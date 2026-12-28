// SPDX-License-Identifier: MIT
//! Resident window: event hooks, automatic snapshots/restores, tray icon and the layout manager.

use crate::topology::{self, Topology};
use crate::wins::{self, Entry};
use crate::{TOOL, WINDOW_CLASS};
use lbf_core::{AppPaths, settings as cfg};
use lbf_i18n::{Arg, num, tr, tr_args};
use lbf_ui::dialogs::{self, Icon};
use lbf_ui::layout::Rect;
use lbf_ui::listview::Align;
use lbf_ui::theme::TextColor;
use lbf_ui::tray::{self, TrayIcon};
use lbf_ui::window::{self, WindowSpec};
use lbf_ui::{Ctl, EditOpts, Flow, Handler, ListView, NMHDR, Win};
use lbf_win::registry::{HKEY_CURRENT_USER, RegKey};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::{NM_CUSTOMDRAW, NM_DBLCLK};
use windows::Win32::UI::WindowsAndMessaging::*;

const ID_DISPLAYS: u16 = 100;
const ID_AUTO: u16 = 101;
const ID_LIST: u16 = 102;
const ID_NAME: u16 = 103;
const ID_SAVE: u16 = 104;
const ID_RESTORE: u16 = 105;
const ID_DELETE: u16 = 106;
const ID_STATUS: u16 = 107;

const MSG_TRAY: u32 = lbf_ui::WM_TOOL + 1;
const TIMER_SNAPSHOT: usize = 1;
const TIMER_DISPLAY: usize = 2;
const SNAPSHOT_DELAY: u32 = 2000;
const SETTLE_DELAY: u32 = 1500;
const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
const WM_POWERBROADCAST: u32 = 0x0218;
const PBT_APMRESUMEAUTOMATIC: usize = 0x12;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "LBF Layout";

const M_OPEN: u16 = 900;
const M_RESTORE: u16 = 901;
const M_AUTOSTART: u16 = 902;
const M_ABOUT: u16 = 903;
const M_EXIT: u16 = 999;

static MAIN: AtomicIsize = AtomicIsize::new(0);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Layout {
    /// Empty for the automatic layout of a display setup.
    name: String,
    topology: String,
    displays: String,
    saved: String,
    windows: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    auto_restore: bool,
    layouts: Vec<Layout>,
}

impl Default for Store {
    fn default() -> Self {
        Store { auto_restore: true, layouts: vec![] }
    }
}

struct Ui {
    displays: Ctl,
    auto: Ctl,
    list: ListView,
    name: Ctl,
    save: Ctl,
    restore: Ctl,
    delete: Ctl,
    status: Ctl,
}

struct App {
    paths: AppPaths,
    store: Store,
    topo: Topology,
    ui: Option<Ui>,
    tray: Option<TrayIcon>,
    hooks: Vec<HWINEVENTHOOK>,
    /// Snapshots are paused while displays are changing.
    settling: bool,
    exiting: bool,
    pending_restore: Option<String>,
    taskbar_created: u32,
}

pub fn run(paths: AppPaths, background: bool, restore: Option<String>) {
    let store: Store = cfg::load(&store_file(&paths));
    let app = App {
        paths,
        store,
        topo: topology::current(),
        ui: None,
        tray: None,
        hooks: vec![],
        settling: false,
        exiting: false,
        pending_restore: restore,
        taskbar_created: tray::taskbar_created_message(),
    };
    let spec = WindowSpec {
        class: WINDOW_CLASS.into(),
        title: tr("app-title"),
        width: 760,
        height: 460,
        min_width: 520,
        min_height: 320,
        accept_files: false,
        main: true,
        popup: false,
    };
    if let Ok(w) = window::create(spec, Box::new(app)) {
        if !background {
            window::show(w);
        }
        lbf_ui::run();
    }
}

fn store_file(paths: &AppPaths) -> std::path::PathBuf {
    paths.data_dir.join("layouts.toml")
}

fn now_text() -> String {
    // SAFETY: plain query.
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let jdn = lbf_calendar::gregorian_to_jdn(lbf_calendar::Date::new(st.wYear as i64, st.wMonth as u32, st.wDay as u32));
    if lbf_i18n::lang() == "fa" {
        let d = lbf_calendar::jdn_to_jalali(jdn);
        num(format!("{}/{:02}/{:02} {:02}:{:02}", d.year, d.month, d.day, st.wHour, st.wMinute))
    } else {
        format!("{}-{:02}-{:02} {:02}:{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute)
    }
}

unsafe extern "system" fn win_event(_hook: HWINEVENTHOOK, _event: u32, hwnd: HWND, id_object: i32, id_child: i32, _thread: u32, _time: u32) {
    // Only top-level window moves/resizes/min/max matter; restart the debounce timer.
    if id_object != 0 || id_child != 0 || hwnd.is_invalid() {
        return;
    }
    // SAFETY: plain queries and a timer on our own window.
    unsafe {
        if GetAncestor(hwnd, GA_ROOT) != hwnd {
            return;
        }
        let main = MAIN.load(Ordering::Relaxed);
        if main != 0 && wins::is_app_window(hwnd) {
            SetTimer(Some(HWND(main as *mut _)), TIMER_SNAPSHOT, SNAPSHOT_DELAY, None);
        }
    }
}

impl App {
    fn save_store(&self) {
        let _ = cfg::save(&store_file(&self.paths), &self.store);
    }

    fn auto_index(&self, topo: &str) -> Option<usize> {
        self.store.layouts.iter().position(|l| l.name.is_empty() && l.topology == topo)
    }

    fn snapshot_auto(&mut self) {
        self.topo = topology::current();
        let windows = wins::snapshot();
        if windows.is_empty() {
            return;
        }
        let layout = Layout { name: String::new(), topology: self.topo.id.clone(), displays: self.topo.description.clone(), saved: now_text(), windows };
        match self.auto_index(&self.topo.id) {
            Some(i) => self.store.layouts[i] = layout,
            None => self.store.layouts.push(layout),
        }
        self.save_store();
        self.refresh_list();
    }

    fn set_status(&self, text: &str, color: Option<TextColor>) {
        if let Some(ui) = &self.ui {
            ui.status.set_text(text);
            ui.status.set_color(color);
        }
    }

    fn restore_layout(&mut self, idx: usize) {
        let Some(l) = self.store.layouts.get(idx) else { return };
        let (ok, failed) = wins::restore(&l.windows);
        let mut msg = tr_args("restored", &[("count", Arg::Str(num(ok)))]);
        if failed > 0 {
            msg = format!("{msg} · {}", tr_args("restore-failed", &[("count", Arg::Str(num(failed)))]));
        }
        self.set_status(&msg, if failed > 0 { Some(TextColor::Bad) } else { Some(TextColor::Ok) });
    }

    /// Called once displays have settled after a change, resume or session reconnect.
    fn displays_settled(&mut self, w: Win) {
        let before = self.topo.id.clone();
        self.topo = topology::current();
        if let Some(ui) = &self.ui {
            ui.displays.set_text(&tr_args("displays-now", &[("displays", Arg::from(lbf_i18n::ltr(&self.topo.description)))]));
        }
        if self.topo.id != before && self.store.auto_restore {
            if let Some(i) = self.auto_index(&self.topo.id) {
                self.restore_layout(i);
            } else {
                self.set_status(&tr("new-setup"), None);
            }
        }
        self.settling = false;
        // Snapshot the (restored) state a little later, once windows stop moving.
        w.set_timer(TIMER_SNAPSHOT, SNAPSHOT_DELAY * 2);
    }

    fn refresh_list(&self) {
        let Some(ui) = &self.ui else { return };
        let sel = ui.list.selected().first().copied();
        ui.list.clear();
        for l in &self.store.layouts {
            let name = if l.name.is_empty() { if l.topology == self.topo.id { tr("auto-current") } else { tr("auto-other") } } else { l.name.clone() };
            let r = ui.list.push_row(&[&name, &lbf_i18n::ltr(&l.displays), &num(l.windows.len()), &l.saved]);
            if l.name.is_empty() {
                ui.list.set_row_color(r, TextColor::Muted);
            }
        }
        if let Some(s) = sel {
            ui.list.select_only(s);
        }
    }

    fn selected(&self) -> Option<usize> {
        self.ui.as_ref()?.list.selected().first().map(|r| *r as usize)
    }

    fn autostart_enabled() -> bool {
        lbf_win::registry::read_string(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE).is_some()
    }

    fn set_autostart(on: bool) {
        if let Ok(k) = RegKey::create(HKEY_CURRENT_USER, RUN_KEY) {
            if on {
                let exe = lbf_win::process::current_exe().display().to_string();
                let _ = k.set_string(RUN_VALUE, &format!("\"{exe}\" --background"));
            } else {
                let _ = k.delete_value(RUN_VALUE);
            }
        }
    }

    fn restore_named(&mut self, name: &str) {
        match self.store.layouts.iter().position(|l| l.name == name) {
            Some(i) => self.restore_layout(i),
            None => self.set_status(&tr_args("no-such-layout", &[("name", Arg::from(name.to_string()))]), Some(TextColor::Bad)),
        }
    }

    fn show_window(&self, w: Win) {
        self.refresh_list();
        window::show(w);
        w.activate();
    }

    fn tray_menu(&mut self, w: Win) {
        let check = |b: bool, s: String| if b { format!("✓ {s}") } else { s };
        let items = [
            Some((M_OPEN, tr("menu-open"))),
            Some((M_RESTORE, tr("menu-restore"))),
            None,
            Some((M_AUTOSTART, check(Self::autostart_enabled(), tr("menu-autostart")))),
            Some((M_ABOUT, tr("menu-about"))),
            Some((M_EXIT, tr("menu-exit"))),
        ];
        let refs: Vec<tray::MenuItem> = items.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
        match tray::popup_menu(w.hwnd, &refs) {
            Some(M_OPEN) => self.show_window(w),
            Some(M_RESTORE) => {
                if let Some(i) = self.auto_index(&self.topo.id) {
                    self.restore_layout(i);
                }
            }
            Some(M_AUTOSTART) => Self::set_autostart(!Self::autostart_enabled()),
            Some(M_ABOUT) => {
                let text = tr_args("about-text", &[("name", Arg::from(TOOL.name)), ("version", Arg::from(TOOL.version))]);
                dialogs::message(None, &text, &tr("about"), Icon::Info);
            }
            Some(M_EXIT) => {
                self.exiting = true;
                w.close();
            }
            _ => {}
        }
    }
}

impl Handler for App {
    fn on_create(&mut self, w: Win) {
        MAIN.store(w.hwnd.0 as isize, Ordering::Relaxed);
        let displays = Ctl::label(w, ID_DISPLAYS, &tr_args("displays-now", &[("displays", Arg::from(lbf_i18n::ltr(&self.topo.description)))]));
        displays.set_font_kind(w.dpi(), lbf_ui::font::FontKind::Bold);
        let list = ListView::create(w, ID_LIST);
        list.set_columns(&[
            (tr("col-name"), w.s(190), Align::Start),
            (tr("col-displays"), w.s(300), Align::Start),
            (tr("col-windows"), w.s(70), Align::End),
            (tr("col-saved"), w.s(130), Align::Start),
        ]);
        let name = Ctl::edit(w, ID_NAME, "", EditOpts::default());
        name.set_cue(&tr("name-cue"));
        let status = Ctl::label(w, ID_STATUS, &tr("hint"));
        status.set_color(Some(TextColor::Muted));
        self.ui = Some(Ui {
            displays,
            auto: Ctl::checkbox(w, ID_AUTO, &tr("auto-restore"), self.store.auto_restore),
            list,
            name,
            save: Ctl::button(w, ID_SAVE, &tr("save-layout")),
            restore: Ctl::button(w, ID_RESTORE, &tr("restore-layout")),
            delete: Ctl::button(w, ID_DELETE, &tr("delete-layout")),
            status,
        });
        self.refresh_list();
        // Window events (out of context: delivered through our message loop, no DLL injection).
        // SAFETY: hooks removed in on_destroy.
        unsafe {
            for (lo, hi) in [
                (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            ] {
                let h = SetWinEventHook(lo, hi, None, Some(win_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
                if !h.is_invalid() {
                    self.hooks.push(h);
                }
            }
            let _ = windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification(w.hwnd, 0);
        }
        self.tray = Some(TrayIcon::add(w.hwnd, 1, MSG_TRAY, window::app_icon(true, w.dpi()), &tr("tray-tip")));
        w.set_timer(TIMER_SNAPSHOT, SNAPSHOT_DELAY);
        if let Some(name) = self.pending_restore.take() {
            self.restore_named(&name);
        }
    }

    fn layout(&mut self, w: Win, client: Rect) {
        let Some(ui) = &self.ui else { return };
        let mut f = Flow::new(client, w.dpi(), 12, 8);
        let lh = f.line_h();
        f.place_fill(&ui.displays, lh);
        f.newline();
        f.place_fill(&ui.auto, lh);
        f.newline();
        let list_h = (client.h - f.y - (lh + f.gap) * 2 - f.s(12)).max(f.s(80));
        f.place_fill(&ui.list.ctl(), list_h);
        f.newline();
        let bw = |c: &Ctl| c.preferred_width() + f.s(24);
        let (sw, rw, dw) = (bw(&ui.save), bw(&ui.restore), bw(&ui.delete));
        let name_w = (f.remaining() - sw - rw - dw - f.gap * 3).max(f.s(120));
        f.place_edit(&ui.name, name_w);
        f.place(&ui.save, sw, lh);
        f.place(&ui.restore, rw, lh);
        f.place(&ui.delete, dw, lh);
        f.newline();
        f.place_fill(&ui.status, lh);
    }

    fn on_command(&mut self, w: Win, id: u16, _code: u16) {
        match id {
            ID_AUTO => {
                self.store.auto_restore = self.ui.as_ref().is_some_and(|u| u.auto.checked());
                self.save_store();
            }
            ID_SAVE | 1 => {
                let Some(ui) = &self.ui else { return };
                let name = ui.name.text().trim().to_string();
                if name.is_empty() {
                    ui.name.focus();
                    return;
                }
                let topo = topology::current();
                let layout = Layout { name: name.clone(), topology: topo.id, displays: topo.description, saved: now_text(), windows: wins::snapshot() };
                let count = layout.windows.len();
                match self.store.layouts.iter().position(|l| l.name == name) {
                    Some(i) => self.store.layouts[i] = layout,
                    None => self.store.layouts.push(layout),
                }
                self.save_store();
                ui.name.set_text("");
                self.refresh_list();
                self.set_status(&tr_args("saved", &[("name", Arg::from(name)), ("count", Arg::Str(num(count)))]), Some(TextColor::Ok));
            }
            ID_RESTORE => {
                if let Some(i) = self.selected() {
                    self.restore_layout(i);
                }
            }
            ID_DELETE => {
                if let Some(i) = self.selected() {
                    self.store.layouts.remove(i);
                    self.save_store();
                    self.refresh_list();
                }
            }
            2 => w.set_visible(false),
            _ => {}
        }
    }

    fn on_notify(&mut self, _w: Win, nm: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
        if nm.idFrom != ID_LIST as usize {
            return None;
        }
        match nm.code {
            NM_CUSTOMDRAW => Some(self.ui.as_ref()?.list.custom_draw(lparam, None)),
            NM_DBLCLK => {
                if let Some(i) = self.selected() {
                    self.restore_layout(i);
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn on_timer(&mut self, w: Win, id: usize) {
        w.kill_timer(id);
        match id {
            TIMER_SNAPSHOT if !self.settling => self.snapshot_auto(),
            TIMER_DISPLAY => self.displays_settled(w),
            _ => {}
        }
    }

    fn on_message(&mut self, w: Win, msg: u32, wparam: WPARAM, _lparam: LPARAM) -> Option<LRESULT> {
        let change = match msg {
            WM_DISPLAYCHANGE => true,
            WM_WTSSESSION_CHANGE => matches!(wparam.0, 0x1 | 0x3 | 0x8), // console/remote connect, unlock
            WM_POWERBROADCAST => wparam.0 == PBT_APMRESUMEAUTOMATIC,
            _ => false,
        };
        if change {
            // Stop snapshotting the scrambled state; restore once things settle.
            self.settling = true;
            w.kill_timer(TIMER_SNAPSHOT);
            w.set_timer(TIMER_DISPLAY, SETTLE_DELAY);
        }
        None
    }

    fn on_app(&mut self, w: Win, msg: u32, _wparam: WPARAM, lparam: LPARAM) {
        if msg == MSG_TRAY {
            match (lparam.0 & 0xFFFF) as u32 {
                0x0202 | 0x0400 => self.show_window(w),
                0x007B | 0x0205 => self.tray_menu(w),
                _ => {}
            }
        } else if msg == self.taskbar_created {
            self.tray = Some(TrayIcon::add(w.hwnd, 1, MSG_TRAY, window::app_icon(true, w.dpi()), &tr("tray-tip")));
        }
    }

    fn on_forwarded_args(&mut self, w: Win, args: Vec<String>) {
        match args.iter().position(|a| a == "--restore").and_then(|i| args.get(i + 1)) {
            Some(name) => self.restore_named(&name.clone()),
            None => self.show_window(w),
        }
    }

    fn on_close(&mut self, w: Win) -> bool {
        if self.exiting {
            return true;
        }
        w.set_visible(false);
        false
    }

    fn on_destroy(&mut self, w: Win) {
        MAIN.store(0, Ordering::Relaxed);
        for h in self.hooks.drain(..) {
            // SAFETY: our hooks.
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        // SAFETY: matching registration in on_create.
        unsafe {
            let _ = windows::Win32::System::RemoteDesktop::WTSUnRegisterSessionNotification(w.hwnd);
        }
        self.tray = None;
    }
}
