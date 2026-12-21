//! Telling from a smart cube's turns whether a solve is done.
//!
//! A cube reports turns of its faces by the colours of their centres, and
//! knows nothing of which way up it is held. So wherever it matters, every
//! way of holding it is tried: [`views`] gives the cube as it would be
//! described from each.

use std::sync::LazyLock;

use kewb::{Color, CubieCube, FaceCube, Move};

use crate::cases::CaseSet;
use crate::oll::first_two_layers_solved;

/// How the turns made so far have left a case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Solved,
    /// The first two layers are back as they were, so an algorithm has been
    /// finished, but it hasn't solved the case.
    Wrong,
    /// The first two layers are still apart.
    Unfinished,
}

/// How a case stands after some turns of a smart cube.
///
/// `case` is a cube with the case to be solved, and `turned` is all the
/// turns made put together: what they would do to a solved cube. The turns
/// needn't have been made on a cube with the case, since what they do to
/// one can be worked out, and they may have been made holding the cube any
/// way round.
pub fn verdict(set: CaseSet, case: &CubieCube, turned: &CubieCube) -> Verdict {
    let after = views(turned).map(|turned| *case * turned);
    if after.iter().any(|cube| is_done(set, cube)) {
        Verdict::Solved
    } else if after.iter().any(first_two_layers_solved) {
        Verdict::Wrong
    } else {
        Verdict::Unfinished
    }
}

/// The ways of holding the cube, as `views` numbers them, in which the
/// turns made have solved a case. None if they haven't.
pub fn solving_ways(set: CaseSet, case: &CubieCube, turned: &CubieCube) -> Vec<usize> {
    let views = views(turned);
    let solves = |way: &usize| is_done(set, &(*case * views[*way]));
    (0..views.len()).filter(solves).collect()
}

/// The way of holding the cube, as `views` numbers them, that a case's
/// pictures are drawn for: yellow on top and green in front, the cube
/// itself calling white the top and green the front.
pub fn usual_way() -> usize {
    let turn = |turn: Move| CubieCube::default().apply_move(turn);
    let (bottom, front) = (views(&turn(Move::D)), views(&turn(Move::F)));
    (0..24)
        .find(|&way| bottom[way] == turn(Move::U) && front[way] == turn(Move::F))
        .expect("one way of holding the cube turns it over about its front")
}

/// Whether a case of a set has been solved: for OLL the last layer is
/// oriented, and for PLL the cube is solved but for a turn of the top.
fn is_done(set: CaseSet, cube: &CubieCube) -> bool {
    let solved = CubieCube::default();
    match set {
        CaseSet::Oll => {
            first_two_layers_solved(cube) && cube.co == solved.co && cube.eo == solved.eo
        }
        CaseSet::Pll => [Move::U, Move::U, Move::U, Move::U]
            .iter()
            .scan(*cube, |cube, &turn| {
                *cube = cube.apply_move(turn);
                Some(*cube)
            })
            .any(|cube| cube == solved),
    }
}

/// How many of the stages of a solve are done: the cross, then the first
/// two layers, then the last layer oriented, then everything. The cross
/// may be on any face.
pub fn stages_done(cube: &CubieCube) -> usize {
    let solved = CubieCube::default();
    let done = |cube: &CubieCube| {
        let cross = cube.ep[8..] == solved.ep[8..] && cube.eo[8..] == solved.eo[8..];
        if *cube == solved {
            4
        } else if is_done(CaseSet::Oll, cube) {
            3
        } else if first_two_layers_solved(cube) {
            2
        } else {
            usize::from(cross)
        }
    };
    views(cube).iter().map(done).max().unwrap_or(0)
}

/// How many of the four pairs of the first two layers are in their places
/// beside a finished cross, a pair being a corner of the cross's layer and
/// the edge above it. The cross may be on any face.
pub fn pairs_done(cube: &CubieCube) -> usize {
    let solved = CubieCube::default();
    // Where kewb keeps the corner and the edge of each pair.
    const PAIRS: [(usize, usize); 4] = [(4, 3), (5, 2), (6, 1), (7, 0)];
    let done = |cube: &CubieCube| {
        let cross = cube.ep[8..] == solved.ep[8..] && cube.eo[8..] == solved.eo[8..];
        let paired = |&&(corner, edge): &&(usize, usize)| {
            cube.cp[corner] == solved.cp[corner]
                && cube.co[corner] == solved.co[corner]
                && cube.ep[edge] == solved.ep[edge]
                && cube.eo[edge] == solved.eo[edge]
        };
        if cross {
            PAIRS.iter().filter(paired).count()
        } else {
            0
        }
    };
    views(cube).iter().map(done).max().unwrap_or(0)
}

/// Whether the first two layers are solved whichever layer is taken to be
/// the last, which is when a cube is fit to start a case from.
pub fn is_tidy(cube: &CubieCube) -> bool {
    views(cube).iter().any(first_two_layers_solved)
}

/// Whether a cube is in the state a scramble leaves, however it was held
/// while it was scrambled.
pub fn is_scrambled(cube: &CubieCube, scrambled: &CubieCube) -> bool {
    views(cube).contains(scrambled)
}

/// How far through a scramble a cube that started solved is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// This many of the scramble's turns have been made, and, if `half`,
    /// a quarter turn of the next, which is a half turn.
    Done { turns: usize, half: bool },
    /// The cube isn't anywhere the scramble takes it.
    Off,
}

/// How far through a scramble's turns a cube is, however it is held: the
/// furthest it could be.
pub fn scramble_progress(cube: &CubieCube, scramble: &[Move]) -> Progress {
    let views = views(cube);
    // The cube after none of the scramble's turns, one of them, and so on.
    let mut after = vec![CubieCube::default()];
    for &turn in scramble {
        after.push(after[after.len() - 1].apply_move(turn));
    }
    if let Some(turns) = after.iter().rposition(|state| views.contains(state)) {
        return Progress::Done { turns, half: false };
    }
    // Half of a half turn, which is the same either way round.
    let solved = CubieCube::default();
    let quarters = [Move::U, Move::D, Move::L, Move::R, Move::F, Move::B];
    let half_done = |turns: usize| {
        let quarter = quarters.into_iter().find(|&quarter| {
            solved.apply_moves(&[quarter, quarter]) == solved.apply_move(scramble[turns])
        });
        quarter.is_some_and(|quarter| {
            views.contains(&after[turns].apply_move(quarter))
                || views.contains(&after[turns].apply_move(quarter.get_inverse()))
        })
    };
    match (0..scramble.len()).rev().find(|&turns| half_done(turns)) {
        Some(turns) => Progress::Done { turns, half: true },
        None => Progress::Off,
    }
}

/// What undoes a cube: the state that, put together with it either way
/// round, gives a solved cube.
pub fn inverse(cube: &CubieCube) -> CubieCube {
    let solved = CubieCube::default();
    let mut inverse = solved;
    for place in 0..8 {
        let piece = cube.cp[place] as usize;
        inverse.cp[piece] = solved.cp[place];
        inverse.co[piece] = (3 - cube.co[place]) % 3;
    }
    for place in 0..12 {
        let piece = cube.ep[place] as usize;
        inverse.ep[piece] = solved.ep[place];
        inverse.eo[piece] = cube.eo[place];
    }
    inverse
}

/// A cube as it is described from each of the 24 ways of holding it. One
/// of them is the cube as given.
pub fn views(cube: &CubieCube) -> [CubieCube; 24] {
    let Ok(stickers) = FaceCube::try_from(cube) else {
        return [*cube; 24];
    };
    std::array::from_fn(|way| {
        let (places, colours) = &ROTATIONS[way];
        let mut turned = FaceCube::default();
        for (from, &to) in places.iter().enumerate() {
            turned.f[to] = colours[stickers.f[from] as usize];
        }
        CubieCube::try_from(&turned).unwrap_or(*cube)
    })
}

type Vector = [i8; 3];
/// Where each sticker goes when the cube is turned over, and what each
/// colour is then called.
type Rotation = ([usize; 54], [Color; 6]);

const COLOURS: [Color; 6] = [Color::U, Color::R, Color::F, Color::D, Color::L, Color::B];
/// Which way each face points, in the order of `COLOURS`: x to the right,
/// y up and z to the front.
const NORMALS: [Vector; 6] = [
    [0, 1, 0],
    [1, 0, 0],
    [0, 0, 1],
    [0, -1, 0],
    [-1, 0, 0],
    [0, 0, -1],
];

/// Where a sticker is, and which way it faces. Stickers are numbered as
/// kewb does: along each face in reading order, the faces in the order of
/// `COLOURS`.
fn sticker(number: usize) -> (Vector, Vector) {
    let (row, column) = ((number % 9 / 3) as i8, (number % 3) as i8);
    let place = match number / 9 {
        0 => [column - 1, 1, row - 1],
        1 => [1, 1 - row, 1 - column],
        2 => [column - 1, 1 - row, 1],
        3 => [column - 1, -1, 1 - row],
        4 => [-1, 1 - row, column - 1],
        _ => [1 - column, 1 - row, -1],
    };
    (place, NORMALS[number / 9])
}

static ROTATIONS: LazyLock<Vec<Rotation>> = LazyLock::new(|| {
    // Every way of holding the cube comes from turning it over about two
    // of its axes.
    let about_x = |[x, y, z]: Vector| [x, -z, y];
    let about_y = |[x, y, z]: Vector| [z, y, -x];
    let mut ways: Vec<[Vector; 3]> = vec![[[1, 0, 0], [0, 1, 0], [0, 0, 1]]];
    let mut next = 0;
    while next < ways.len() {
        for turned in [ways[next].map(about_x), ways[next].map(about_y)] {
            if !ways.contains(&turned) {
                ways.push(turned);
            }
        }
        next += 1;
    }

    let stickers: Vec<(Vector, Vector)> = (0..54).map(sticker).collect();
    ways.into_iter()
        .map(|axes| {
            // `axes` is where each of the three axes ends up.
            let turn = |v: Vector| -> Vector {
                std::array::from_fn(|i| (0..3).map(|axis| v[axis] * axes[axis][i]).sum())
            };
            let place_of = |sticker: (Vector, Vector)| {
                stickers
                    .iter()
                    .position(|&other| other == sticker)
                    .expect("a turned sticker is where another was")
            };
            let places = std::array::from_fn(|from| {
                let (place, facing) = stickers[from];
                place_of((turn(place), turn(facing)))
            });
            let colours = std::array::from_fn(|colour| {
                let facing = turn(NORMALS[colour]);
                let face = NORMALS.iter().position(|&normal| normal == facing);
                COLOURS[face.expect("a turned face is where another was")]
            });
            (places, colours)
        })
        .collect()
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oll::face_turns;
    use kewb::scramble::scramble_from_str;

    fn after(turns: &str) -> CubieCube {
        CubieCube::default().apply_moves(&face_turns(turns))
    }

    #[test]
    fn there_are_24_ways_of_holding_a_cube() {
        assert_eq!(ROTATIONS.len(), 24);
        assert_eq!(views(&CubieCube::default()), [CubieCube::default(); 24]);

        // A clockwise turn of a face is one of some face however the cube
        // is held, and each way of holding it names the faces differently.
        let faces = ["U", "R", "F", "D", "L", "B"].map(after);
        let named =
            |turn: &str| views(&after(turn)).map(|view| faces.iter().position(|f| *f == view));
        let (up, right) = (named("U"), named("R"));
        let mut names: Vec<_> = up.iter().zip(right).collect();
        assert!(
            names
                .iter()
                .all(|(up, right)| up.is_some() && right.is_some())
        );
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 24);
    }

    #[test]
    fn a_view_of_turns_is_those_turns_held_another_way() {
        // Turned over, a sequence is the same sequence with the faces
        // renamed, so views of it put together are the view of the whole.
        let (first, second) = (after("R U2 F' L D B2"), after("F R' D2 U B L'"));
        let whole = views(&(first * second));
        let (first, second) = (views(&first), views(&second));
        for way in 0..24 {
            assert_eq!(first[way] * second[way], whole[way]);
        }
    }

    #[test]
    fn a_cube_put_together_with_its_inverse_is_solved() {
        let cube = after("R U2 F' L D B2 R' U F2");
        assert_eq!(cube * inverse(&cube), CubieCube::default());
        assert_eq!(inverse(&cube) * cube, CubieCube::default());
    }

    #[test]
    fn a_case_is_solved_by_its_algorithm_done_on_any_cube() {
        for set in CaseSet::ALL {
            for case in set.cases() {
                let state = CubieCube::default().apply_moves(case.setup);
                let start = verdict(set, &state, &CubieCube::default());
                assert_eq!(start, Verdict::Wrong, "{} {}", set.name(), case.label);

                let turns = face_turns(case.alg);
                let turned = CubieCube::default().apply_moves(&turns);
                assert_eq!(verdict(set, &state, &turned), Verdict::Solved);
                // Held any way round.
                for view in views(&turned) {
                    assert_eq!(verdict(set, &state, &view), Verdict::Solved);
                }
                // Part of the way through, it isn't.
                let part = CubieCube::default().apply_moves(&turns[..turns.len() / 2]);
                assert_ne!(verdict(set, &state, &part), Verdict::Solved);
            }
        }
    }

    #[test]
    fn the_way_a_cube_was_held_is_told_from_what_solved_the_case() {
        let case = CaseSet::Pll.labelled("T").unwrap();
        let state = CubieCube::default().apply_moves(case.setup);
        let usual = usual_way();
        // The algorithm as a cube held the usual way reports it: its top
        // is the cube's bottom, and its right the cube's left.
        let held = after(&format!("z2 {}", case.alg));
        assert!(solving_ways(CaseSet::Pll, &state, &held).contains(&usual));
        assert_eq!(views(&held)[usual], after(case.alg));
        // Held as the cube itself sees things, it was another way.
        assert!(!solving_ways(CaseSet::Pll, &state, &after(case.alg)).contains(&usual));
        assert!(solving_ways(CaseSet::Pll, &state, &after("R U R'")).is_empty());
    }

    #[test]
    fn pairs_are_counted_beside_a_finished_cross() {
        assert_eq!(pairs_done(&CubieCube::default()), 4);
        // An algorithm of the last layer leaves them alone.
        assert_eq!(pairs_done(&after("R U R' U R U2 R'")), 4);
        // One pair taken out, and then another.
        assert_eq!(pairs_done(&after("R U R'")), 3);
        assert_eq!(pairs_done(&after("R U R' U L' U' L")), 2);
        // Whichever face the cross is on.
        assert_eq!(pairs_done(&after("x2 y R U R'")), 3);
        // Without the cross there are none to speak of.
        assert_eq!(pairs_done(&after("R U R' D R")), 0);
    }

    #[test]
    fn a_scramble_is_followed_turn_by_turn() {
        let scramble = scramble_from_str("R U2 F' L D B2").unwrap();
        let progress = |turns: &str| scramble_progress(&after(turns), &scramble);
        let done = |turns, half| Progress::Done { turns, half };

        assert_eq!(progress(""), done(0, false));
        assert_eq!(progress("R"), done(1, false));
        // Half of a half turn, either way round.
        assert_eq!(progress("R U"), done(1, true));
        assert_eq!(progress("R U'"), done(1, true));
        assert_eq!(progress("R U2"), done(2, false));
        assert_eq!(progress("R U2 F' L D B2"), done(6, false));
        // Held another way while it is scrambled.
        assert_eq!(progress("x y R U2 F'"), done(3, false));

        assert_eq!(progress("R U2 F"), Progress::Off);
        assert_eq!(progress("R U2 F' L D B2 U"), Progress::Off);
    }

    #[test]
    fn another_cases_algorithm_is_wrong() {
        let sune = after("R U R' U R U2 R'");
        let t_perm = CubieCube::default().apply_moves(CaseSet::Pll.labelled("T").unwrap().setup);
        assert_eq!(verdict(CaseSet::Pll, &t_perm, &sune), Verdict::Wrong);
        // A turn of the top is all a solved last layer may be out by.
        let turned = inverse(&t_perm) * after("U'");
        assert_eq!(verdict(CaseSet::Pll, &t_perm, &turned), Verdict::Solved);
    }

    #[test]
    fn a_cube_is_tidy_with_two_layers_solved_about_any_face() {
        assert!(is_tidy(&after("R U R' U R U2 R'")));
        assert!(is_tidy(&after("L F L' F L F2 L'")));
        assert!(!is_tidy(&after("R U R'")));
        let sexy = after("R U R' U'");
        let t_perm = CubieCube::default().apply_moves(CaseSet::Pll.labelled("T").unwrap().setup);
        assert_eq!(verdict(CaseSet::Pll, &t_perm, &sexy), Verdict::Unfinished);
    }

    #[test]
    fn the_stages_of_a_solve_are_told_from_the_cube() {
        assert_eq!(stages_done(&after("R U2 F' L D B2")), 0);
        // A cross on the left, and nothing else.
        assert_eq!(stages_done(&after("R U R' F R' F' R U R U' R'")), 1);
        assert_eq!(stages_done(&after("R U R' U R U2 R'")), 2);
        let t_perm = CubieCube::default().apply_moves(CaseSet::Pll.labelled("T").unwrap().setup);
        assert_eq!(stages_done(&t_perm), 3);
        assert_eq!(stages_done(&after("x y")), 4);
    }

    #[test]
    fn a_scramble_done_holding_the_cube_another_way_still_counts() {
        let scramble = scramble_from_str("R U2 F' L D B2").unwrap();
        let scrambled = CubieCube::default().apply_moves(&scramble);
        // The same turns with white on top and green in front, by a cube
        // that calls yellow the top.
        let held = after("x2 R U2 F' L D B2");
        assert_ne!(held, scrambled);
        assert!(is_scrambled(&held, &scrambled));
        assert!(!is_scrambled(&after("R U2 F' L D"), &scrambled));
    }
}
