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

/// The property holding the stage times of every solve that has them, each
/// under the solve's timestamp.
const TIMES: &str = "zvtimerStageTimes";

/// How far through its stages the solve in progress is, if it is one a
/// smart cube is being watched through.
#[derive(Debug, Default)]
pub struct Stages {
    /// The time on the clock when each stage finished so far was first
    /// seen to be done. None while no solve is being watched.
    ends: Option<Vec<Duration>>,
}

impl Stages {
    /// A solve that will be watched has started.
    pub fn begin(&mut self) {
        self.ends = Some(Vec::new());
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
    /// stage took, if the solve was being watched.
    pub fn finish(&mut self, elapsed: Duration) -> Option<Times> {
        let mut ends = self.ends.take()?;
        ends.resize(COUNT, elapsed);
        // Whole milliseconds on the clock at each end, so that the stages
        // add up to exactly the solve's time.
        let mut start = 0;
        Some(std::array::from_fn(|stage| {
            let end = ends[stage].as_millis() as u64;
            let time = end.saturating_sub(start);
            start = end;
            time
        }))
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
        parts.push(format!("{}…", NAMES[ends.len().min(COUNT - 1)]));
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
        assert_eq!(stages.running_hint().as_deref(), Some("cross 4.00 · F2L…"));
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
            stages.finish(ms(38_123)),
            Some([4_000, 20_500, 5_500, 8_123])
        );

        // The next solve is not watched until it is said to be.
        assert_eq!(stages.finish(ms(10_000)), None);
    }

    #[test]
    fn a_stage_that_was_skipped_took_no_time() {
        let mut stages = Stages::default();
        stages.begin();
        stages.seen(1, ms(4_000));
        // The last pair went in with the last layer already oriented.
        stages.seen(3, ms(20_000));

        assert_eq!(stages.finish(ms(26_000)), Some([4_000, 16_000, 0, 6_000]));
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
