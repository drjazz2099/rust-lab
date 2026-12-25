use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio_retry_fanout::{fanout_with_retry, CircuitBreaker};

#[tokio::main]
async fn main() {
    let breaker = Arc::new(CircuitBreaker::new(4));
    let (_tx, rx) = watch::channel(false);
    let work = Arc::new(|id: usize, attempt: u32| async move {
        if id % 3 == 0 && attempt == 1 {
            Err(())
        } else {
            Ok(())
        }
    });

    let results = fanout_with_retry(
        (1..=6).collect(),
        2,
        2,
        Duration::from_millis(10),
        Duration::from_millis(50),
        breaker,
        rx,
        work,
    )
    .await;

    for outcome in results {
        println!("{outcome:?}");
    }
}
