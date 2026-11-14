//! A periodic tick, for the watchdog's heartbeat. Windows has no timerfd: tokio's interval.

use std::time::Duration;

/// Ticks every `period`, starting one `period` from now. Create it inside the runtime.
pub struct Ticker(tokio::time::Interval);

impl Ticker {
    pub fn new(period: Duration) -> Self {
        let period = period.max(Duration::from_millis(1));
        let mut i = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        i.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        Self(i)
    }

    /// Waits for the next tick. A tick missed while the task ran elsewhere is not made up.
    pub async fn tick(&mut self) {
        self.0.tick().await;
    }
}
