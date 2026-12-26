//! Reads many files at once.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use crate::progress::{Monitor, Phase};

/// Enough to keep a solid-state drive busy without thrashing a spinning one.
const WORKERS: usize = 4;

/// Runs `work` on every item and returns the results in order, or `None` when
/// cancelled. `tools` makes whatever one worker reuses between items.
///
/// Photo decoders can panic on a damaged file. That file gets the default
/// result, so one bad photo can't stop a whole library.
pub fn map<Item: Sync, Tools, Out: Send + Default>(
    items: &[Item],
    phase: Phase,
    monitor: &Monitor,
    tools: impl Fn() -> Tools + Sync,
    work: impl Fn(&mut Tools, &Item) -> Out + Sync,
) -> Option<Vec<Out>> {
    let next = AtomicUsize::new(0);
    let finished = Mutex::new(Vec::with_capacity(items.len()));
    thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| {
                let mut own_tools = tools();
                while !monitor.is_cancelled() {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(index) else { return };
                    let attempt = catch_unwind(AssertUnwindSafe(|| work(&mut own_tools, item)));
                    let out = attempt.unwrap_or_else(|_| {
                        own_tools = tools();
                        Out::default()
                    });
                    let Ok(mut finished) = finished.lock() else { return };
                    finished.push((index, out));
                    monitor.report(phase, finished.len(), Some(items.len()));
                }
            });
        }
    });
    let mut finished = finished.into_inner().ok()?;
    if finished.len() < items.len() {
        return None;
    }
    finished.sort_unstable_by_key(|(index, _)| *index);
    Some(finished.into_iter().map(|(_, out)| out).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn keeps_order_survives_panics_and_cancels() {
        let cancelled = AtomicBool::new(false);
        let monitor = Monitor { report: &|_| {}, cancelled: &cancelled };
        let run = |monitor: &Monitor| {
            map(
                &[1, 2, 3, 4, 5],
                Phase::Dating,
                monitor,
                || (),
                |(), n| {
                    assert!(*n != 3, "damaged file");
                    n * 10
                },
            )
        };
        assert_eq!(run(&monitor), Some(vec![10, 20, 0, 40, 50]));
        cancelled.store(true, Ordering::Relaxed);
        assert_eq!(run(&monitor), None);
    }
}
