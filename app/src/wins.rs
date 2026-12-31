// SPDX-License-Identifier: MIT
//! Enumerating application windows, capturing their placement and restoring it.

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// Left, top, right, bottom.
pub type Box4 = [i32; 4];

const NORMAL: u32 = SW_SHOWNORMAL.0 as u32;
const MINIMIZED: u32 = SW_SHOWMINIMIZED.0 as u32;
const MAXIMIZED: u32 = SW_SHOWMAXIMIZED.0 as u32;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub exe: String,
    pub class: String,
    /// A checksum of the title. Titles tell what somebody reads and writes: they do not belong into a file.
    pub title: String,
    pub hwnd: u64,
    pub pid: u32,
    /// SW_SHOWNORMAL / SW_SHOWMINIMIZED / SW_SHOWMAXIMIZED.
    pub show: u32,
    /// Minimised from the maximised state: goes back to it.
    pub to_max: bool,
    /// Restored (normal) rectangle in workspace coordinates.
    pub normal: Box4,
    pub max_pos: [i32; 2],
    /// Where the window really is (screen coordinates) if `normal` does not tell: snapped to a side, or maximised.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<Box4>,
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: valid buffer.
    let n = unsafe { GetClassNameW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn title_of(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: valid buffer.
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn checksum(title: &str) -> String {
    format!("{:016x}", crate::topology::fnv64(title))
}

impl Entry {
    /// Replaces a title by its checksum, unless it is one already.
    pub fn hide_title(&mut self) {
        if self.title.len() != 16 || !self.title.bytes().all(|b| b.is_ascii_hexdigit()) {
            self.title = checksum(&self.title);
        }
    }
}

const SKIP_CLASSES: &[&str] =
    &["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "Windows.UI.Core.CoreWindow", "ApplicationManager_ImmersiveShellWindow"];

/// True for windows a user thinks of as "app windows" (what Alt+Tab shows, roughly).
pub fn is_app_window(h: HWND) -> bool {
    // SAFETY: plain window queries.
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let style = GetWindowLongW(h, GWL_STYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 || style & WS_CAPTION.0 != WS_CAPTION.0 {
            return false;
        }
        if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) && ex & WS_EX_APPWINDOW.0 == 0 {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        if cloaked != 0 {
            return false;
        }
        let class = class_of(h);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        pid != std::process::id() && !SKIP_CLASSES.contains(&class.as_str()) && !title_of(h).is_empty()
    }
}

/// Front to back.
pub fn app_windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is our Vec for the duration of EnumWindows.
        unsafe {
            let v = &mut *(lp.0 as *mut Vec<HWND>);
            if is_app_window(h) {
                v.push(h);
            }
        }
        BOOL(1)
    }
    let mut v: Vec<HWND> = Vec::new();
    // SAFETY: callback only runs during this call.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

// ---- monitors ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Monitor {
    pub all: Box4,
    /// Without the taskbar.
    pub work: Box4,
    pub primary: bool,
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(h: HMONITOR, _dc: HDC, _r: *mut RECT, lp: LPARAM) -> BOOL {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        // SAFETY: lp is our Vec for the duration of EnumDisplayMonitors; valid out-struct.
        unsafe {
            if GetMonitorInfoW(h, &mut mi).as_bool() {
                // 1: MONITORINFOF_PRIMARY
                (*(lp.0 as *mut Vec<Monitor>)).push(Monitor { all: boxed(mi.rcMonitor), work: boxed(mi.rcWork), primary: mi.dwFlags & 1 != 0 });
            }
        }
        BOOL(1)
    }
    let mut v: Vec<Monitor> = Vec::new();
    // SAFETY: callback only runs during this call.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

fn boxed(r: RECT) -> Box4 {
    [r.left, r.top, r.right, r.bottom]
}

fn shift(b: Box4, [dx, dy]: [i32; 2]) -> Box4 {
    [b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy]
}

fn overlap(a: Box4, b: Box4) -> i64 {
    let (w, h) = (a[2].min(b[2]) - a[0].max(b[0]), a[3].min(b[3]) - a[1].max(b[1]));
    w.max(0) as i64 * h.max(0) as i64
}

/// Workspace coordinates count from the corner of the primary monitor's work area (a taskbar at the top or left moves it).
fn workspace_origin(m: &[Monitor]) -> [i32; 2] {
    m.iter().find(|m| m.primary).map_or([0, 0], |m| [m.work[0] - m.all[0], m.work[1] - m.all[1]])
}

/// The monitor with the largest part of the window, or else the nearest one.
fn monitor_of(b: Box4, monitors: &[Monitor]) -> Option<usize> {
    let far = |m: &Monitor| {
        let d = |lo: i32, hi: i32, mlo: i32, mhi: i32| (mlo - hi).max(lo - mhi).max(0) as i64;
        d(b[0], b[2], m.all[0], m.all[2]) + d(b[1], b[3], m.all[1], m.all[3])
    };
    (0..monitors.len()).min_by_key(|i| (far(&monitors[*i]), -overlap(b, monitors[*i].all)))
}

/// Moves a window that could not be reached on these monitors to the nearest one; all others stay exactly where they are.
fn reachable(b: Box4, monitors: &[Monitor]) -> Box4 {
    // The part of the title bar one can take hold of.
    let title = [b[0], b[1], b[2], (b[1] + 32).min(b[3].max(b[1] + 1))];
    let needed = (b[2] - b[0]).clamp(1, 80) as i64 * 8;
    if monitors.iter().any(|m| overlap(title, m.work) >= needed) {
        return b;
    }
    let Some(i) = monitor_of(b, monitors) else { return b };
    into(b, monitors[i].work)
}

fn into(b: Box4, w: Box4) -> Box4 {
    let (bw, bh) = ((b[2] - b[0]).min(w[2] - w[0]), (b[3] - b[1]).min(w[3] - w[1]));
    let (x, y) = (b[0].clamp(w[0], w[2] - bw), b[1].clamp(w[1], w[3] - bh));
    [x, y, x + bw, y + bh]
}

// ---- capture -------------------------------------------------------------------

pub fn capture(h: HWND, origin: [i32; 2]) -> Option<Entry> {
    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let mut now = RECT::default();
    // SAFETY: valid window and structs.
    unsafe {
        GetWindowPlacement(h, &mut wp).ok()?;
        GetWindowRect(h, &mut now).ok()?;
    }
    let mut pid = 0u32;
    // SAFETY: plain query.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let normal = boxed(wp.rcNormalPosition);
    let elsewhere = wp.showCmd == MAXIMIZED || (wp.showCmd == NORMAL && shift(normal, origin) != boxed(now));
    Some(Entry {
        exe: lbf_win::process::image_name(pid).unwrap_or_default(),
        class: class_of(h),
        title: checksum(&title_of(h)),
        // Window handles are 32 bits wide, also in 64-bit programs.
        hwnd: h.0 as usize as u32 as u64,
        pid,
        show: wp.showCmd,
        to_max: wp.showCmd == MINIMIZED && wp.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0,
        normal,
        max_pos: [wp.ptMaxPosition.x, wp.ptMaxPosition.y],
        actual: elsewhere.then(|| boxed(now)),
    })
}

fn capture_all() -> Vec<(HWND, Entry)> {
    let origin = workspace_origin(&monitors());
    app_windows().into_iter().filter_map(|h| capture(h, origin).map(|e| (h, e))).collect()
}

pub fn snapshot() -> Vec<Entry> {
    capture_all().into_iter().map(|(_, e)| e).collect()
}

// ---- restore -------------------------------------------------------------------

/// For each current window the remembered one it corresponds to: the very same window, else the same program, kind and
/// title, else the same program and kind.
fn assign(saved: &[Entry], current: &[Entry]) -> Vec<Option<usize>> {
    let matches = |pass: u8, s: &Entry, c: &Entry| {
        s.exe == c.exe
            && s.class == c.class
            && match pass {
                // Handles and process numbers are given out again; both together with the same program hardly are.
                0 => s.hwnd == c.hwnd && s.pid == c.pid,
                1 => s.title == c.title,
                // One host program shows the windows of all Store apps: without the title nobody knows which app it is.
                _ => !s.exe.is_empty() && s.class != "ApplicationFrameWindow",
            }
    };
    let mut used = vec![false; saved.len()];
    let mut assigned: Vec<Option<usize>> = vec![None; current.len()];
    for pass in 0..3 {
        for (c, slot) in current.iter().zip(&mut assigned).filter(|(_, slot)| slot.is_none()) {
            if let Some(i) = (0..saved.len()).find(|i| !used[*i] && matches(pass, &saved[*i], c)) {
                used[i] = true;
                *slot = Some(i);
            }
        }
    }
    assigned
}

/// What to do with one window.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Move {
    show: u32,
    to_max: bool,
    normal: Box4,
    max_pos: [i32; 2],
    /// A maximised window only goes to another monitor when it is not maximised for a moment.
    leave_max_first: bool,
    /// Snapped windows: the place on the screen, after the normal position was set.
    then: Option<Box4>,
}

fn plan(s: &Entry, c: &Entry, monitors: &[Monitor]) -> Option<Move> {
    if s.show == c.show && s.normal == c.normal && s.actual == c.actual && s.to_max == c.to_max {
        return None; // already in place
    }
    let origin = workspace_origin(monitors);
    let mut normal = reachable(shift(s.normal, origin), monitors);
    let mut leave_max_first = false;
    if s.show == MAXIMIZED
        && let Some(target) = s.actual.and_then(|a| monitor_of(a, monitors))
    {
        // A window is maximised on the monitor its normal position is on.
        if monitor_of(normal, monitors) != Some(target) {
            normal = into(normal, monitors[target].work);
        }
        leave_max_first = c.show == MAXIMIZED && c.actual.and_then(|a| monitor_of(a, monitors)) != Some(target);
    }
    Some(Move {
        show: match s.show {
            MINIMIZED => SW_SHOWMINNOACTIVE.0 as u32,
            MAXIMIZED => MAXIMIZED,
            _ => SW_SHOWNOACTIVATE.0 as u32,
        },
        to_max: s.to_max,
        normal: shift(normal, [-origin[0], -origin[1]]),
        max_pos: s.max_pos,
        leave_max_first,
        then: s.actual.filter(|_| s.show == NORMAL).map(|a| reachable(a, monitors)),
    })
}

fn apply(h: HWND, m: &Move) -> windows::core::Result<()> {
    let place = |show: u32| WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        flags: if m.to_max { WPF_ASYNCWINDOWPLACEMENT | WPF_RESTORETOMAXIMIZED } else { WPF_ASYNCWINDOWPLACEMENT },
        showCmd: show,
        ptMinPosition: POINT { x: -1, y: -1 },
        ptMaxPosition: POINT { x: m.max_pos[0], y: m.max_pos[1] },
        rcNormalPosition: RECT { left: m.normal[0], top: m.normal[1], right: m.normal[2], bottom: m.normal[3] },
    };
    // SAFETY: plain window calls that do not wait for the other program. Everything is done twice, so that a change of the
    // scale by the first move (a monitor with another DPI) is corrected by the second.
    unsafe {
        if m.leave_max_first {
            SetWindowPlacement(h, &place(SW_SHOWNOACTIVATE.0 as u32))?;
        }
        for _ in 0..2 {
            SetWindowPlacement(h, &place(m.show))?;
        }
        if let Some([l, t, r, b]) = m.then {
            for _ in 0..2 {
                SetWindowPos(h, None, l, t, r - l, b - t, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS)?;
            }
        }
    }
    Ok(())
}

/// Moves windows back to the positions in `saved`. Returns (restored, failed).
pub fn restore(saved: &[Entry]) -> (usize, usize) {
    restore_in(saved, &capture_all(), &monitors())
}

fn restore_in(saved: &[Entry], windows: &[(HWND, Entry)], monitors: &[Monitor]) -> (usize, usize) {
    let current: Vec<Entry> = windows.iter().map(|(_, e)| e.clone()).collect();
    let assigned = assign(saved, &current);
    let (mut ok, mut failed) = (0, 0);
    // From back to front: maximising brings a window to the front, so the front one has to be the last.
    for ((h, c), si) in windows.iter().zip(assigned).rev() {
        let Some(m) = si.and_then(|si| plan(&saved[si], c, monitors)) else { continue };
        if apply(*h, &m).is_ok() { ok += 1 } else { failed += 1 }
    }
    (ok, failed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(hwnd: u64, pid: u32, exe: &str, class: &str, title: &str) -> Entry {
        Entry { exe: exe.into(), class: class.into(), title: checksum(title), hwnd, pid, show: NORMAL, normal: [100, 100, 900, 700], ..Default::default() }
    }

    fn monitor(all: Box4, taskbar: i32, primary: bool) -> Monitor {
        Monitor { all, work: [all[0], all[1], all[2], all[3] - taskbar], primary }
    }

    fn two() -> Vec<Monitor> {
        vec![monitor([0, 0, 1920, 1080], 48, true), monitor([1920, 0, 4480, 1440], 0, false)]
    }

    #[test]
    fn the_same_window_wins_over_its_title() {
        let saved = [entry(1, 10, "e.exe", "E", "Report"), entry(2, 10, "e.exe", "E", "Budget")];
        // The two documents were swapped between the windows: windows count.
        let now = [entry(2, 10, "e.exe", "E", "Report"), entry(1, 10, "e.exe", "E", "Budget")];
        assert_eq!(assign(&saved, &now), [Some(1), Some(0)]);
    }

    #[test]
    fn after_a_restart_titles_decide_not_recycled_handles() {
        let saved = [entry(1, 10, "e.exe", "E", "Report"), entry(2, 10, "e.exe", "E", "Budget")];
        // New process; by accident a handle comes back for the other window.
        let now = [entry(1, 77, "e.exe", "E", "Budget"), entry(9, 77, "e.exe", "E", "Report")];
        assert_eq!(assign(&saved, &now), [Some(1), Some(0)]);
    }

    #[test]
    fn store_apps_are_not_mixed_up() {
        let host = "applicationframehost.exe";
        let saved = [entry(1, 10, host, "ApplicationFrameWindow", "Calculator")];
        assert_eq!(assign(&saved, &[entry(5, 11, host, "ApplicationFrameWindow", "Settings")]), [None]);
        assert_eq!(assign(&saved, &[entry(5, 11, host, "ApplicationFrameWindow", "Calculator")]), [Some(0)]);
        // Programs whose name Windows does not tell.
        assert_eq!(assign(&[entry(1, 1, "", "X", "a")], &[entry(2, 2, "", "X", "b")]), [None]);
    }

    #[test]
    fn a_title_that_changed_is_no_problem() {
        let saved = [entry(1, 10, "b.exe", "B", "Page one")];
        assert_eq!(assign(&saved, &[entry(5, 11, "b.exe", "B", "Page two"), entry(6, 11, "b.exe", "B", "Page three")]), [Some(0), None]);
    }

    #[test]
    fn windows_only_go_to_monitors_that_exist() {
        let one = &two()[..1];
        let lost = [2500, 200, 3700, 1300];
        assert_eq!(reachable(lost, &two()), lost);
        assert_eq!(reachable(lost, one), [720, 0, 1920, 1032]);
        // Left of a screen that is gone, higher than all screens, larger than the screen.
        assert_eq!(reachable([-1500, 50, -700, 650], one), [0, 50, 800, 650]);
        assert_eq!(reachable([100, -900, 900, -300], one), [100, 0, 900, 600]);
        assert_eq!(reachable([5000, 0, 9000, 3000], one), [0, 0, 1920, 1032]);
        // Partly outside, but one can take hold of it: left alone.
        for b in [[1700, 900, 2500, 1500], [-600, 10, 200, 500], [-8, -8, 960, 1040]] {
            assert_eq!(reachable(b, one), b);
        }
        assert_eq!(reachable(lost, &[]), lost);
    }

    #[test]
    fn maximised_windows_find_their_monitor() {
        let m = two();
        let mut saved = entry(1, 1, "a", "A", "");
        (saved.show, saved.actual) = (MAXIMIZED, Some([1912, -8, 4488, 1448]));
        // Normal position on the first monitor, maximised on the second.
        let mut now = saved.clone();
        now.actual = Some([-8, -8, 1928, 1040]);
        let p = plan(&saved, &now, &m).unwrap();
        assert!(p.leave_max_first && p.show == MAXIMIZED);
        assert_eq!(monitor_of(p.normal, &m), Some(1));
        assert_eq!(plan(&saved, &saved, &m), None);
        now.show = NORMAL;
        now.actual = None;
        assert!(!plan(&saved, &now, &m).unwrap().leave_max_first);
        // The second monitor is gone.
        assert_eq!(monitor_of(plan(&saved, &now, &m[..1]).unwrap().normal, &m[..1]), Some(0));
    }

    #[test]
    fn snapped_and_minimised_windows() {
        let m = two();
        let mut saved = entry(1, 1, "a", "A", "");
        saved.actual = Some([0, 0, 960, 1032]);
        // The window was put back to its normal position: that is not "already in place".
        let now = entry(1, 1, "a", "A", "");
        assert_eq!(plan(&saved, &now, &m).unwrap().then, Some([0, 0, 960, 1032]));
        assert_eq!(plan(&now, &saved, &m).unwrap().then, None);
        let mut min = entry(1, 1, "a", "A", "");
        (min.show, min.to_max) = (MINIMIZED, true);
        let p = plan(&min, &now, &m).unwrap();
        assert!(p.to_max && p.show == SW_SHOWMINNOACTIVE.0 as u32);
    }

    #[test]
    fn a_taskbar_at_the_top_shifts_the_coordinates() {
        let m = [Monitor { all: [0, 0, 1920, 1080], work: [0, 48, 1920, 1080], primary: true }];
        assert_eq!(workspace_origin(&m), [0, 48]);
        let mut saved = entry(1, 1, "a", "A", "");
        saved.normal = [100, 5000, 900, 5600];
        // On the screen the window ends at 1080, counted from below the taskbar at 1032.
        assert_eq!(plan(&saved, &entry(1, 1, "a", "A", ""), &m).unwrap().normal, [100, 432, 900, 1032]);
    }

    /// Real windows of this test only: `cargo test real_windows -- --ignored`
    #[test]
    #[ignore = "shows two small windows for a moment"]
    fn real_windows_go_back() {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::core::w;
        unsafe extern "system" fn wndproc(h: HWND, m: u32, w: windows::Win32::Foundation::WPARAM, l: LPARAM) -> windows::Win32::Foundation::LRESULT {
            // SAFETY: default handling.
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        // SAFETY: windows of our own, destroyed at the end.
        unsafe {
            // Real pixels, like the program itself.
            let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let inst = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst.into(), lpszClassName: w!("LBF.Layout.Test"), ..Default::default() });
            let make = |x: i32| {
                let h = CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_APPWINDOW,
                    w!("LBF.Layout.Test"),
                    w!("test"),
                    WS_OVERLAPPEDWINDOW,
                    x,
                    120,
                    300,
                    200,
                    None,
                    None,
                    Some(inst.into()),
                    None,
                )
                .unwrap();
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(h, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                h
            };
            let pump = || {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
            };
            let (a, b) = (make(100), make(500));
            let origin = workspace_origin(&monitors());
            let take = || [a, b].map(|h| (h, capture(h, origin).unwrap()));
            let before = take();
            assert_eq!(before[0].1.show, NORMAL);
            assert_eq!(before[0].1.actual, None);
            let saved: Vec<Entry> = before.iter().map(|(_, e)| e.clone()).collect();
            // Scrambled: one moved, one minimised.
            SetWindowPos(a, None, 40, 40, 250, 180, SWP_NOACTIVATE | SWP_NOZORDER).unwrap();
            let _ = ShowWindow(b, SW_SHOWMINNOACTIVE);
            pump();
            let scrambled = take();
            assert_eq!(scrambled[1].1.show, MINIMIZED);
            assert_eq!(restore_in(&saved, &scrambled, &monitors()), (2, 0));
            pump();
            assert_eq!(take().map(|(_, e)| e), [saved[0].clone(), saved[1].clone()]);
            // Nothing left to do the second time.
            assert_eq!(restore_in(&saved, &take(), &monitors()), (0, 0));
            // Saved on a monitor that is not there.
            let mut lost = saved[0].clone();
            lost.normal = [30000, 30000, 30300, 30200];
            assert_eq!(restore_in(&[lost], &take()[..1], &monitors()), (1, 0));
            pump();
            let now = boxed({
                let mut r = RECT::default();
                GetWindowRect(a, &mut r).unwrap();
                r
            });
            assert!(monitors().iter().any(|m| overlap(now, m.work) == 300 * 200), "{now:?}");
            // Snapped: the place on the screen is not the normal position.
            let mut snapped = saved[0].clone();
            snapped.actual = Some([10, 10, 410, 510]);
            assert_eq!(restore_in(&[snapped], &take()[..1], &monitors()), (1, 0));
            pump();
            let mut r = RECT::default();
            GetWindowRect(a, &mut r).unwrap();
            assert_eq!(boxed(r), [10, 10, 410, 510]);
            let _ = DestroyWindow(a);
            let _ = DestroyWindow(b);
        }
    }
}
