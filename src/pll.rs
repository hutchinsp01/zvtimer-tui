//! The 21 PLL cases: the ways the last layer's pieces can be left to put in
//! place once they are all oriented.
//!
//! As with OLL, each case is defined by an algorithm that solves it, and
//! the rest is worked out from that.

use std::sync::LazyLock;

use kewb::scramble::scramble_from_str;
use kewb::{Color, CubieCube, Move};

use crate::oll::{face_turns, inverse, top_layer};

/// How many PLL cases there are.
pub const COUNT: usize = 21;

/// A case seen from above, laid out as an OLL case's diagram is: the colour
/// of each sticker of the top layer, and nothing in the grid's corners.
pub type Picture = [[Option<Color>; 5]; 5];

pub struct PllCase {
    /// Where the case comes in the usual order, from 1.
    pub number: u8,
    /// The letter the case is known by.
    pub name: &'static str,
    /// Which pieces the case moves: edges or corners alone, a pair of
    /// corners and a pair of edges, or three of each.
    pub shape: &'static str,
    /// An algorithm that solves the case, held as in `picture`.
    pub alg: &'static str,
    /// Face turns that take a solved cube to this case.
    pub setup: Vec<Move>,
    pub picture: Picture,
    /// What tells the case apart from the others, however the top layer is
    /// turned before and after.
    key: Key,
}

/// Every case, in order of its name.
pub fn cases() -> &'static [PllCase] {
    &CASES
}

/// The case with this number, if there is one.
pub fn case(number: u8) -> Option<&'static PllCase> {
    cases().get(usize::from(number).checked_sub(1)?)
}

/// The number of the case a scramble leaves, if it leaves the first two
/// layers solved and the last layer oriented but not in place.
pub fn identify(scramble: &str) -> Option<u8> {
    let cube = CubieCube::from(&scramble_from_str(scramble).ok()?);
    let solved = CubieCube::default();
    let only_the_last_layer_moved = cube.cp[4..] == solved.cp[4..]
        && cube.ep[..4] == solved.ep[..4]
        && cube.ep[8..] == solved.ep[8..]
        && cube.co == solved.co
        && cube.eo == solved.eo;
    if !only_the_last_layer_moved {
        return None;
    }
    let key = key(cube);
    let case = cases().iter().find(|case| case.key == key)?;
    Some(case.number)
}

/// Where the top layer's corners and edges are.
type Key = ([u8; 4], [u8; 4]);

/// The same for every state that is the same case as `cube`: the one that
/// sorts first of those reached by turning the top layer before and after.
fn key(cube: CubieCube) -> Key {
    let turns = [vec![], vec![Move::U], vec![Move::U2], vec![Move::U3]];
    let turns = turns.map(|turn| CubieCube::default().apply_moves(&turn));
    let mut keys = Vec::new();
    for before in turns {
        for after in turns {
            let cube = before * cube * after;
            // kewb keeps the top layer's corners first and its edges fifth
            // to eighth.
            let corners: [u8; 4] = std::array::from_fn(|place| cube.cp[place] as u8);
            let edges: [u8; 4] = std::array::from_fn(|place| cube.ep[place + 4] as u8);
            keys.push((corners, edges));
        }
    }
    keys.into_iter().min().expect("there are sixteen")
}

static CASES: LazyLock<Vec<PllCase>> = LazyLock::new(|| {
    ALGS.iter()
        .zip(1..)
        .map(|(&(name, shape, alg), number)| {
            let setup = inverse(&face_turns(alg));
            let cube = CubieCube::default().apply_moves(&setup);
            PllCase {
                number,
                name,
                shape,
                alg,
                setup,
                picture: top_layer(&cube),
                key: key(cube),
            }
        })
        .collect()
});

const EDGES: &str = "Edges only";
const CORNERS: &str = "Corners only";
const ADJACENT: &str = "Adjacent swap";
const DIAGONAL: &str = "Diagonal swap";
const CYCLES: &str = "Two 3-cycles";

/// Each case's name, what it moves, and an algorithm for it.
const ALGS: [(&str, &str, &str); COUNT] = [
    ("Aa", CORNERS, "x R' U R' D2 R U' R' D2 R2 x'"),
    ("Ab", CORNERS, "x R2 D2 R U R' D2 R U' R x'"),
    ("E", CORNERS, "x' R U' R' D R U R' D' R U R' D R U' R' D' x"),
    (
        "F",
        ADJACENT,
        "R' U' F' R U R' U' R' F R2 U' R' U' R U R' U R",
    ),
    ("Ga", CYCLES, "R2 U R' U R' U' R U' R2 D U' R' U R D'"),
    ("Gb", CYCLES, "R' U' R U D' R2 U R' U R U' R U' R2 D"),
    ("Gc", CYCLES, "R2 U' R U' R U R' U R2 D' U R U' R' D"),
    ("Gd", CYCLES, "R U R' U' D R2 U' R U' R' U R' U R2 D'"),
    ("H", EDGES, "M2 U M2 U2 M2 U M2"),
    ("Ja", ADJACENT, "x R2 F R F' R U2 r' U r U2 x'"),
    ("Jb", ADJACENT, "R U R' F' R U R' U' R' F R2 U' R'"),
    (
        "Na",
        DIAGONAL,
        "R U R' U R U R' F' R U R' U' R' F R2 U' R' U2 R U' R'",
    ),
    ("Nb", DIAGONAL, "R' U R U' R' F' U' F R U R' F R' F' R U' R"),
    ("Ra", ADJACENT, "R U' R' U' R U R D R' U' R D' R' U2 R'"),
    ("Rb", ADJACENT, "R' U2 R U2 R' F R U R' U' R' F' R2"),
    ("T", ADJACENT, "R U R' U' R' F R2 U' R' U' R U R' F'"),
    ("Ua", EDGES, "M2 U M U2 M' U M2"),
    ("Ub", EDGES, "M2 U' M U2 M' U' M2"),
    ("V", DIAGONAL, "R' U R' U' y R' F' R2 U' R' U R' F R F"),
    ("Y", DIAGONAL, "F R U' R' U' R U R' F' R U R' U' R' F R F'"),
    ("Z", EDGES, "M' U M2 U M2 U M' U2 M2"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// The lengths of the cycles a permutation of four pieces is made of,
    /// longest first, leaving out the pieces that stay put.
    fn cycles(places: [u8; 4], first: u8) -> Vec<usize> {
        let mut seen = [false; 4];
        let mut lengths = Vec::new();
        for start in 0..4 {
            let mut length = 0;
            let mut at = start;
            while !seen[at] {
                seen[at] = true;
                at = usize::from(places[at] - first);
                length += 1;
            }
            if length > 1 {
                lengths.push(length);
            }
        }
        lengths.sort_unstable_by(|a, b| b.cmp(a));
        lengths
    }

    #[test]
    fn every_case_is_a_different_arrangement_of_the_oriented_last_layer() {
        let solved = CubieCube::default();
        let mut keys = HashSet::new();
        for case in cases() {
            let cube = solved.apply_moves(&case.setup);
            assert_eq!(cube.co, solved.co, "{}", case.name);
            assert_eq!(cube.eo, solved.eo, "{}", case.name);
            assert_eq!(cube.cp[4..], solved.cp[4..], "{}", case.name);
            assert_eq!(cube.ep[..4], solved.ep[..4], "{}", case.name);
            assert_eq!(cube.ep[8..], solved.ep[8..], "{}", case.name);
            assert_ne!(case.key, key(solved), "{}", case.name);
            assert!(keys.insert(case.key), "{} is a case twice", case.name);
        }
        // There are 21 cases in all, so these are every one of them.
        assert_eq!(keys.len(), COUNT);
    }

    #[test]
    fn cases_move_the_pieces_their_names_say() {
        let turns = [vec![], vec![Move::U], vec![Move::U2], vec![Move::U3]];
        for case in cases() {
            let expected: (&[usize], &[usize]) = match &case.name[..1] {
                "A" => (&[3], &[]),
                "E" => (&[2, 2], &[]),
                "U" => (&[], &[3]),
                "H" | "Z" => (&[], &[2, 2]),
                "G" => (&[3], &[3]),
                _ => (&[2], &[2]),
            };
            // With the top layer turned the right way afterwards.
            let found = turns.iter().any(|turn| {
                let cube = CubieCube::default()
                    .apply_moves(&case.setup)
                    .apply_moves(turn);
                let corners = cycles(std::array::from_fn(|place| cube.cp[place] as u8), 0);
                let edges = cycles(std::array::from_fn(|place| cube.ep[place + 4] as u8), 4);
                let moved: Vec<usize> = (0..4)
                    .filter(|&place| cube.cp[place] as usize != place)
                    .collect();
                // Whether the corners swapped are next to each other.
                let adjacent = moved.len() == 2 && (moved[1] - moved[0]) % 2 == 1;
                (&corners[..], &edges[..]) == expected
                    && (expected.0 != [2] || adjacent == (case.shape == ADJACENT))
            });
            assert!(found, "{}", case.name);
        }
    }

    #[test]
    fn a_scramble_is_identified_as_the_case_it_leaves() {
        let named = |scramble| identify(scramble).and_then(case).map(|case| case.name);
        // A T perm undoes itself, however the top layer is turned.
        assert_eq!(named("R U R' U' R' F R2 U' R' U' R U R' F'"), Some("T"));
        assert_eq!(
            named("U R U R' U' R' F R2 U' R' U' R U R' F' U2"),
            Some("T")
        );
        for case in cases() {
            let setup: Vec<String> = case.setup.iter().map(ToString::to_string).collect();
            assert_eq!(identify(&setup.join(" ")), Some(case.number));
        }

        // Nothing left to do, the last layer not oriented, the first two
        // layers not solved, and not a scramble at all.
        assert_eq!(identify("U"), None);
        assert_eq!(identify("R U2 R' U' R U' R'"), None);
        assert_eq!(identify("R U R' U' R' F R2 U' R' U' R U R' F' D"), None);
        assert_eq!(identify("scramble 1"), None);
        assert_eq!(identify(""), None);
    }
}
