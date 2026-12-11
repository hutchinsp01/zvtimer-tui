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
pub fn weights(chosen: &[u8], stats: &[CaseStats]) -> Vec<(u8, u32)> {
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
}
