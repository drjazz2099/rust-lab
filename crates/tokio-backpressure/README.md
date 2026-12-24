# 01: Tokio Backpressure, Timeout Isolation, and Graceful Shutdown

## Why I Tested This
Most async pipelines fail in production in one of two ways: unbounded queues quietly eat memory when a downstream API slows down, or shutdown signals cancel in-flight workers mid-write.

## What Surprised Me
- With `cap=32`, the producer finishes immediately (`total_send_wait_ms: 0`), which hides slowness until memory grows or callers time out far upstream.
- With `cap=2`, `tx.send().await` pushes latency right back to the producer without extra code.
- Separating the shutdown signal (`watch::Sender<bool>`) from closing `tx` (`drop(tx)`) makes graceful draining trivial: stop accepting new jobs immediately, then let workers drain what was already accepted.

## Production Takeaway
Comparing this to Node.js event loops or .NET `System.Threading.Channels`: Tokio's `mpsc::channel(capacity)` gives explicit, typed backpressure out of the box, and wrapping individual units of work in `tokio::time::timeout` keeps one slow downstream call from starving the whole pool.

## Run
```bash
cargo run -p tokio-backpressure
cargo test -p tokio-backpressure
```
