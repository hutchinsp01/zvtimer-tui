//! Core domain types: a timed solve, its penalty, and how results are shown.

use std::fmt;

/// A WCA penalty applied to a solve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Penalty {
    #[default]
    None,
    PlusTwo,
    Dnf,
}

/// The result that counts for a solve or an average: a time in milliseconds,
/// or DNF. Ordered so that any time beats a DNF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    Time(u64),
    Dnf,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Outcome::Time(ms) => f.write_str(&format_ms(*ms)),
            Outcome::Dnf => f.write_str("DNF"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Solve {
    /// Time on the clock in milliseconds, before any penalty.
    pub time_ms: u64,
    pub penalty: Penalty,
    pub scramble: String,
    pub comment: String,
    /// Unix time, in seconds, at which the solve finished.
    pub timestamp: i64,
}

impl Solve {
    pub const PLUS_TWO_MS: u64 = 2000;

    pub fn outcome(&self) -> Outcome {
        match self.penalty {
            Penalty::None => Outcome::Time(self.time_ms),
            Penalty::PlusTwo => Outcome::Time(self.time_ms + Self::PLUS_TWO_MS),
            Penalty::Dnf => Outcome::Dnf,
        }
    }

    /// The result as shown to the user: `12.34`, `14.34+` or `DNF`.
    pub fn display(&self) -> String {
        match self.penalty {
            Penalty::PlusTwo => format!("{}+", self.outcome()),
            _ => self.outcome().to_string(),
        }
    }
}

/// Combines two lists of solves into one, ordered by when the solves were
/// done.
///
/// The lists are interleaved rather than sorted: each keeps the order it was
/// in, so a list that isn't in time order is not rearranged. Where two solves
/// share a time, the one from `first` comes first.
pub fn merge_by_time(first: Vec<Solve>, second: Vec<Solve>) -> Vec<Solve> {
    let mut merged = Vec::with_capacity(first.len() + second.len());
    let mut first = first.into_iter().peekable();
    let mut second = second.into_iter().peekable();
    loop {
        let next = match (first.peek(), second.peek()) {
            (Some(a), Some(b)) if b.timestamp < a.timestamp => second.next(),
            (Some(_), _) => first.next(),
            (None, _) => second.next(),
        };
        match next {
            Some(solve) => merged.push(solve),
            None => return merged,
        }
    }
}

/// Formats milliseconds as `s.cc` or `m:ss.cc`, truncated to hundredths the
/// way the WCA records single results.
pub fn format_ms(ms: u64) -> String {
    let total_centis = ms / 10;
    let minutes = total_centis / 6000;
    let seconds = (total_centis / 100) % 60;
    let centis = total_centis % 100;
    if minutes > 0 {
        format!("{minutes}:{seconds:02}.{centis:02}")
    } else {
        format!("{seconds}.{centis:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solve(time_ms: u64, penalty: Penalty) -> Solve {
        Solve {
            time_ms,
            penalty,
            scramble: String::new(),
            comment: String::new(),
            timestamp: 0,
        }
    }

    #[test]
    fn formats_times_truncated_to_hundredths() {
        assert_eq!(format_ms(0), "0.00");
        assert_eq!(format_ms(9_999), "9.99");
        assert_eq!(format_ms(52_669), "52.66");
        assert_eq!(format_ms(60_000), "1:00.00");
        assert_eq!(format_ms(102_540), "1:42.54");
        assert_eq!(format_ms(3_723_450), "62:03.45");
    }

    #[test]
    fn penalties_change_the_outcome() {
        assert_eq!(
            solve(12_340, Penalty::None).outcome(),
            Outcome::Time(12_340)
        );
        assert_eq!(
            solve(12_340, Penalty::PlusTwo).outcome(),
            Outcome::Time(14_340)
        );
        assert_eq!(solve(12_340, Penalty::Dnf).outcome(), Outcome::Dnf);
    }

    #[test]
    fn displays_penalties() {
        assert_eq!(solve(12_340, Penalty::None).display(), "12.34");
        assert_eq!(solve(12_340, Penalty::PlusTwo).display(), "14.34+");
        assert_eq!(solve(12_340, Penalty::Dnf).display(), "DNF");
    }

    /// Solves done at `timestamps`, each with its timestamp as its time so
    /// they can be told apart.
    fn done_at(timestamps: &[i64], scramble: &str) -> Vec<Solve> {
        timestamps
            .iter()
            .map(|&timestamp| Solve {
                scramble: scramble.to_owned(),
                timestamp,
                ..solve(timestamp as u64, Penalty::None)
            })
            .collect()
    }

    fn summary(solves: &[Solve]) -> Vec<String> {
        solves
            .iter()
            .map(|solve| format!("{}{}", solve.scramble, solve.timestamp))
            .collect()
    }

    #[test]
    fn merging_interleaves_solves_by_time() {
        let merged = merge_by_time(done_at(&[10, 30, 50], "a"), done_at(&[20, 40, 60, 70], "b"));

        assert_eq!(
            summary(&merged),
            ["a10", "b20", "a30", "b40", "a50", "b60", "b70"]
        );
    }

    #[test]
    fn merging_with_an_empty_list_changes_nothing() {
        let solves = done_at(&[10, 20], "a");

        assert_eq!(merge_by_time(solves.clone(), vec![]), solves);
        assert_eq!(merge_by_time(vec![], solves.clone()), solves);
    }

    #[test]
    fn merging_puts_the_first_list_first_on_a_tie() {
        let merged = merge_by_time(done_at(&[10, 20], "a"), done_at(&[10, 20], "b"));

        assert_eq!(summary(&merged), ["a10", "b10", "a20", "b20"]);
    }

    #[test]
    fn merging_keeps_each_list_in_its_own_order() {
        // Neither list is in time order, and neither is rearranged.
        let merged = merge_by_time(done_at(&[30, 10], "a"), done_at(&[20, 0], "b"));

        assert_eq!(summary(&merged), ["b20", "b0", "a30", "a10"]);
    }

    #[test]
    fn any_time_beats_a_dnf() {
        assert!(Outcome::Time(u64::MAX) < Outcome::Dnf);
        assert!(Outcome::Time(1) < Outcome::Time(2));
    }
}
