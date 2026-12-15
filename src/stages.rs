//! Timing a solve in four stages: cross, F2L, OLL and PLL.
//!
//! A session can have this turned on. Then every key press while the clock
//! runs ends a stage, and only the one that ends the last stage stops it.
//!
//! This is kept apart from the rest so that it can be taken out again.
//! Nothing about a solve itself changes: a session's setting is in its
//! `opt`, and the stage times of every solve are together in one of the
//! file's properties, under when the solve was done. To remove it, delete
//! this file and the lines marked `stages` in `main.rs`, `app.rs` and
//! `ui.rs`.

use std::time::Duration;

use serde_json::{Value, json};

use crate::solve::{Penalty, Solve, format_ms};
use crate::storage::SolveFile;

/// What the stages are called, in the order they are done.
pub const NAMES: [&str; 4] = ["cross", "F2L", "OLL", "PLL"];
const COUNT: usize = NAMES.len();

/// How long each stage of a solve took, in milliseconds.
pub type Times = [u64; COUNT];

/// Where a session's `opt` says that its solves are timed in stages.
const ENABLED: &str = "zvtimerStages";
/// The property holding the stage times of every solve that has them, each
/// under the solve's timestamp.
const TIMES: &str = "zvtimerStageTimes";
/// A press this soon after another is taken to be the same one: a key held
/// a moment too long repeats, and where the terminal doesn't report
/// releases a repeat looks like another press.
const MIN_GAP: Duration = Duration::from_millis(500);

/// Whether the current session is timed in stages, and how far through
/// them the solve in progress is.
#[derive(Debug, Default)]
pub struct Stages {
    enabled: bool,
    /// The time on the clock when each stage finished so far was ended.
    ends: Vec<Duration>,
    /// The time on the clock at the last press, counted or not.
    last_press: Option<Duration>,
}

impl Stages {
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Takes the setting from the file's current session. Call whenever
    /// that may have changed.
    pub fn sync(&mut self, file: &SolveFile) {
        self.enabled = file.session_setting(ENABLED) == Some(&json!(true));
    }

    /// Turns stages on or off for the file's current session.
    pub fn toggle(&mut self, file: &mut SolveFile) {
        let setting = (!self.enabled).then(|| json!(true));
        file.set_session_setting(ENABLED, setting);
        self.sync(file);
    }

    /// A key was pressed with `elapsed` on the running clock. Returns
    /// whether that stops the clock, which it always does with stages off.
    pub fn press(&mut self, elapsed: Duration) -> bool {
        if !self.enabled {
            return true;
        }
        let last_press = self.last_press.replace(elapsed);
        if last_press.is_some_and(|last| elapsed.saturating_sub(last) < MIN_GAP) {
            return false;
        }
        if self.ends.len() + 1 < COUNT {
            self.ends.push(elapsed);
            return false;
        }
        true
    }

    /// The clock was stopped with `elapsed` on it. Returns how long each
    /// stage took, if the solve was timed in stages.
    pub fn finish(&mut self, elapsed: Duration) -> Option<Times> {
        let mut ends = std::mem::take(&mut self.ends);
        self.last_press = None;
        ends.push(elapsed);
        if !self.enabled || ends.len() != COUNT {
            return None;
        }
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
    /// being timed. Nothing with stages off.
    pub fn running_hint(&self) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let mut start = Duration::ZERO;
        let mut parts: Vec<String> = Vec::new();
        for (name, &end) in NAMES.iter().zip(&self.ends) {
            let time = end.saturating_sub(start).as_millis() as u64;
            parts.push(format!("{name} {}", format_ms(time)));
            start = end;
        }
        let current = NAMES[self.ends.len().min(COUNT - 1)];
        parts.push(format!("{current}: any key when done"));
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

    fn on() -> Stages {
        Stages {
            enabled: true,
            ..Stages::default()
        }
    }

    #[test]
    fn with_stages_off_any_press_stops_the_clock() {
        let mut stages = Stages::default();

        assert!(stages.press(ms(12_000)));
        assert_eq!(stages.finish(ms(12_000)), None);
        assert_eq!(stages.running_hint(), None);
    }

    #[test]
    fn the_fourth_press_stops_the_clock_and_the_stages_add_up() {
        let mut stages = on();

        assert!(!stages.press(ms(4_000)));
        assert!(!stages.press(ms(24_500)));
        assert!(!stages.press(ms(30_000)));
        assert!(stages.press(ms(38_123)));
        assert_eq!(
            stages.finish(ms(38_123)),
            Some([4_000, 20_500, 5_500, 8_123])
        );

        // The next solve starts from the cross again.
        assert!(!stages.press(ms(3_000)));
        assert_eq!(
            stages.running_hint().as_deref(),
            Some("cross 3.00 · F2L: any key when done")
        );
    }

    #[test]
    fn a_press_right_after_another_is_not_counted() {
        let mut stages = on();

        // A key held down repeats for as long as it is held.
        assert!(!stages.press(ms(4_000)));
        assert!(!stages.press(ms(4_400)));
        assert!(!stages.press(ms(4_450)));
        assert!(!stages.press(ms(4_500)));
        assert_eq!(
            stages.running_hint().as_deref(),
            Some("cross 4.00 · F2L: any key when done")
        );

        assert!(!stages.press(ms(20_000)));
        assert!(!stages.press(ms(26_000)));
        assert!(!stages.press(ms(26_100)));
        assert!(stages.press(ms(33_000)));
    }

    #[test]
    fn the_hint_names_the_stage_being_timed() {
        let mut stages = on();
        assert_eq!(
            stages.running_hint().as_deref(),
            Some("cross: any key when done")
        );

        stages.press(ms(4_000));
        stages.press(ms(24_000));
        stages.press(ms(30_000));
        assert_eq!(
            stages.running_hint().as_deref(),
            Some("cross 4.00 · F2L 20.00 · OLL 6.00 · PLL: any key when done")
        );
    }

    #[test]
    fn the_setting_belongs_to_the_session() {
        let (mut file, _dir) = file();
        let mut stages = Stages::default();
        stages.sync(&file);
        assert!(!stages.enabled());

        stages.toggle(&mut file);
        assert!(stages.enabled());

        // A new session starts with the settings of the one it was made
        // from, and from then on has its own.
        let first = file.current();
        file.create("other");
        stages.sync(&file);
        assert!(stages.enabled());
        stages.toggle(&mut file);
        assert!(!stages.enabled());

        file.switch_to(first).unwrap();
        stages.sync(&file);
        assert!(stages.enabled());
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
