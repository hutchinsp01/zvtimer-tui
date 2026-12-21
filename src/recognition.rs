//! How long cases done on a smart cube took to recognise.
//!
//! A case comes up as the clock starts, and the cube says when it is first
//! turned, so the time between the two is known: the time taken to tell
//! which case it is and to think of its algorithm. The rest of the solve's
//! time is the doing of it. Nothing about a solve itself changes: the
//! recognition times of every solve that has one are together in one of
//! the file's properties, under when the solve was done.

use serde_json::{Value, json};

use crate::solve::{Penalty, Solve, format_ms};
use crate::storage::SolveFile;

/// The property holding the recognition time of every solve that has one,
/// in milliseconds, each under the solve's timestamp.
const TIMES: &str = "zvtimerRecognitionTimes";

/// Keeps the recognition time of the solve done at `timestamp`. It is
/// written when the file next is.
pub fn record(file: &mut SolveFile, timestamp: i64, ms: u64) {
    let mut all = match file.property(TIMES) {
        Some(Value::Object(all)) => all.clone(),
        _ => Default::default(),
    };
    all.insert(timestamp.to_string(), json!(ms));
    file.set_property(TIMES, Value::Object(all));
}

/// How long a solve's case took to recognise, if the solve was of a case
/// shown to a smart cube.
pub fn time_of(file: &SolveFile, solve: &Solve) -> Option<u64> {
    let stored = file.property(TIMES)?.get(solve.timestamp.to_string())?;
    // Another solve done in the same second could be shorter than this.
    stored.as_u64().filter(|&ms| ms <= solve.time_ms)
}

/// The mean of the latest `latest` of these recognition times, oldest
/// first.
pub fn mean(times: &[u64], latest: usize) -> Option<u64> {
    let times = &times[times.len().saturating_sub(latest)..];
    let count = u64::try_from(times.len()).ok().filter(|&count| count > 0)?;
    Some(times.iter().sum::<u64>() / count)
}

/// What to show under the clock between cases: how the newest solve's time
/// divides into recognising the case and doing it, and the mean of each
/// over the session's solves that have both, DNFs left out.
pub fn summary(file: &SolveFile, solves: &[Solve]) -> Vec<String> {
    let line = |recognition: u64, whole: u64| {
        let doing = whole.saturating_sub(recognition);
        format!(
            "recognition {} · execution {}",
            format_ms(recognition),
            format_ms(doing)
        )
    };

    let mut lines = Vec::new();
    let Some(newest) = solves.last() else {
        return lines;
    };
    if let Some(recognition) = time_of(file, newest) {
        lines.push(line(recognition, newest.time_ms));
    }
    let timed: Vec<(u64, u64)> = solves
        .iter()
        .filter(|solve| solve.penalty != Penalty::Dnf)
        .filter_map(|solve| Some((time_of(file, solve)?, solve.time_ms)))
        .collect();
    if timed.len() > 1 {
        let count = timed.len() as u64;
        let recognition = timed.iter().map(|&(time, _)| time).sum::<u64>() / count;
        let whole = timed.iter().map(|&(_, time)| time).sum::<u64>() / count;
        lines.push(format!("mean of {count}: {}", line(recognition, whole)));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> (SolveFile, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (file, _) = SolveFile::open(dir.path().join("solves.txt")).unwrap();
        (file, dir)
    }

    fn solve(time_ms: u64, timestamp: i64, penalty: Penalty) -> Solve {
        Solve {
            time_ms,
            penalty,
            scramble: String::new(),
            comment: String::new(),
            timestamp,
        }
    }

    #[test]
    fn a_recognition_time_is_kept_under_when_its_solve_was_done() {
        let (mut file, _dir) = file();
        record(&mut file, 100, 800);

        assert_eq!(time_of(&file, &solve(3_000, 100, Penalty::None)), Some(800));
        assert_eq!(time_of(&file, &solve(3_000, 101, Penalty::None)), None);
        // It can't have been longer than the solve it is of.
        assert_eq!(time_of(&file, &solve(500, 100, Penalty::None)), None);
    }

    #[test]
    fn the_mean_is_of_the_latest_times() {
        assert_eq!(mean(&[], 12), None);
        assert_eq!(mean(&[900, 500, 700], 12), Some(700));
        assert_eq!(mean(&[900, 500, 700], 2), Some(600));
    }

    #[test]
    fn the_summary_divides_solves_into_recognising_and_doing() {
        let (mut file, _dir) = file();
        let solves = [
            solve(3_000, 100, Penalty::None),
            // Done at the keyboard.
            solve(9_000, 110, Penalty::None),
            solve(8_000, 120, Penalty::Dnf),
            solve(2_000, 130, Penalty::None),
        ];
        assert_eq!(summary(&file, &solves), [] as [&str; 0]);

        record(&mut file, 100, 1_000);
        record(&mut file, 120, 4_000);
        record(&mut file, 130, 600);
        assert_eq!(
            summary(&file, &solves),
            [
                "recognition 0.60 · execution 1.40",
                "mean of 2: recognition 0.80 · execution 1.70",
            ]
        );
        assert_eq!(
            summary(&file, &solves[..1]),
            ["recognition 1.00 · execution 2.00"]
        );
    }
}
