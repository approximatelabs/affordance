//! Threads that are kept between the pieces of work they do.
use super::host::{lock, wait, wait_timeout};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce() + Send>;

/// Threads running boxed jobs. The first is there from the start; another is started when a job
/// finds none idle, up to `most`. They stay until the pool is dropped.
pub(super) struct Pool {
    name: String,
    most: usize,
    shared: Arc<PoolState>,
}

#[derive(Default)]
struct PoolState {
    jobs: Mutex<Jobs>,
    /// A job was queued, or the pool dropped.
    work: Condvar,
    /// The last job running has ended.
    quiet: Condvar,
}

#[derive(Default)]
struct Jobs {
    queued: VecDeque<Job>,
    threads: usize,
    /// Threads waiting for a job.
    idle: usize,
    running: usize,
    /// `settle` waits for the last one running to end.
    settling: bool,
    dropped: bool,
}

impl Pool {
    pub(super) fn new(most: usize, name: &str) -> Pool {
        let pool = Pool {
            name: name.to_string(),
            most: most.max(1),
            shared: Default::default(),
        };
        lock(&pool.shared.jobs).threads = 1;
        pool.start(0).expect("spawn pool thread");
        pool
    }
    fn start(&self, i: usize) -> std::io::Result<()> {
        let shared = self.shared.clone();
        std::thread::Builder::new()
            .name(format!("{}-{i}", self.name))
            .spawn(move || shared.serve())
            .map(drop)
    }
    pub(super) fn submit(&self, job: Job) {
        let mut jobs = lock(&self.shared.jobs);
        jobs.queued.push_back(job);
        if jobs.queued.len() <= jobs.idle {
            drop(jobs);
            return self.shared.work.notify_one();
        }
        if jobs.threads == self.most {
            return;
        }
        let i = jobs.threads;
        jobs.threads += 1;
        drop(jobs);
        // Out of threads: the job waits for one of those the pool has.
        if self.start(i).is_err() {
            lock(&self.shared.jobs).threads -= 1;
        }
    }
    /// Wait until no job is running, at most `limit`.
    pub(super) fn settle(&self, limit: Duration) {
        let until = Instant::now() + limit;
        let mut jobs = lock(&self.shared.jobs);
        jobs.settling = true;
        while jobs.running > 0 {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            jobs = wait_timeout(&self.shared.quiet, jobs, left).0;
        }
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        lock(&self.shared.jobs).dropped = true;
        self.shared.work.notify_all();
    }
}

impl PoolState {
    /// One thread's work: the jobs queued, one after another, until the pool is gone and none is left.
    fn serve(&self) {
        let mut jobs = lock(&self.jobs);
        loop {
            let Some(job) = jobs.queued.pop_front() else {
                if jobs.dropped {
                    return;
                }
                jobs.idle += 1;
                jobs = wait(&self.work, jobs);
                jobs.idle -= 1;
                continue;
            };
            jobs.running += 1;
            drop(jobs);
            // A job that panics loses its own work only: the thread serves the next one.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            jobs = lock(&self.jobs);
            jobs.running -= 1;
            if jobs.running == 0 && jobs.settling {
                self.quiet.notify_all();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// A pool starts a thread for a job only when it finds none idle, up to its most; a job past
    /// that waits for one of them. A job that panics leaves its thread to the next.
    #[test]
    fn a_pool_starts_threads_as_jobs_need_them() {
        let pool = Pool::new(3, "pool-test");
        let threads = || lock(&pool.shared.jobs).threads;
        let idle = |n: usize| {
            let until = Instant::now() + Duration::from_secs(20);
            while lock(&pool.shared.jobs).idle != n {
                assert!(Instant::now() < until, "{n} idle threads");
                std::thread::yield_now();
            }
        };
        let limit = Duration::from_secs(20);
        let (started, starts) = channel();
        idle(1);
        for i in 0..20 {
            let started = started.clone();
            pool.submit(Box::new(move || {
                started.send(i).unwrap();
                panic!("a job's own panic");
            }));
            assert_eq!(starts.recv_timeout(limit).unwrap(), i);
            idle(1);
        }
        assert_eq!(threads(), 1, "one job at a time needs one thread");
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        for i in 0..4 {
            let (started, gate) = (started.clone(), gate.clone());
            pool.submit(Box::new(move || {
                started.send(i).unwrap();
                let mut open = lock(&gate.0);
                while !*open {
                    open = wait(&gate.1, open);
                }
            }));
        }
        let mut first: Vec<i32> = (0..3).map(|_| starts.recv_timeout(limit).unwrap()).collect();
        first.sort_unstable();
        assert_eq!((first, threads()), (vec![0, 1, 2], 3));
        assert!(starts.try_recv().is_err(), "the fourth waits for a thread");
        pool.settle(Duration::from_millis(1));
        assert_eq!(
            lock(&pool.shared.jobs).running,
            3,
            "settling waits no longer than its limit"
        );
        *lock(&gate.0) = true;
        gate.1.notify_all();
        assert_eq!(starts.recv_timeout(limit).unwrap(), 3);
        pool.settle(limit);
        assert_eq!(lock(&pool.shared.jobs).running, 0);
        assert_eq!(threads(), 3, "the pool keeps the threads it has");
    }
}
