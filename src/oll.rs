//! The 57 OLL cases: the ways the last layer can be left to orient once the
//! first two layers are solved.
//!
//! Each case is defined by an algorithm that solves it. Everything else, the
//! moves that set the case up and the picture of it, is worked out from that.

use std::sync::LazyLock;

use kewb::scramble::scramble_from_str;
use kewb::{Color, CubieCube, FaceCube, Move};

use crate::solve::Outcome;

/// How many OLL cases there are.
pub const COUNT: usize = 57;

/// A case seen from above: the top face in the middle three rows and
/// columns, and around it the stickers on the sides of the top layer, with
/// the front at the bottom. True where a sticker has the top face's colour.
/// The four corners of the grid are not stickers and are always false.
pub type Diagram = [[bool; 5]; 5];

pub struct OllCase {
    /// The case's number in the usual numbering, from 1.
    pub number: u8,
    /// What the shape made by the oriented stickers is known as.
    pub shape: &'static str,
    /// An algorithm that solves the case, held as in `diagram`.
    pub alg: &'static str,
    /// Face turns that take a cube with its last layer oriented to this case.
    pub setup: Vec<Move>,
    pub diagram: Diagram,
}

/// Every case, in order of its number.
pub fn cases() -> &'static [OllCase] {
    &CASES
}

/// The case with this number, if there is one.
pub fn case(number: u8) -> Option<&'static OllCase> {
    cases().get(usize::from(number).checked_sub(1)?)
}

/// The number of the case a scramble leaves, if it leaves the first two
/// layers solved and the last layer not yet oriented.
pub fn identify(scramble: &str) -> Option<u8> {
    let cube = CubieCube::from(&scramble_from_str(scramble).ok()?);
    let solved = CubieCube::default();
    let first_two_layers_solved = cube.cp[4..] == solved.cp[4..]
        && cube.co[4..] == solved.co[4..]
        && cube.ep[..4] == solved.ep[..4]
        && cube.ep[8..] == solved.ep[8..]
        && cube.eo[..4] == solved.eo[..4]
        && cube.eo[8..] == solved.eo[8..];
    if !first_two_layers_solved {
        return None;
    }
    // The case may be any way round.
    let seen = turnings(&diagram(&cube));
    let case = cases().iter().find(|case| seen.contains(&case.diagram))?;
    Some(case.number)
}

/// What is written in a solve's comment to say which case it was.
pub fn tag(number: u8) -> String {
    format!("{TAG}{number}")
}

/// The case a solve's comment says it was, if it says.
pub fn tagged(comment: &str) -> Option<u8> {
    let number = comment.strip_prefix(TAG)?;
    let digits = number.find(|c: char| !c.is_ascii_digit());
    let number = number[..digits.unwrap_or(number.len())].parse().ok()?;
    case(number).map(|case| case.number)
}

const TAG: &str = "OLL ";

/// How the solves of one case have gone. Times are in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CaseStats {
    /// How many solves of the case there have been, DNFs included.
    pub solves: usize,
    /// How many of those were DNFs.
    pub dnfs: usize,
    /// The mean of every solve of the case that has a time.
    pub mean: Option<u64>,
    /// The mean of those of the case's latest `RECENT` solves that have a
    /// time, to set beside `mean`.
    pub recent: Option<u64>,
    /// What decides how often the case comes up: the mean of its latest
    /// `RECENT` solves with a DNF counted as the slowest time any case has
    /// had, since it is no better than that.
    pub form: Option<u64>,
    /// The fastest solve of the case there has been.
    pub best: Option<u64>,
}

/// Each case's stats, in order of the cases' numbers.
pub type Stats = [CaseStats; COUNT];

/// How many of a case's latest solves its recent mean is taken over, so
/// that it follows a case as it is learnt.
pub const RECENT: usize = 12;

/// Each case's stats. `results` are the case and outcome of every solve of
/// a case, oldest first.
pub fn stats(results: impl IntoIterator<Item = (u8, Outcome)>) -> Stats {
    let mut by_case = [const { Vec::new() }; COUNT];
    for (number, outcome) in results {
        if let Some(outcomes) = by_case.get_mut(usize::from(number).wrapping_sub(1)) {
            outcomes.push(outcome);
        }
    }
    let slowest = by_case
        .iter()
        .flatten()
        .filter_map(|outcome| match outcome {
            Outcome::Time(ms) => Some(*ms),
            Outcome::Dnf => None,
        })
        .max();

    by_case.map(|outcomes| {
        // The times of some solves, with this in place of a DNF.
        let times = |outcomes: &[Outcome], dnf: Option<u64>| -> Vec<u64> {
            outcomes
                .iter()
                .filter_map(|outcome| match outcome {
                    Outcome::Time(ms) => Some(*ms),
                    Outcome::Dnf => dnf,
                })
                .collect()
        };
        let latest = &outcomes[outcomes.len().saturating_sub(RECENT)..];
        let timed = times(&outcomes, None);
        let mean_of = |times: &[u64]| {
            let count = u64::try_from(times.len()).ok().filter(|&count| count > 0)?;
            Some(times.iter().sum::<u64>() / count)
        };
        CaseStats {
            solves: outcomes.len(),
            dnfs: outcomes.iter().filter(|&&o| o == Outcome::Dnf).count(),
            mean: mean_of(&timed),
            recent: mean_of(&times(latest, None)),
            form: mean_of(&times(latest, slowest)),
            best: timed.iter().copied().min(),
        }
    })
}

/// The weight every case has when they are all as likely as each other.
pub const EVEN_WEIGHT: u32 = 100;
/// The most a slow case is favoured by: nine times the fastest, which it
/// gets by taking three times as long.
const MAX_WEIGHT: u32 = 900;

/// How likely each of the `chosen` cases should be to come up, as its number
/// and a weight. A case's weight goes with the square of how many times
/// slower it is than the fastest of them, so one that takes half as long
/// again comes up a little over twice as often. A case that hasn't been
/// timed yet is as likely as the slowest, until there is a time for it.
pub fn weights(chosen: &[u8], stats: &Stats) -> Vec<(u8, u32)> {
    let mean_of = |number: u8| stats.get(usize::from(number).wrapping_sub(1))?.form;
    let fastest = chosen.iter().filter_map(|&number| mean_of(number)).min();

    let timed: Vec<(u8, Option<u32>)> = chosen
        .iter()
        .map(|&number| {
            let weight = mean_of(number).zip(fastest).map(|(mean, fastest)| {
                let slower_by = mean as f64 / fastest.max(1) as f64;
                let weight = f64::from(EVEN_WEIGHT) * slower_by * slower_by;
                (weight.round() as u32).clamp(EVEN_WEIGHT, MAX_WEIGHT)
            });
            (number, weight)
        })
        .collect();
    let heaviest = timed.iter().filter_map(|&(_, weight)| weight).max();
    timed
        .into_iter()
        .map(|(number, weight)| (number, weight.or(heaviest).unwrap_or(EVEN_WEIGHT)))
        .collect()
}

static CASES: LazyLock<Vec<OllCase>> = LazyLock::new(|| {
    ALGS.iter()
        .zip(1..)
        .map(|(&(shape, alg), number)| {
            let setup = inverse(&face_turns(alg));
            let diagram = diagram(&CubieCube::default().apply_moves(&setup));
            OllCase {
                number,
                shape,
                alg,
                setup,
                diagram,
            }
        })
        .collect()
});

/// The shape and an algorithm for each case, in order of its number.
const ALGS: [(&str, &str); COUNT] = [
    ("Dot", "R U2 R2 F R F' U2 R' F R F'"),
    ("Dot", "F R U R' U' F' f R U R' U' f'"),
    ("Dot", "f R U R' U' f' U' F R U R' U' F'"),
    ("Dot", "f R U R' U' f' U F R U R' U' F'"),
    ("Square", "r' U2 R U R' U r"),
    ("Square", "r U2 R' U' R U' r'"),
    ("Small lightning bolt", "r U R' U R U2 r'"),
    ("Small lightning bolt", "r' U' R U' R' U2 r"),
    ("Fish", "R U R' U' R' F R2 U R' U' F'"),
    ("Fish", "R U R' U R' F R F' R U2 R'"),
    ("Small lightning bolt", "r' R2 U R' U R U2 R' U M'"),
    ("Small lightning bolt", "M' R' U' R U' R' U2 R U' M"),
    ("Knight move", "F U R U' R2 F' R U R U' R'"),
    ("Knight move", "R' F R U R' F' R F U' F'"),
    ("Knight move", "r' U' r R' U' R U r' U r"),
    ("Knight move", "r U r' R U R' U' r U' r'"),
    ("Dot", "R U R' U R' F R F' U2 R' F R F'"),
    ("Dot", "r U R' U R U2 r2 U' R U' R' U2 r"),
    ("Dot", "M U R U R' U' M' R' F R F'"),
    ("Dot", "M U R U R' U' M2 U R U' r'"),
    ("Cross: H", "R U2 R' U' R U R' U' R U' R'"),
    ("Cross: Pi", "R U2 R2 U' R2 U' R2 U2 R"),
    ("Cross: Headlights", "R2 D R' U2 R D' R' U2 R'"),
    ("Cross: Chameleon", "r U R' U' r' F R F'"),
    ("Cross: Bowtie", "F' r U R' U' r' F R"),
    ("Cross: Antisune", "R U2 R' U' R U' R'"),
    ("Cross: Sune", "R U R' U R U2 R'"),
    ("Corners oriented", "r U R' U' r' R U R U' R'"),
    ("Awkward", "R U R' U' R U' R' F' U' F R U R'"),
    ("Awkward", "F U R U2 R' U' R U2 R' U' F'"),
    ("P", "R' U' F U R U' R' F' R"),
    ("P", "L U F' U' L' U L F L'"),
    ("T", "R U R' U' R' F R F'"),
    ("C", "R U R2 U' R' F R U R U' F'"),
    ("Fish", "R U2 R2 F R F' R U2 R'"),
    ("W", "L' U' L U' L' U L U L F' L' F"),
    ("Fish", "F R' F' R U R U' R'"),
    ("W", "R U R' U R U' R' U' R' F R F'"),
    ("Big lightning bolt", "L F' L' U' L U F U' L'"),
    ("Big lightning bolt", "R' F R U R' U' F' U R"),
    ("Awkward", "R U R' U R U2 R' F R U R' U' F'"),
    ("Awkward", "R' U' R U' R' U2 R F R U R' U' F'"),
    ("P", "F' U' L' U L F"),
    ("P", "F U R U' R' F'"),
    ("T", "F R U R' U' F'"),
    ("C", "R' U' R' F R F' U R"),
    ("Small L", "R' U' R' F R F' R' F R F' U R"),
    ("Small L", "F R U R' U' R U R' U' F'"),
    ("Small L", "r U' r2 U r2 U r2 U' r"),
    ("Small L", "r' U r2 U' r2 U' r2 U r'"),
    ("Line", "F U R U' R' U R U' R' F'"),
    ("Line", "R U R' U R U' B U' B' R'"),
    ("Small L", "r' U' R U' R' U R U' R' U2 r"),
    ("Small L", "r U R' U R U' R' U R U2 r'"),
    ("Line", "R U2 R2 U' R U' R' U2 F R F'"),
    ("Line", "r U r' U R U' R' U R U' R' r U' r'"),
    ("Corners oriented", "R U R' U' M' U R U' r'"),
];

/// The faces in the order kewb numbers them, which `TURNS` and the frame in
/// `face_turns` are indexed by.
const FACES: &str = "URFDLB";
const U: usize = 0;
const R: usize = 1;
const F: usize = 2;
const D: usize = 3;
const L: usize = 4;
const B: usize = 5;

/// The clockwise, half and anticlockwise turn of each face.
const TURNS: [[Move; 3]; 6] = [
    [Move::U, Move::U2, Move::U3],
    [Move::R, Move::R2, Move::R3],
    [Move::F, Move::F2, Move::F3],
    [Move::D, Move::D2, Move::D3],
    [Move::L, Move::L2, Move::L3],
    [Move::B, Move::B2, Move::B3],
];

/// Whole-cube rotations, as the faces that take each other's places: after
/// the rotation, the first face is where the second was, and so on round.
const X: [usize; 4] = [U, F, D, B];
const Y: [usize; 4] = [F, R, B, L];
const Z: [usize; 4] = [U, L, D, R];

/// Rewrites an algorithm as turns of single faces, which is all kewb knows.
/// Wide turns (`r`), slices (`M`) and rotations (`x`) are followed by
/// keeping track of where each face has got to, as if the centres never
/// moved.
///
/// Panics on notation it doesn't know: algorithms are constants of this
/// program, not something the user types.
pub fn face_turns(alg: &str) -> Vec<Move> {
    // Which fixed face is currently where each face is named from.
    let mut frame = [U, R, F, D, L, B];
    let mut turns = Vec::new();

    for token in alg.split_whitespace() {
        let mut letters = token.chars();
        let letter = letters.next().expect("tokens are not empty");
        // Quarter turns clockwise, and the same number anticlockwise.
        let (by, back) = match letters.as_str() {
            "" => (1, 3),
            "2" | "2'" => (2, 2),
            "'" => (3, 1),
            _ => panic!("unknown turn {token}"),
        };

        let mut turn = |frame: &[usize; 6], face: usize, by: usize| {
            turns.push(TURNS[frame[face]][by - 1]);
        };
        let rotate = |frame: &mut [usize; 6], cycle: [usize; 4], by: usize| {
            for _ in 0..by {
                let first = frame[cycle[0]];
                for place in 0..3 {
                    frame[cycle[place]] = frame[cycle[place + 1]];
                }
                frame[cycle[3]] = first;
            }
        };

        // A wide turn or a slice is the outer faces turning the other way
        // and the whole cube following.
        match letter {
            'x' => rotate(&mut frame, X, by),
            'y' => rotate(&mut frame, Y, by),
            'z' => rotate(&mut frame, Z, by),
            'r' => (turn(&frame, L, by), rotate(&mut frame, X, by)).1,
            'l' => (turn(&frame, R, by), rotate(&mut frame, X, back)).1,
            'u' => (turn(&frame, D, by), rotate(&mut frame, Y, by)).1,
            'd' => (turn(&frame, U, by), rotate(&mut frame, Y, back)).1,
            'f' => (turn(&frame, B, by), rotate(&mut frame, Z, by)).1,
            'b' => (turn(&frame, F, by), rotate(&mut frame, Z, back)).1,
            'M' => {
                turn(&frame, R, by);
                turn(&frame, L, back);
                rotate(&mut frame, X, back);
            }
            'E' => {
                turn(&frame, U, by);
                turn(&frame, D, back);
                rotate(&mut frame, Y, back);
            }
            'S' => {
                turn(&frame, F, back);
                turn(&frame, B, by);
                rotate(&mut frame, Z, by);
            }
            face => {
                let face = FACES
                    .find(face)
                    .unwrap_or_else(|| panic!("unknown turn {token}"));
                turn(&frame, face, by);
            }
        }
    }
    turns
}

/// The moves that undo `moves`.
fn inverse(moves: &[Move]) -> Vec<Move> {
    moves.iter().rev().map(|turn| turn.get_inverse()).collect()
}

/// The top layer of `cube` seen from above.
fn diagram(cube: &CubieCube) -> Diagram {
    // Where each cell is among kewb's facelets, which run along each face
    // in reading order, the faces in the order of `FACES`.
    const NONE: usize = usize::MAX;
    const FACELETS: [[usize; 5]; 5] = [
        [NONE, 47, 46, 45, NONE],
        [36, 0, 1, 2, 11],
        [37, 3, 4, 5, 10],
        [38, 6, 7, 8, 9],
        [NONE, 18, 19, 20, NONE],
    ];
    let faces = FaceCube::try_from(cube).expect("moves leave a cube valid");
    FACELETS.map(|row| row.map(|facelet| facelet != NONE && faces.f[facelet] == Color::U))
}

/// The four ways round a diagram can be drawn.
fn turnings(diagram: &Diagram) -> [Diagram; 4] {
    let turned = |diagram: &Diagram| {
        let mut turned = [[false; 5]; 5];
        for (row, cells) in turned.iter_mut().enumerate() {
            for (column, cell) in cells.iter_mut().enumerate() {
                *cell = diagram[4 - column][row];
            }
        }
        turned
    };
    let quarter = turned(diagram);
    let half = turned(&quarter);
    [*diagram, quarter, half, turned(&half)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scramble_is_identified_as_the_case_it_leaves() {
        // Doing an alg backwards sets up the case it solves, here with the
        // top layer turned as well.
        assert_eq!(identify("R U2 R' U' R U' R'"), Some(27));
        assert_eq!(identify("R U2 R' U' R U' R' U"), Some(27));
        assert_eq!(identify("U2 R U R' U R U2 R'"), Some(26));
        for case in cases() {
            let setup: Vec<String> = case.setup.iter().map(ToString::to_string).collect();
            assert_eq!(identify(&setup.join(" ")), Some(case.number));
        }

        // Nothing left to orient, the first two layers not solved, and not
        // a scramble at all.
        assert_eq!(identify("U"), None);
        assert_eq!(identify("R U R' U' R' F R2 U' R' U' R U R' F'"), None);
        assert_eq!(identify("R U R' U R U2 R' D"), None);
        assert_eq!(identify("R U F' L2 D B"), None);
        assert_eq!(identify("scramble 1"), None);
        assert_eq!(identify(""), None);
    }

    #[test]
    fn a_comment_says_which_case_a_solve_was() {
        assert_eq!(tag(27), "OLL 27");
        assert_eq!(tagged("OLL 27"), Some(27));
        assert_eq!(tagged("OLL 3, slipped"), Some(3));
        assert_eq!(tagged("OLL 58"), None);
        assert_eq!(tagged("OLL"), None);
        assert_eq!(tagged("PLL 3"), None);
        assert_eq!(tagged(""), None);
    }

    #[test]
    fn stats_are_kept_for_each_case() {
        let mut results = vec![(1, Outcome::Time(9000)), (2, Outcome::Time(3000))];
        results.extend([(1, Outcome::Time(2000)); 11]);
        results.push((1, Outcome::Time(4000)));
        results.push((2, Outcome::Dnf));
        results.push((3, Outcome::Dnf));
        results.push((99, Outcome::Time(1)));

        let stats = stats(results);

        // The first solve of case 1 is too old to count towards its recent
        // mean. The means leave DNFs out. For how often a case comes up
        // they count as 9.00, the slowest time there has been.
        let stats_of = |solves, dnfs, mean, recent, best| CaseStats {
            solves,
            dnfs,
            mean,
            recent,
            form: recent,
            best,
        };
        let with_form = |form, stats| CaseStats { form, ..stats };
        let all = (9000 + 11 * 2000 + 4000) / 13;
        let latest = (11 * 2000 + 4000) / 12;
        assert_eq!(
            stats[0],
            stats_of(13, 0, Some(all), Some(latest), Some(2000))
        );
        assert_eq!(
            stats[1],
            with_form(
                Some(6000),
                stats_of(2, 1, Some(3000), Some(3000), Some(3000))
            )
        );
        assert_eq!(
            stats[2],
            with_form(Some(9000), stats_of(1, 1, None, None, None))
        );
        assert_eq!(stats[3..], [CaseStats::default(); COUNT - 3]);
    }

    #[test]
    fn a_case_with_only_dnfs_and_no_times_anywhere_has_no_mean() {
        let stats = stats([(1, Outcome::Dnf)]);
        assert_eq!(stats[0].solves, 1);
        assert_eq!(stats[0].mean, None);
        assert_eq!(stats[0].recent, None);
        assert_eq!(stats[0].form, None);
        assert_eq!(stats[0].best, None);
    }

    #[test]
    fn slower_cases_weigh_more() {
        let mut means = [CaseStats::default(); COUNT];
        for (case, mean) in [2000, 3000, 1000, 10_000].into_iter().enumerate() {
            means[case].form = Some(mean);
        }

        // Case 3 is the fastest. Case 1 takes twice as long and case 2
        // three times. Case 4 is slower still but no more favoured, and
        // case 5, not yet timed, is put with the slowest.
        assert_eq!(
            weights(&[1, 2, 3, 4, 5], &means),
            [(1, 400), (2, 900), (3, 100), (4, 900), (5, 900)]
        );
        // Only the chosen cases are compared.
        assert_eq!(weights(&[1, 2], &means), [(1, 100), (2, 225)]);
        assert_eq!(weights(&[5, 6], &means), [(5, 100), (6, 100)]);
        assert_eq!(weights(&[], &means), []);
    }

    fn oriented_edges(diagram: &Diagram) -> usize {
        [(1, 2), (2, 1), (2, 3), (3, 2)]
            .iter()
            .filter(|&&(row, column)| diagram[row][column])
            .count()
    }

    fn oriented_corners(diagram: &Diagram) -> usize {
        [(1, 1), (1, 3), (3, 1), (3, 3)]
            .iter()
            .filter(|&&(row, column)| diagram[row][column])
            .count()
    }

    fn picture(diagram: &Diagram) -> String {
        diagram
            .map(|row| String::from_iter(row.map(|on| if on { '#' } else { '.' })))
            .join("\n")
    }

    #[test]
    fn wide_turns_slices_and_rotations_become_face_turns() {
        let text = |alg| {
            let turns: Vec<String> = face_turns(alg).iter().map(ToString::to_string).collect();
            turns.join(" ")
        };

        assert_eq!(text("R U2 F'"), "R U2 F'");
        assert_eq!(text("x U"), "F");
        assert_eq!(text("y R"), "B");
        assert_eq!(text("z U"), "L");
        assert_eq!(text("r U"), "L F");
        assert_eq!(text("M' U"), "R' L F");
        assert_eq!(text("f R"), "B U");
        // Turning about the same axis leaves the outer faces where they
        // were, so a wide turn can be repeated.
        assert_eq!(text("r r U"), "L L D");
        assert_eq!(text("r2 M2 U"), "L2 R2 L2 U");
    }

    #[test]
    fn every_case_leaves_the_first_two_layers_solved() {
        for case in cases() {
            let solved = CubieCube::default();
            let cube = solved.apply_moves(&case.setup);
            let n = case.number;

            assert_eq!(cube.cp[4..], solved.cp[4..], "OLL {n} moves F2L corners");
            assert_eq!(cube.co[4..], [0; 4], "OLL {n} twists F2L corners");
            assert_eq!(cube.ep[..4], solved.ep[..4], "OLL {n} moves F2L edges");
            assert_eq!(cube.ep[8..], solved.ep[8..], "OLL {n} moves cross edges");
            assert_eq!(cube.eo[..4], [0; 4], "OLL {n} flips F2L edges");
            assert_eq!(cube.eo[8..], [0; 4], "OLL {n} flips cross edges");
            assert_eq!(
                cube.apply_moves(&face_turns(case.alg)),
                solved,
                "the alg for OLL {n} does not solve it"
            );
        }
    }

    /// There are 57 cases and no more, so 57 that all differ are all of
    /// them.
    #[test]
    fn the_cases_are_all_different_however_they_are_held() {
        for (index, case) in cases().iter().enumerate() {
            assert_eq!(usize::from(case.number), index + 1);
            assert_eq!(
                case.diagram.as_flattened().iter().filter(|&&on| on).count(),
                9,
                "OLL {} shows the top colour nine times",
                case.number
            );
            for other in &cases()[index + 1..] {
                assert!(
                    !turnings(&other.diagram).contains(&case.diagram),
                    "OLL {} and OLL {} are the same case",
                    case.number,
                    other.number
                );
            }
        }
    }

    #[test]
    fn each_case_has_the_shape_it_is_filed_under() {
        for case in cases() {
            let edges = oriented_edges(&case.diagram);
            let corners = oriented_corners(&case.diagram);
            let n = case.number;

            assert!(case.diagram[2][2], "the centre is always oriented");
            let expected_edges = match case.shape {
                "Dot" => 0,
                shape if shape.starts_with("Cross") => 4,
                _ => 2,
            };
            assert_eq!(edges, expected_edges, "OLL {n}\n{}", picture(&case.diagram));
            if case.shape == "Corners oriented" {
                assert_eq!(corners, 4, "OLL {n}\n{}", picture(&case.diagram));
            } else {
                assert!(edges + corners < 8, "OLL {n} is solved");
            }
        }
    }

    #[test]
    fn diagrams_are_drawn_as_the_alg_is_held() {
        // Sune: one corner oriented at the front left, the other three
        // showing their top colour at the front, right and back.
        let sune = case(27).unwrap();
        assert_eq!(
            picture(&sune.diagram),
            [".#...", "..#.#", ".###.", ".##..", "...#."].join("\n")
        );
    }

    #[test]
    fn cases_are_found_by_number() {
        assert_eq!(cases().len(), COUNT);
        assert_eq!(case(1).unwrap().number, 1);
        assert_eq!(case(57).unwrap().number, 57);
        assert!(case(0).is_none());
        assert!(case(58).is_none());
    }
}
