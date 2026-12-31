// SPDX-License-Identifier: MIT
//! Decides when positions may be saved and when they must be restored. While monitors come and go Windows shuffles the
//! windows around: saving that state would replace the good one.

/// Why nobody is looking at the screen. Monitors are switched off then, and windows get moved.
#[derive(Debug, Clone, Copy)]
pub enum Away {
    Locked = 1,
    Disconnected = 2,
    Asleep = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snapshot {
    Save,
    Wait,
    /// The displays are not the ones we know, although nobody has told us yet.
    DisplaysChanged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Nothing,
    Restore,
    /// A display setup without remembered positions.
    New,
    /// Remembered, but restoring is up to the user.
    Offer,
}

#[derive(Debug, Default)]
pub struct Guard {
    /// The display setup the last saved positions belong to.
    topology: String,
    settling: bool,
    /// Displays changed since windows were last known to be in place — also when they are back to what they were: a
    /// monitor that slept for a second is enough to lose all positions.
    changed: bool,
    away: u8,
    /// Remembered positions wait to be restored by hand; saving would replace them.
    offered: bool,
}

impl Guard {
    pub fn new(topology: &str) -> Guard {
        Guard { topology: topology.to_string(), ..Default::default() }
    }

    pub fn topology(&self) -> &str {
        &self.topology
    }

    pub fn displays_changed(&mut self) {
        self.settling = true;
        self.changed = true;
    }

    pub fn left(&mut self, why: Away) {
        self.away |= why as u8;
    }

    /// Unlocked, connected again or awake: look at the displays once they have settled.
    pub fn back(&mut self, why: Away) {
        self.away &= !(why as u8);
        self.settling = true;
    }

    /// The user moved a window: the way it is now is meant to be.
    pub fn user_moved(&mut self) {
        self.away = 0;
        self.offered = false;
    }

    pub fn restored(&mut self) {
        self.offered = false;
    }

    /// `now` is the current display setup (empty: Windows does not say).
    pub fn may_save(&self, now: &str) -> Snapshot {
        if self.settling || self.away != 0 || self.offered || now.is_empty() {
            Snapshot::Wait
        } else if now != self.topology {
            Snapshot::DisplaysChanged
        } else {
            Snapshot::Save
        }
    }

    /// The displays have not changed for a moment.
    pub fn settled(&mut self, now: &str, auto_restore: bool, remembered: impl FnOnce(&str) -> bool) -> Settled {
        if self.away != 0 || now.is_empty() {
            return Settled::Nothing; // `back` or the next change of the displays starts this again
        }
        self.settling = false;
        if !std::mem::take(&mut self.changed) && now == self.topology {
            return Settled::Nothing;
        }
        self.topology = now.to_string();
        self.offered = false;
        match (remembered(now), auto_restore) {
            (false, _) => Settled::New,
            (true, true) => Settled::Restore,
            (true, false) => {
                self.offered = true;
                Settled::Offer
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOWN: fn(&str) -> bool = |t| t != "new";

    #[test]
    fn docking_restores() {
        let mut g = Guard::new("laptop");
        assert_eq!(g.may_save("laptop"), Snapshot::Save);
        g.displays_changed();
        assert_eq!(g.may_save("desk"), Snapshot::Wait);
        assert_eq!(g.settled("desk", true, KNOWN), Settled::Restore);
        assert_eq!(g.may_save("desk"), Snapshot::Save);
        g.displays_changed();
        assert_eq!(g.settled("new", true, KNOWN), Settled::New);
    }

    #[test]
    fn a_monitor_that_was_gone_for_a_second() {
        let mut g = Guard::new("desk");
        g.displays_changed(); // gone: windows pushed together
        g.displays_changed(); // back, before anything has settled
        assert_eq!(g.may_save("desk"), Snapshot::Wait);
        assert_eq!(g.settled("desk", true, KNOWN), Settled::Restore);
    }

    #[test]
    fn a_change_nobody_announced_yet() {
        let mut g = Guard::new("desk");
        // Windows were pushed around and the timer for saving fires before WM_DISPLAYCHANGE arrives.
        assert_eq!(g.may_save("laptop"), Snapshot::DisplaysChanged);
        g.displays_changed();
        assert_eq!(g.settled("laptop", true, KNOWN), Settled::Restore);
    }

    #[test]
    fn nothing_is_saved_behind_the_lock_screen() {
        let mut g = Guard::new("desk");
        g.left(Away::Locked);
        g.left(Away::Asleep);
        g.displays_changed();
        assert_eq!(g.settled("one", true, KNOWN), Settled::Nothing);
        assert_eq!(g.may_save("one"), Snapshot::Wait);
        g.back(Away::Asleep);
        g.displays_changed();
        assert_eq!(g.settled("desk", true, KNOWN), Settled::Nothing, "still locked");
        assert_eq!(g.may_save("desk"), Snapshot::Wait);
        g.back(Away::Locked);
        assert_eq!(g.settled("desk", true, KNOWN), Settled::Restore);
        assert_eq!(g.may_save("desk"), Snapshot::Save);
    }

    #[test]
    fn unlocking_alone_moves_nothing() {
        let mut g = Guard::new("desk");
        g.left(Away::Locked);
        g.back(Away::Locked);
        assert_eq!(g.may_save("desk"), Snapshot::Wait);
        assert_eq!(g.settled("desk", true, KNOWN), Settled::Nothing);
        assert_eq!(g.may_save("desk"), Snapshot::Save);
    }

    #[test]
    fn without_automatic_restoring_the_good_positions_are_kept() {
        let mut g = Guard::new("laptop");
        g.displays_changed();
        assert_eq!(g.settled("desk", false, KNOWN), Settled::Offer);
        assert_eq!(g.may_save("desk"), Snapshot::Wait, "saving now would replace what the user may want to restore");
        g.restored();
        assert_eq!(g.may_save("desk"), Snapshot::Save);
        g.displays_changed();
        assert_eq!(g.settled("laptop", false, KNOWN), Settled::Offer);
        g.user_moved();
        assert_eq!(g.may_save("laptop"), Snapshot::Save);
    }

    #[test]
    fn unknown_displays_are_no_setup() {
        let mut g = Guard::new("desk");
        assert_eq!(g.may_save(""), Snapshot::Wait);
        g.displays_changed();
        assert_eq!(g.settled("", true, KNOWN), Settled::Nothing);
        g.displays_changed();
        assert_eq!(g.settled("desk", true, KNOWN), Settled::Restore);
    }
}
