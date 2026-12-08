//! Works out when the start key is physically held down and released.
//!
//! Terminals only report key *releases* if they implement the kitty keyboard
//! protocol. Everywhere else a held key is just a stream of presses: one when
//! it goes down, then the OS auto-repeat for as long as it stays down. There
//! a hold is inferred from the repeats arriving, and a release from them
//! stopping.
//!
//! [`HoldDetector`] hides that difference: feed it raw key events and it
//! emits [`HoldEvent`]s that mean the same thing in either kind of terminal.

use std::time::{Duration, Instant};

/// How long to wait for auto-repeat to begin after a press before deciding
/// the key was tapped rather than held. Must exceed the OS "delay until
/// repeat" setting.
const REPEAT_START_TIMEOUT: Duration = Duration::from_millis(1000);

/// Auto-repeat has to go quiet for this many repeat intervals before the key
/// counts as released.
const RELEASE_GAP_INTERVALS: u32 = 3;
const MIN_RELEASE_GAP: Duration = Duration::from_millis(120);
const MAX_RELEASE_GAP: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldEvent {
    /// The key is definitely being held, and has been since `since`.
    Down { since: Instant },
    /// The key was released at `at`.
    Up { at: Instant },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    /// A press was seen but it isn't yet clear whether the key is being held
    /// or was just tapped. Only used when releases have to be inferred.
    Pending {
        since: Instant,
        last_seen: Instant,
    },
    Held {
        since: Instant,
        last_seen: Instant,
        /// The most recent gap between auto-repeats.
        interval: Option<Duration>,
    },
    /// The current press is being ignored until the key comes back up.
    Suppressed {
        last_seen: Instant,
        interval: Option<Duration>,
    },
}

#[derive(Debug)]
pub struct HoldDetector {
    releases_reported: bool,
    state: State,
}

impl HoldDetector {
    /// `releases_reported` says whether the terminal sends key-release
    /// events. When it doesn't, releases are inferred from auto-repeat.
    pub fn new(releases_reported: bool) -> Self {
        Self {
            releases_reported,
            state: State::Idle,
        }
    }

    /// True when no press is being tracked, so there is nothing to poll for.
    pub fn is_idle(&self) -> bool {
        self.state == State::Idle
    }

    /// Feed a key press or auto-repeat.
    pub fn on_press(&mut self, now: Instant) -> Option<HoldEvent> {
        match self.state {
            State::Idle if self.releases_reported => {
                self.state = State::Held {
                    since: now,
                    last_seen: now,
                    interval: None,
                };
                Some(HoldEvent::Down { since: now })
            }
            State::Idle => {
                self.state = State::Pending {
                    since: now,
                    last_seen: now,
                };
                None
            }
            // The first repeat arrives after the OS's initial delay, which a
            // second tap could imitate. Only a further repeat confirms a hold.
            State::Pending { since, last_seen } if last_seen == since => {
                self.state = State::Pending {
                    since,
                    last_seen: now,
                };
                None
            }
            State::Pending { since, last_seen } => {
                self.state = State::Held {
                    since,
                    last_seen: now,
                    interval: Some(now.saturating_duration_since(last_seen)),
                };
                Some(HoldEvent::Down { since })
            }
            State::Held {
                since, last_seen, ..
            } => {
                self.state = State::Held {
                    since,
                    last_seen: now,
                    interval: Some(now.saturating_duration_since(last_seen)),
                };
                None
            }
            State::Suppressed { last_seen, .. } => {
                self.state = State::Suppressed {
                    last_seen: now,
                    interval: Some(now.saturating_duration_since(last_seen)),
                };
                None
            }
        }
    }

    /// Feed a key release reported by the terminal.
    pub fn on_release(&mut self, now: Instant) -> Option<HoldEvent> {
        let was_held = matches!(self.state, State::Held { .. });
        self.state = State::Idle;
        was_held.then_some(HoldEvent::Up { at: now })
    }

    /// Call regularly: notices releases that have to be inferred from
    /// auto-repeat going quiet.
    pub fn poll(&mut self, now: Instant) -> Option<HoldEvent> {
        if self.releases_reported {
            return None;
        }
        match self.state {
            State::Idle => None,
            State::Pending { last_seen, .. } => {
                if now.saturating_duration_since(last_seen) > REPEAT_START_TIMEOUT {
                    self.state = State::Idle;
                }
                None
            }
            State::Held {
                last_seen,
                interval,
                ..
            } => {
                if now.saturating_duration_since(last_seen) <= release_gap(interval) {
                    return None;
                }
                self.state = State::Idle;
                // The key came up somewhere between the last repeat and when
                // the next was due, so aim for the middle of that window.
                let at = last_seen + interval.unwrap_or_default() / 2;
                Some(HoldEvent::Up { at })
            }
            State::Suppressed {
                last_seen,
                interval,
            } => {
                if now.saturating_duration_since(last_seen) > release_gap(interval) {
                    self.state = State::Idle;
                }
                None
            }
        }
    }

    /// Ignore the press currently in progress: nothing more is emitted for it
    /// however long the key stays down.
    pub fn suppress(&mut self) {
        self.state = match self.state {
            State::Idle => State::Idle,
            State::Pending { last_seen, .. } => State::Suppressed {
                last_seen,
                interval: None,
            },
            State::Held {
                last_seen,
                interval,
                ..
            }
            | State::Suppressed {
                last_seen,
                interval,
            } => State::Suppressed {
                last_seen,
                interval,
            },
        };
    }

    /// Forget any press in progress, e.g. because the terminal lost focus and
    /// the release may never be seen.
    pub fn reset(&mut self) {
        self.state = State::Idle;
    }
}

/// How long auto-repeat must be quiet before the key counts as released.
fn release_gap(interval: Option<Duration>) -> Duration {
    match interval {
        // No repeat rate measured yet, so allow for the initial repeat delay.
        None => REPEAT_START_TIMEOUT,
        Some(interval) => {
            (interval * RELEASE_GAP_INTERVALS).clamp(MIN_RELEASE_GAP, MAX_RELEASE_GAP)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    mod with_reported_releases {
        use super::*;

        #[test]
        fn press_and_release_map_directly_to_hold_events() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(true);

            assert_eq!(hold.on_press(t0), Some(HoldEvent::Down { since: t0 }));
            assert_eq!(hold.on_press(t0 + ms(30)), None, "auto-repeat is ignored");
            assert_eq!(hold.poll(t0 + ms(5000)), None, "silence is not a release");
            assert_eq!(
                hold.on_release(t0 + ms(6000)),
                Some(HoldEvent::Up { at: t0 + ms(6000) })
            );
            assert!(hold.is_idle());
        }

        #[test]
        fn a_suppressed_press_emits_nothing_until_the_next_press() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(true);

            hold.on_press(t0);
            hold.suppress();
            assert_eq!(hold.on_press(t0 + ms(30)), None);
            assert_eq!(hold.on_release(t0 + ms(800)), None);

            let t1 = t0 + ms(900);
            assert_eq!(hold.on_press(t1), Some(HoldEvent::Down { since: t1 }));
        }
    }

    mod with_inferred_releases {
        use super::*;

        /// Sends `repeats` auto-repeats, the first at `first` and the rest
        /// every `interval`. Returns the events emitted and the time of the
        /// last repeat.
        fn send_repeats(
            hold: &mut HoldDetector,
            first: Instant,
            interval: Duration,
            repeats: u32,
        ) -> (Vec<HoldEvent>, Instant) {
            let mut events = Vec::new();
            let mut at = first;
            for n in 0..repeats {
                at = first + interval * n;
                events.extend(hold.poll(at));
                events.extend(hold.on_press(at));
            }
            (events, at)
        }

        /// Presses the key at `start` and holds it: auto-repeat begins after
        /// `delay` and then fires every `interval`.
        fn hold_key(
            hold: &mut HoldDetector,
            start: Instant,
            delay: Duration,
            interval: Duration,
            repeats: u32,
        ) -> (Vec<HoldEvent>, Instant) {
            let mut events: Vec<HoldEvent> = hold.on_press(start).into_iter().collect();
            let (more, last) = send_repeats(hold, start + delay, interval, repeats);
            events.extend(more);
            (events, last)
        }

        #[test]
        fn a_tap_emits_nothing() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(false);

            assert_eq!(hold.on_press(t0), None);
            assert_eq!(hold.poll(t0 + ms(500)), None);
            assert!(!hold.is_idle());
            assert_eq!(hold.poll(t0 + ms(1001)), None);
            assert!(hold.is_idle());
        }

        #[test]
        fn a_hold_is_confirmed_by_repeats_and_backdated_to_the_first_press() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(false);

            let (events, _) = hold_key(&mut hold, t0, ms(225), ms(30), 2);

            assert_eq!(events, vec![HoldEvent::Down { since: t0 }]);
        }

        #[test]
        fn two_taps_are_not_mistaken_for_a_hold() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(false);

            assert_eq!(hold.on_press(t0), None);
            assert_eq!(hold.on_press(t0 + ms(400)), None);
            assert_eq!(hold.poll(t0 + ms(1401)), None);
            assert!(hold.is_idle());
        }

        #[test]
        fn release_is_inferred_when_repeats_stop() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(false);
            let (_, last) = hold_key(&mut hold, t0, ms(225), ms(30), 20);

            assert_eq!(
                hold.poll(last + ms(120)),
                None,
                "still within the release gap"
            );
            assert_eq!(
                hold.poll(last + ms(121)),
                Some(HoldEvent::Up { at: last + ms(15) }),
                "release is placed midway through the repeat interval"
            );
            assert!(hold.is_idle());
        }

        #[test]
        fn slow_repeat_rates_widen_the_release_gap() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(false);
            let (_, last) = hold_key(&mut hold, t0, ms(500), ms(200), 5);

            assert_eq!(hold.poll(last + ms(599)), None);
            assert_eq!(
                hold.poll(last + ms(601)),
                Some(HoldEvent::Up { at: last + ms(100) })
            );
        }

        #[test]
        fn a_suppressed_tap_expires_quietly() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(false);

            hold.on_press(t0);
            hold.suppress();
            assert_eq!(hold.poll(t0 + ms(1001)), None);
            assert!(hold.is_idle());
        }

        #[test]
        fn a_suppressed_hold_emits_nothing_however_long_it_lasts() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(false);

            hold.on_press(t0);
            hold.suppress();
            let (events, last) = send_repeats(&mut hold, t0 + ms(225), ms(30), 40);
            assert_eq!(events, vec![]);

            assert_eq!(hold.poll(last + ms(121)), None);
            assert!(hold.is_idle());
        }

        #[test]
        fn a_reported_release_is_trusted_if_one_ever_arrives() {
            let t0 = Instant::now();
            let mut hold = HoldDetector::new(false);
            let (_, last) = hold_key(&mut hold, t0, ms(225), ms(30), 5);

            assert_eq!(
                hold.on_release(last + ms(10)),
                Some(HoldEvent::Up { at: last + ms(10) })
            );
        }
    }

    #[test]
    fn reset_forgets_the_press_in_progress() {
        let t0 = Instant::now();
        let mut hold = HoldDetector::new(true);

        hold.on_press(t0);
        hold.reset();

        assert!(hold.is_idle());
        assert_eq!(hold.on_release(t0 + ms(100)), None);
    }
}
