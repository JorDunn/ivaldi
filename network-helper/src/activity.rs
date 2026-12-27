//! When the helper may exit: after some idle time, or at once after a call that brought a
//! key into its memory.

use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, sleep_until};

#[derive(Clone)]
pub struct Activity(watch::Sender<Now>);

#[derive(Clone, Copy)]
struct Now {
    calls: usize,
    /// When the last call began or ended.
    since: Instant,
    exit_soon: bool,
}

/// A call that has not been answered yet.
pub struct Call(Activity);

impl Default for Activity {
    fn default() -> Self {
        Self(watch::Sender::new(Now {
            calls: 0,
            since: Instant::now(),
            exit_soon: false,
        }))
    }
}

impl Activity {
    pub fn begin(&self) -> Call {
        self.0.send_modify(|now| {
            now.calls += 1;
            now.since = Instant::now();
        });
        Call(self.clone())
    }

    /// Lets the helper exit as soon as no call is open.
    pub fn exit_soon(&self) {
        self.0.send_modify(|now| now.exit_soon = true);
    }

    /// Waits until the helper may exit.
    pub async fn finished(&self, idle: Duration) {
        let mut changes = self.0.subscribe();
        loop {
            let now = *changes.borrow_and_update();
            let end = if now.exit_soon {
                now.since
            } else {
                now.since + idle
            };
            if now.calls == 0 && end <= Instant::now() {
                return;
            }
            tokio::select! {
                // The sender lives as long as `self`, so this never fails.
                _ = changes.changed() => {}
                () = sleep_until(end), if now.calls == 0 => {}
            }
        }
    }

    /// Waits until no call is open.
    pub async fn quiet(&self) {
        let _ = self.0.subscribe().wait_for(|now| now.calls == 0).await;
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.0.0.send_modify(|now| {
            now.calls -= 1;
            now.since = Instant::now();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Duration = Duration::from_secs(60);

    async fn waited(activity: &Activity) -> Duration {
        let start = Instant::now();
        activity.finished(IDLE).await;
        start.elapsed()
    }

    #[tokio::test(start_paused = true)]
    async fn the_idle_time_starts_again_after_each_call() {
        let activity = Activity::default();
        tokio::time::sleep(Duration::from_secs(50)).await;
        drop(activity.begin());
        assert!(waited(&activity).await >= IDLE);
    }

    #[tokio::test(start_paused = true)]
    async fn an_open_call_keeps_the_helper_running() {
        let activity = Activity::default();
        let call = activity.begin();
        activity.exit_soon();
        let other = activity.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(300)).await;
            drop(call);
            drop(other);
        });
        let waited = waited(&activity).await;
        assert!(waited >= Duration::from_secs(300) && waited < Duration::from_secs(301));
    }

    #[tokio::test(start_paused = true)]
    async fn an_early_exit_does_not_wait() {
        let activity = Activity::default();
        activity.exit_soon();
        assert!(waited(&activity).await < Duration::from_secs(1));
    }
}
