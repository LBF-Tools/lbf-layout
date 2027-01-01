// SPDX-License-Identifier: MIT
//! The remembered layouts and their file.

use crate::wins::Entry;
use lbf_core::settings as cfg;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Every projector and every game resolution is a display setup: the ones not seen for longest are forgotten.
const MAX_AUTOMATIC: usize = 40;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    /// Empty for the automatic layout of a display setup.
    pub name: String,
    pub topology: String,
    pub displays: String,
    /// Local time as "2027-01-31 18:05", in every language.
    pub saved: String,
    pub windows: Vec<Entry>,
}

impl Layout {
    /// Two layouts with the same key are the same one, only newer. Names differ by more than capital letters.
    pub fn key(&self) -> (String, &str) {
        (self.name.to_lowercase(), if self.name.is_empty() { &self.topology } else { "" })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    auto_restore: bool,
    layouts: Vec<Layout>,
}

impl Default for Data {
    fn default() -> Self {
        Data { auto_restore: true, layouts: vec![] }
    }
}

pub struct Store {
    file: PathBuf,
    data: Data,
    /// The file is there but could not be read (in use by a backup, say): it must not be replaced by an empty one.
    unread: bool,
}

/// Err: the file exists but cannot be read now. A damaged file is set aside by `lbf_core` and starts anew.
fn read(file: &Path) -> std::io::Result<Data> {
    match std::fs::read(file) {
        Ok(_) => {
            let mut d: Data = cfg::load(file);
            // Version 0.1.0 saved the name of the built-in display in the language of that time.
            d.layouts.iter_mut().for_each(|l| l.displays = crate::topology::neutral(&l.displays));
            // Versions before the first release kept the titles themselves.
            d.layouts.iter_mut().flat_map(|l| &mut l.windows).for_each(Entry::hide_title);
            Ok(d)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Data::default()),
        Err(e) => Err(e),
    }
}

impl Store {
    pub fn open(file: PathBuf) -> Store {
        for _ in 0..5 {
            if let Ok(data) = read(&file) {
                return Store { file, data, unread: false };
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Store { file, data: Data::default(), unread: true }
    }

    pub fn layouts(&self) -> &[Layout] {
        &self.data.layouts
    }

    pub fn auto_restore(&self) -> bool {
        self.data.auto_restore
    }

    pub fn set_auto_restore(&mut self, on: bool) -> std::io::Result<()> {
        self.data.auto_restore = on;
        self.save()
    }

    pub fn automatic(&self, topology: &str) -> Option<usize> {
        self.data.layouts.iter().position(|l| l.name.is_empty() && l.topology == topology)
    }

    /// The layout with this name; capital letters matter only if there are several.
    pub fn named(&self, name: &str) -> Option<usize> {
        let l = &self.data.layouts;
        let lower = name.to_lowercase();
        l.iter().position(|l| !name.is_empty() && l.name == name).or_else(|| l.iter().position(|l| !l.name.is_empty() && l.name.to_lowercase() == lower))
    }

    fn put(layouts: &mut Vec<Layout>, new: Layout) {
        match layouts.iter().position(|l| l.key() == new.key()) {
            Some(i) => layouts[i] = new,
            None => layouts.push(new),
        }
        while layouts.iter().filter(|l| l.name.is_empty()).count() > MAX_AUTOMATIC {
            let oldest = layouts.iter().enumerate().filter(|(_, l)| l.name.is_empty()).min_by(|a, b| a.1.saved.cmp(&b.1.saved)).map(|(i, _)| i);
            layouts.remove(oldest.unwrap_or(0));
        }
    }

    /// Adds a layout or replaces the one with the same key. Nothing is written when only the time differs.
    pub fn save_layout(&mut self, new: Layout) -> std::io::Result<bool> {
        if self.data.layouts.iter().any(|l| l.key() == new.key() && l.name == new.name && l.windows == new.windows && l.displays == new.displays) {
            return Ok(false);
        }
        Self::put(&mut self.data.layouts, new);
        self.save().map(|_| true)
    }

    pub fn delete(&mut self, i: usize) -> std::io::Result<()> {
        self.data.layouts.remove(i);
        self.save()
    }

    fn save(&mut self) -> std::io::Result<()> {
        if self.unread {
            // Readable by now? Then what is in it stays, except for what is newer here.
            let mut disk = read(&self.file)?;
            for l in self.data.layouts.drain(..) {
                Self::put(&mut disk.layouts, l);
            }
            self.data.layouts = disk.layouts;
            self.unread = false;
        }
        cfg::save(&self.file, &self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lbf-layout-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("layouts.toml")
    }

    fn layout(name: &str, topology: &str, saved: &str) -> Layout {
        let w = Entry {
            exe: "a.exe".into(),
            class: "A".into(),
            title: "0123456789abcdef".into(),
            pid: 4_000_000_000,
            hwnd: u32::MAX as u64,
            normal: [-1920, -7, 0, 900],
            ..Default::default()
        };
        Layout { name: name.into(), topology: topology.into(), displays: "X".into(), saved: saved.into(), windows: vec![w] }
    }

    #[test]
    fn round_trip_and_names() {
        let f = file("names");
        let mut s = Store::open(f.clone());
        assert!(s.save_layout(layout("Work", "t1", "2027-01-01 10:00")).unwrap());
        assert!(s.save_layout(layout("", "t1", "2027-01-01 10:00")).unwrap());
        assert!(s.save_layout(layout("کار", "t1", "2027-01-01 10:00")).unwrap());
        let s = Store::open(f.clone());
        assert_eq!(s.layouts().len(), 3);
        assert_eq!(s.layouts()[0], layout("Work", "t1", "2027-01-01 10:00"));
        assert_eq!(s.named("work"), Some(0));
        assert_eq!(s.named("کار"), Some(2));
        assert_eq!(s.named(""), None, "an automatic layout has no name");
        assert_eq!(s.automatic("t1"), Some(1));
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn titles_are_not_kept() {
        let f = file("titles");
        std::fs::write(&f, "[[layouts]]\nname = \"A\"\n[[layouts.windows]]\nexe = \"a.exe\"\ntitle = \"Letter to my doctor\"\n").unwrap();
        let mut s = Store::open(f.clone());
        s.set_auto_restore(true).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("a.exe") && !text.contains("doctor"), "{text}");
        assert_eq!(Store::open(f.clone()).layouts(), s.layouts());
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn unchanged_positions_are_not_written_again() {
        let f = file("same");
        let mut s = Store::open(f.clone());
        assert!(s.save_layout(layout("", "t1", "2027-01-01 10:00")).unwrap());
        assert!(!s.save_layout(layout("", "t1", "2027-01-01 10:07")).unwrap());
        let mut moved = layout("", "t1", "2027-01-01 10:08");
        moved.windows[0].normal[0] += 1;
        assert!(s.save_layout(moved).unwrap());
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn a_file_in_use_is_not_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let f = file("locked");
        Store::open(f.clone()).save_layout(layout("Work", "t1", "2027-01-01 10:00")).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&f).unwrap();
        let mut s = Store::open(f.clone());
        assert!(s.layouts().is_empty());
        assert!(s.save_layout(layout("", "t2", "2027-01-02 10:00")).is_err());
        drop(lock);
        s.set_auto_restore(false).unwrap();
        let names: Vec<String> = Store::open(f.clone()).layouts().iter().map(|l| l.name.clone()).collect();
        assert_eq!(names, ["Work", ""]);
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn a_damaged_file_is_set_aside() {
        let f = file("damaged");
        std::fs::write(&f, "auto_restore = tr").unwrap();
        let mut s = Store::open(f.clone());
        assert!(s.layouts().is_empty() && s.auto_restore());
        s.save_layout(layout("A", "t", "2027-01-01 10:00")).unwrap();
        assert_eq!(std::fs::read(f.with_extension("toml.broken")).unwrap(), b"auto_restore = tr");
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    #[test]
    fn old_automatic_layouts_are_forgotten_named_ones_never() {
        let mut v = vec![layout("Mine", "t0", "2020-01-01 00:00")];
        for i in 0..MAX_AUTOMATIC + 5 {
            Store::put(&mut v, layout("", &format!("t{i}"), &format!("2027-01-01 00:{i:02}")));
        }
        assert_eq!(v.len(), MAX_AUTOMATIC + 1);
        assert_eq!(v[0].name, "Mine");
        assert_eq!(v[1].topology, "t5");
    }
}
