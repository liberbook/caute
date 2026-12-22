//! One background thread that runs use cases in the order they were asked for,
//! so the user interface never waits for the chat core.

use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::thread::JoinHandle;

type Job = Box<dyn FnOnce() + Send>;

/// A queue of jobs run one after another on its own thread.
pub struct Worker {
    jobs: Mutex<Option<Sender<Job>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Worker").finish_non_exhaustive()
    }
}

impl Worker {
    pub fn spawn(name: &str) -> Self {
        let (jobs, queue) = channel::<Job>();
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                for job in queue {
                    job();
                }
            })
            .expect("the system can start a thread");
        Self { jobs: Mutex::new(Some(jobs)), thread: Mutex::new(Some(thread)) }
    }

    /// Queues a job. Jobs queued after [`Worker::finish`] are dropped.
    pub fn submit(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(jobs) = self.jobs.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            let _ = jobs.send(Box::new(job));
        }
    }

    /// Runs what is queued, then stops the thread and waits for it.
    pub fn finish(&self) {
        drop(self.jobs.lock().unwrap_or_else(|p| p.into_inner()).take());
        if let Some(thread) = self.thread.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::Worker;
    use std::sync::{Arc, Mutex};

    #[test]
    fn jobs_run_in_order_and_finish_waits_for_them() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let worker = Worker::spawn("test");
        for n in 0..5 {
            let seen = Arc::clone(&seen);
            worker.submit(move || seen.lock().unwrap().push(n));
        }
        worker.finish();
        assert_eq!(*seen.lock().unwrap(), [0, 1, 2, 3, 4]);
        worker.submit(|| panic!("not run after finish"));
    }
}
