//! Scramble generation.
//!
//! [`Scrambler`] is the extension point for other puzzles or scramble styles.
//! [`ScrambleQueue`] runs one on a background thread so the UI never waits on
//! a slow search.

use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use kewb::generators::generate_random_state;
use kewb::scramble::scramble_from_state;
use kewb::{CubieCube, DataTable, Move, Solver};
use rand::Rng;
use rand::seq::{IndexedRandom, SliceRandom};

use crate::oll::{self, OllCase};

/// What a scramble should leave to be solved.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ScrambleKind {
    /// The whole cube, from a random state.
    #[default]
    Random,
    /// Only the last layer's orientation: one of the OLL cases with these
    /// numbers, picked at random each time. With no numbers this is the
    /// same as `Random`.
    Oll(Vec<u8>),
}

/// Produces scrambles for one puzzle.
pub trait Scrambler {
    fn next_scramble(&mut self) -> String;

    /// Changes the kind of scramble produced from now on. Scramblers that
    /// only make one kind ignore this.
    fn set_kind(&mut self, _kind: &ScrambleKind) {}
}

/// 3x3x3 scrambles generated the way the WCA requires: pick a cube state
/// uniformly at random from all 43 quintillion, then find a short move
/// sequence that reaches it. Scrambles for a case are made the same way,
/// from a state picked at random among those that have the case.
pub struct Cube333 {
    table: DataTable,
    kind: ScrambleKind,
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
            kind: ScrambleKind::Random,
        }
    }

    /// A state to scramble to.
    fn random_state(&self) -> CubieCube {
        let ScrambleKind::Oll(numbers) = &self.kind else {
            return generate_random_state();
        };
        let case = numbers
            .choose(&mut rand::rng())
            .and_then(|&number| oll::case(number));
        match case {
            Some(case) => oll_state(case),
            None => generate_random_state(),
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
            let Ok(moves) = scramble_from_state(self.random_state(), &mut solver) else {
                continue;
            };
            if moves.len() >= Self::MIN_MOVES {
                let moves: Vec<String> = moves.iter().map(ToString::to_string).collect();
                return moves.join(" ");
            }
        }
    }

    fn set_kind(&mut self, kind: &ScrambleKind) {
        self.kind = kind.clone();
    }
}

/// A state picked uniformly at random from those where the first two layers
/// are solved and the last layer is this OLL case: any way round, and with
/// its pieces in any places they could be.
fn oll_state(case: &OllCase) -> CubieCube {
    const TURNS_OF_U: [Option<Move>; 4] = [None, Some(Move::U), Some(Move::U2), Some(Move::U3)];
    let mut rng = rand::rng();

    // Start with the last layer oriented and its pieces anywhere. kewb
    // keeps the top layer's corners first and its edges fifth to eighth.
    let mut cube = CubieCube::default();
    cube.cp[..4].shuffle(&mut rng);
    cube.ep[4..8].shuffle(&mut rng);
    if !cube.is_solvable() {
        // One swap makes an impossible arrangement a possible one, and
        // every possible one is still as likely as any other.
        cube.ep.swap(4, 5);
    }

    let cube = cube.apply_moves(&case.setup);
    match TURNS_OF_U[rng.random_range(0..4)] {
        Some(turn) => cube.apply_move(turn),
        None => cube,
    }
}

/// Scrambles generated ahead of time on a background thread.
pub struct ScrambleQueue {
    /// Each scramble, and the number of the request it was generated for.
    ready: Receiver<(u64, String)>,
    wanted: Arc<Mutex<Request>>,
}

/// The kind of scramble being asked for. `number` goes up each time the
/// kind changes, which is how scrambles of the old kind are told apart.
#[derive(Default)]
struct Request {
    number: u64,
    kind: ScrambleKind,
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
        let wanted = Arc::new(Mutex::new(Request::default()));
        let request = Arc::clone(&wanted);
        thread::spawn(move || {
            let mut scrambler = make_scrambler();
            let mut number = 0;
            loop {
                {
                    let request = lock(&request);
                    if request.number != number {
                        number = request.number;
                        scrambler.set_kind(&request.kind);
                    }
                }
                // `send` blocks while the buffer is full and fails once the
                // queue has been dropped, which ends the thread.
                if sender.send((number, scrambler.next_scramble())).is_err() {
                    break;
                }
            }
        });
        Self { ready, wanted }
    }

    /// The next scramble, if one has been generated yet.
    pub fn try_next(&self) -> Option<String> {
        let wanted = lock(&self.wanted).number;
        // Throw away any that were generated before the kind last changed.
        self.ready
            .try_iter()
            .find(|&(number, _)| number == wanted)
            .map(|(_, scramble)| scramble)
    }

    /// Asks for scrambles of another kind from now on. Those already
    /// generated are not handed out.
    pub fn set_kind(&self, kind: ScrambleKind) {
        let mut wanted = lock(&self.wanted);
        wanted.number += 1;
        wanted.kind = kind;
    }
}

/// Locks a request. Nothing can panic while holding the lock, so it is
/// never poisoned in a way that matters.
fn lock(request: &Mutex<Request>) -> MutexGuard<'_, Request> {
    request
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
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

    #[test]
    fn oll_scrambles_give_the_case_asked_for() {
        let mut scrambler = Cube333::new();

        for case in oll::cases() {
            scrambler.set_kind(&ScrambleKind::Oll(vec![case.number]));
            let scramble = scrambler.next_scramble();
            let cube = CubieCube::from(&parse(&scramble));

            // Some turn of the top layer puts the case the way round its
            // alg is done from, and the alg then orients the last layer.
            let alg = oll::face_turns(case.alg);
            let solved_by_alg = [None, Some(Move::U), Some(Move::U2), Some(Move::U3)]
                .into_iter()
                .any(|turn| {
                    let cube = turn.map_or(cube, |turn| cube.apply_move(turn));
                    let cube = cube.apply_moves(&alg);
                    let solved = CubieCube::default();
                    cube.co == solved.co
                        && cube.eo == solved.eo
                        && cube.cp[4..] == solved.cp[4..]
                        && cube.ep[..4] == solved.ep[..4]
                        && cube.ep[8..] == solved.ep[8..]
                });
            assert!(solved_by_alg, "not OLL {}: {scramble}", case.number);
        }
    }

    #[test]
    fn oll_scrambles_are_drawn_from_every_case_asked_for() {
        let mut scrambler = Cube333::new();
        // OLL 1 has every edge of the last layer flipped and OLL 27 none.
        scrambler.set_kind(&ScrambleKind::Oll(vec![1, 27]));

        let mut flipped_edges = Vec::new();
        for _ in 0..40 {
            let cube = CubieCube::from(&parse(&scrambler.next_scramble()));
            flipped_edges.push(cube.eo.iter().sum::<u8>());
        }

        assert!(flipped_edges.contains(&0), "never OLL 27");
        assert!(flipped_edges.contains(&4), "never OLL 1");
        assert!(
            flipped_edges
                .iter()
                .all(|&flipped| flipped == 0 || flipped == 4)
        );
    }

    #[test]
    fn oll_states_cover_every_arrangement_of_the_last_layer() {
        let case = oll::case(27).unwrap();
        let mut seen = Vec::new();
        for _ in 0..20_000 {
            let cube = oll_state(case);
            assert!(cube.is_solvable());
            if !seen.contains(&cube) {
                seen.push(cube);
            }
        }
        // 4! corner arrangements, 4! of the edges, half of them possible
        // together, and four ways round.
        assert_eq!(seen.len(), 24 * 24 / 2 * 4);
    }

    #[test]
    fn no_oll_cases_means_ordinary_scrambles() {
        let mut scrambler = Cube333::new();
        scrambler.set_kind(&ScrambleKind::Oll(Vec::new()));

        let cube = CubieCube::from(&parse(&scrambler.next_scramble()));

        // One in 5 billion random states has its first two layers solved.
        assert_ne!(cube.ep[..4], CubieCube::default().ep[..4]);
    }

    /// Numbers its scrambles, and says what kind they are.
    struct Counting(u32, ScrambleKind);

    impl Scrambler for Counting {
        fn next_scramble(&mut self) -> String {
            self.0 += 1;
            match &self.1 {
                ScrambleKind::Random => format!("scramble {}", self.0),
                ScrambleKind::Oll(cases) => format!("OLL {cases:?} scramble {}", self.0),
            }
        }

        fn set_kind(&mut self, kind: &ScrambleKind) {
            self.1 = kind.clone();
        }
    }

    fn wait_for(queue: &ScrambleQueue) -> String {
        loop {
            match queue.try_next() {
                Some(scramble) => return scramble,
                None => thread::sleep(Duration::from_millis(1)),
            }
        }
    }

    #[test]
    fn queue_switches_kind_and_drops_scrambles_of_the_old_one() {
        let queue = ScrambleQueue::spawn(|| Counting(0, ScrambleKind::Random));
        assert_eq!(wait_for(&queue), "scramble 1");
        // Let the buffer fill with scrambles of the old kind.
        thread::sleep(Duration::from_millis(20));

        queue.set_kind(ScrambleKind::Oll(vec![27]));
        let scramble = wait_for(&queue);
        assert!(scramble.starts_with("OLL [27] scramble "), "{scramble}");

        queue.set_kind(ScrambleKind::Random);
        let scramble = wait_for(&queue);
        assert!(scramble.starts_with("scramble "), "{scramble}");
    }

    #[test]
    fn queue_hands_out_scrambles_in_order() {
        let queue = ScrambleQueue::spawn(|| Counting(0, ScrambleKind::Random));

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
