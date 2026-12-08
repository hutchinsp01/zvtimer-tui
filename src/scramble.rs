//! Scramble generation.
//!
//! [`Scrambler`] is the extension point for other puzzles or scramble styles.
//! [`ScrambleQueue`] runs one on a background thread so the UI never waits on
//! a slow search.

use std::sync::mpsc::{Receiver, sync_channel};
use std::thread;

use kewb::generators::generate_random_state;
use kewb::scramble::scramble_from_state;
use kewb::{DataTable, Solver};

/// Produces scrambles for one puzzle.
pub trait Scrambler {
    fn next_scramble(&mut self) -> String;
}

/// 3x3x3 scrambles generated the way the WCA requires: pick a cube state
/// uniformly at random from all 43 quintillion, then find a short move
/// sequence that reaches it.
pub struct Cube333 {
    table: DataTable,
}

impl Cube333 {
    /// The solver looks for solutions strictly shorter than this, so
    /// scrambles are at most 21 moves. That usually takes milliseconds but
    /// occasionally seconds; one move tighter is far slower still.
    const SEARCH_BOUND: u8 = 22;

    /// WCA regulation 4b3: the scrambled state must need at least two moves
    /// to solve.
    const MIN_MOVES: usize = 2;

    /// Builds the solver's lookup tables, which takes a moment.
    pub fn new() -> Self {
        Self {
            table: DataTable::default(),
        }
    }
}

impl Scrambler for Cube333 {
    fn next_scramble(&mut self) -> String {
        loop {
            let mut solver = Solver::new(&self.table, Self::SEARCH_BOUND, None);
            // The scramble is the inverse of the solver's solution. The
            // solver tries shorter solutions first, so a state that is one
            // move from solved always comes back as a one-move scramble.
            let Ok(moves) = scramble_from_state(generate_random_state(), &mut solver) else {
                continue;
            };
            if moves.len() >= Self::MIN_MOVES {
                let moves: Vec<String> = moves.iter().map(ToString::to_string).collect();
                return moves.join(" ");
            }
        }
    }
}

/// Scrambles generated ahead of time on a background thread.
pub struct ScrambleQueue {
    ready: Receiver<String>,
}

impl ScrambleQueue {
    /// How many scrambles to keep generated ahead of the one on screen.
    const BUFFERED: usize = 3;

    /// Starts generating scrambles. The scrambler is built on the worker
    /// thread too, since setting one up can be slow.
    pub fn spawn<S, F>(make_scrambler: F) -> Self
    where
        S: Scrambler,
        F: FnOnce() -> S + Send + 'static,
    {
        let (sender, ready) = sync_channel(Self::BUFFERED);
        thread::spawn(move || {
            let mut scrambler = make_scrambler();
            // `send` blocks while the buffer is full and fails once the
            // queue has been dropped, which ends the thread.
            while sender.send(scrambler.next_scramble()).is_ok() {}
        });
        Self { ready }
    }

    /// The next scramble, if one has been generated yet.
    pub fn try_next(&self) -> Option<String> {
        self.ready.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;
    use std::time::Duration;

    use kewb::{CubieCube, Move};

    fn parse(scramble: &str) -> Vec<Move> {
        scramble
            .split(' ')
            .map(|turn| Move::from_str(turn).expect("scramble uses standard notation"))
            .collect()
    }

    #[test]
    fn cube333_scrambles_are_valid_wca_scrambles() {
        let mut scrambler = Cube333::new();

        for _ in 0..20 {
            let scramble = scrambler.next_scramble();
            let moves = parse(&scramble);

            assert!((2..=21).contains(&moves.len()), "bad length: {scramble}");
            assert_ne!(
                CubieCube::from(&moves),
                CubieCube::default(),
                "scramble leaves the cube solved: {scramble}"
            );
            for pair in moves.windows(2) {
                assert!(
                    !pair[0].is_same_layer(pair[1]),
                    "consecutive turns of one face: {scramble}"
                );
            }
        }
    }

    #[test]
    fn cube333_scrambles_differ() {
        let mut scrambler = Cube333::new();
        assert_ne!(scrambler.next_scramble(), scrambler.next_scramble());
    }

    struct Counting(u32);

    impl Scrambler for Counting {
        fn next_scramble(&mut self) -> String {
            self.0 += 1;
            format!("scramble {}", self.0)
        }
    }

    #[test]
    fn queue_hands_out_scrambles_in_order() {
        let queue = ScrambleQueue::spawn(|| Counting(0));

        let mut received = Vec::new();
        while received.len() < 5 {
            match queue.try_next() {
                Some(scramble) => received.push(scramble),
                None => thread::sleep(Duration::from_millis(1)),
            }
        }

        let expected: Vec<String> = (1..=5).map(|n| format!("scramble {n}")).collect();
        assert_eq!(received, expected);
    }
}
