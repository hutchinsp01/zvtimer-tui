//! The cases of F2L, told from a smart cube.
//!
//! Each of the four pairs of the first two layers is a corner and an edge
//! that go into a slot beside the cross. Where the two are when a pair is
//! begun is its case, of which there are 41, and a smart cube says where
//! every piece is, so the case behind each pair of a whole solve is known
//! without anything being pressed, along with how long it took, how long
//! went by before its first turn, and how many turns it took.
//!
//! A case is named as it looks with the cross on the bottom and the pair's
//! slot at the front right. `F` and `R` are the colours of the front and
//! the right of the slot, and white is the colour of the cross, whatever
//! colour that is.
//!
//! Nothing about a solve itself changes: the pairs of every solve that has
//! them are together in one of the file's properties, under when the solve
//! was done.

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::time::Duration;

use kewb::{Color, CubieCube, FaceCube, Move};
use serde_json::{Value, json};

use crate::judge;
use crate::oll::face_turns;
use crate::solve::{Penalty, Solve};
use crate::storage::SolveFile;

/// The property holding the pairs of every solve that has them, each under
/// the solve's timestamp, as a list of `[case, ms, look ms, turns]`.
const PAIRS: &str = "zvtimerF2lPairs";

/// A case of F2L, by its number here: see `label`.
pub type Case = u8;
/// The pair is in its slot already.
const IN_PLACE: Case = 36;
/// One of the pair's pieces is in another pair's slot, which is one of the
/// 41 cases only once it has been taken out.
const STUCK: Case = 42;

/// The number each case is known by, as SpeedCubeDB and most lists of the
/// 41 have them, in the order of the cases here. Nothing for the two that
/// aren't among the 41.
const NUMBERS: [u8; 43] = [
    23, 18, 17, 24, 19, 22, 21, 20, 32, 31, 12, 2, 14, 16, 4, 8, 10, 6, 34, 36, 15, 13, 1, 11, 5,
    9, 7, 3, 33, 35, 25, 26, 27, 29, 30, 28, 0, 37, 38, 40, 39, 41, 0,
];

/// A short way of doing each case from where it is told from, with the
/// slot at the front right: the fewest turns of the top, right and front
/// that do it, and of those the least awkward. Found by the search in this
/// file's tests.
#[rustfmt::skip]
const SOLUTIONS: [&str; 43] = [
    "U2 R2 U2 R' U' R U' R2", // 0: white up · edge front, F up
    "F' U2 F U F' U' F", // 1: white up · edge front, R up
    "R U2 R' U' R U R'", // 2: white up · edge right, F up
    "U2 F2 U2 F U F' U F2", // 3: white up · edge right, R up
    "U R U2 R2 F R F'", // 4: white up · edge back, F up
    "U2 R U R' F' U' F", // 5: white up · edge back, R up
    "R U' R' U2 R U R'", // 6: white up · edge left, F up
    "U' F' U2 F2 R' F' R", // 7: white up · edge left, R up
    "R2 U R2 U R2 U2 R2", // 8: white up · edge in
    "F' U F R U2 R'", // 9: white up · edge in, flipped
    "R' U2 R2 U R2 U R", // 10: white right · edge front, F up
    "F R' F' R", // 11: white right · edge front, R up
    "U' R U' R' U R U R'", // 12: white right · edge right, F up
    "R U' R' U2 F' U' F", // 13: white right · edge right, R up
    "R U R'", // 14: white right · edge back, F up
    "R2 U2 F R2 F' U2 R2", // 15: white right · edge back, R up
    "U' R U R' U R U R'", // 16: white right · edge left, F up
    "R' U' R F R' F' U R", // 17: white right · edge left, R up
    "U' R U2 R' U R U R'", // 18: white right · edge in
    "U F' U' F U' R U R'", // 19: white right · edge in, flipped
    "F' U F U2 R U R'", // 20: white front · edge front, F up
    "U F' U F U' F' U' F", // 21: white front · edge front, R up
    "U R U' R'", // 22: white front · edge right, F up
    "F U2 F2 U' F2 U' F'", // 23: white front · edge right, R up
    "U' R U R' U2 R U' R'", // 24: white front · edge back, F up
    "U' R U' R' U F' U' F", // 25: white front · edge back, R up
    "F2 U2 R' F2 R U2 F2", // 26: white front · edge left, F up
    "F' U' F", // 27: white front · edge left, R up
    "U' R U' R' U2 R U' R'", // 28: white front · edge in
    "U' R U R' U F' U' F", // 29: white front · edge in, flipped
    "F' U2 F U2 R U R'", // 30: corner in · edge front, F up
    "R' U' R F' R' U R F", // 31: corner in · edge front, R up
    "U' R U' R2 F R F'", // 32: corner in, white front · edge front, F up
    "U2 R U' R' F' U' F", // 33: corner in, white front · edge front, R up
    "U F' U F R U R'", // 34: corner in, white right · edge front, F up
    "R U2 R' F' U2 F", // 35: corner in, white right · edge front, R up
    "", // 36: corner in · edge in
    "R2 U2 F R2 F' U2 R' U R'", // 37: corner in · edge in, flipped
    "R2 U2 R' U' R U' R' U2 R'", // 38: corner in, white front · edge in
    "R F U R U' R' F' U' R'", // 39: corner in, white front · edge in, flipped
    "R U2 R U R' U R U2 R2", // 40: corner in, white right · edge in
    "R U F R U R' U' F' R'", // 41: corner in, white right · edge in, flipped
    "", // 42: a piece in another slot
];

/// The number a case is known by, 1 to 41, if it is one of the 41.
pub fn number(case: Case) -> Option<u8> {
    NUMBERS
        .get(usize::from(case))
        .copied()
        .filter(|&number| number > 0)
}

/// A short way of doing a case, once the top has been turned to where the
/// case is told from, if it is one of the 41.
pub fn solution(case: Case) -> Option<&'static str> {
    SOLUTIONS
        .get(usize::from(case))
        .copied()
        .filter(|turns| !turns.is_empty())
}

/// How many quarter turns that takes, a half turn being two.
pub fn solution_turns(case: Case) -> Option<u64> {
    let quarters = |turn: &str| if turn.ends_with('2') { 2 } else { 1 };
    Some(solution(case)?.split_whitespace().map(quarters).sum())
}

/// The stickers of each corner's place among kewb's facelets, the one on
/// the top or the bottom first: URF, UFL, ULB, UBR, DFR, DLF, DBL, DRB.
const CORNERS: [[usize; 3]; 8] = [
    [8, 9, 20],
    [6, 18, 38],
    [0, 36, 47],
    [2, 45, 11],
    [29, 26, 15],
    [27, 44, 24],
    [33, 53, 42],
    [35, 17, 51],
];
/// The same for the edges: UR, UF, UL, UB, DR, DF, DL, DB, FR, FL, BL, BR.
const EDGES: [[usize; 2]; 12] = [
    [5, 10],
    [7, 19],
    [3, 37],
    [1, 46],
    [32, 16],
    [28, 25],
    [30, 43],
    [34, 52],
    [23, 12],
    [21, 41],
    [50, 39],
    [48, 14],
];
/// Where kewb keeps the corner and the edge of each slot, as `judge` has
/// them: front left, front right, back right, back left.
const SLOTS: [(usize, usize); 4] = [(4, 3), (5, 2), (6, 1), (7, 0)];

/// The way of looking at the cube, as `judge::views` numbers them, that
/// puts each slot at the front right with the cross still on the bottom.
static TO_FRONT_RIGHT: LazyLock<[usize; 4]> = LazyLock::new(|| {
    let after = |turns: &str| CubieCube::default().apply_moves(&face_turns(turns));
    // The pair of each slot taken out, which seen with the slot at the
    // front right is one of the two ways of taking that pair out.
    let out = ["L' U' L", "R U R'", "R' U' R", "L U L'"];
    let front_right = [after("R U R'"), after("F' U' F")];
    out.map(|turns| {
        let views = judge::views(&after(turns));
        (0..views.len())
            .find(|&way| front_right.contains(&views[way]))
            .expect("every slot can be turned to the front right")
    })
});

/// Which of the cases a cube's front right pair is in, the cross being on
/// the bottom.
fn classify(cube: &CubieCube) -> Case {
    let mut cube = *cube;
    // A turn of the top doesn't change the case, so the top is turned to
    // where the case is told from.
    for _ in 0..4 {
        if let Some(case) = case_as_it_lies(&cube) {
            return case;
        }
        cube = cube.apply_move(Move::U);
    }
    STUCK
}

/// The case, if the corner is over its slot or in it and, with the corner
/// in its slot, the edge is at the front of the top or in the slot too.
fn case_as_it_lies(cube: &CubieCube) -> Option<Case> {
    let (corner, twist, edge, flip) = pair_places(cube)?;
    // The edge's places on top, from the front round to the left.
    let on_top = [1, 0, 3, 2].iter().position(|&place| place == edge);
    match (corner, edge, on_top) {
        (5..=7, _, _) | (_, 4..=7 | 9..=11, _) => Some(STUCK),
        (0, _, Some(place)) => Some(twist * 10 + place as u8 * 2 + flip),
        (0, 8, _) => Some(twist * 10 + 8 + flip),
        (4, _, Some(0)) => Some(30 + twist * 2 + flip),
        (4, 8, _) => Some(IN_PLACE + twist * 2 + flip),
        _ => None,
    }
}

/// Where the corner and the edge of the front right pair are, as `CORNERS`
/// and `EDGES` number the places, each with which way round it is.
fn pair_places(cube: &CubieCube) -> Option<(usize, u8, usize, u8)> {
    let stickers = FaceCube::try_from(cube).ok()?;
    let colour = |facelet: usize| stickers.f[facelet];
    // The corner with the cross's colour, and which of its stickers that
    // is: the one on the top or bottom, the next round, or the third.
    let (corner, twist) = CORNERS.iter().enumerate().find_map(|(place, facelets)| {
        let colours = facelets.map(colour);
        let wanted = [Color::D, Color::F, Color::R];
        let twist = colours.iter().position(|&colour| colour == Color::D)?;
        wanted
            .iter()
            .all(|colour| colours.contains(colour))
            .then_some((place, twist as u8))
    })?;
    // The edge, and whether its front colour is on the side.
    let (edge, flip) =
        EDGES
            .iter()
            .enumerate()
            .find_map(|(place, facelets)| match facelets.map(colour) {
                [Color::F, Color::R] => Some((place, 0)),
                [Color::R, Color::F] => Some((place, 1)),
                _ => None,
            })?;

    Some((corner, twist, edge, flip))
}

/// What a case is called: where the corner is and which way its white
/// sticker faces, then where the edge is and which of its colours is on
/// top, with the slot at the front right.
pub fn label(case: Case) -> String {
    if case >= STUCK {
        return "a piece in another slot".to_owned();
    }
    let top_edge = |place: u8, flip: u8| {
        let place = ["front", "right", "back", "left"][usize::from(place)];
        let up = ["F", "R"][usize::from(flip)];
        format!("edge {place}, {up} up")
    };
    let slot_edge = |flip: u8| ["edge in", "edge in, flipped"][usize::from(flip)].to_owned();
    if case < 30 {
        let corner = ["white up", "white right", "white front"][usize::from(case / 10)];
        let edge = match case % 10 {
            edge @ 0..8 => top_edge(edge / 2, edge % 2),
            edge => slot_edge(edge - 8),
        };
        return format!("{corner} · {edge}");
    }
    let (twist, flip) = ((case - 30) % 6 / 2, case % 2);
    let corner = [
        "corner in",
        "corner in, white front",
        "corner in, white right",
    ];
    let corner = corner[usize::from(twist)];
    let edge = match case {
        30..IN_PLACE => top_edge(0, flip),
        _ => slot_edge(flip),
    };
    format!("{corner} · {edge}")
}

/// How one pair of a solve went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pair {
    /// The case it was when it was begun.
    pub case: Case,
    /// How long it took, from the pair before it, or the cross, being
    /// done, in milliseconds.
    pub ms: u64,
    /// How much of that had gone by at its first turn.
    pub look_ms: u64,
    /// How many quarter turns it took.
    pub turns: u64,
}

/// The pair being done.
#[derive(Debug, Clone, Copy)]
struct Doing {
    /// The cube when the pair was begun, with the cross on the bottom.
    cube: CubieCube,
    began: Duration,
    first_turn: Option<Duration>,
    turns: u64,
}

/// Follows the pairs of the solve in progress, if it is one a smart cube
/// is being watched through.
#[derive(Debug, Default)]
pub struct Tracker {
    watching: bool,
    /// The way of looking at the cube that has the cross on the bottom,
    /// once there is a cross.
    way: Option<usize>,
    /// The slots that have been filled.
    filled: [bool; 4],
    doing: Option<Doing>,
    pairs: Vec<Pair>,
}

impl Tracker {
    /// A solve that will be watched has started.
    pub fn begin(&mut self) {
        *self = Self {
            watching: true,
            ..Self::default()
        };
    }

    /// With `elapsed` on the clock, the cube is like this, after a turn if
    /// `turned`.
    pub fn seen(&mut self, cube: &CubieCube, turned: bool, elapsed: Duration) {
        if !self.watching || self.pairs.len() == 4 {
            return;
        }
        let views = judge::views(cube);
        let Some(way) = self.way else {
            // The pairs start from the cross, on whichever face it is, and
            // the slots already filled beside it took no doing.
            let filled = |way: &usize| slots_filled(&views[*way]).map(|slots| (slots, *way));
            let most = |(slots, _): &([bool; 4], usize)| slots.iter().filter(|&&slot| slot).count();
            if let Some((slots, way)) = (0..views.len())
                .filter_map(|way| filled(&way))
                .max_by_key(most)
            {
                self.way = Some(way);
                self.filled = slots;
                self.doing = Some(Doing {
                    cube: views[way],
                    began: elapsed,
                    first_turn: None,
                    turns: 0,
                });
            }
            return;
        };
        let cube = views[way];
        let Some(doing) = &mut self.doing else {
            return;
        };
        if turned {
            doing.turns += 1;
            doing.first_turn.get_or_insert(elapsed);
        }
        let Some(slots) = slots_filled(&cube) else {
            return;
        };
        for slot in 0..4 {
            if !slots[slot] || self.filled[slot] {
                continue;
            }
            // A pair is done when its slot is first filled, whatever is
            // taken out again later.
            self.filled[slot] = true;
            let doing = self.doing.replace(Doing {
                cube,
                began: elapsed,
                first_turn: None,
                turns: 0,
            });
            if let Some(doing) = doing {
                let since = |at: Duration| at.saturating_sub(doing.began).as_millis() as u64;
                let seen = judge::views(&doing.cube)[TO_FRONT_RIGHT[slot]];
                self.pairs.push(Pair {
                    case: classify(&seen),
                    ms: since(elapsed),
                    look_ms: since(doing.first_turn.unwrap_or(elapsed)),
                    turns: doing.turns,
                });
            }
        }
    }

    /// The clock was stopped. Returns the pairs that were done, in the
    /// order they were.
    pub fn finish(&mut self) -> Vec<Pair> {
        std::mem::take(self).pairs
    }
}

/// Which slots are filled beside a cross on the bottom. None without the
/// cross.
fn slots_filled(cube: &CubieCube) -> Option<[bool; 4]> {
    let solved = CubieCube::default();
    let cross = cube.ep[8..] == solved.ep[8..] && cube.eo[8..] == solved.eo[8..];
    cross.then(|| {
        SLOTS.map(|(corner, edge)| {
            cube.cp[corner] == solved.cp[corner]
                && cube.co[corner] == solved.co[corner]
                && cube.ep[edge] == solved.ep[edge]
                && cube.eo[edge] == solved.eo[edge]
        })
    })
}

/// Keeps the pairs of the solve done at `timestamp`. They are written when
/// the file next is.
pub fn record(file: &mut SolveFile, timestamp: i64, pairs: &[Pair]) {
    let mut all = match file.property(PAIRS) {
        Some(Value::Object(all)) => all.clone(),
        _ => Default::default(),
    };
    let pairs: Vec<Value> = pairs
        .iter()
        .map(|pair| json!([pair.case, pair.ms, pair.look_ms, pair.turns]))
        .collect();
    all.insert(timestamp.to_string(), json!(pairs));
    file.set_property(PAIRS, Value::Object(all));
}

/// The pairs of a solve, if a smart cube followed them.
pub fn pairs_of(file: &SolveFile, solve: &Solve) -> Option<Vec<Pair>> {
    let stored = file.property(PAIRS)?.get(solve.timestamp.to_string())?;
    let pair = |stored: &Value| {
        let numbers = stored.as_array()?;
        let number = |place: usize| numbers.get(place)?.as_u64();
        Some(Pair {
            case: u8::try_from(number(0)?).ok()?,
            ms: number(1)?,
            look_ms: number(2)?,
            turns: number(3)?,
        })
    };
    let pairs: Vec<Pair> = stored.as_array()?.iter().map(pair).collect::<Option<_>>()?;
    // Another solve done in the same second could be shorter than these.
    (pairs.iter().map(|pair| pair.ms).sum::<u64>() <= solve.time_ms).then_some(pairs)
}

/// How the pairs of one case have gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaseStats {
    pub case: Case,
    /// How many times it has come up.
    pub count: u64,
    /// The mean time it took, in milliseconds.
    pub mean: u64,
    /// The mean time before its first turn.
    pub look: u64,
    /// The mean number of quarter turns it took, in tenths of a turn.
    pub turns: u64,
}

/// How each case that has come up in these solves has gone, the slowest
/// first. Solves given up on are left out, and so are pairs that were in
/// place before they were begun.
pub fn stats(file: &SolveFile, solves: &[Solve]) -> Vec<CaseStats> {
    let mut by_case: BTreeMap<Case, Vec<Pair>> = BTreeMap::new();
    let followed = solves
        .iter()
        .filter(|solve| solve.penalty != Penalty::Dnf)
        .filter_map(|solve| pairs_of(file, solve));
    for pair in followed.flatten().filter(|pair| pair.case != IN_PLACE) {
        by_case.entry(pair.case).or_default().push(pair);
    }
    let mut stats: Vec<CaseStats> = by_case
        .into_iter()
        .map(|(case, pairs)| {
            let count = pairs.len() as u64;
            let mean = |of: fn(&Pair) -> u64| pairs.iter().map(of).sum::<u64>() / count;
            CaseStats {
                case,
                count,
                mean: mean(|pair| pair.ms),
                look: mean(|pair| pair.look_ms),
                turns: mean(|pair| pair.turns * 10),
            }
        })
        .collect();
    stats.sort_by_key(|stats| std::cmp::Reverse(stats.mean));
    stats
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn after(turns: &str) -> CubieCube {
        CubieCube::default().apply_moves(&face_turns(turns))
    }

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// The case a tracker takes the one pair missing from this cube for.
    fn case_of(cube: CubieCube) -> Case {
        let mut tracker = Tracker::default();
        tracker.begin();
        tracker.seen(&cube, false, ms(0));
        tracker.seen(&CubieCube::default(), true, ms(1_000));
        match tracker.finish()[..] {
            [pair] => pair.case,
            ref pairs => panic!("one pair was done, not {pairs:?}"),
        }
    }

    #[test]
    fn there_are_41_cases_and_the_pair_in_place() {
        // Everything that can be done to the front right pair without
        // touching the others, which is every case.
        let ways = [
            "U", "R U R'", "R U' R'", "R U2 R'", "F' U F", "F' U' F", "F' U2 F",
        ];
        let mut seen_cases = BTreeSet::new();
        let mut places = BTreeSet::from([pair_places(&CubieCube::default())]);
        let mut cubes = vec![CubieCube::default()];
        while let Some(cube) = cubes.pop() {
            for way in ways {
                let cube = cube.apply_moves(&face_turns(way));
                if places.insert(pair_places(&cube)) {
                    cubes.push(cube);
                }
            }
            seen_cases.insert(classify(&cube));
        }
        let every: BTreeSet<Case> = (0..STUCK).collect();
        assert_eq!(seen_cases, every);

        let labels: BTreeSet<String> = (0..=STUCK).map(label).collect();
        assert_eq!(labels.len(), 43, "each has a name of its own");
    }

    #[test]
    fn every_case_has_its_number_and_a_solution_that_does_it() {
        let numbers: BTreeSet<u8> = (0..=STUCK).filter_map(number).collect();
        assert_eq!(numbers, (1..=41).collect());
        assert_eq!(number(IN_PLACE), None);
        assert_eq!(number(STUCK), None);
        assert_eq!(solution(STUCK), None);
        // The pair joined on top and put in with three turns is the 4th.
        assert_eq!(number(classify(&after("R U' R'"))), Some(4));
        assert_eq!(solution(classify(&after("R U' R'"))), Some("R U R'"));

        for case in (0..STUCK).filter(|&case| case != IN_PLACE) {
            let turns = face_turns(solution(case).unwrap());
            // Undone from solved, a solution leaves its case, where the
            // case is told from.
            let cube = CubieCube::default().apply_moves(&crate::oll::inverse(&turns));
            assert_eq!(case_as_it_lies(&cube), Some(case), "{}", label(case));
            assert_eq!(slots_filled(&cube.apply_moves(&turns)), Some([true; 4]));
        }
        assert_eq!(solution_turns(classify(&after("R U' R'"))), Some(3));
        assert_eq!(solution_turns(0), Some(12));
    }

    #[test]
    fn cases_are_named_as_they_look_from_the_slot() {
        assert_eq!(
            label(classify(&CubieCube::default())),
            "corner in · edge in"
        );
        // The pair joined on top, as it is put in with three turns.
        assert_eq!(
            label(classify(&after("R U R'"))),
            "white front · edge right, F up"
        );
        assert_eq!(
            label(classify(&after("F' U' F"))),
            "white right · edge front, R up"
        );
        // The corner twisted in its slot, and the edge flipped in it.
        assert_eq!(
            label(classify(&after("R U R' U' R U R'"))),
            "corner in, white front · edge front, F up"
        );
        assert_eq!(
            label(classify(&after("R U' R' U F' U2 F U F' U2 F"))),
            "corner in · edge in, flipped"
        );
        // A turn of the top is the same case.
        assert_eq!(classify(&after("R U R' U2")), classify(&after("R U R'")));
        assert_eq!(label(STUCK), "a piece in another slot");
    }

    #[test]
    fn a_case_is_the_same_in_whichever_slot_it_is() {
        let front_right = case_of(after("R U R'"));
        assert_eq!(label(front_right), "white front · edge right, F up");
        for turned in ["y", "y2", "y'"] {
            assert_eq!(case_of(after(&format!("{turned} R U R'"))), front_right);
        }
        // And whichever face the cross is on.
        assert_eq!(case_of(after("x2 y R U R'")), front_right);
        assert_eq!(case_of(after("z F' U' F")), case_of(after("F' U' F")));
    }

    #[test]
    fn a_piece_in_another_pairs_slot_is_not_one_of_the_cases() {
        // The front right pair put in the back right slot, and the pair
        // that belongs there left on top.
        let cube = after("R U R' U R' U R");
        assert_eq!(slots_filled(&cube), Some([true, false, false, true]));
        let seen_from = |slot: usize| classify(&judge::views(&cube)[TO_FRONT_RIGHT[slot]]);
        assert_eq!(seen_from(1), STUCK);
        assert!(seen_from(2) < 30, "{}", label(seen_from(2)));
    }

    #[test]
    fn each_pair_is_timed_from_the_one_before_it() {
        // Two pairs out, and the cross a turn away.
        let scramble = "L' U L U' R U' R' D";
        let mut tracker = Tracker::default();
        tracker.begin();
        let mut cube = after(scramble);
        tracker.seen(&cube, false, ms(0));

        let mut turn = |tracker: &mut Tracker, turns: &str, mut at: u64| {
            for turn in face_turns(turns) {
                cube = cube.apply_move(turn);
                at += 100;
                tracker.seen(&cube, true, ms(at));
            }
        };
        // The cross, a second in, takes no turns of the pairs.
        turn(&mut tracker, "D'", 900);
        // Half a second's look, then three turns, the last 0.7 s after the
        // cross.
        turn(&mut tracker, "R U R'", 1_400);
        // The next is begun 0.2 s after that.
        turn(&mut tracker, "U L' U' L", 1_800);

        let pairs = tracker.finish();
        let first = Pair {
            case: classify(&after("R U' R'")),
            ms: 700,
            look_ms: 500,
            turns: 3,
        };
        let second = Pair {
            case: classify(&judge::views(&after("L' U L U'"))[TO_FRONT_RIGHT[0]]),
            ms: 500,
            look_ms: 200,
            turns: 4,
        };
        assert_eq!(pairs, [first, second]);
        assert_eq!(
            tracker.finish(),
            [],
            "nothing is watched until it is said to be"
        );
    }

    #[test]
    fn pairs_are_kept_in_the_file_and_the_slowest_cases_come_first() {
        let dir = tempfile::tempdir().unwrap();
        let (mut file, _) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
        let solve = |time_ms, timestamp, penalty| Solve {
            time_ms,
            penalty,
            scramble: String::new(),
            comment: String::new(),
            timestamp,
        };
        let pair = |case, ms, look_ms, turns| Pair {
            case,
            ms,
            look_ms,
            turns,
        };
        let solves = [
            solve(30_000, 100, Penalty::None),
            solve(40_000, 200, Penalty::None),
            solve(50_000, 300, Penalty::Dnf),
            solve(60_000, 400, Penalty::None),
        ];
        assert_eq!(stats(&file, &solves), []);

        let first = [pair(3, 4_000, 1_000, 7), pair(12, 9_000, 5_000, 8)];
        record(&mut file, 100, &first);
        record(
            &mut file,
            200,
            &[pair(3, 6_000, 2_000, 10), pair(IN_PLACE, 0, 0, 0)],
        );
        record(&mut file, 300, &[pair(3, 90_000, 0, 0)]);
        assert_eq!(pairs_of(&file, &solves[0]), Some(first.to_vec()));
        assert_eq!(pairs_of(&file, &solves[3]), None);

        let stats = stats(&file, &solves);
        let slowest = CaseStats {
            case: 12,
            count: 1,
            mean: 9_000,
            look: 5_000,
            turns: 80,
        };
        let other = CaseStats {
            case: 3,
            count: 2,
            mean: 5_000,
            look: 1_500,
            turns: 85,
        };
        assert_eq!(stats, [slowest, other]);
    }
}

#[cfg(test)]
mod search {
    //! Finds the solutions in `SOLUTIONS`: run with `--ignored --nocapture`.
    use std::collections::{BTreeMap, HashMap};

    use super::*;

    const TURNS: [(Move, &str); 9] = [
        (Move::U, "U"),
        (Move::U2, "U2"),
        (Move::U3, "U'"),
        (Move::R, "R"),
        (Move::R2, "R2"),
        (Move::R3, "R'"),
        (Move::F, "F"),
        (Move::F2, "F2"),
        (Move::F3, "F'"),
    ];

    /// Where the pieces of the first two layers are, the others being all
    /// alike.
    fn key(cube: &CubieCube) -> Vec<u8> {
        let corners = (0..8).map(|place| match cube.cp[place] as u8 {
            piece @ 4.. => piece * 3 + cube.co[place],
            _ => u8::MAX,
        });
        let edges = (0..12).map(|place| match cube.ep[place] as u8 {
            4..8 => u8::MAX,
            piece => piece * 2 + cube.eo[place],
        });
        corners.chain(edges).collect()
    }

    /// How awkward a solution is: turns of the front most of all.
    fn cost(turns: &[usize]) -> usize {
        let of = |&turn: &usize| match turn {
            0 | 2 | 3 | 5 => 10,
            1 | 4 => 14,
            6 | 8 => 16,
            _ => 22,
        };
        turns.iter().map(of).sum()
    }

    #[test]
    #[ignore]
    fn find_solutions() {
        // How far every state within six turns of solved is from it, and
        // the turn that got there.
        let solved = CubieCube::default();
        let mut near: HashMap<Vec<u8>, (usize, usize)> = HashMap::from([(key(&solved), (0, 9))]);
        let mut edge = vec![solved];
        for depth in 1..=6 {
            let mut next = Vec::new();
            for cube in &edge {
                for (turn, (by, _)) in TURNS.iter().enumerate() {
                    let cube = cube.apply_move(*by);
                    if let std::collections::hash_map::Entry::Vacant(entry) = near.entry(key(&cube))
                    {
                        entry.insert((depth, turn));
                        next.push(cube);
                    }
                }
            }
            edge = next;
        }

        // A cube with each case, the pair where the case is told from.
        let ways = [
            "U", "R U R'", "R U' R'", "R U2 R'", "F' U F", "F' U' F", "F' U2 F",
        ];
        let mut places = std::collections::BTreeSet::from([pair_places(&solved)]);
        let mut cases: BTreeMap<Case, CubieCube> = BTreeMap::new();
        let mut cubes = vec![solved];
        while let Some(cube) = cubes.pop() {
            for way in ways {
                let cube = cube.apply_moves(&face_turns(way));
                if places.insert(pair_places(&cube)) {
                    cubes.push(cube);
                }
            }
            if let Some(case) = case_as_it_lies(&cube) {
                cases.entry(case).or_insert(cube);
            }
        }

        let inverse = |turn: usize| turn / 3 * 3 + 2 - turn % 3;
        let mut table = vec![String::new(); 43];
        for (&case, &cube) in &cases {
            if case == IN_PLACE {
                continue;
            }
            let mut best: Option<(usize, usize, Vec<usize>)> = None;
            let mut stack = vec![(cube, Vec::new())];
            while let Some((cube, turns)) = stack.pop() {
                if let Some(&(depth, _)) = near.get(&key(&cube)) {
                    // The rest of the way is back along the turns that
                    // came here from solved.
                    let mut all = turns.clone();
                    let mut at = cube;
                    for _ in 0..depth {
                        let (_, turn) = near[&key(&at)];
                        all.push(inverse(turn));
                        at = at.apply_move(TURNS[inverse(turn)].0);
                    }
                    let found = (all.len(), cost(&all), all);
                    if best
                        .as_ref()
                        .is_none_or(|best| (found.0, found.1) < (best.0, best.1))
                    {
                        best = Some(found);
                    }
                }
                let longest = best.as_ref().map_or(6, |best| best.0.min(6));
                if turns.len() < longest {
                    for (turn, (by, _)) in TURNS.iter().enumerate() {
                        if turns.last().is_none_or(|last| last / 3 != turn / 3) {
                            let mut turns = turns.clone();
                            turns.push(turn);
                            stack.push((cube.apply_move(*by), turns));
                        }
                    }
                }
            }
            let (_, _, turns) = best.unwrap_or_else(|| panic!("nothing found for {case}"));
            let names: Vec<&str> = turns.iter().map(|&turn| TURNS[turn].1).collect();
            table[usize::from(case)] = names.join(" ");
        }
        for (case, solution) in table.iter().enumerate() {
            println!("    {solution:?}, // {case}: {}", label(case as Case));
        }
    }
}
