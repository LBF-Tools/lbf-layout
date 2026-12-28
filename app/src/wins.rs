// SPDX-License-Identifier: MIT
//! Enumerating application windows, capturing their placement and restoring it.

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub exe: String,
    pub class: String,
    pub title: String,
    pub hwnd: u64,
    /// SW_SHOWNORMAL / SW_SHOWMINIMIZED / SW_SHOWMAXIMIZED.
    pub show: u32,
    /// Restored (normal) rectangle in workspace coordinates: left, top, right, bottom.
    pub normal: [i32; 4],
    pub max_pos: [i32; 2],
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

pub fn capture(h: HWND) -> Option<Entry> {
    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    // SAFETY: valid window and struct.
    unsafe { GetWindowPlacement(h, &mut wp).ok()? };
    let mut pid = 0u32;
    // SAFETY: plain query.
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let r = wp.rcNormalPosition;
    Some(Entry {
        exe: lbf_win::process::image_name(pid).unwrap_or_default(),
        class: class_of(h),
        title: title_of(h),
        hwnd: h.0 as u64,
        show: wp.showCmd,
        normal: [r.left, r.top, r.right, r.bottom],
        max_pos: [wp.ptMaxPosition.x, wp.ptMaxPosition.y],
    })
}

pub fn snapshot() -> Vec<Entry> {
    app_windows().into_iter().filter_map(capture).collect()
}

/// Moves windows back to the positions in `saved`. Returns (restored, failed).
type Matcher = dyn Fn(&Entry, &Entry) -> bool;

pub fn restore(saved: &[Entry]) -> (usize, usize) {
    let mut used = vec![false; saved.len()];
    let (mut ok, mut failed) = (0, 0);
    let current: Vec<(HWND, Entry)> = app_windows().into_iter().filter_map(|h| capture(h).map(|e| (h, e))).collect();
    // Match passes: same window handle → same app/class/title → same app/class.
    let passes: [&Matcher; 3] = [&|s, c| s.hwnd == c.hwnd && s.exe == c.exe, &|s, c| s.exe == c.exe && s.class == c.class && s.title == c.title, &|s, c| {
        s.exe == c.exe && s.class == c.class
    }];
    let mut assigned: Vec<Option<usize>> = vec![None; current.len()];
    for pass in passes {
        for (ci, (_, c)) in current.iter().enumerate() {
            if assigned[ci].is_some() {
                continue;
            }
            if let Some(si) = saved.iter().enumerate().position(|(si, s)| !used[si] && pass(s, c)) {
                used[si] = true;
                assigned[ci] = Some(si);
            }
        }
    }
    for (ci, (h, c)) in current.iter().enumerate() {
        let Some(si) = assigned[ci] else { continue };
        let s = &saved[si];
        if s.show == c.show && s.normal == c.normal {
            continue; // already in place
        }
        let show = match s.show {
            x if x == SW_SHOWMINIMIZED.0 as u32 => SW_SHOWMINNOACTIVE.0 as u32,
            x if x == SW_SHOWMAXIMIZED.0 as u32 => SW_SHOWMAXIMIZED.0 as u32,
            _ => SW_SHOWNOACTIVATE.0 as u32,
        };
        let wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            flags: WPF_ASYNCWINDOWPLACEMENT,
            showCmd: show,
            ptMinPosition: POINT { x: -1, y: -1 },
            ptMaxPosition: POINT { x: s.max_pos[0], y: s.max_pos[1] },
            rcNormalPosition: RECT { left: s.normal[0], top: s.normal[1], right: s.normal[2], bottom: s.normal[3] },
        };
        // SAFETY: valid window; applied twice so a DPI change on the first move is corrected by the second.
        let res = unsafe { SetWindowPlacement(*h, &wp).and_then(|_| SetWindowPlacement(*h, &wp)) };
        if res.is_ok() { ok += 1 } else { failed += 1 }
    }
    (ok, failed)
}
