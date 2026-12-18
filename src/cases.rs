//! The sets of last-layer cases there are to practise, and what is kept
//! about how the solves of each case have gone.

use std::sync::LazyLock;

use kewb::Move;

use crate::solve::Outcome;
use crate::{oll, pll};

/// A set of cases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseSet {
    /// The ways the last layer can be left to orient.
    Oll,
    /// The ways it can then be left to put in place.
    Pll,
}

/// One case of a set.
pub struct Case {
    /// Where the case comes in its set, from 1.
    pub number: u8,
    /// What the case is called within its set: a number for OLL, and a
    /// letter for PLL.
    pub label: String,
    /// What kind of case it is.
    pub shape: &'static str,
    /// An algorithm that solves the case.
    pub alg: &'static str,
    /// Face turns that take a cube with the step before solved to the case.
    pub setup: &'static [Move],
}

/// A case of a set, by its number.
pub type CaseId = (CaseSet, u8);

impl CaseSet {
    pub const ALL: [Self; 2] = [Self::Oll, Self::Pll];

    /// Where the set comes in `ALL`.
    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Oll => "OLL",
            Self::Pll => "PLL",
        }
    }

    /// Every case of the set, in order of its number.
    pub fn cases(self) -> &'static [Case] {
        &CASES[self.index()]
    }

    /// The case with this number, if there is one.
    pub fn case(self, number: u8) -> Option<&'static Case> {
        self.cases().get(usize::from(number).checked_sub(1)?)
    }

    /// The case called this, if there is one.
    pub fn labelled(self, label: &str) -> Option<&'static Case> {
        self.cases().iter().find(|case| case.label == label)
    }

    /// The numbers of every case of the set.
    pub fn numbers(self) -> Vec<u8> {
        self.cases().iter().map(|case| case.number).collect()
    }
}

static CASES: LazyLock<[Vec<Case>; 2]> = LazyLock::new(|| {
    let oll = oll::cases().iter().map(|case| Case {
        number: case.number,
        label: case.number.to_string(),
        shape: case.shape,
        alg: case.alg,
        setup: &case.setup,
    });
    let pll = pll::cases().iter().map(|case| Case {
        number: case.number,
        label: case.name.to_owned(),
        shape: case.shape,
        alg: case.alg,
        setup: &case.setup,
    });
    [oll.collect(), pll.collect()]
});

/// The case a scramble leaves, if it leaves the first two layers solved
/// and the last layer as a case of one of the sets.
pub fn identify(scramble: &str) -> Option<CaseId> {
    let oll = || Some((CaseSet::Oll, oll::identify(scramble)?));
    let pll = || Some((CaseSet::Pll, pll::identify(scramble)?));
    oll().or_else(pll)
}

/// What is written in a solve's comment to say which case it was.
pub fn tag((set, number): CaseId) -> String {
    let label = set.case(number).map_or("", |case| &case.label);
    format!("{} {label}", set.name())
}

/// The case a solve's comment says it was, if it says.
pub fn tagged(comment: &str) -> Option<CaseId> {
    CaseSet::ALL.into_iter().find_map(|set| {
        let label = comment.strip_prefix(set.name())?.strip_prefix(' ')?;
        let end = label.find(|c: char| !c.is_ascii_alphanumeric());
        let case = set.labelled(&label[..end.unwrap_or(label.len())])?;
        Some((set, case.number))
    })
}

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

/// How many of a case's latest solves its recent mean is taken over, so
/// that it follows a case as it is learnt.
pub const RECENT: usize = 12;

/// The stats of each of a set's `count` cases, in order of their numbers.
/// `results` are the case and outcome of every solve of one of them, oldest
/// first.
pub fn stats(count: usize, results: impl IntoIterator<Item = (u8, Outcome)>) -> Vec<CaseStats> {
    let mut by_case = vec![Vec::new(); count];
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

    let stats = by_case.into_iter().map(|outcomes| {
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
    });
    stats.collect()
}

/// How well a solve went, for the memory of its case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grade {
    /// The case wasn't remembered: a DNF, or a time so slow it must have
    /// been worked out again.
    Again,
    /// Remembered, slowly.
    Hard,
    Good,
}

/// How many times a case's usual time a solve takes to be `Hard`.
const HARD_AT: f64 = 1.3;
/// How many times it takes to be no better than a DNF.
const AGAIN_AT: f64 = 2.0;

/// How long a case is remembered for after its first solve, by how that
/// went. Like every length of time here it is in solves of the case's set,
/// with a day away counting as `SOLVES_PER_DAY` of them.
const FIRST_STABILITY: [f64; 3] = [3.0, 8.0, 15.0];
/// How many solves a day without one counts as. Forgetting goes by the
/// calendar and practice doesn't, so this is what a break costs.
const SOLVES_PER_DAY: f64 = 30.0;
/// How hard a case starts out, from 1 to 10, and how far a grade short of
/// `Good` raises that.
const FIRST_DIFFICULTY: f64 = 5.0;
const DIFFICULTY_STEP: f64 = 0.6;
/// How far a case's difficulty drifts back to where it started each solve.
const DIFFICULTY_REVERT: f64 = 0.08;
/// How much a remembered solve lengthens the memory: by more for an easy
/// case, by less for a memory that is already long, and by far more for a
/// case that was close to forgotten than one that had only just been seen.
const GROWTH: f64 = 5.5;
const GROWTH_FADE: f64 = 0.12;
/// How much of that growth a `Hard` solve gets.
const HARD_GROWTH: f64 = 0.5;
/// How much of its length a memory keeps when the case is forgotten, and
/// the most that can be: a forgotten case is back within this many solves.
const LAPSE_KEEPS: f64 = 0.2;
const LAPSE_MOST: f64 = 20.0;
/// The chance of remembering a case that was last seen as long ago as its
/// stability.
const DUE_AT: f64 = 0.9;

/// The memory of one case, after the model Anki schedules its cards with:
/// FSRS, with solves in place of days and numbers of its own.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Memory {
    /// How long after a solve the chance of remembering the case has
    /// dropped to `DUE_AT`.
    stability: f64,
    /// How hard the case is to remember, from 1 to 10.
    difficulty: f64,
    /// How many solves of the set there had been when the case was last
    /// solved, that one included.
    solve: usize,
    /// When it was last solved, in Unix time.
    at: i64,
}

impl Memory {
    fn first(grade: Grade, solve: usize, at: i64) -> Self {
        Self {
            stability: FIRST_STABILITY[grade as usize],
            difficulty: Self::harder(FIRST_DIFFICULTY, grade),
            solve,
            at,
        }
    }

    fn harder(difficulty: f64, grade: Grade) -> f64 {
        let steps = f64::from(Grade::Good as u8 - grade as u8);
        (difficulty + DIFFICULTY_STEP * steps).clamp(1.0, 10.0)
    }

    /// How long it has been since the case was solved, once there have been
    /// `solves` of the set and the time is `now`.
    fn elapsed(&self, solves: usize, now: i64) -> f64 {
        let days = (now - self.at).max(0) as f64 / 86_400.0;
        solves.saturating_sub(self.solve) as f64 + days * SOLVES_PER_DAY
    }

    /// The chance the case is still remembered that long after its last
    /// solve.
    fn recall(&self, elapsed: f64) -> f64 {
        // The curve FSRS uses, which passes through `DUE_AT` when as long
        // has gone by as the memory is stable for.
        let factor = DUE_AT.powi(-2) - 1.0;
        (1.0 + factor * elapsed / self.stability).powf(-0.5)
    }

    /// The memory after another solve of the case.
    fn after(&self, grade: Grade, solve: usize, at: i64) -> Self {
        let recall = self.recall(self.elapsed(solve, at));
        let stability = match grade {
            Grade::Again => {
                let floor = FIRST_STABILITY[0].min(self.stability);
                (self.stability * LAPSE_KEEPS).clamp(floor, LAPSE_MOST)
            }
            Grade::Hard | Grade::Good => {
                let growth = GROWTH
                    * (11.0 - self.difficulty)
                    * self.stability.powf(-GROWTH_FADE)
                    * ((1.0 - recall).exp() - 1.0);
                let share = if grade == Grade::Hard {
                    HARD_GROWTH
                } else {
                    1.0
                };
                self.stability * (1.0 + growth * share)
            }
        };
        let moved = Self::harder(self.difficulty, grade);
        Self {
            stability,
            difficulty: DIFFICULTY_REVERT * FIRST_DIFFICULTY + (1.0 - DIFFICULTY_REVERT) * moved,
            solve,
            at,
        }
    }
}

/// How well each case of a set is remembered.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Memories {
    /// The memory of each case that has been solved, in order of their
    /// numbers.
    cases: Vec<Option<Memory>>,
    /// How many solves of the set there have been.
    solves: usize,
}

impl Memories {
    /// The memories of a set's `count` cases. `results` are the case,
    /// outcome and Unix time of every solve of one of them, oldest first.
    pub fn of(count: usize, results: impl IntoIterator<Item = (u8, Outcome, i64)>) -> Self {
        let mut cases: Vec<Option<Memory>> = vec![None; count];
        // The latest times of each case, to grade its next solve against.
        let mut times: Vec<Vec<u64>> = vec![Vec::new(); count];
        let mut solves = 0;
        for (number, outcome, at) in results {
            let index = usize::from(number).wrapping_sub(1);
            let Some(memory) = cases.get_mut(index) else {
                continue;
            };
            solves += 1;
            let latest = &times[index][times[index].len().saturating_sub(RECENT)..];
            let usual = match latest.len() {
                0 => None,
                count => Some(latest.iter().sum::<u64>() as f64 / count as f64),
            };
            let grade = match outcome {
                Outcome::Dnf => Grade::Again,
                Outcome::Time(ms) => {
                    times[index].push(ms);
                    match usual.map(|usual| ms as f64 / usual.max(1.0)) {
                        Some(slower_by) if slower_by >= AGAIN_AT => Grade::Again,
                        Some(slower_by) if slower_by >= HARD_AT => Grade::Hard,
                        _ => Grade::Good,
                    }
                }
            };
            *memory = Some(match *memory {
                Some(memory) => memory.after(grade, solves, at),
                None => Memory::first(grade, solves, at),
            });
        }
        Self { cases, solves }
    }

    /// The chance that a case would be remembered if it came up next, at
    /// the time `now`. `None` for a case that hasn't been solved.
    pub fn recall(&self, number: u8, now: i64) -> Option<f64> {
        let memory = self
            .cases
            .get(usize::from(number).wrapping_sub(1))?
            .as_ref()?;
        Some(memory.recall(memory.elapsed(self.solves + 1, now)))
    }

    /// How much of the weight its times give it a case should have, for
    /// how likely it is to have been forgotten: all of it for a case that
    /// is `MOST_FORGOTTEN` or hasn't been solved, a quarter for one that is
    /// just due, and `LEAST_URGENCY` for one that has only just come up.
    fn urgency(&self, number: u8, now: i64) -> f64 {
        let forgotten = |recall: f64| (1.0 - recall) / (1.0 - DUE_AT);
        let urgency = self
            .recall(number, now)
            .map(forgotten)
            .unwrap_or(MOST_FORGOTTEN)
            / MOST_FORGOTTEN;
        urgency.clamp(LEAST_URGENCY, 1.0)
    }
}

/// How many times likelier to be forgotten than a case that is due a case
/// can be before it stops coming up any more often for it.
const MOST_FORGOTTEN: f64 = 4.0;
/// The least of its weight a case keeps for being well remembered.
const LEAST_URGENCY: f64 = 1.0 / 16.0;

/// The weight every case has when they are all as likely as each other.
pub const EVEN_WEIGHT: u32 = 100;
/// The most a slow case is favoured by: nine times the fastest, which it
/// gets by taking three times as long.
const MAX_WEIGHT: u32 = 900;

/// How likely each of the `chosen` cases should be to come up at the time
/// `now`, as its number and a weight. Two things go into a case's weight,
/// multiplied together.
///
/// One is how slow it is: the square of how many times slower it is than
/// the fastest of them, so one that takes half as long again comes up a
/// little over twice as often. A case that hasn't been timed yet is as
/// likely as the slowest, until there is a time for it.
///
/// The other is how likely it is to have been forgotten: see
/// `Memories::urgency`.
pub fn weights(
    chosen: &[u8],
    stats: &[CaseStats],
    memories: &Memories,
    now: i64,
) -> Vec<(u8, u32)> {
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
        .map(|(number, weight)| {
            let slowness = weight.or(heaviest).unwrap_or(EVEN_WEIGHT);
            let weight = f64::from(slowness) * memories.urgency(number, now);
            (number, (weight.round() as u32).max(1))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_set_has_its_cases() {
        assert_eq!(CaseSet::Oll.cases().len(), 57);
        assert_eq!(CaseSet::Pll.cases().len(), 21);
        assert_eq!(CaseSet::Oll.case(27).map(|case| &*case.label), Some("27"));
        assert_eq!(CaseSet::Pll.case(1).map(|case| &*case.label), Some("Aa"));
        assert_eq!(CaseSet::Pll.labelled("T").map(|case| case.number), Some(16));
        assert!(CaseSet::Pll.case(0).is_none());
        assert!(CaseSet::Pll.case(22).is_none());
        assert!(CaseSet::Pll.labelled("t").is_none());
        assert_eq!(CaseSet::Pll.numbers(), (1..=21).collect::<Vec<u8>>());
    }

    #[test]
    fn a_scramble_is_identified_as_the_case_it_leaves() {
        assert_eq!(identify("R U2 R' U' R U' R'"), Some((CaseSet::Oll, 27)));
        assert_eq!(
            identify("R U R' U' R' F R2 U' R' U' R U R' F'"),
            Some((CaseSet::Pll, 16))
        );
        assert_eq!(identify("U2"), None);
        assert_eq!(identify("R U F' L2 D B"), None);
        assert_eq!(identify(""), None);
    }

    #[test]
    fn a_comment_says_which_case_a_solve_was() {
        assert_eq!(tag((CaseSet::Oll, 27)), "OLL 27");
        assert_eq!(tag((CaseSet::Pll, 16)), "PLL T");
        assert_eq!(tagged("OLL 27"), Some((CaseSet::Oll, 27)));
        assert_eq!(tagged("OLL 3, slipped"), Some((CaseSet::Oll, 3)));
        assert_eq!(tagged("PLL T"), Some((CaseSet::Pll, 16)));
        assert_eq!(tagged("PLL Ja: slipped"), Some((CaseSet::Pll, 10)));
        assert_eq!(tagged("OLL 58"), None);
        assert_eq!(tagged("OLL"), None);
        assert_eq!(tagged("OLL27"), None);
        assert_eq!(tagged("PLL 3"), None);
        assert_eq!(tagged("PLL Q"), None);
        assert_eq!(tagged("OLL T"), None);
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

        let stats = stats(57, results);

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
        assert_eq!(stats[3..], [CaseStats::default(); 54]);
    }

    #[test]
    fn a_case_with_only_dnfs_and_no_times_anywhere_has_no_mean() {
        let stats = stats(57, [(1, Outcome::Dnf)]);
        assert_eq!(stats[0].solves, 1);
        assert_eq!(stats[0].mean, None);
        assert_eq!(stats[0].recent, None);
        assert_eq!(stats[0].form, None);
        assert_eq!(stats[0].best, None);
    }

    #[test]
    fn slower_cases_weigh_more() {
        let mut means = [CaseStats::default(); 57];
        for (case, mean) in [2000, 3000, 1000, 10_000].into_iter().enumerate() {
            means[case].form = Some(mean);
        }
        // With no solves to remember, the times alone decide.
        let weights = |chosen: &[u8]| weights(chosen, &means, &Memories::default(), 0);

        // Case 3 is the fastest. Case 1 takes twice as long and case 2
        // three times. Case 4 is slower still but no more favoured, and
        // case 5, not yet timed, is put with the slowest.
        assert_eq!(
            weights(&[1, 2, 3, 4, 5]),
            [(1, 400), (2, 900), (3, 100), (4, 900), (5, 900)]
        );
        // Only the chosen cases are compared.
        assert_eq!(weights(&[1, 2]), [(1, 100), (2, 225)]);
        assert_eq!(weights(&[5, 6]), [(5, 100), (6, 100)]);
        assert_eq!(weights(&[]), []);
    }

    const DAY: i64 = 86_400;

    /// Solves of case 1 at these times, with one of case 2 after each so
    /// that solves of the set go by as well.
    fn spaced(times: &[u64]) -> Memories {
        let solves = times
            .iter()
            .flat_map(|&ms| [(1, Outcome::Time(ms), 0), (2, Outcome::Time(1000), 0)]);
        Memories::of(57, solves)
    }

    #[test]
    fn a_case_is_forgotten_as_solves_and_days_go_by() {
        let memories = Memories::of(57, [(1, Outcome::Time(2000), 0)]);
        let recall = |memories: &Memories, now| memories.recall(1, now).unwrap();

        // Next up straight after its solve it is all but sure to be
        // remembered, and after a day away it is past due.
        assert!(recall(&memories, 0) > 0.99);
        assert!(recall(&memories, DAY) < DUE_AT);
        assert!(recall(&memories, 7 * DAY) < recall(&memories, DAY));
        assert_eq!(memories.recall(2, 0), None);
        assert_eq!(memories.recall(0, 0), None);

        // Solves of other cases count against it too: fifteen later, it is
        // due.
        let others = (0..14).map(|_| (2, Outcome::Time(2000), 0));
        let later = Memories::of(57, [(1, Outcome::Time(2000), 0)].into_iter().chain(others));
        assert!((recall(&later, 0) - DUE_AT).abs() < 1e-9);
    }

    #[test]
    fn remembering_a_case_makes_the_memory_last_longer() {
        let stability = |memories: &Memories| memories.cases[0].unwrap().stability;

        let once = spaced(&[2000]);
        let twice = spaced(&[2000, 2000]);
        let often = spaced(&[2000; 6]);
        assert!(stability(&twice) > stability(&once));
        assert!(stability(&often) > stability(&twice));

        // A slow solve lengthens it by less, and a solve after a gap by
        // more than one straight away.
        let slowly = spaced(&[2000, 2800]);
        assert!(stability(&slowly) > stability(&once));
        assert!(stability(&slowly) < stability(&twice));
        let after = |gap| {
            let solves = [(1, Outcome::Time(2000), 0), (1, Outcome::Time(2000), gap)];
            stability(&Memories::of(57, solves))
        };
        assert!(after(DAY) > after(0));
    }

    #[test]
    fn forgetting_a_case_cuts_the_memory_short() {
        let memory = |memories: &Memories| memories.cases[0].unwrap();
        let known = spaced(&[2000; 8]);
        assert!(memory(&known).stability > LAPSE_MOST);

        // A DNF, or a solve that took twice as long as usual.
        let mut solves: Vec<(u8, Outcome, i64)> = (0..8)
            .flat_map(|_| [(1, Outcome::Time(2000), 0), (2, Outcome::Time(1000), 0)])
            .collect();
        for forgotten in [Outcome::Dnf, Outcome::Time(4000)] {
            solves.push((1, forgotten, 0));
            let lapsed = memory(&Memories::of(57, solves.clone()));
            assert!(lapsed.stability <= LAPSE_MOST, "{forgotten:?}");
            assert!(lapsed.difficulty > memory(&known).difficulty);
            solves.pop();
        }

        // A case that starts with a DNF is remembered for the least time.
        let first = Memories::of(57, [(1, Outcome::Dnf, 0)]);
        assert_eq!(memory(&first).stability, FIRST_STABILITY[0]);
    }

    #[test]
    fn cases_likelier_to_be_forgotten_weigh_more() {
        // Three cases as fast as each other: one just solved, one solved
        // fifteen solves ago and so due, and one long before that.
        let stats = [CaseStats {
            form: Some(2000),
            ..CaseStats::default()
        }; 57];
        let solves = [
            (3, Outcome::Time(2000), -30 * DAY),
            (2, Outcome::Time(2000), 0),
        ]
        .into_iter()
        .chain((0..13).map(|_| (5, Outcome::Time(2000), 0)))
        .chain([(1, Outcome::Time(2000), 0)]);
        let memories = Memories::of(57, solves);

        // Case 4 hasn't been solved, and goes with the most forgotten.
        assert_eq!(
            weights(&[1, 2, 3, 4], &stats, &memories, 0),
            [(1, 6), (2, 25), (3, 100), (4, 100)]
        );
    }
}
