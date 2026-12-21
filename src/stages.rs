//! The four stages of a solve: cross, F2L, OLL and PLL.
//!
//! A smart cube says where its pieces are after every turn, so when each
//! stage of a whole solve was finished can be seen without anything being
//! pressed. Nothing about a solve itself changes: the stage times of every
//! solve that has them are together in one of the file's properties, under
//! when the solve was done.

use std::time::Duration;

use serde_json::{Value, json};

use crate::solve::{Penalty, Solve, format_ms};
use crate::storage::SolveFile;

/// What the stages are called, in the order they are done.
pub const NAMES: [&str; 4] = ["cross", "F2L", "OLL", "PLL"];
const COUNT: usize = NAMES.len();

/// How long each stage of a solve took, in milliseconds.
pub type Times = [u64; COUNT];

/// How long each of the four pairs of the first two layers took, in the
/// order they were done, in milliseconds. Together they are the F2L stage.
pub type PairTimes = [u64; 4];

/// The property holding the stage times of every solve that has them, each
/// under the solve's timestamp.
const TIMES: &str = "zvtimerStageTimes";
/// The same for the times of the pairs.
const PAIR_TIMES: &str = "zvtimerPairTimes";

/// How far through its stages the solve in progress is, if it is one a
/// smart cube is being watched through.
#[derive(Debug, Default)]
pub struct Stages {
    /// The time on the clock when each stage finished so far was first
    /// seen to be done. None while no solve is being watched.
    ends: Option<Vec<Duration>>,
    /// The time on the clock when one pair, then two, and so on, were
    /// first seen in place.
    pair_ends: Vec<Duration>,
}

impl Stages {
    /// A solve that will be watched has started.
    pub fn begin(&mut self) {
        self.ends = Some(Vec::new());
        self.pair_ends.clear();
    }

    /// With `elapsed` on the clock, this many pairs of the first two
    /// layers were in place. A pair is done when that many are first seen,
    /// whatever is taken out again later.
    pub fn seen_pairs(&mut self, pairs: usize, elapsed: Duration) {
        if self.ends.is_some() {
            while self.pair_ends.len() < pairs.min(4) {
                self.pair_ends.push(elapsed);
            }
        }
    }

    /// With `elapsed` on the clock, this many stages were done. A stage
    /// ends when it is first seen done, whatever is taken apart again
    /// later, and one that was never seen undone took no time.
    pub fn seen(&mut self, done: usize, elapsed: Duration) {
        if let Some(ends) = &mut self.ends {
            while ends.len() < done.min(COUNT - 1) {
                ends.push(elapsed);
            }
        }
    }

    /// The clock was stopped with `elapsed` on it. Returns how long each
    /// stage took, and each pair of the first two layers, if the solve was
    /// being watched.
    pub fn finish(&mut self, elapsed: Duration) -> Option<(Times, PairTimes)> {
        let mut ends = self.ends.take()?;
        ends.resize(COUNT, elapsed);
        // The pairs are done between the cross and the end of the first
        // two layers, the last of them at that end.
        let (cross, layers) = (ends[0], ends[1]);
        let mut pair_ends = std::mem::take(&mut self.pair_ends);
        pair_ends.truncate(3);
        pair_ends.resize(4, layers);
        let pair_ends = pair_ends.iter().map(|end| (*end).clamp(cross, layers));
        // Whole milliseconds on the clock at each end, so that the stages
        // add up to exactly the solve's time, and the pairs to their stage.
        let lengths = |start: Duration, ends: &[Duration]| -> Vec<u64> {
            let mut start = start.as_millis() as u64;
            let length = |end: &Duration| {
                let end = end.as_millis() as u64;
                let time = end.saturating_sub(start);
                start = start.max(end);
                time
            };
            ends.iter().map(length).collect()
        };
        let pairs = lengths(cross, &pair_ends.collect::<Vec<_>>());
        let stages = lengths(Duration::ZERO, &ends);
        Some((
            std::array::from_fn(|stage| stages[stage]),
            std::array::from_fn(|pair| pairs[pair]),
        ))
    }

    /// What to show under the running clock: the stages done, and the one
    /// being done. Nothing unless the solve is being watched.
    pub fn running_hint(&self) -> Option<String> {
        let ends = self.ends.as_ref()?;
        let mut start = Duration::ZERO;
        let mut parts: Vec<String> = Vec::new();
        for (name, &end) in NAMES.iter().zip(ends) {
            let time = end.saturating_sub(start).as_millis() as u64;
            parts.push(format!("{name} {}", format_ms(time)));
            start = end;
        }
        // The pairs are counted off through the first two layers.
        let doing = NAMES[ends.len().min(COUNT - 1)];
        parts.push(match ends.len() {
            1 => format!("{doing} {}/4…", self.pair_ends.len().min(3)),
            _ => format!("{doing}…"),
        });
        Some(parts.join(" · "))
    }
}

/// Keeps the stage times of the solve done at `timestamp`. They are
/// written when the file next is.
pub fn record(file: &mut SolveFile, timestamp: i64, times: Times) {
    let mut all = match file.property(TIMES) {
        Some(Value::Object(all)) => all.clone(),
        _ => Default::default(),
    };
    all.insert(timestamp.to_string(), json!(times));
    file.set_property(TIMES, Value::Object(all));
}

/// Keeps the pair times of the solve done at `timestamp`, likewise.
pub fn record_pairs(file: &mut SolveFile, timestamp: i64, times: PairTimes) {
    let mut all = match file.property(PAIR_TIMES) {
        Some(Value::Object(all)) => all.clone(),
        _ => Default::default(),
    };
    all.insert(timestamp.to_string(), json!(times));
    file.set_property(PAIR_TIMES, Value::Object(all));
}

/// How long each pair of a solve's first two layers took, if the solve was
/// timed in stages since pairs were.
pub fn pair_times_of(file: &SolveFile, solve: &Solve) -> Option<PairTimes> {
    let stages = times_of(file, solve)?;
    let stored = file
        .property(PAIR_TIMES)?
        .get(solve.timestamp.to_string())?;
    let stored = stored.as_array()?;
    if stored.len() != 4 {
        return None;
    }
    let mut times = [0; 4];
    for (time, stored) in times.iter_mut().zip(stored) {
        *time = stored.as_u64()?;
    }
    (times.iter().sum::<u64>() == stages[1]).then_some(times)
}

/// How long each stage of a solve took, if it was timed in stages.
pub fn times_of(file: &SolveFile, solve: &Solve) -> Option<Times> {
    let stored = file.property(TIMES)?.get(solve.timestamp.to_string())?;
    let stored = stored.as_array()?;
    if stored.len() != COUNT {
        return None;
    }
    let mut times = [0; COUNT];
    for (time, stored) in times.iter_mut().zip(stored) {
        *time = stored.as_u64()?;
    }
    // Another solve done in the same second would have another time.
    (times.iter().sum::<u64>() == solve.time_ms).then_some(times)
}

/// What to show under the clock between solves: the stages of the newest
/// solve, and the mean of each stage over the session's solves that were
/// timed in stages, DNFs left out.
pub fn summary(file: &SolveFile, solves: &[Solve]) -> Vec<String> {
    let line = |times: Times| {
        let parts: Vec<String> = NAMES
            .iter()
            .zip(times)
            .map(|(name, time)| format!("{name} {}", format_ms(time)))
            .collect();
        parts.join(" · ")
    };

    let mut lines = Vec::new();
    if let Some(times) = solves.last().and_then(|solve| times_of(file, solve)) {
        lines.push(line(times));
    }
    let timed: Vec<Times> = solves
        .iter()
        .filter(|solve| solve.penalty != Penalty::Dnf)
        .filter_map(|solve| times_of(file, solve))
        .collect();
    if timed.len() > 1 {
        let count = timed.len() as u64;
        let means = std::array::from_fn(|stage| {
            timed.iter().map(|times| times[stage]).sum::<u64>() / count
        });
        lines.push(format!("mean of {count}: {}", line(means)));
    }

    // The pairs of the first two layers, for the solves that have them.
    let pairs = |times: PairTimes| {
        let parts: Vec<String> = times.into_iter().map(format_ms).collect();
        format!("pairs {}", parts.join(" · "))
    };
    if let Some(times) = solves.last().and_then(|solve| pair_times_of(file, solve)) {
        lines.push(pairs(times));
    }
    let timed: Vec<PairTimes> = solves
        .iter()
        .filter(|solve| solve.penalty != Penalty::Dnf)
        .filter_map(|solve| pair_times_of(file, solve))
        .collect();
    if timed.len() > 1 {
        let count = timed.len() as u64;
        let means =
            std::array::from_fn(|pair| timed.iter().map(|times| times[pair]).sum::<u64>() / count);
        lines.push(format!("mean of {count}: {}", pairs(means)));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn file() -> (SolveFile, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (file, _) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
        (file, dir)
    }

    fn solve(time_ms: u64, timestamp: i64) -> Solve {
        Solve {
            time_ms,
            penalty: Penalty::None,
            scramble: String::new(),
            comment: String::new(),
            timestamp,
        }
    }

    #[test]
    fn a_solve_that_is_not_watched_has_no_stages() {
        let mut stages = Stages::default();

        stages.seen(2, ms(5_000));
        assert_eq!(stages.running_hint(), None);
        assert_eq!(stages.finish(ms(12_000)), None);
    }

    #[test]
    fn each_stage_ends_when_it_is_first_seen_done() {
        let mut stages = Stages::default();
        stages.begin();
        assert_eq!(stages.running_hint().as_deref(), Some("cross…"));

        stages.seen(0, ms(1_000));
        stages.seen(1, ms(4_000));
        assert_eq!(
            stages.running_hint().as_deref(),
            Some("cross 4.00 · F2L 0/4…")
        );
        // An algorithm takes the layers apart on its way.
        stages.seen(2, ms(24_500));
        stages.seen(1, ms(25_000));
        stages.seen(3, ms(30_000));
        assert_eq!(
            stages.running_hint().as_deref(),
            Some("cross 4.00 · F2L 20.50 · OLL 5.50 · PLL…")
        );
        stages.seen(4, ms(38_123));
        assert_eq!(
            stages.finish(ms(38_123)).map(|(stages, _)| stages),
            Some([4_000, 20_500, 5_500, 8_123])
        );

        // The next solve is not watched until it is said to be.
        assert_eq!(stages.finish(ms(10_000)), None);
    }

    #[test]
    fn each_pair_is_done_when_that_many_are_first_in_place() {
        let mut stages = Stages::default();
        stages.begin();
        // A pair put in before the cross is finished waits for it.
        stages.seen(1, ms(4_000));
        stages.seen_pairs(1, ms(4_000));
        stages.seen_pairs(2, ms(10_000));
        assert_eq!(
            stages.running_hint().as_deref(),
            Some("cross 4.00 · F2L 2/4…")
        );
        // One taken out again to put the third in.
        stages.seen_pairs(1, ms(12_000));
        stages.seen_pairs(3, ms(19_500));
        stages.seen_pairs(4, ms(24_000));
        stages.seen(2, ms(24_000));
        stages.seen(3, ms(30_000));

        let (times, pairs) = stages.finish(ms(36_000)).unwrap();
        assert_eq!(times, [4_000, 20_000, 6_000, 6_000]);
        assert_eq!(pairs, [0, 6_000, 9_500, 4_500]);

        // Pairs seen in an earlier solve are not this one's.
        stages.begin();
        stages.seen(2, ms(9_000));
        let (times, pairs) = stages.finish(ms(15_000)).unwrap();
        assert_eq!(times, [9_000, 0, 6_000, 0]);
        assert_eq!(pairs, [0, 0, 0, 0]);
    }

    #[test]
    fn pair_times_are_kept_with_the_stage_times_they_add_up_to() {
        let (mut file, _dir) = file();
        let solve = solve(30_000, 100);
        record_pairs(&mut file, 100, [1_000, 6_000, 9_000, 4_000]);
        assert_eq!(pair_times_of(&file, &solve), None, "it has no stages");

        record(&mut file, 100, [4_000, 20_000, 0, 6_000]);
        assert_eq!(
            pair_times_of(&file, &solve),
            Some([1_000, 6_000, 9_000, 4_000])
        );
        assert_eq!(
            summary(&file, &[solve]),
            [
                "cross 4.00 · F2L 20.00 · OLL 0.00 · PLL 6.00",
                "pairs 1.00 · 6.00 · 9.00 · 4.00",
            ]
        );
    }

    #[test]
    fn a_stage_that_was_skipped_took_no_time() {
        let mut stages = Stages::default();
        stages.begin();
        stages.seen(1, ms(4_000));
        // The last pair went in with the last layer already oriented.
        stages.seen(3, ms(20_000));

        assert_eq!(
            stages.finish(ms(26_000)).map(|(stages, _)| stages),
            Some([4_000, 16_000, 0, 6_000])
        );
    }

    #[test]
    fn stage_times_are_kept_in_the_file_apart_from_the_solves() {
        let (mut file, dir) = file();
        let solves = [solve(38_000, 1_797_000_000), solve(41_000, 1_797_000_100)];
        record(&mut file, 1_797_000_000, [4_000, 20_000, 6_000, 8_000]);
        file.save(&solves).unwrap();

        let (file, read) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
        assert_eq!(read, solves);
        assert_eq!(
            times_of(&file, &solves[0]),
            Some([4_000, 20_000, 6_000, 8_000])
        );
        assert_eq!(times_of(&file, &solves[1]), None);
        // Not the stages of another solve that finished in the same second.
        assert_eq!(times_of(&file, &solve(39_000, 1_797_000_000)), None);
    }

    #[test]
    fn the_summary_has_the_newest_solve_and_the_means() {
        let (mut file, _dir) = file();
        let mut solves = vec![solve(38_000, 100), solve(50_000, 200), solve(40_000, 300)];
        assert!(summary(&file, &solves).is_empty());

        record(&mut file, 100, [4_000, 20_000, 6_000, 8_000]);
        record(&mut file, 300, [6_000, 22_000, 4_000, 8_000]);
        assert_eq!(
            summary(&file, &solves),
            [
                "cross 6.00 · F2L 22.00 · OLL 4.00 · PLL 8.00",
                "mean of 2: cross 5.00 · F2L 21.00 · OLL 5.00 · PLL 8.00",
            ]
        );

        // A DNF doesn't count towards the means.
        solves[0].penalty = Penalty::Dnf;
        assert_eq!(
            summary(&file, &solves),
            ["cross 6.00 · F2L 22.00 · OLL 4.00 · PLL 8.00"]
        );
    }
}
