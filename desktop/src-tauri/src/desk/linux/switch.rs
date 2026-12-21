// The switch of the desktop that tells all apps to show their controls. It costs every app some work, and GNOME keeps it after the
// session, so who switched it on switches it off: after the last session, when the app quits, and after a crash at the next start.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::{sleep, spawn};
use std::time::Duration;

use super::lock;
use super::read::Bus;

#[derive(Default)]
struct On {
    by_us: bool,
    wanted: bool,
    trying: bool,
}

#[derive(Clone)]
pub struct Switch {
    bus: Arc<dyn Bus>,
    /// A file that is there while the switch is on by us.
    mark: Option<PathBuf>,
    // held while the switch is moved: one at a time
    on: Arc<Mutex<On>>,
    again: [Duration; 5],
}

impl Switch {
    /// Left on by a crash, it goes back beside this.
    pub fn new(bus: Arc<dyn Bus>, mark: Option<PathBuf>) -> Switch {
        Self::with(bus, mark, [1, 5, 30, 120, 600].map(Duration::from_secs))
    }

    fn with(bus: Arc<dyn Bus>, mark: Option<PathBuf>, again: [Duration; 5]) -> Switch {
        let by_us = mark.as_ref().is_some_and(|m| m.exists());
        let s = Switch { bus, mark, on: Arc::new(Mutex::new(On { by_us, ..On::default() })), again };
        if by_us {
            let s = s.clone();
            spawn(move || s.back(&mut lock(&s.on)));
        }
        s
    }

    pub fn on(&self) {
        let mut on = lock(&self.on);
        on.wanted = true;
        if self.bus.switched() != Some(false) {
            return;
        }
        // before it is on, or a crash in between leaves it on
        if let Some(m) = &self.mark {
            let _ = std::fs::write(m, "");
        }
        on.by_us = true;
        if !self.bus.switch(true) && self.bus.switched() == Some(false) {
            self.forget(&mut on);
        }
    }

    pub fn off(&self) {
        let mut on = lock(&self.on);
        on.wanted = false;
        self.back(&mut on);
    }

    fn forget(&self, on: &mut On) {
        on.by_us = false;
        if let Some(m) = &self.mark {
            let _ = std::fs::remove_file(m);
        }
    }

    // when it does not work, it is tried again for some minutes; after that, at the next start
    fn back(&self, on: &mut On) {
        if on.wanted || !on.by_us {
            return;
        }
        if self.bus.switch(false) {
            return self.forget(on);
        }
        if !std::mem::replace(&mut on.trying, true) {
            let s = self.clone();
            spawn(move || {
                for wait in s.again {
                    sleep(wait);
                    let mut on = lock(&s.on);
                    if !on.wanted && on.by_us && s.bus.switch(false) {
                        s.forget(&mut on);
                    }
                    if !on.by_us {
                        break;
                    }
                }
                lock(&s.on).trying = false;
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::desk;
    use super::*;

    const SOON: [Duration; 5] = [Duration::from_millis(20); 5];

    fn until(f: impl Fn() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            sleep(Duration::from_millis(10));
        }
        panic!("it did not come");
    }

    #[test]
    fn what_a_crash_left_on_goes_off_at_the_next_start() {
        let mark = std::env::temp_dir().join(format!("switch-mark-{}", std::process::id()));
        let (bus, ..) = desk();
        let s = Switch::with(bus.clone(), Some(mark.clone()), SOON);
        s.on();
        assert!(mark.exists());
        drop(s);   // no `off`
        Switch::with(bus.clone(), Some(mark.clone()), SOON);
        until(|| !mark.exists());
        assert_eq!(bus.st().switches, [true, false]);
        // with nothing left behind, nothing is touched, and a normal end takes the mark away
        let s = Switch::with(bus.clone(), Some(mark.clone()), SOON);
        sleep(Duration::from_millis(50));
        assert_eq!(bus.st().switches.len(), 2);
        s.on();
        s.off();
        assert!(!mark.exists());
        assert_eq!(bus.st().switches, [true, false, true, false]);
    }

    #[test]
    fn a_failed_switch_back_is_tried_again_while_nobody_wants_it_on() {
        let (bus, ..) = desk();
        let s = Switch::with(bus.clone(), None, SOON);
        s.on();
        bus.st().stuck = true;
        s.off();
        assert_eq!(bus.st().on, Some(true));
        // somebody wants it: the next tries leave it alone
        s.on();
        bus.st().stuck = false;
        sleep(Duration::from_millis(60));
        assert_eq!(bus.st().on, Some(true));
        s.off();
        assert_eq!(bus.st().on, Some(false));
        s.on();
        bus.st().stuck = true;
        s.off();
        bus.st().stuck = false;
        until(|| bus.st().on == Some(false));
    }
}
