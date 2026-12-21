//! A smart cube over Bluetooth.
//!
//! [`Link`] finds a cube and follows it on a thread of its own, so the UI
//! never waits on a radio. What the cube says is made sense of by `gan.rs`;
//! this is only the finding, connecting, and passing of bytes.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use btleplug::api::{
    Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Manager, Peripheral};
use futures::{FutureExt, StreamExt};
use kewb::CubieCube;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use uuid::Uuid;

use crate::gan::{self, Cipher, Event, Tracker};

/// How long to look for a cube before giving up.
const LOOK_FOR: Duration = Duration::from_secs(30);
/// How often to look at what has been found, and then to check the cube is
/// still there.
const LOOK_EVERY: Duration = Duration::from_millis(500);
const CHECK_EVERY: Duration = Duration::from_secs(2);
/// The battery is asked after every this many checks.
const BATTERY_EVERY: u32 = 60;

/// How things stand with the cube.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Looking,
    /// A cube with this name was found.
    Connecting(String),
    Connected(String),
    /// There is no cube any more, or never was, and this is why. Nothing
    /// follows it.
    Lost(String),
}

/// News from the cube.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Status(Status),
    /// Where the cube's pieces are as of `at`. `turned` if a turn has just
    /// been made, rather than this being where they already were.
    State {
        cube: CubieCube,
        turned: bool,
        at: Instant,
    },
    /// How full the battery is, out of 100.
    Battery(u8),
}

enum Command {
    MarkSolved,
}

/// A cube being looked for or followed. Dropping it disconnects.
pub struct Link {
    updates: Receiver<Update>,
    commands: UnboundedSender<Command>,
}

impl Link {
    /// Starts looking for a cube. How that goes is told by the updates.
    pub fn open() -> Self {
        let (updates, receiver) = channel();
        let (commands, received) = unbounded_channel();
        thread::spawn(move || {
            let outcome = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|runtime| runtime.block_on(follow(&updates, received)));
            if let Err(error) = outcome {
                // Nobody is listening if the link was dropped meanwhile.
                let _ = updates.send(Update::Status(Status::Lost(format!("{error:#}"))));
            }
        });
        Self {
            updates: receiver,
            commands,
        }
    }

    /// The next piece of news, if there is any waiting.
    pub fn try_next(&self) -> Option<Update> {
        self.updates.try_recv().ok()
    }

    /// Takes the cube to be solved as it is now, whatever it thinks.
    pub fn mark_solved(&self) {
        let _ = self.commands.send(Command::MarkSolved);
    }
}

/// Finds a cube and passes on what it says until the link is dropped, which
/// is the only way this ends well.
async fn follow(updates: &Sender<Update>, mut commands: UnboundedReceiver<Command>) -> Result<()> {
    let status = |status| updates.send(Update::Status(status)).is_ok();

    status(Status::Looking);
    let manager = Manager::new().await.context("Bluetooth isn't available")?;
    let adapters = manager.adapters().await?;
    let adapter = adapters.first().context("there is no Bluetooth adapter")?;
    adapter
        .start_scan(ScanFilter::default())
        .await
        .context("couldn't look for Bluetooth devices")?;
    let started = Instant::now();
    let (cube, name, address) = loop {
        if commands.is_closed() {
            return Ok(());
        }
        if let Some(found) = find(&adapter.peripherals().await?, started.elapsed()).await {
            break found;
        }
        if started.elapsed() > LOOK_FOR {
            bail!("no cube found: turn a face to wake it, and close any other app using it");
        }
        tokio::time::sleep(LOOK_EVERY).await;
    };
    let _ = adapter.stop_scan().await;

    if !status(Status::Connecting(name.clone())) {
        return Ok(());
    }
    cube.connect()
        .await
        .context("couldn't connect to the cube")?;
    let outcome = talk(&cube, address, &name, updates, &mut commands).await;
    let _ = cube.disconnect().await;
    outcome
}

/// A cube among the devices seen so far, with its name and address. A
/// cube's address is in what it advertises, which may come a moment after
/// its name; where the system gives the address itself that will do, once
/// the advert has had `waited` long enough to turn up.
async fn find(seen: &[Peripheral], waited: Duration) -> Option<(Peripheral, String, [u8; 6])> {
    for device in seen {
        let Ok(Some(properties)) = device.properties().await else {
            continue;
        };
        let Some(name) = properties.local_name else {
            continue;
        };
        if !gan::NAME_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            continue;
        }
        // GAN's adverts are under company numbers ending 01.
        let mut adverts: Vec<_> = properties.manufacturer_data.iter().collect();
        adverts.sort_by_key(|&(&company, _)| (company & 0xFF != 1, company));
        let advertised = adverts
            .into_iter()
            .find_map(|(_, data)| gan::address_from_advert(data));
        let given = Some(properties.address.into_inner())
            .filter(|address| *address != [0; 6] && waited > Duration::from_secs(3));
        if let Some(address) = advertised.or(given) {
            return Some((device.clone(), name, address));
        }
    }
    None
}

async fn talk(
    cube: &Peripheral,
    address: [u8; 6],
    name: &str,
    updates: &Sender<Update>,
    commands: &mut UnboundedReceiver<Command>,
) -> Result<()> {
    cube.discover_services().await?;
    let characteristic = |uuid: &str| -> Result<Characteristic> {
        let (service, uuid) = (Uuid::parse_str(gan::SERVICE)?, Uuid::parse_str(uuid)?);
        cube.characteristics()
            .into_iter()
            .find(|found| found.uuid == uuid && found.service_uuid == service)
            .ok_or_else(|| anyhow!("{name} isn't a kind of cube this knows how to talk to"))
    };
    let (notify, write) = (characteristic(gan::NOTIFY)?, characteristic(gan::WRITE)?);
    let write_type = if write
        .properties
        .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
    {
        WriteType::WithoutResponse
    } else {
        WriteType::WithResponse
    };

    let cipher = Cipher::new(address);
    let send = async |mut request: gan::Request| {
        cipher.encrypt(&mut request);
        cube.write(&write, &request, write_type).await
    };
    let mut tracker = Tracker::default();
    let mut notifications = cube.notifications().await?.fuse();
    cube.subscribe(&notify).await?;
    send(gan::request_state()).await?;
    send(gan::request_battery()).await?;
    if updates
        .send(Update::Status(Status::Connected(name.to_owned())))
        .is_err()
    {
        return Ok(());
    }

    let mut check = tokio::time::interval(CHECK_EVERY);
    let mut checks = 0;
    loop {
        let events = futures::select! {
            notification = notifications.next() => {
                let notification = notification.context("the cube disconnected")?;
                if notification.uuid != notify.uuid {
                    continue;
                }
                let mut message = notification.value;
                cipher.decrypt(&mut message);
                tracker.message(&message, Instant::now())
            }
            command = Box::pin(commands.recv()).fuse() => match command {
                Some(Command::MarkSolved) => tracker.mark_solved(),
                // The link was dropped.
                None => return Ok(()),
            },
            _ = Box::pin(check.tick()).fuse() => {
                if !cube.is_connected().await.unwrap_or(false) {
                    bail!("the cube disconnected");
                }
                checks += 1;
                if checks % BATTERY_EVERY == 0 {
                    send(gan::request_battery()).await?;
                }
                Vec::new()
            }
        };
        for event in events {
            let update = match event {
                Event::Send(request) => {
                    // What was asked for is asked for again if it is still
                    // wanted, so a write that fails can be let go.
                    let _ = send(request).await;
                    continue;
                }
                Event::State { cube, turned } => Update::State {
                    cube,
                    turned,
                    at: Instant::now(),
                },
                Event::Battery(level) => Update::Battery(level),
            };
            if updates.send(update).is_err() {
                return Ok(());
            }
        }
    }
}
