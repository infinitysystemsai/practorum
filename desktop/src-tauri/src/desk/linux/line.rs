// A connection: it is made on a thread of its own and then kept, so nobody waits longer for it than its clock says, and who
// only wants to know whether there is one hears it at once.

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::lock;
use super::read::{is_over, Clock, Miss};

/// One that could not be made is tried again after this long; one that hangs is given up after this long.
const AGAIN: Duration = Duration::from_secs(5);
const HUNG: Duration = Duration::from_secs(30);

struct State<T> {
    kept: Option<Arc<T>>,
    began: Option<Instant>,
    busy: bool,
    /// It was tried, and there was none.
    none: bool,
}

pub struct Line<T>(Arc<(Mutex<State<T>>, Condvar)>);

impl<T> Default for Line<T> {
    fn default() -> Self {
        Line(Arc::new((Mutex::new(State { kept: None, began: None, busy: false, none: false }), Condvar::new())))
    }
}

impl<T> Clone for Line<T> {
    fn clone(&self) -> Self {
        Line(self.0.clone())
    }
}

impl<T: Send + Sync + 'static> Line<T> {
    fn begin(&self, alive: fn(&T) -> bool, make: impl FnOnce() -> Option<T> + Send + 'static) -> MutexGuard<'_, State<T>> {
        let mut s = lock(&self.0.0);
        if s.kept.as_ref().is_some_and(|k| !alive(k)) {
            (s.kept, s.began, s.none) = (None, None, false);
        }
        if s.kept.is_none() && s.began.is_none_or(|t| t.elapsed() > if s.busy { HUNG } else { AGAIN }) {
            (s.busy, s.began) = (true, Some(Instant::now()));
            let me = self.0.clone();
            std::thread::spawn(move || {
                let made = make().map(Arc::new);
                let mut s = lock(&me.0);
                (s.busy, s.none) = (false, made.is_none());
                s.kept = made;
                me.1.notify_all();
            });
        }
        s
    }

    pub fn get(&self, clock: &Clock, alive: fn(&T) -> bool, make: impl FnOnce() -> Option<T> + Send + 'static) -> Result<Arc<T>, Miss> {
        let mut s = self.begin(alive, make);
        loop {
            if let Some(k) = &s.kept {
                return Ok(k.clone());
            }
            if !s.busy {
                return Err(Miss::NoAnswer);
            }
            if let Some(m) = is_over(clock) {
                return Err(m);
            }
            s = self.0.1.wait_timeout(s, clock.left().min(Duration::from_millis(50))).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Whether there is one. Only the first time this waits; later it is tried again beside the answer.
    pub fn there(&self, clock: &Clock, alive: fn(&T) -> bool, make: impl FnOnce() -> Option<T> + Send + 'static) -> bool {
        let s = self.begin(alive, make);
        if s.none {
            return false;
        }
        drop(s);
        let there = self.get(clock, alive, || None).is_ok();
        let mut s = lock(&self.0.0);
        // the next one does not wait again for one that hangs
        s.none = !there && s.kept.is_none();
        there
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::thread::sleep;

    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn nobody_waits_longer_than_the_clock_or_a_stop() {
        let (line, ended) = (Line::<u32>::default(), AtomicBool::new(false));
        let slow = || { sleep(MS(700)); Some(7) };
        let t = Instant::now();
        assert_eq!(line.get(&Clock::new(MS(200), &ended), |_| true, slow), Err(Miss::NoAnswer));
        assert!(t.elapsed() < MS(450), "{:?}", t.elapsed());   // the clock (200 ms), not the slow answer (700 ms)
        // each wait timed from its own start: many tests run beside this one
        let t = Instant::now();
        std::thread::scope(|s| {
            s.spawn(|| { sleep(MS(100)); ended.store(true, Relaxed) });
            assert_eq!(line.get(&Clock::new(MS(5000), &ended), |_| true, || panic!("one is on its way")), Err(Miss::Stopped));
        });
        assert!(t.elapsed() < MS(450), "{:?}", t.elapsed());   // the stop (100 ms), not the clock (5 s) nor the answer still on its way
        ended.store(false, Relaxed);
        assert_eq!(line.get(&Clock::new(MS(5000), &ended), |_| true, || panic!("one is on its way")).as_deref(), Ok(&7));
        // it broke: a new one
        assert_eq!(line.get(&Clock::new(MS(5000), &ended), |n| *n != 7, || Some(8)).as_deref(), Ok(&8));
    }

    #[test]
    fn whether_there_is_one_is_known_at_once_after_the_first_time() {
        let (line, ended) = (Line::<u32>::default(), AtomicBool::new(false));
        let clock = || Clock::new(MS(2000), &ended);
        assert!(!line.there(&clock(), |_| true, || { sleep(MS(50)); None }));
        lock(&line.0.0).began = Some(Instant::now().checked_sub(AGAIN + AGAIN).unwrap());
        let t = Instant::now();
        assert!(!line.there(&clock(), |_| true, || { sleep(MS(300)); Some(1) }), "the last answer, while it is tried again");
        assert!(t.elapsed() < MS(100));
        sleep(MS(600));
        assert!(line.there(&clock(), |_| true, || panic!("there is one")));
        // one that hangs is waited for once
        let line = Line::<u32>::default();
        let t = Instant::now();
        for _ in 0..5 {
            assert!(!line.there(&Clock::new(MS(200), &ended), |_| true, || { sleep(MS(700)); Some(1) }));
        }
        assert!(t.elapsed() < MS(400));
        sleep(MS(800));
        assert!(line.there(&clock(), |_| true, || panic!("there is one")));
    }
}
