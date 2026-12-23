//! Single-thread executors: one for screen capture + input + image work, one for UI Automation.
//! Capture and UIA therefore run in parallel, and each keeps its thread affinity (DXGI / COM).

use std::sync::mpsc;
use std::thread;
use tokio::sync::oneshot;

type Job = Box<dyn FnOnce() + Send + 'static>;

pub struct Worker {
    tx: parking_lot::Mutex<Option<mpsc::Sender<Job>>>,
    name: String,
}

impl Worker {
    pub fn new(name: &str) -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let n = name.to_string();
        let _ = thread::Builder::new().name(n.clone()).spawn(move || {
            while let Ok(job) = rx.recv() {
                // a panicking job must not kill the worker
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            }
        });
        Worker { tx: parking_lot::Mutex::new(Some(tx)), name: n }
    }

    /// Run `f` on the worker thread and await its result.
    pub async fn run<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> anyhow::Result<T> {
        let (otx, orx) = oneshot::channel();
        let job: Job = Box::new(move || {
            let _ = otx.send(f());
        });
        {
            let g = self.tx.lock();
            let tx = g.as_ref().ok_or_else(|| anyhow::anyhow!("worker {} is shut down", self.name))?;
            tx.send(job).map_err(|_| anyhow::anyhow!("worker {} is gone", self.name))?;
        }
        orx.await.map_err(|_| anyhow::anyhow!("worker {}: job panicked", self.name))
    }

    pub fn shutdown(&self) {
        self.tx.lock().take();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn runs_jobs_in_parallel_workers() {
        let a = Worker::new("a");
        let b = Worker::new("b");
        let t0 = std::time::Instant::now();
        let (x, y) = tokio::join!(
            a.run(|| {
                std::thread::sleep(std::time::Duration::from_millis(250));
                1
            }),
            b.run(|| {
                std::thread::sleep(std::time::Duration::from_millis(250));
                2
            })
        );
        assert_eq!((x.unwrap(), y.unwrap()), (1, 2));
        assert!(t0.elapsed().as_millis() < 480, "one after the other: {:?}", t0.elapsed());
        let r = a.run(|| -> i32 { panic!("boom") }).await;
        assert!(r.is_err());
        assert_eq!(a.run(|| 3).await.unwrap(), 3);
    }
}
