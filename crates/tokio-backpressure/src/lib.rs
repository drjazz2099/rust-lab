use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::timeout;

#[derive(Debug, Clone)]
pub struct Job {
    pub id: usize,
    pub work_ms: u64,
}

#[derive(Debug, Clone)]
pub struct PipelineConfig {
    pub total_jobs: usize,
    pub channel_capacity: usize,
    pub workers: usize,
    pub job_timeout_ms: u64,
    pub produce_interval_ms: u64,
    pub normal_work_ms: u64,
    pub slow_job_every: Option<usize>,
    pub slow_work_ms: u64,
    pub cancel_after_jobs: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct PipelineReport {
    pub enqueued: usize,
    pub completed: usize,
    pub timed_out: usize,
    pub cancelled_before_enqueue: usize,
    pub max_send_wait_ms: u64,
    pub total_send_wait_ms: u64,
    pub elapsed_ms: u64,
}

/// Runs a bounded fan-out pipeline measuring producer backpressure, timeout isolation,
/// and cooperative drain on shutdown.
pub async fn run_pipeline(cfg: PipelineConfig) -> PipelineReport {
    let started = Instant::now();
    let (tx, rx) = mpsc::channel::<Job>(cfg.channel_capacity.max(1));
    let rx = Arc::new(tokio::sync::Mutex::new(rx));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let completed = Arc::new(AtomicUsize::new(0));
    let timed_out = Arc::new(AtomicUsize::new(0));
    let mut workers = JoinSet::new();

    for _ in 0..cfg.workers.max(1) {
        let rx = Arc::clone(&rx);
        let completed = Arc::clone(&completed);
        let timed_out = Arc::clone(&timed_out);
        let job_timeout = Duration::from_millis(cfg.job_timeout_ms);

        workers.spawn(async move {
            loop {
                // Workers drain every item already accepted into the channel before exiting.
                let next_job = {
                    let mut guard = rx.lock().await;
                    guard.recv().await
                };

                let Some(job) = next_job else {
                    break;
                };

                let result = timeout(job_timeout, tokio::time::sleep(Duration::from_millis(job.work_ms))).await;
                match result {
                    Ok(()) => {
                        completed.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(_) => {
                        timed_out.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
        });
    }

    let mut enqueued = 0usize;
    let mut cancelled_before_enqueue = 0usize;
    let mut total_send_wait_ms = 0u64;
    let mut max_send_wait_ms = 0u64;
    let mut producer_shutdown = shutdown_rx.clone();

    for id in 1..=cfg.total_jobs {
        if cfg.cancel_after_jobs == Some(enqueued) {
            let _ = shutdown_tx.send(true);
        }

        if *producer_shutdown.borrow() {
            cancelled_before_enqueue = cfg.total_jobs - enqueued;
            break;
        }

        let work_ms = match cfg.slow_job_every {
            Some(n) if n > 0 && id % n == 0 => cfg.slow_work_ms,
            _ => cfg.normal_work_ms,
        };

        let send_started = Instant::now();
        tokio::select! {
            res = tx.send(Job { id, work_ms }) => {
                if res.is_err() {
                    cancelled_before_enqueue = cfg.total_jobs - enqueued;
                    break;
                }
                let waited = send_started.elapsed().as_millis() as u64;
                total_send_wait_ms += waited;
                if waited > max_send_wait_ms {
                    max_send_wait_ms = waited;
                }
                enqueued += 1;
            }
            _ = producer_shutdown.changed() => {
                if *producer_shutdown.borrow() {
                    cancelled_before_enqueue = cfg.total_jobs - enqueued;
                    break;
                }
            }
        }

        if cfg.produce_interval_ms > 0 {
            tokio::time::sleep(Duration::from_millis(cfg.produce_interval_ms)).await;
        }
    }

    // Dropping the sender signals workers to finish draining queued work and exit cleanly.
    drop(tx);
    while workers.join_next().await.is_some() {}

    PipelineReport {
        enqueued,
        completed: completed.load(Ordering::Relaxed),
        timed_out: timed_out.load(Ordering::Relaxed),
        cancelled_before_enqueue,
        max_send_wait_ms,
        total_send_wait_ms,
        elapsed_ms: started.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_channel_applies_real_backpressure() {
        let report = run_pipeline(PipelineConfig {
            total_jobs: 12,
            channel_capacity: 2,
            workers: 2,
            job_timeout_ms: 200,
            produce_interval_ms: 0,
            normal_work_ms: 30,
            slow_job_every: None,
            slow_work_ms: 0,
            cancel_after_jobs: None,
        })
        .await;

        assert_eq!(report.enqueued, 12);
        assert_eq!(report.completed, 12);
        assert_eq!(report.timed_out, 0);
        assert!(
            report.total_send_wait_ms >= 30,
            "expected producer to wait under backpressure, got {}ms",
            report.total_send_wait_ms
        );
    }

    #[tokio::test]
    async fn slow_jobs_time_out_without_stalling_healthy_work() {
        let report = run_pipeline(PipelineConfig {
            total_jobs: 8,
            channel_capacity: 4,
            workers: 4,
            job_timeout_ms: 40,
            produce_interval_ms: 0,
            normal_work_ms: 10,
            slow_job_every: Some(4),
            slow_work_ms: 250,
            cancel_after_jobs: None,
        })
        .await;

        assert_eq!(report.enqueued, 8);
        assert_eq!(report.timed_out, 2);
        assert_eq!(report.completed, 6);
    }

    #[tokio::test]
    async fn graceful_shutdown_drains_all_accepted_jobs() {
        let report = run_pipeline(PipelineConfig {
            total_jobs: 20,
            channel_capacity: 4,
            workers: 2,
            job_timeout_ms: 200,
            produce_interval_ms: 0,
            normal_work_ms: 15,
            slow_job_every: None,
            slow_work_ms: 0,
            cancel_after_jobs: Some(6),
        })
        .await;

        assert_eq!(report.enqueued, 6);
        assert_eq!(report.cancelled_before_enqueue, 14);
        assert_eq!(report.completed + report.timed_out, report.enqueued);
    }
}
