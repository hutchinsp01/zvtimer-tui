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

use crate::cases::{Case, CaseSet};
use crate::oll::inverse;

/// The types of scramble there are to choose between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrambleType {
    /// The whole cube.
    #[default]
    Cube,
    /// The last layer's orientation.
    Oll,
    /// The last layer's permutation.
    Pll,
}

impl ScrambleType {
    /// Every type, in the order they are offered.
    pub const ALL: [Self; 3] = [Self::Cube, Self::Oll, Self::Pll];

    pub fn name(self) -> &'static str {
        match self.case_set() {
            Some(set) => set.name(),
            None => "3x3x3",
        }
    }

    /// The set of cases this type's scrambles are for, if it is for cases.
    pub fn case_set(self) -> Option<CaseSet> {
        match self {
            Self::Cube => None,
            Self::Oll => Some(CaseSet::Oll),
            Self::Pll => Some(CaseSet::Pll),
        }
    }
}

/// What a session's scrambles are of: the type, and what has been chosen
/// within each type that has a choice. That is kept while another type is
/// in use, for going back to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScrambleChoice {
    pub kind: ScrambleType,
    /// The numbers of the OLL cases to practise, in order. None means all
    /// of them.
    pub oll_cases: Vec<u8>,
    /// The same for the PLL cases.
    pub pll_cases: Vec<u8>,
}

impl ScrambleChoice {
    /// The cases of a set chosen to practise.
    pub fn cases(&self, set: CaseSet) -> &[u8] {
        match set {
            CaseSet::Oll => &self.oll_cases,
            CaseSet::Pll => &self.pll_cases,
        }
    }

    /// The set of cases the scrambles are for, and those chosen from it,
    /// if the scrambles are for cases.
    pub fn practised(&self) -> Option<(CaseSet, &[u8])> {
        let set = self.kind.case_set()?;
        Some((set, self.cases(set)))
    }
}

/// What a scramble should leave to be solved.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ScrambleKind {
    /// The whole cube, from a random state.
    #[default]
    Random,
    /// Only the last layer: one of these cases of a set, picked at random
    /// each time. Each is a case's number and its weight: a case comes up
    /// in proportion to its share of the weights. With no cases this is
    /// the same as `Random`.
    Cases(CaseSet, Vec<(u8, u32)>),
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
/// from states picked at random among those that have the case, keeping
/// a short scramble of several.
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

    /// How many states with a case are tried for a short scramble to it.
    /// More find shorter ones, but each takes a millisecond or so.
    const OLL_TRIES: usize = 64;

    /// A scramble for a case is never shorter than this. One that was
    /// would be an algorithm for the case done backwards, or near enough,
    /// and would give away how to solve it.
    const CASE_MIN_MOVES: usize = 14;

    /// A scramble for a case this short is not worth trying to better.
    const OLL_GOOD_MOVES: usize = 15;

    /// How many scrambles to a PLL case are tried for one short enough.
    const PLL_TRIES: usize = 16;

    /// A scramble to a PLL case is good enough at this length, which is
    /// the most an ordinary scramble comes to.
    const PLL_GOOD_MOVES: usize = 21;

    /// How many turns picked at random a scramble to a PLL case starts
    /// with.
    const PLL_LEAD: usize = 2;

    /// Builds the solver's lookup tables, which takes a moment.
    pub fn new() -> Self {
        Self {
            table: DataTable::default(),
            kind: ScrambleKind::Random,
        }
    }

    /// The case to scramble to, if scrambles are for cases: one of them
    /// picked at random, by weight.
    fn pick_case(&self) -> Option<(CaseSet, &'static Case)> {
        let ScrambleKind::Cases(set, cases) = &self.kind else {
            return None;
        };
        let &(number, _) = cases
            .choose_weighted(&mut rand::rng(), |&(_, weight)| weight)
            .ok()?;
        Some((*set, set.case(number)?))
    }

    /// The moves that take a solved cube to `state`, if the solver finds
    /// any within its bound.
    fn scramble_to(&self, state: CubieCube) -> Option<Vec<Move>> {
        let mut solver = Solver::new(&self.table, Self::SEARCH_BOUND, None);
        // The scramble is the inverse of the solver's solution. The solver
        // tries shorter solutions first, so a state that is one move from
        // solved always comes back as a one-move scramble.
        scramble_from_state(state, &mut solver).ok()
    }

    /// A scramble to a state with this OLL case. The solver's first answer
    /// for a state is around 20 moves but now and then far fewer, so the
    /// shortest for several states is a good deal shorter than for one.
    fn oll_scramble(&self, case: &Case) -> Vec<Move> {
        let mut shortest: Option<Vec<Move>> = None;
        let mut tries = 0;
        loop {
            tries += 1;
            if let Some(moves) = self.scramble_to(oll_state(case))
                && moves.len() >= Self::CASE_MIN_MOVES
                && shortest
                    .as_ref()
                    .is_none_or(|best| moves.len() < best.len())
            {
                shortest = Some(moves);
            }
            // Carry on past the usual number of tries if none has done.
            if let Some(moves) = &shortest
                && (moves.len() <= Self::OLL_GOOD_MOVES || tries >= Self::OLL_TRIES)
            {
                return shortest.unwrap_or_default();
            }
        }
    }

    /// A scramble to this PLL case. There are only sixteen states with a
    /// case, one for each way the top layer can be turned before and
    /// after, and the solver always gives the same scramble to a state. So
    /// that a case's scrambles aren't soon known by sight, each starts
    /// with a few turns picked at random, and the solver finds the rest.
    fn pll_scramble(&self, case: &Case) -> Vec<Move> {
        let mut rng = rand::rng();
        let mut shortest: Option<Vec<Move>> = None;
        let mut tries = 0;
        loop {
            tries += 1;
            let lead = lead(&mut rng, Self::PLL_LEAD);
            let turn = |rng: &mut _| TURNS_OF_U.choose(rng).copied().flatten();
            // The state the rest of the scramble has to reach from solved
            // is the case's with the lead undone first.
            let mut state = inverse(&lead);
            state.extend(turn(&mut rng));
            state.extend(case.setup);
            state.extend(turn(&mut rng));
            if let Some(rest) = self.scramble_to(CubieCube::default().apply_moves(&state)) {
                let moves = [lead, rest].concat();
                if is_tidy(&moves)
                    && moves.len() >= Self::CASE_MIN_MOVES
                    && shortest
                        .as_ref()
                        .is_none_or(|best| moves.len() < best.len())
                {
                    shortest = Some(moves);
                }
            }
            if let Some(moves) = &shortest
                && (moves.len() <= Self::PLL_GOOD_MOVES || tries >= Self::PLL_TRIES)
            {
                return shortest.unwrap_or_default();
            }
        }
    }
}

/// The top layer left alone, and each way of turning it.
const TURNS_OF_U: [Option<Move>; 4] = [None, Some(Move::U), Some(Move::U2), Some(Move::U3)];

/// Every turn of a face, the three of each face together and opposite
/// faces next to each other.
#[rustfmt::skip]
const TURNS: [Move; 18] = [
    Move::U, Move::U2, Move::U3, Move::D, Move::D2, Move::D3,
    Move::R, Move::R2, Move::R3, Move::L, Move::L2, Move::L3,
    Move::F, Move::F2, Move::F3, Move::B, Move::B2, Move::B3,
];

/// Which of the cube's three axes a turn is about.
fn axis(turn: Move) -> usize {
    TURNS.iter().position(|&other| other == turn).unwrap_or(0) / 6
}

/// This many turns picked at random, each about another axis than the
/// last.
fn lead(rng: &mut impl Rng, turns: usize) -> Vec<Move> {
    let mut lead: Vec<Move> = Vec::new();
    while lead.len() < turns {
        let turn = TURNS[rng.random_range(0..TURNS.len())];
        if lead.last().is_none_or(|&last| axis(last) != axis(turn)) {
            lead.push(turn);
        }
    }
    lead
}

/// Whether no turn of `moves` could be joined with one near it: none turns
/// the same face as the one before, or as the one before that with only
/// the opposite face turned between.
fn is_tidy(moves: &[Move]) -> bool {
    let pairs = moves.windows(2).all(|pair| !pair[0].is_same_layer(pair[1]));
    let triples = moves
        .windows(3)
        .all(|three| !(three[0].is_same_layer(three[2]) && axis(three[0]) == axis(three[1])));
    pairs && triples
}

impl Scrambler for Cube333 {
    fn next_scramble(&mut self) -> String {
        let moves = match self.pick_case() {
            Some((CaseSet::Oll, case)) => self.oll_scramble(case),
            Some((CaseSet::Pll, case)) => self.pll_scramble(case),
            None => loop {
                if let Some(moves) = self.scramble_to(generate_random_state())
                    && moves.len() >= Self::MIN_MOVES
                {
                    break moves;
                }
            },
        };
        let moves: Vec<String> = moves.iter().map(ToString::to_string).collect();
        moves.join(" ")
    }

    fn set_kind(&mut self, kind: &ScrambleKind) {
        self.kind = kind.clone();
    }
}

/// A state picked uniformly at random from those where the first two layers
/// are solved and the last layer is this OLL case: any way round, and with
/// its pieces in any places they could be.
fn oll_state(case: &Case) -> CubieCube {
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

    let cube = cube.apply_moves(case.setup);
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

/// The kind of scramble being asked for. `number` goes up each time
/// scrambles already generated stop being wanted, which is how those are
/// told apart.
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
            let mut kind = ScrambleKind::default();
            loop {
                let number = {
                    let request = lock(&request);
                    if request.kind != kind {
                        kind = request.kind.clone();
                        scrambler.set_kind(&kind);
                    }
                    request.number
                };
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

    /// Asks for scrambles of a slightly different kind from now on, such as
    /// the same cases with other weights. Those already generated are still
    /// good enough to hand out.
    pub fn adjust_kind(&self, kind: ScrambleKind) {
        lock(&self.wanted).kind = kind;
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

    use crate::cases::{
        self,
        CaseSet::{Oll, Pll},
    };
    use crate::oll;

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
            scrambler.set_kind(&ScrambleKind::Cases(Oll, vec![(case.number, 1)]));
            let scramble = scrambler.next_scramble();
            let moves = parse(&scramble);
            let cube = CubieCube::from(&moves);
            // Too long to be an alg for the case done backwards. Usually
            // well short of the solver's bound, though nothing promises it.
            assert!((14..=21).contains(&moves.len()), "length: {scramble}");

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
        scrambler.set_kind(&ScrambleKind::Cases(Oll, vec![(1, 100), (27, 100)]));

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
    fn oll_cases_come_up_in_proportion_to_their_weights() {
        let mut scrambler = Cube333::new();
        scrambler.set_kind(&ScrambleKind::Cases(
            Oll,
            vec![(1, 100), (27, 900), (33, 0)],
        ));

        let mut counts = [0; oll::COUNT + 1];
        for _ in 0..150 {
            let case = oll::identify(&scrambler.next_scramble()).unwrap();
            counts[usize::from(case)] += 1;
        }

        // A tenth of them should be OLL 1: 15, give or take 4 or so.
        assert_eq!(counts[1] + counts[27], 150);
        assert!((2..=40).contains(&counts[1]), "OLL 1: {}", counts[1]);
    }

    #[test]
    fn oll_states_cover_every_arrangement_of_the_last_layer() {
        let case = Oll.case(27).unwrap();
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
    fn pll_scrambles_give_the_case_asked_for() {
        let mut scrambler = Cube333::new();

        for case in Pll.cases() {
            scrambler.set_kind(&ScrambleKind::Cases(Pll, vec![(case.number, 1)]));
            let mut seen = Vec::new();
            for _ in 0..8 {
                let scramble = scrambler.next_scramble();
                let moves = parse(&scramble);
                // Too long to be an alg for the case done backwards.
                assert!((14..=23).contains(&moves.len()), "length: {scramble}");
                assert!(is_tidy(&moves), "untidy: {scramble}");
                assert_eq!(
                    cases::identify(&scramble),
                    Some((Pll, case.number)),
                    "not PLL {}: {scramble}",
                    case.label
                );
                seen.push(scramble);
            }
            // A case's scrambles are not the same few over and over.
            seen.sort();
            seen.dedup();
            assert!(seen.len() >= 6, "PLL {}: {seen:?}", case.label);
        }
    }

    #[test]
    fn untidy_scrambles_are_told_apart() {
        let tidy = |scramble: &str| is_tidy(&parse(scramble));
        assert!(tidy("R U R' D L2 R"));
        assert!(tidy("R L U R"));
        assert!(!tidy("R U U2 F"));
        assert!(!tidy("R L R2 F"));
        assert!(!tidy("F U D' U2"));
        for _ in 0..50 {
            let lead = lead(&mut rand::rng(), 3);
            assert_eq!(lead.len(), 3);
            assert!(is_tidy(&lead), "{lead:?}");
        }
    }

    #[test]
    fn no_oll_cases_means_ordinary_scrambles() {
        let mut scrambler = Cube333::new();
        scrambler.set_kind(&ScrambleKind::Cases(Oll, Vec::new()));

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
                ScrambleKind::Cases(set, cases) => {
                    format!("{} {cases:?} scramble {}", set.name(), self.0)
                }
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

        queue.set_kind(ScrambleKind::Cases(Oll, vec![(27, 1)]));
        let scramble = wait_for(&queue);
        assert!(
            scramble.starts_with("OLL [(27, 1)] scramble "),
            "{scramble}"
        );

        // A kind that is only adjusted takes over once the scrambles made
        // before it have been handed out.
        queue.adjust_kind(ScrambleKind::Cases(Oll, vec![(27, 5)]));
        let before: Vec<String> = (0..10).map(|_| wait_for(&queue)).collect();
        assert!(before[0].starts_with("OLL [(27, 1)] "), "{before:?}");
        assert!(before[9].starts_with("OLL [(27, 5)] "), "{before:?}");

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
