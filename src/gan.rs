//! What a GAN smart cube says over Bluetooth, and what to say to it.
//!
//! This is the fourth generation of GAN's protocol, which the GAN 16 UI,
//! 14 UI and 12 UI Maglev speak. Nothing here touches a radio: [`Cipher`]
//! and [`Tracker`] are given the bytes that arrived and return what they
//! mean and what to send back, which keeps them testable against packets
//! recorded from a real cube. `smartcube.rs` does the talking.
//!
//! The layout of the packets is as csTimer reads them.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use aes::Aes128;
use aes::cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use kewb::{CubieCube, Move};

/// The service the cube offers, the characteristic it notifies on and the
/// one it is written to on.
pub const SERVICE: &str = "00000010-0000-fff7-fff6-fff5fff4fff0";
pub const NOTIFY: &str = "0000fff6-0000-1000-8000-00805f9b34fb";
pub const WRITE: &str = "0000fff5-0000-1000-8000-00805f9b34fb";

/// What the names of the cubes that speak this protocol start with.
pub const NAME_PREFIXES: [&str; 2] = ["GAN", "MG"];

/// Every message sent to the cube is this long.
pub const REQUEST_LENGTH: usize = 20;
pub type Request = [u8; REQUEST_LENGTH];

const KEY: [u8; 16] = [
    0x01, 0x02, 0x42, 0x28, 0x31, 0x91, 0x16, 0x07, 0x20, 0x05, 0x18, 0x54, 0x42, 0x11, 0x12, 0x53,
];
const IV: [u8; 16] = [
    0x11, 0x03, 0x32, 0x28, 0x21, 0x01, 0x76, 0x27, 0x20, 0x95, 0x78, 0x14, 0x32, 0x12, 0x02, 0x43,
];

/// The cube's Bluetooth address as it advertises it: the last six of the
/// first nine bytes of its manufacturer data, back to front. This is what
/// its messages are keyed with, and is there for the systems (macOS among
/// them) that don't tell a program a device's address.
pub fn address_from_advert(manufacturer_data: &[u8]) -> Option<[u8; 6]> {
    let data = &manufacturer_data[..manufacturer_data.len().min(9)];
    let mut address: [u8; 6] = data.last_chunk::<6>().copied()?;
    address.reverse();
    Some(address)
}

/// Encrypts what is sent to a cube and decrypts what it sends.
///
/// The cipher is AES-128 with a key and IV made from fixed ones and the
/// cube's address. Only the first and the last 16 bytes of a message are
/// encrypted, each as a block of its own, and they overlap in a message
/// shorter than 32 bytes.
pub struct Cipher {
    aes: Aes128,
    iv: [u8; 16],
}

impl Cipher {
    /// `address` is the cube's Bluetooth address, as it is written.
    pub fn new(address: [u8; 6]) -> Self {
        let (mut key, mut iv) = (KEY, IV);
        for (place, &byte) in address.iter().rev().enumerate() {
            key[place] = ((u16::from(key[place]) + u16::from(byte)) % 255) as u8;
            iv[place] = ((u16::from(iv[place]) + u16::from(byte)) % 255) as u8;
        }
        Self {
            aes: Aes128::new(&key.into()),
            iv,
        }
    }

    /// Does nothing to a message too short to be one.
    pub fn decrypt(&self, message: &mut [u8]) {
        if message.len() < 16 {
            return;
        }
        if message.len() > 16 {
            self.block(message, message.len() - 16, false);
        }
        self.block(message, 0, false);
    }

    pub fn encrypt(&self, message: &mut [u8]) {
        if message.len() < 16 {
            return;
        }
        self.block(message, 0, true);
        if message.len() > 16 {
            self.block(message, message.len() - 16, true);
        }
    }

    fn block(&self, message: &mut [u8], at: usize, encrypt: bool) {
        let bytes: &mut [u8; 16] = (&mut message[at..at + 16])
            .try_into()
            .expect("sixteen bytes were asked for");
        let mut block = aes::Block::from(*bytes);
        if encrypt {
            for (byte, mask) in block.iter_mut().zip(self.iv) {
                *byte ^= mask;
            }
            self.aes.encrypt_block(&mut block);
        } else {
            self.aes.decrypt_block(&mut block);
            for (byte, mask) in block.iter_mut().zip(self.iv) {
                *byte ^= mask;
            }
        }
        bytes.copy_from_slice(&block);
    }
}

/// Asks the cube where its pieces are.
pub fn request_state() -> Request {
    request(&[0xDD, 0x04, 0x00, 0xED])
}

/// Asks the cube how full its battery is.
pub fn request_battery() -> Request {
    request(&[0xDD, 0x04, 0x00, 0xEF])
}

/// Asks the cube for turns it has made: `count` of them, the latest
/// numbered `newest`.
fn request_history(newest: u8, count: u8) -> Request {
    // The answer always starts at an odd number and holds an even number
    // of turns, and the cube gives nonsense for turns from before its
    // numbering last went round.
    let newest = if newest.is_multiple_of(2) {
        newest.wrapping_sub(1)
    } else {
        newest
    };
    let count = (count + count % 2).min(newest.saturating_add(1));
    request(&[0xD1, 0x04, newest, 0x00, count, 0x00])
}

fn request(start: &[u8]) -> Request {
    let mut request = [0; REQUEST_LENGTH];
    request[..start.len()].copy_from_slice(start);
    request
}

/// Something learnt from a message, or to be done about it.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Where the cube's pieces are now. `turned` if this follows a turn,
    /// rather than being where they already were.
    State { cube: CubieCube, turned: bool },
    /// How full the battery is, out of 100.
    Battery(u8),
    /// This should be sent to the cube.
    Send(Request),
}

/// The faces in the order the cube numbers them, each with its bit in a
/// turn's message.
const FACE_BITS: [u8; 6] = [2, 32, 8, 1, 16, 4];
/// The clockwise, half and anticlockwise turn of each face, in that order.
const TURNS: [[Move; 3]; 6] = [
    [Move::U, Move::U2, Move::U3],
    [Move::R, Move::R2, Move::R3],
    [Move::F, Move::F2, Move::F3],
    [Move::D, Move::D2, Move::D3],
    [Move::L, Move::L2, Move::L3],
    [Move::B, Move::B2, Move::B3],
];
/// Which of those faces each face is in a history of turns, which numbers
/// them another way: D, U, B, F, L, R.
const HISTORY_FACES: [usize; 6] = [3, 0, 5, 2, 4, 1];

/// Where kewb keeps each corner and edge, in the order the cube lists them:
/// corners URF, UFL, ULB, UBR, DFR, DLF, DBL, DRB, and edges UR, UF, UL, UB,
/// DR, DF, DL, DB, FR, FL, BL, BR.
const CORNERS: [usize; 8] = [2, 3, 0, 1, 5, 4, 7, 6];
const EDGES: [usize; 12] = [5, 6, 7, 4, 9, 8, 11, 10, 2, 3, 0, 1];

/// A state message is ignored for this long after a turn, since the turns
/// that would explain it may still be on their way.
const SETTLE: Duration = Duration::from_millis(500);
/// With this many turns waiting on missing ones, the missing ones aren't
/// coming, and the cube is asked where everything is instead.
const MOST_WAITING: usize = 16;

/// Follows a cube's state from its messages.
///
/// The cube says where its pieces are when asked, and reports each turn as
/// it is made. Turns are numbered, so one that was lost on the way shows as
/// a gap: the turns after it wait while the cube is asked for the missing
/// ones, so that the state is never wrong, only late. If they never come,
/// the pieces are put where the cube next says they are.
#[derive(Default)]
pub struct Tracker {
    /// Where the pieces are after the last turn followed. None until the
    /// cube has said.
    cube: Option<CubieCube>,
    /// The number of that turn.
    followed: u8,
    /// The number of the latest turn the cube has mentioned.
    latest: u8,
    /// Turns that came after a gap, in order.
    waiting: VecDeque<(u8, Move)>,
    last_turn: Option<Instant>,
    /// What takes where the cube says its pieces are to where they are
    /// taken to be, which differ once the cube has been marked solved.
    /// Worked out whenever the cube says where they are with no turn
    /// missing.
    apart: Option<CubieCube>,
    /// Whether the cube has been asked for missed turns since it last
    /// said where its pieces are, and they haven't come.
    asked: bool,
}

impl Tracker {
    /// Takes the state the cube is in to be solved, whatever the cube
    /// thinks, for when the two have come apart.
    pub fn mark_solved(&mut self) -> Vec<Event> {
        if self.cube.is_none() {
            return Vec::new();
        }
        self.cube = Some(CubieCube::default());
        self.state(false).into_iter().collect()
    }

    /// What a decrypted message from the cube means.
    pub fn message(&mut self, message: &[u8], now: Instant) -> Vec<Event> {
        let mut events = Vec::new();
        match message {
            [0x01, ..] => self.turns(message, now, &mut events),
            [0xED, ..] if message.len() >= 15 => self.reported(message, now, &mut events),
            [0xD1, length, newest, turns @ ..] => {
                let count = usize::from(length.saturating_sub(1)) * 2;
                for place in 0..count.min(turns.len() * 2) {
                    let nibble = turns[place / 2] >> (4 - 4 * (place % 2)) & 0xF;
                    let face = usize::from(nibble >> 1);
                    if face < 6 {
                        let turn = TURNS[HISTORY_FACES[face]][usize::from(nibble & 1) * 2];
                        self.recover(newest.wrapping_sub(place as u8), turn);
                    }
                }
                self.follow(false, &mut events);
            }
            [0xEF, length, ..] => {
                if let Some(&level) = message.get(usize::from(*length) + 1) {
                    events.push(Event::Battery(level.min(100)));
                }
            }
            _ => {}
        }
        events
    }

    /// One or more turns, nine bytes each: a clock reading, the turn's
    /// number, and which turn it was.
    fn turns(&mut self, message: &[u8], now: Instant, events: &mut Vec<Event>) {
        self.last_turn = Some(now);
        if self.cube.is_none() {
            return;
        }
        for record in message.chunks_exact(9).take_while(|record| record[0] == 1) {
            let number = record[6];
            self.latest = number;
            let face = FACE_BITS.iter().position(|&bit| bit == record[8] & 0x3F);
            let by = usize::from(record[8] >> 6);
            let (Some(face), true) = (face, by < 3) else {
                break;
            };
            // 0 is clockwise, 1 anticlockwise and 2 a half turn.
            let turn = TURNS[face][[0, 2, 1][by]];
            let known = number == self.followed
                || self.waiting.iter().any(|&(waiting, _)| waiting == number);
            if !known {
                self.waiting.push_back((number, turn));
            }
        }
        self.follow(true, events);
    }

    /// Where the cube says its pieces are, and the number of its last turn.
    fn reported(&mut self, message: &[u8], now: Instant, events: &mut Vec<Event>) {
        self.latest = message[2];
        if self.cube.is_none() {
            // A message read with the wrong key gives no possible cube.
            if let Some(cube) = parse_state(message) {
                self.cube = Some(cube);
                self.followed = self.latest;
                self.waiting.clear();
                events.extend(self.state(false));
            }
            return;
        }
        // After that the turns are followed, and this only shows whether
        // any were missed. A turn numbered 0 can't be told from one a whole
        // round of the numbering ago.
        let settled = self
            .last_turn
            .is_none_or(|last| now.saturating_duration_since(last) > SETTLE);
        let behind = self.latest.wrapping_sub(self.followed);
        let said = parse_state(message);
        if behind == 0 {
            self.asked = false;
            if let (Some(cube), Some(said)) = (self.cube, said) {
                self.apart = Some(cube * crate::judge::inverse(&said));
            }
        } else if let (true, true, Some(said)) = (settled, self.asked, said) {
            // The missed turns were asked for and haven't come, which
            // would leave every turn after them waiting for good.
            let apart = self.apart.unwrap_or_default();
            self.cube = Some(apart * said);
            self.followed = self.latest;
            self.waiting.clear();
            self.asked = false;
            events.extend(self.state(true));
        } else if settled {
            self.asked = true;
            if self.latest != 0 {
                let newest = self
                    .waiting
                    .front()
                    .map_or(self.latest.wrapping_add(1), |&(number, _)| number);
                events.push(Event::Send(request_history(
                    newest,
                    behind.saturating_add(1),
                )));
            }
        }
    }

    /// Puts a turn the cube was asked for where it belongs, if it is one
    /// that was missing.
    fn recover(&mut self, number: u8, turn: Move) {
        if self.cube.is_none() || self.waiting.iter().any(|&(waiting, _)| waiting == number) {
            return;
        }
        // The turns asked for come newest first, so each goes in front of
        // the last. Whether `number` is after `from` and no later than
        // `to`, the numbering going round at 255:
        let between = |from: u8, to: u8| {
            let gap = number.wrapping_sub(from);
            gap > 0 && gap <= to.wrapping_sub(from)
        };
        let wanted = match self.waiting.front() {
            Some(&(first, _)) => number == first.wrapping_sub(1) && between(self.followed, first),
            None => between(self.followed, self.latest),
        };
        if wanted {
            self.waiting.push_front((number, turn));
        }
    }

    /// Makes the turns that are waiting, up to the first gap, and asks for
    /// what is missing if `ask`.
    fn follow(&mut self, ask: bool, events: &mut Vec<Event>) {
        while let Some(&(number, turn)) = self.waiting.front() {
            let ahead = number.wrapping_sub(self.followed);
            if ahead > 1 {
                if ask {
                    events.push(Event::Send(request_history(number, ahead)));
                }
                break;
            }
            self.waiting.pop_front();
            if ahead == 1 {
                self.cube = self.cube.map(|cube| cube.apply_move(turn));
                self.followed = number;
                events.extend(self.state(true));
            }
        }
        if self.waiting.len() > MOST_WAITING {
            // Start again from wherever the cube says it is.
            *self = Self::default();
            events.push(Event::Send(request_state()));
        }
    }

    fn state(&self, turned: bool) -> Option<Event> {
        let cube = self.cube?;
        Some(Event::State { cube, turned })
    }
}

/// `count` bits of a message from bit `start`, the first bit of a byte
/// being its highest.
fn bits(message: &[u8], start: usize, count: usize) -> usize {
    (start..start + count).fold(0, |value, bit| {
        let byte = message.get(bit / 8).copied().unwrap_or(0);
        value << 1 | usize::from(byte >> (7 - bit % 8) & 1)
    })
}

/// The cube a state message describes, if it is one that could be. The
/// message leaves out the last corner and the last edge, which are whatever
/// the others leave.
fn parse_state(message: &[u8]) -> Option<CubieCube> {
    let solved = CubieCube::default();
    let mut cube = solved;

    let mut corners = [(0, 0); 8];
    for (place, corner) in corners.iter_mut().take(7).enumerate() {
        *corner = (
            bits(message, 32 + place * 3, 3),
            bits(message, 53 + place * 2, 2),
        );
    }
    let (others, twists) = corners[..7]
        .iter()
        .fold((0, 0), |(pieces, twists), &(piece, twist)| {
            (pieces ^ piece, twists + twist)
        });
    corners[7] = (others, (3 - twists % 3) % 3);
    for (place, (piece, twist)) in corners.into_iter().enumerate() {
        if twist > 2 {
            return None;
        }
        cube.cp[CORNERS[place]] = solved.cp[CORNERS[piece]];
        cube.co[CORNERS[place]] = twist as u8;
    }

    let mut edges = [(0, 0); 12];
    for (place, edge) in edges.iter_mut().take(11).enumerate() {
        *edge = (
            bits(message, 69 + place * 4, 4),
            bits(message, 113 + place, 1),
        );
    }
    edges[11] = edges[..11]
        .iter()
        .fold((0, 0), |(pieces, flips), &(piece, flip)| {
            (pieces ^ piece, flips ^ flip)
        });
    for (place, (piece, flip)) in edges.into_iter().enumerate() {
        cube.ep[EDGES[place]] = solved.ep[*EDGES.get(piece)?];
        cube.eo[EDGES[place]] = flip as u8;
    }

    cube.is_solvable().then_some(cube)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kewb::FaceCube;

    /// The address of the GAN 16 UI the messages below were recorded from.
    const ADDRESS: [u8; 6] = [0x54, 0x6C, 0x50, 0x89, 0xFF, 0x89];
    const SOLVED: &str = "UUUUUUUUURRRRRRRRRFFFFFFFFFDDDDDDDDDLLLLLLLLLBBBBBBBBB";
    const AFTER_R: &str = "UUFUUFUUFRRRRRRRRRFFDFFDFFDDDBDDBDDBLLLLLLLLLUBBUBBUBB";

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len() / 2)
            .map(|at| u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).unwrap())
            .collect()
    }

    fn decrypted(hex: &str) -> Vec<u8> {
        let mut message = bytes(hex);
        Cipher::new(ADDRESS).decrypt(&mut message);
        message
    }

    /// The stickers of each state the events give, and whether each
    /// followed a turn.
    fn states(events: &[Event]) -> Vec<(String, bool)> {
        let state = |event: &Event| match event {
            Event::State { cube, turned } => {
                Some((FaceCube::try_from(cube).unwrap().to_string(), *turned))
            }
            _ => None,
        };
        events.iter().filter_map(state).collect()
    }

    /// A tracker that has been told the cube is solved, its last turn
    /// numbered 9.
    fn tracker(now: Instant) -> Tracker {
        let mut tracker = Tracker::default();
        let mut solved = vec![
            0xED, 0x0E, 9, 0, 0x05, 0x39, 0x70, 0, 0, 0x09, 0x1A, 0x2B, 0x3C,
        ];
        solved.extend([0x4D, 0, 0, 0, 0, 0, 0]);
        let events = tracker.message(&solved, now);
        assert_eq!(states(&events), [(SOLVED.to_owned(), false)]);
        tracker
    }

    /// The message for a turn: its number, and the byte that says which.
    fn turn(number: u8, which: u8) -> Vec<u8> {
        vec![
            1, 7, 0, 0, 0, 0, number, 0, which, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]
    }

    #[test]
    fn requests_are_encrypted_as_the_cube_expects() {
        let cipher = Cipher::new(ADDRESS);
        let mut state = request_state();
        cipher.encrypt(&mut state);
        assert_eq!(
            state.to_vec(),
            bytes("B8F39DA2698DB6283C02D97E311D576E370C378E")
        );
        let mut battery = request_battery();
        cipher.encrypt(&mut battery);
        assert_eq!(
            battery.to_vec(),
            bytes("2E409B7CEC2B3B0639533D6C967C6F4957D5F7BA")
        );

        cipher.decrypt(&mut state);
        assert_eq!(state, request_state());
    }

    #[test]
    fn the_address_is_read_from_the_end_of_an_advert() {
        let advert = [0x01, 0x00, 0x00, 0x89, 0xFF, 0x89, 0x50, 0x6C, 0x54, 0xAA];
        assert_eq!(address_from_advert(&advert), Some(ADDRESS));
        assert_eq!(address_from_advert(&advert[3..9]), Some(ADDRESS));
        assert_eq!(address_from_advert(&advert[..5]), None);
    }

    #[test]
    fn a_recorded_cube_is_followed_turn_by_turn() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        let mut message = |hex: &str| tracker.message(&decrypted(hex), now);

        // A turn before the cube has said where its pieces are is no use.
        assert_eq!(message("CD7E806D7924D145C784B17CF5A0589627324956"), []);

        let solved = message("ECEA9AF51654B14CAA548FB5F59046F8F608777E");
        assert_eq!(states(&solved), [(SOLVED.to_owned(), false)]);
        // R, then R' twice, then R.
        let turned = message("ECBCFFA1DB130C77DFB8952FC72B1912B4A6F5D1");
        assert_eq!(states(&turned), [(AFTER_R.to_owned(), true)]);
        // The cube saying where it now is changes nothing.
        assert_eq!(message("5F215373B9406E323C7710ABAE9A066981179B55"), []);
        let back = message("2222C9A13D9CC3A26855D633C44E572D75D7413B");
        assert_eq!(states(&back), [(SOLVED.to_owned(), true)]);
        let other_way = message("34E033CCF092387DF45ABF15DFC6A6B91CE8A78D");
        assert_ne!(states(&other_way), states(&turned));
        let back = message("52CC99E8830EE884D9A2377738E512C408DE9C14");
        assert_eq!(states(&back), [(SOLVED.to_owned(), true)]);

        assert_eq!(
            message("7C741B5B73F37291ECF656238D05898E7F275E9E"),
            [Event::Battery(100)]
        );
    }

    #[test]
    fn a_cube_that_is_not_solved_says_where_its_pieces_are() {
        let mut tracker = Tracker::default();
        let events = tracker.message(
            &decrypted("5F215373B9406E323C7710ABAE9A066981179B55"),
            Instant::now(),
        );
        assert_eq!(states(&events), [(AFTER_R.to_owned(), false)]);
    }

    #[test]
    fn a_message_read_with_the_wrong_key_is_ignored() {
        let mut message = bytes("5F215373B9406E323C7710ABAE9A066981179B55");
        Cipher::new([1, 2, 3, 4, 5, 6]).decrypt(&mut message);
        assert_eq!(Tracker::default().message(&message, Instant::now()), []);
    }

    #[test]
    fn a_turn_that_was_lost_is_asked_for_and_put_back_in_order() {
        let now = Instant::now();
        let mut tracker = tracker(now);

        // Turn 10 never arrives. Turn 11, an R, waits for it.
        let asked = tracker.message(&turn(11, 0x20), now);
        let mut history = [0; REQUEST_LENGTH];
        history[..6].copy_from_slice(&[0xD1, 0x04, 11, 0, 2, 0]);
        assert_eq!(asked, [Event::Send(history)]);

        // The cube's answer: turn 11 was an R and turn 10 a U'.
        let events = tracker.message(&[0xD1, 2, 11, 0xA3], now);
        let expected = [Move::U3, Move::R].map(|_| ());
        assert_eq!(states(&events).len(), expected.len());
        let last = CubieCube::default().apply_moves(&[Move::U3, Move::R]);
        assert_eq!(
            events.last(),
            Some(&Event::State {
                cube: last,
                turned: true
            })
        );

        // Nothing is left waiting: the next turn is followed at once.
        let next = tracker.message(&turn(12, 0x42), now);
        let after = last.apply_move(Move::U3);
        assert_eq!(
            next,
            [Event::State {
                cube: after,
                turned: true
            }]
        );
    }

    #[test]
    fn a_state_ahead_of_the_turns_followed_asks_for_what_was_missed() {
        let now = Instant::now();
        let mut tracker = tracker(now);
        let mut state = vec![0xED, 0x0E, 11, 0];
        state.extend([0; 16]);

        // Straight after a turn, the turns may just not have arrived yet.
        tracker.message(&turn(9, 0x20), now);
        assert_eq!(
            tracker.message(&state, now + Duration::from_millis(100)),
            []
        );

        let asked = tracker.message(&state, now + Duration::from_secs(1));
        let mut history = [0; REQUEST_LENGTH];
        history[..6].copy_from_slice(&[0xD1, 0x04, 11, 0, 4, 0]);
        assert_eq!(asked, [Event::Send(history)]);

        let events = tracker.message(&[0xD1, 3, 11, 0xA3, 0x00], now);
        let cube = CubieCube::default().apply_moves(&[Move::U3, Move::R]);
        assert_eq!(events.last(), Some(&Event::State { cube, turned: true }));
    }

    /// The message in which a solved cube says where its pieces are,
    /// after the turn with this number.
    fn solved_state(number: u8) -> Vec<u8> {
        let mut solved = vec![
            0xED, 0x0E, number, 0, 0x05, 0x39, 0x70, 0, 0, 0x09, 0x1A, 0x2B, 0x3C,
        ];
        solved.extend([0x4D, 0, 0, 0, 0, 0, 0]);
        solved
    }

    #[test]
    fn missed_turns_that_never_come_are_made_up_for_by_where_the_cube_says_it_is() {
        let now = Instant::now();
        let later = |seconds| now + Duration::from_secs(seconds);
        let mut tracker = tracker(now);
        let turned = CubieCube::default().apply_move(Move::U);
        tracker.message(&turn(10, 0x02), now);

        // Two turns went missing, and a third is waiting behind them.
        assert_eq!(tracker.message(&turn(13, 0x20), now).len(), 1);
        let asked = tracker.message(&solved_state(13), later(1));
        assert!(matches!(asked[..], [Event::Send(_)]));

        // Nothing came of asking, and the cube says it is solved.
        let events = tracker.message(&solved_state(13), later(2));
        let cube = CubieCube::default();
        assert_eq!(events, [Event::State { cube, turned: true }]);

        // The turns after that are followed as before.
        let events = tracker.message(&turn(14, 0x02), later(2));
        assert_eq!(
            events,
            [Event::State {
                cube: turned,
                turned: true
            }]
        );
    }

    #[test]
    fn a_cube_marked_solved_stays_apart_from_where_the_cube_says_it_is() {
        let now = Instant::now();
        let later = |seconds| now + Duration::from_secs(seconds);
        let mut tracker = tracker(now);
        tracker.message(&turn(10, 0x02), now);
        tracker.mark_solved();
        // The cube now says where its pieces are, which isn't where they
        // are taken to be. What is between the two is kept.
        assert_eq!(tracker.message(&solved_state(10), later(1)), []);

        // Turns go missing, and the cube is back where it said it was.
        tracker.message(&solved_state(12), later(2));
        let events = tracker.message(&solved_state(12), later(3));
        assert_eq!(states(&events), [(SOLVED.to_owned(), true)]);
    }

    #[test]
    fn half_turns_and_every_face_are_understood() {
        let now = Instant::now();
        let mut tracker = tracker(now);
        let turns = [
            (0x02, Move::U),
            (0x60, Move::R3),
            (0x88, Move::F2),
            (0x01, Move::D),
            (0x50, Move::L3),
            (0x04, Move::B),
        ];
        let mut cube = CubieCube::default();
        for (number, (which, turn)) in (10..).zip(turns) {
            cube = cube.apply_move(turn);
            let events = tracker.message(&self::turn(number, which), now);
            assert_eq!(events, [Event::State { cube, turned: true }], "{turn}");
        }
    }

    #[test]
    fn the_cube_can_be_taken_to_be_solved() {
        let now = Instant::now();
        let mut tracker = tracker(now);
        tracker.message(&turn(10, 0x20), now);

        let events = tracker.mark_solved();
        assert_eq!(states(&events), [(SOLVED.to_owned(), false)]);
        let events = tracker.message(&turn(11, 0x60), now);
        let cube = CubieCube::default().apply_move(Move::R3);
        assert_eq!(events, [Event::State { cube, turned: true }]);
    }
}
