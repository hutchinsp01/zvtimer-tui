//! The solve timer's state machine.
//!
//! The timer knows nothing about keyboards or terminals: it is driven by
//! "the start key went down / came up" notifications and explicit instants,
//! which keeps it deterministic to test.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerState {
    Idle,
    /// The start key is down but hasn't been held for long enough yet.
    Holding {
        since: Instant,
    },
    /// The start key has been held long enough: releasing it starts the timer.
    Ready,
    Running {
        started: Instant,
    },
}

#[derive(Debug)]
pub struct Timer {
    state: TimerState,
    hold_time: Duration,
}

impl Timer {
    /// `hold_time` is how long the start key must be held before releasing
    /// it starts the timer.
    pub fn new(hold_time: Duration) -> Self {
        Self {
            state: TimerState::Idle,
            hold_time,
        }
    }

    pub fn state(&self) -> TimerState {
        self.state
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, TimerState::Running { .. })
    }

    pub fn is_idle(&self) -> bool {
        self.state == TimerState::Idle
    }

    /// The start key is being held, and has been since `since`.
    pub fn hold_started(&mut self, since: Instant) {
        if self.state == TimerState::Idle {
            self.state = TimerState::Holding { since };
        }
    }

    /// The start key was released at `at`. Starts the timer if it had been
    /// held for long enough, otherwise the attempt is abandoned.
    pub fn hold_released(&mut self, at: Instant) {
        self.state = match self.state {
            TimerState::Ready => TimerState::Running { started: at },
            TimerState::Holding { since }
                if at.saturating_duration_since(since) >= self.hold_time =>
            {
                TimerState::Running { started: at }
            }
            TimerState::Holding { .. } => TimerState::Idle,
            other => other,
        };
    }

    /// Starts the timer as of `at` with no hold, for a solve that something
    /// other than the start key begins. Does nothing unless it is idle.
    pub fn start(&mut self, at: Instant) {
        if self.state == TimerState::Idle {
            self.state = TimerState::Running { started: at };
        }
    }

    /// Abandons a hold in progress without starting the timer.
    pub fn cancel_hold(&mut self) {
        if matches!(self.state, TimerState::Holding { .. } | TimerState::Ready) {
            self.state = TimerState::Idle;
        }
    }

    /// Advances time-based transitions.
    pub fn tick(&mut self, now: Instant) {
        if let TimerState::Holding { since } = self.state
            && now.saturating_duration_since(since) >= self.hold_time
        {
            self.state = TimerState::Ready;
        }
    }

    /// Stops a running timer, returning the elapsed time.
    pub fn stop(&mut self, now: Instant) -> Option<Duration> {
        let elapsed = self.elapsed(now)?;
        self.state = TimerState::Idle;
        Some(elapsed)
    }

    /// Time on the clock, if the timer is running.
    pub fn elapsed(&self, now: Instant) -> Option<Duration> {
        match self.state {
            TimerState::Running { started } => Some(now.saturating_duration_since(started)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOLD: Duration = Duration::from_millis(300);

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    #[test]
    fn holding_long_enough_then_releasing_starts_the_timer() {
        let t0 = Instant::now();
        let mut timer = Timer::new(HOLD);

        timer.hold_started(t0);
        assert_eq!(timer.state(), TimerState::Holding { since: t0 });

        timer.tick(t0 + ms(299));
        assert_eq!(timer.state(), TimerState::Holding { since: t0 });

        timer.tick(t0 + ms(300));
        assert_eq!(timer.state(), TimerState::Ready);

        timer.hold_released(t0 + ms(450));
        assert_eq!(
            timer.state(),
            TimerState::Running {
                started: t0 + ms(450)
            }
        );
        assert_eq!(timer.elapsed(t0 + ms(1450)), Some(ms(1000)));
    }

    #[test]
    fn releasing_too_early_abandons_the_attempt() {
        let t0 = Instant::now();
        let mut timer = Timer::new(HOLD);

        timer.hold_started(t0);
        timer.hold_released(t0 + ms(100));

        assert_eq!(timer.state(), TimerState::Idle);
    }

    #[test]
    fn a_long_enough_hold_starts_even_without_a_tick_in_between() {
        let t0 = Instant::now();
        let mut timer = Timer::new(HOLD);

        timer.hold_started(t0);
        timer.hold_released(t0 + ms(500));

        assert_eq!(
            timer.state(),
            TimerState::Running {
                started: t0 + ms(500)
            }
        );
    }

    #[test]
    fn stopping_returns_the_elapsed_time() {
        let t0 = Instant::now();
        let mut timer = Timer::new(HOLD);
        timer.hold_started(t0);
        timer.hold_released(t0 + ms(400));

        assert_eq!(timer.stop(t0 + ms(12_740)), Some(ms(12_340)));
        assert_eq!(timer.state(), TimerState::Idle);
        assert_eq!(timer.stop(t0 + ms(13_000)), None);
    }

    #[test]
    fn hold_notifications_are_ignored_while_running() {
        let t0 = Instant::now();
        let mut timer = Timer::new(HOLD);
        timer.hold_started(t0);
        timer.hold_released(t0 + ms(400));
        let running = timer.state();

        timer.hold_started(t0 + ms(500));
        timer.hold_released(t0 + ms(900));
        timer.tick(t0 + ms(1000));
        timer.cancel_hold();

        assert_eq!(timer.state(), running);
    }

    #[test]
    fn cancelling_a_hold_returns_to_idle() {
        let t0 = Instant::now();
        let mut timer = Timer::new(HOLD);

        timer.hold_started(t0);
        timer.tick(t0 + ms(400));
        timer.cancel_hold();
        timer.hold_released(t0 + ms(500));

        assert_eq!(timer.state(), TimerState::Idle);
    }
}
