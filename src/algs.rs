//! The user's own algorithms for cases, and which cases they are still
//! learning.
//!
//! Each case comes with an algorithm, which is also what defines it. The
//! user can put their own in its place to be shown instead: it has to solve
//! the case, but changes nothing else about it. A case marked as being
//! learnt has its algorithm shown with the running clock whenever a
//! scramble is of it.
//!
//! Both belong to the user rather than to a session, so they are kept in
//! the file's properties, under the name a case is given in a solve's
//! comment.

use std::collections::{BTreeMap, BTreeSet};

use kewb::{CubieCube, Move};
use serde_json::{Value, json};

use crate::cases::{self, CaseId, CaseSet};
use crate::oll::parse_turns;
use crate::storage::SolveFile;

/// The property holding the user's algorithms, each under its case.
const OWN: &str = "zvtimerAlgs";
/// The property listing the cases being learnt.
const LEARNING: &str = "zvtimerLearning";
/// The longest algorithm that can be typed.
pub const MAX_LENGTH: usize = 100;

#[derive(Debug, Default)]
pub struct Algs {
    own: BTreeMap<String, String>,
    learning: BTreeSet<String>,
}

impl Algs {
    /// Takes what the file has. Anything in it that isn't an algorithm for
    /// a case, or that doesn't solve its case, is left out.
    pub fn load(file: &SolveFile) -> Self {
        let own = match file.property(OWN) {
            Some(Value::Object(own)) => own
                .iter()
                .filter_map(|(tag, alg)| {
                    let alg = alg.as_str()?;
                    check(cases::tagged(tag)?, alg).ok()?;
                    Some((tag.clone(), alg.to_owned()))
                })
                .collect(),
            _ => BTreeMap::new(),
        };
        let learning = match file.property(LEARNING) {
            Some(Value::Array(learning)) => learning
                .iter()
                .filter_map(|tag| {
                    let tag = tag.as_str()?;
                    cases::tagged(tag)?;
                    Some(tag.to_owned())
                })
                .collect(),
            _ => BTreeSet::new(),
        };
        Self { own, learning }
    }

    /// The user's own algorithm for a case, if they have given one.
    pub fn own(&self, case: CaseId) -> Option<&str> {
        self.own.get(&cases::tag(case)).map(String::as_str)
    }

    /// The algorithm to show for a case: the user's, or else the one the
    /// case comes with.
    pub fn alg(&self, (set, number): CaseId) -> &str {
        self.own((set, number))
            .or_else(|| set.case(number).map(|case| case.alg))
            .unwrap_or_default()
    }

    pub fn is_learning(&self, case: CaseId) -> bool {
        self.learning.contains(&cases::tag(case))
    }

    /// The case a scramble is of and the algorithm for it, if it is of a
    /// case being learnt.
    pub fn help(&self, scramble: &str) -> Option<(CaseId, &str)> {
        if self.learning.is_empty() {
            return None;
        }
        let case = cases::identify(scramble)?;
        self.is_learning(case).then(|| (case, self.alg(case)))
    }

    /// Makes `alg` the user's algorithm for a case, or goes back to the one
    /// the case comes with if it is empty. Says what is wrong with it if it
    /// doesn't solve the case, and then nothing changes. It is written when
    /// the file next is.
    pub fn set(&mut self, file: &mut SolveFile, case: CaseId, alg: &str) -> Result<(), String> {
        let alg = alg.split_whitespace().collect::<Vec<_>>().join(" ");
        let tag = cases::tag(case);
        if alg.is_empty() {
            self.own.remove(&tag);
        } else {
            check(case, &alg)?;
            self.own.insert(tag, alg);
        }
        file.set_property(OWN, json!(self.own));
        Ok(())
    }

    /// Starts or stops a case being one that is being learnt. It is written
    /// when the file next is.
    pub fn toggle_learning(&mut self, file: &mut SolveFile, case: CaseId) {
        let tag = cases::tag(case);
        if !self.learning.remove(&tag) {
            self.learning.insert(tag);
        }
        file.set_property(LEARNING, json!(self.learning));
    }
}

/// Whether an algorithm solves a case, held any way round, and if not what
/// is wrong with it.
fn check((set, number): CaseId, alg: &str) -> Result<(), String> {
    let turns = parse_turns(alg)?;
    let case = set.case(number).ok_or("there is no such case")?;
    let state = CubieCube::default().apply_moves(case.setup);
    let top_turns = [vec![], vec![Move::U], vec![Move::U2], vec![Move::U3]];
    let solves = top_turns.iter().any(|turn| {
        let after = state.apply_moves(turn).apply_moves(&turns);
        match set {
            CaseSet::Oll => is_oriented(&after),
            CaseSet::Pll => top_turns
                .iter()
                .any(|turn| after.apply_moves(turn) == CubieCube::default()),
        }
    });
    if solves {
        Ok(())
    } else {
        Err(format!("that doesn't solve {}", cases::tag((set, number))))
    }
}

/// Whether the first two layers are solved and the last layer's pieces are
/// all the right way up, wherever in it they are.
fn is_oriented(cube: &CubieCube) -> bool {
    let solved = CubieCube::default();
    cube.cp[4..] == solved.cp[4..]
        && cube.ep[..4] == solved.ep[..4]
        && cube.ep[8..] == solved.ep[8..]
        && cube.co == solved.co
        && cube.eo == solved.eo
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> (SolveFile, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (file, _) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
        (file, dir)
    }

    fn case(tag: &str) -> CaseId {
        cases::tagged(tag).unwrap()
    }

    #[test]
    fn every_case_is_solved_by_the_algorithm_it_comes_with() {
        for set in CaseSet::ALL {
            for case in set.cases() {
                assert_eq!(check((set, case.number), case.alg), Ok(()));
            }
        }
    }

    #[test]
    fn an_algorithm_has_to_solve_its_case() {
        let sune = case("OLL 27");
        assert_eq!(check(sune, "R U R' U R U2 R'"), Ok(()));
        // From another side, in brackets, and with turns of the whole cube.
        assert_eq!(check(sune, "y' (R U R' U) R U2' R'"), Ok(()));
        assert_eq!(check(sune, "U2 L' U2 L U L' U L"), Ok(()));
        assert_eq!(
            check(sune, "R U R' U R U R'"),
            Err("that doesn't solve OLL 27".to_owned())
        );
        // The antisune's.
        assert!(check(sune, "R U2 R' U' R U' R'").is_err());
        assert_eq!(check(sune, "R U R' Q"), Err("unknown turn Q".to_owned()));

        let t = case("PLL T");
        assert_eq!(check(t, "R U R' U' R' F R2 U' R' U' R U R' F'"), Ok(()));
        assert_eq!(
            check(t, "U' R U R' U' R' F R2 U' R' U' R U R' F' U2"),
            Ok(())
        );
        // An OLL algorithm leaves the last layer's pieces out of place.
        assert!(check(t, "R U R' U R U2 R'").is_err());
        // Wide turns either way of writing them.
        let ja = case("PLL Ja");
        assert_eq!(check(ja, "x R2 F R F' R U2 r' U r U2 x'"), Ok(()));
        assert_eq!(check(ja, "x R2 F R F' R U2 Rw' U Rw U2 x'"), Ok(()));
    }

    #[test]
    fn own_algorithms_and_cases_being_learnt_are_kept_in_the_file() {
        let (mut file, _dir) = file();
        let mut algs = Algs::load(&file);
        let sune = case("OLL 27");
        let built_in = CaseSet::Oll.case(27).unwrap().alg;
        assert_eq!(algs.alg(sune), built_in);
        assert_eq!(algs.own(sune), None);

        assert_eq!(algs.set(&mut file, sune, "  y' R U R'  U R U2 R' "), Ok(()));
        algs.toggle_learning(&mut file, case("PLL Ja"));
        file.write().unwrap();

        let (file, _) = SolveFile::open(file.path()).unwrap();
        let mut algs = Algs::load(&file);
        assert_eq!(algs.alg(sune), "y' R U R' U R U2 R'");
        assert!(algs.is_learning(case("PLL Ja")));
        assert!(!algs.is_learning(sune));

        // One that doesn't solve the case changes nothing, and an empty
        // one goes back to the case's own.
        let mut file = file;
        assert!(algs.set(&mut file, sune, "R U R'").is_err());
        assert_eq!(algs.alg(sune), "y' R U R' U R U2 R'");
        assert_eq!(algs.set(&mut file, sune, " "), Ok(()));
        assert_eq!(algs.alg(sune), built_in);
        algs.toggle_learning(&mut file, case("PLL Ja"));
        assert!(!algs.is_learning(case("PLL Ja")));
    }

    #[test]
    fn help_is_given_for_scrambles_of_cases_being_learnt() {
        let (mut file, _dir) = file();
        let mut algs = Algs::load(&file);
        // The antisune's algorithm leaves the sune.
        let scramble = "R U2 R' U' R U' R' U";
        assert_eq!(algs.help(scramble), None);

        algs.toggle_learning(&mut file, case("OLL 27"));
        let built_in = CaseSet::Oll.case(27).unwrap().alg;
        assert_eq!(algs.help(scramble), Some((case("OLL 27"), built_in)));
        assert_eq!(algs.help("R U R' U' F2 D"), None);
        // Another case's scramble.
        assert_eq!(algs.help("U2 R U R' U R U2 R'"), None);
    }
}
