use tokio_backpressure::{run_pipeline, PipelineConfig};

#[tokio::main]
async fn main() {
    let small_buffer = run_pipeline(PipelineConfig {
        total_jobs: 20,
        channel_capacity: 2,
        workers: 2,
        job_timeout_ms: 80,
        produce_interval_ms: 0,
        normal_work_ms: 20,
        slow_job_every: Some(7),
        slow_work_ms: 250,
        cancel_after_jobs: None,
    })
    .await;

    let large_buffer = run_pipeline(PipelineConfig {
        total_jobs: 20,
        channel_capacity: 32,
        workers: 2,
        job_timeout_ms: 80,
        produce_interval_ms: 0,
        normal_work_ms: 20,
        slow_job_every: Some(7),
        slow_work_ms: 250,
        cancel_after_jobs: None,
    })
    .await;

    println!("Tokio Bounded Channel Comparison (20 jobs, 2 workers, slow every 7th):");
    println!("  cap=2   -> {:?}", small_buffer);
    println!("  cap=32  -> {:?}", large_buffer);
}
