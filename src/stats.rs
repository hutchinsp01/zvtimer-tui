//! Session statistics: best, mean and WCA-style rolling averages.

use crate::solve::Outcome;

/// WCA-style trimmed average: drop the best and worst 5% of results (at least
/// one of each) and take the mean of the rest. Singles are truncated to
/// hundredths first and the average is rounded to the nearest hundredth.
///
/// Returns `None` when there are too few results to trim.
pub fn average(outcomes: &[Outcome]) -> Option<Outcome> {
    let trim = outcomes.len().div_ceil(20);
    if outcomes.len() <= 2 * trim {
        return None;
    }

    let mut sorted = outcomes.to_vec();
    sorted.sort_unstable();
    let counted = &sorted[trim..sorted.len() - trim];

    // DNFs sort last, so one left in the counted results means there were
    // more of them than the trim could absorb.
    let mut total_centis = 0;
    for outcome in counted {
        match outcome {
            Outcome::Time(ms) => total_centis += ms / 10,
            Outcome::Dnf => return Some(Outcome::Dnf),
        }
    }
    let n = counted.len() as u64;
    Some(Outcome::Time((total_centis + n / 2) / n * 10))
}

/// Statistics derived from a session's results. Recomputed whenever the
/// solves change rather than on every frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionStats {
    pub count: usize,
    pub dnfs: usize,
    pub best: Option<u64>,
    /// Mean of every result that isn't a DNF, in milliseconds. Calculated
    /// like an average: from truncated singles, rounded to hundredths.
    pub mean: Option<u64>,
    /// Average of the 5 solves ending at each solve; same indexing as the
    /// solves themselves.
    pub ao5: Vec<Option<Outcome>>,
    pub ao12: Vec<Option<Outcome>>,
    /// Whether each solve set a new record for the session at the time, for
    /// its single, its ao5 and its ao12. Same indexing as the solves.
    pub single_records: Vec<bool>,
    pub ao5_records: Vec<bool>,
    pub ao12_records: Vec<bool>,
}

impl SessionStats {
    pub fn compute(outcomes: &[Outcome]) -> Self {
        let times: Vec<u64> = outcomes
            .iter()
            .filter_map(|outcome| match outcome {
                Outcome::Time(ms) => Some(*ms),
                Outcome::Dnf => None,
            })
            .collect();
        let mean = (!times.is_empty()).then(|| {
            let n = times.len() as u64;
            let total_centis: u64 = times.iter().map(|ms| ms / 10).sum();
            (total_centis + n / 2) / n * 10
        });

        let ao5 = rolling(outcomes, 5);
        let ao12 = rolling(outcomes, 12);

        Self {
            count: outcomes.len(),
            dnfs: outcomes.len() - times.len(),
            best: times.iter().min().copied(),
            mean,
            single_records: records(outcomes.iter().copied().map(Some)),
            ao5_records: records(ao5.iter().copied()),
            ao12_records: records(ao12.iter().copied()),
            ao5,
            ao12,
        }
    }

    pub fn current_ao5(&self) -> Option<Outcome> {
        self.ao5.last().copied().flatten()
    }

    pub fn current_ao12(&self) -> Option<Outcome> {
        self.ao12.last().copied().flatten()
    }

    pub fn best_ao5(&self) -> Option<Outcome> {
        self.ao5.iter().flatten().min().copied()
    }

    pub fn best_ao12(&self) -> Option<Outcome> {
        self.ao12.iter().flatten().min().copied()
    }
}

/// The average of the `size` results ending at each index, where there are
/// enough results before it.
fn rolling(outcomes: &[Outcome], size: usize) -> Vec<Option<Outcome>> {
    (0..outcomes.len())
        .map(|end| {
            let start = (end + 1).checked_sub(size)?;
            average(&outcomes[start..=end])
        })
        .collect()
}

/// Marks each result that beat every time before it. Times are compared in
/// hundredths, the precision they are shown at. Matching the best isn't a
/// record, and nor is the first time, which has nothing to beat.
fn records(results: impl Iterator<Item = Option<Outcome>>) -> Vec<bool> {
    let mut best: Option<u64> = None;
    results
        .map(|result| {
            let Some(Outcome::Time(ms)) = result else {
                return false;
            };
            let centis = ms / 10;
            let is_record = best.is_some_and(|best| centis < best);
            best = Some(best.map_or(centis, |best| best.min(centis)));
            is_record
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Outcome::{Dnf, Time};

    #[test]
    fn average_of_five_drops_best_and_worst() {
        let results = [
            Time(10_000),
            Time(50_000),
            Time(20_000),
            Time(30_000),
            Time(40_000),
        ];
        assert_eq!(average(&results), Some(Time(30_000)));
    }

    #[test]
    fn a_single_dnf_counts_as_the_worst_result() {
        let results = [Time(10_000), Dnf, Time(20_000), Time(30_000), Time(40_000)];
        assert_eq!(average(&results), Some(Time(30_000)));
    }

    #[test]
    fn two_dnfs_make_an_average_of_five_dnf() {
        let results = [Time(10_000), Dnf, Time(20_000), Dnf, Time(40_000)];
        assert_eq!(average(&results), Some(Dnf));
    }

    #[test]
    fn average_truncates_singles_then_rounds_to_hundredths() {
        // Counted singles truncate to 10.01, 10.02 and 10.02: a mean of
        // 10.0166…, which rounds to 10.02.
        let results = [
            Time(1_000),
            Time(10_019),
            Time(10_029),
            Time(10_021),
            Time(99_000),
        ];
        assert_eq!(average(&results), Some(Time(10_020)));
    }

    #[test]
    fn too_few_results_have_no_average() {
        assert_eq!(average(&[]), None);
        assert_eq!(average(&[Time(1), Time(2)]), None);
    }

    #[test]
    fn larger_averages_trim_five_percent_from_each_end() {
        // 40 results trim 2 from each end.
        let mut results = vec![Time(20_000); 36];
        results.extend([Time(1_000), Time(2_000), Dnf, Dnf]);
        assert_eq!(average(&results), Some(Time(20_000)));

        // 42 results trim 3, which can't absorb 4 DNFs.
        results.extend([Dnf, Dnf]);
        assert_eq!(average(&results), Some(Dnf));
    }

    #[test]
    fn session_stats_summarise_results() {
        let results = [
            Time(30_000),
            Dnf,
            Time(10_000),
            Time(20_000),
            Time(40_000),
            Time(50_000),
        ];
        let stats = SessionStats::compute(&results);

        assert_eq!(stats.count, 6);
        assert_eq!(stats.dnfs, 1);
        assert_eq!(stats.best, Some(10_000));
        assert_eq!(stats.mean, Some(30_000));
        assert_eq!(stats.ao5[..4], [None, None, None, None]);
        // [30, DNF, 10, 20, 40] -> 30; [DNF, 10, 20, 40, 50] -> 36.67
        assert_eq!(stats.ao5[4], Some(Time(30_000)));
        assert_eq!(stats.current_ao5(), Some(Time(36_670)));
        assert_eq!(stats.best_ao5(), Some(Time(30_000)));
        assert_eq!(stats.current_ao12(), None);
        assert_eq!(stats.best_ao12(), None);
    }

    #[test]
    fn mean_truncates_singles_then_rounds_to_hundredths() {
        // 10.01 and 10.02 average 10.015, which rounds up.
        let stats = SessionStats::compute(&[Time(10_019), Dnf, Time(10_021)]);
        assert_eq!(stats.mean, Some(10_020));
    }

    #[test]
    fn a_single_is_a_record_when_it_beats_every_time_before_it() {
        let results = [
            Time(30_000),
            Time(20_000),
            Time(25_000),
            Time(20_000),
            Dnf,
            Time(10_000),
        ];
        let stats = SessionStats::compute(&results);

        assert_eq!(
            stats.single_records,
            [false, true, false, false, false, true],
            "the first time and a tie are not records"
        );
    }

    #[test]
    fn the_first_time_after_only_dnfs_is_not_a_record() {
        let stats = SessionStats::compute(&[Dnf, Time(20_000), Time(15_000)]);
        assert_eq!(stats.single_records, [false, false, true]);
    }

    #[test]
    fn records_are_judged_at_the_precision_times_are_shown() {
        // Both show as 10.01.
        let stats = SessionStats::compute(&[Time(10_019), Time(10_011)]);
        assert_eq!(stats.single_records, [false, false]);
    }

    #[test]
    fn averages_have_their_own_records() {
        let mut results = vec![Time(30_000); 12];
        results.extend([Time(20_000), Time(20_000), Time(20_000)]);
        let stats = SessionStats::compute(&results);

        // The first 20 is trimmed as the best of five, so the ao5 only drops
        // from the second one on: 30.00, 30.00, 26.67, 23.33.
        let mut ao5_records = vec![false; 13];
        ao5_records.extend([true, true]);
        assert_eq!(stats.ao5_records, ao5_records);

        // The ao12 goes 30.00, 30.00, 29.00, 28.00.
        let mut ao12_records = vec![false; 13];
        ao12_records.extend([true, true]);
        assert_eq!(stats.ao12_records, ao12_records);
    }

    #[test]
    fn empty_session_has_no_stats() {
        let stats = SessionStats::compute(&[]);
        assert_eq!(stats, SessionStats::default());
        assert_eq!(stats.current_ao5(), None);
    }
}
