//! V3.0 (T2, `BOGDY_FG_WORKER`, aggressive level): a line of jobs one thread
//! runs in order, and the point where the title's next present waits until
//! every job handed before it has run ([`Worker::settle`]). The frame
//! generation side's use of it is in [`super::present`].

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct Line<J> {
    queue: VecDeque<J>,
    sent: u64,
    done: u64,
}

/// Jobs in the order they were sent, with the counts of sent and done.
pub(super) struct Worker<J> {
    line: Mutex<Line<J>>,
    given: Condvar,
    ran: Condvar,
}

impl<J> Worker<J> {
    pub(super) const fn new() -> Self {
        Worker { line: Mutex::new(Line { queue: VecDeque::new(), sent: 0, done: 0 }), given: Condvar::new(), ran: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, Line<J>> {
        self.line.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hands `job` to the thread, behind every job sent before.
    pub(super) fn send(&self, job: J) {
        let mut line = self.lock();
        line.queue.push_back(job);
        line.sent += 1;
        drop(line);
        self.given.notify_one();
    }

    /// Waits until every job sent so far has run; how long it waited.
    pub(super) fn settle(&self) -> Duration {
        let began = Instant::now();
        let mut line = self.lock();
        let target = line.sent;
        while line.done < target {
            line = self.ran.wait(line).unwrap_or_else(|e| e.into_inner());
        }
        began.elapsed()
    }

    /// On the thread: the next job, waiting for one.
    pub(super) fn next(&self) -> J {
        let mut line = self.lock();
        loop {
            if let Some(job) = line.queue.pop_front() {
                return job;
            }
            line = self.given.wait(line).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// On the thread: the job [`Worker::next`] gave has run.
    pub(super) fn finished(&self) {
        self.lock().done += 1;
        self.ran.notify_all();
    }

    /// Whether every job sent has run.
    #[cfg(test)]
    fn idle(&self) -> bool {
        let line = self.lock();
        line.done == line.sent && line.queue.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::Worker;
    use std::sync::{Arc, Mutex};

    /// Jobs run in the order sent, and a settle returns only once every job
    /// sent before it has run, however slow the jobs are.
    #[test]
    fn should_run_jobs_in_order_and_settle_only_after_all_sent_ran() {
        static LINE: Worker<Box<dyn FnOnce() + Send>> = Worker::new();
        std::thread::spawn(|| {
            loop {
                let job = LINE.next();
                job();
                LINE.finished();
            }
        });
        let seen = Arc::new(Mutex::new(Vec::new()));
        for round in 0..20u32 {
            for i in 0..5u32 {
                let seen = Arc::clone(&seen);
                let n = round * 5 + i;
                LINE.send(Box::new(move || {
                    if n % 7 == 0 {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    seen.lock().unwrap().push(n);
                }));
            }
            LINE.settle();
            assert_eq!(seen.lock().unwrap().len() as u32, (round + 1) * 5, "a settle waits for every job sent");
            assert!(LINE.idle());
        }
        assert_eq!(*seen.lock().unwrap(), (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn should_not_wait_to_settle_with_nothing_sent() {
        let line: Worker<u32> = Worker::new();
        assert!(line.settle() < std::time::Duration::from_millis(50));
    }
}
