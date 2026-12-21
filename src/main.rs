mod algs;
mod app;
mod cases;
mod f2l;
mod gan;
mod input;
mod judge;
mod oll;
mod pll;
mod recognition;
mod scramble;
mod smartcube;
mod solve;
mod stages;
mod stats;
mod storage;
mod terminal;
mod timer;
mod ui;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use crossterm::event;
use ratatui::DefaultTerminal;

use crate::app::App;
use crate::scramble::{Cube333, ScrambleQueue};
use crate::storage::SolveFile;

/// How often to redraw while the timer is running or a key is being held.
const ACTIVE_TICK: Duration = Duration::from_millis(10);
const IDLE_TICK: Duration = Duration::from_millis(100);

/// A Rubik's cube timer for the terminal.
///
/// Hold space until the clock turns green, release to start, and press any
/// key to stop.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Solves file to load and record to, in csTimer's export format.
    /// Created if it doesn't exist. Defaults to zvtimer/solves.txt in your
    /// user data directory.
    file: Option<PathBuf>,

    /// How long space must be held before releasing it starts the timer.
    #[arg(long, value_name = "MILLISECONDS", default_value_t = 300)]
    hold_ms: u64,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let path = match cli.file {
        Some(path) => path,
        None => default_solves_path()?,
    };

    // Load before taking over the terminal so a bad file is reported plainly.
    let (file, solves) = SolveFile::open(path)?;
    let scrambles = ScrambleQueue::spawn(Cube333::new);

    let (mut terminal, key_releases_reported) = terminal::enter()?;
    let mut app = App::new(
        file,
        solves,
        scrambles,
        Duration::from_millis(cli.hold_ms),
        key_releases_reported,
    );
    let result = run(&mut terminal, &mut app);
    terminal::leave();
    result
}

fn run(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    while !app.should_quit {
        let now = Instant::now();
        app.tick(now);
        terminal.draw(|frame| ui::draw(frame, app, now))?;

        let tick = if app.is_active() {
            ACTIVE_TICK
        } else {
            IDLE_TICK
        };
        if event::poll(tick)? {
            // Handle everything that's waiting before drawing again, so a
            // burst of key repeats can't make the display fall behind.
            loop {
                app.handle_event(event::read()?, Instant::now());
                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn default_solves_path() -> Result<PathBuf> {
    let data_dir = dirs::data_dir()
        .context("could not find your user data directory; pass a solves file path instead")?;
    Ok(data_dir.join("zvtimer").join("solves.txt"))
}
