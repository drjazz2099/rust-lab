//! Resilient concurrent fan-out patterns built only on `tokio` primitives:
//! - Deterministic exponential backoff with bounded jitter
//! - Simple consecutive-failure circuit breaker
//! - Semaphore-bounded concurrency + cooperative `watch` cancellation

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{watch, Semaphore};

/// Computes exponential backoff with deterministic pseudo-jitter (`seed`) so tests stay repeatable.
pub fn backoff_with_jitter(base: Duration, attempt: u32, cap: Duration, seed: u64) -> Duration {
    let mult = 1u32.checked_shl(attempt.min(10)).unwrap_or(1024);
    let exp = base.saturating_mul(mult).min(cap);
    let jitter_pct = (seed.wrapping_mul(2654435761) % 31) as u32; // 0..=30%
    let added = exp.mul_f64(jitter_pct as f64 / 100.0);
    (exp + added).min(cap)
}

#[derive(Debug, Default)]
pub struct CircuitBreaker {
    threshold: usize,
    consecutive_failures: AtomicUsize,
}

impl CircuitBreaker {
    pub fn new(threshold: usize) -> Self {
        Self {
            threshold: threshold.max(1),
            consecutive_failures: AtomicUsize::new(0),
        }
    }

    pub fn is_open(&self) -> bool {
        self.consecutive_failures.load(Ordering::Acquire) >= self.threshold
    }

    pub fn record_success(&self) {
        self.consecutive_failures.store(0, Ordering::Release);
    }

    pub fn record_failure(&self) {
        self.consecutive_failures.fetch_add(1, Ordering::AcqRel);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallOutcome {
    Ok { id: usize, attempts: u32 },
    Failed { id: usize, attempts: u32 },
    CircuitOpen { id: usize },
    Cancelled { id: usize },
}

/// Runs `items` with at most `max_concurrency` in flight, respecting retries, breaker state, and cancellation.
pub async fn fanout_with_retry<F, Fut>(
    items: Vec<usize>,
    max_concurrency: usize,
    max_retries: u32,
    base_delay: Duration,
    cap_delay: Duration,
    breaker: Arc<CircuitBreaker>,
    cancel_rx: watch::Receiver<bool>,
    work: Arc<F>,
) -> Vec<CallOutcome>
where
    F: Fn(usize, u32) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<(), ()>> + Send,
{
    let sem = Arc::new(Semaphore::new(max_concurrency.max(1)));
    let mut handles = Vec::with_capacity(items.len());

    for id in items {
        let sem = Arc::clone(&sem);
        let breaker = Arc::clone(&breaker);
        let mut cancel_rx = cancel_rx.clone();
        let work = Arc::clone(&work);

        handles.push(tokio::spawn(async move {
            let _permit = match sem.acquire_owned().await {
                Ok(p) => p,
                Err(_) => return CallOutcome::Cancelled { id },
            };

            let mut attempt = 0;
            loop {
                if *cancel_rx.borrow() {
                    return CallOutcome::Cancelled { id };
                }
                if breaker.is_open() {
                    return CallOutcome::CircuitOpen { id };
                }

                attempt += 1;
                match work(id, attempt).await {
                    Ok(()) => {
                        breaker.record_success();
                        return CallOutcome::Ok { id, attempts: attempt };
                    }
                    Err(()) => {
                        breaker.record_failure();
                        if attempt > max_retries || breaker.is_open() {
                            return CallOutcome::Failed { id, attempts: attempt };
                        }
                        let delay = backoff_with_jitter(
                            base_delay,
                            attempt - 1,
                            cap_delay,
                            (id as u64).wrapping_mul(17).wrapping_add(attempt as u64),
                        );
                        tokio::select! {
                            _ = tokio::time::sleep(delay) => {}
                            _ = cancel_rx.changed() => {
                                if *cancel_rx.borrow() {
                                    return CallOutcome::Cancelled { id };
                                }
                            }
                        }
                    }
                }
            }
        }));
    }

    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        out.push(h.await.expect("task should not panic"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_respects_cap_and_is_deterministic() {
        let base = Duration::from_millis(20);
        let cap = Duration::from_millis(100);
        let d1 = backoff_with_jitter(base, 0, cap, 7);
        let d2 = backoff_with_jitter(base, 0, cap, 7);
        let d_hi = backoff_with_jitter(base, 10, cap, 99);
        assert_eq!(d1, d2);
        assert!(d1 >= base && d1 <= cap);
        assert_eq!(d_hi, cap);
    }

    #[tokio::test]
    async fn retries_transient_failure_and_recovers() {
        let breaker = Arc::new(CircuitBreaker::new(5));
        let (_tx, rx) = watch::channel(false);
        let work = Arc::new(|id: usize, attempt: u32| async move {
            if id == 2 && attempt < 3 {
                Err(())
            } else {
                Ok(())
            }
        });

        let outcomes = fanout_with_retry(
            vec![1, 2, 3],
            2,
            3,
            Duration::from_millis(2),
            Duration::from_millis(10),
            breaker,
            rx,
            work,
        )
        .await;

        assert!(outcomes.contains(&CallOutcome::Ok { id: 1, attempts: 1 }));
        assert!(outcomes.contains(&CallOutcome::Ok { id: 2, attempts: 3 }));
        assert!(outcomes.contains(&CallOutcome::Ok { id: 3, attempts: 1 }));
    }

    #[tokio::test]
    async fn opens_circuit_after_threshold_failures() {
        let breaker = Arc::new(CircuitBreaker::new(2));
        let (_tx, rx) = watch::channel(false);
        let work = Arc::new(|_id: usize, _attempt: u32| async { Err(()) });

        let outcomes = fanout_with_retry(
            vec![1, 2, 3, 4],
            1,
            2,
            Duration::from_millis(1),
            Duration::from_millis(5),
            breaker.clone(),
            rx,
            work,
        )
        .await;

        assert!(breaker.is_open());
        assert!(outcomes.iter().any(|o| matches!(o, CallOutcome::CircuitOpen { .. })));
    }
}
