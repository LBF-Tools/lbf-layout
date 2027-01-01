// SPDX-License-Identifier: MIT
//! Resident window: event hooks, automatic snapshots/restores, tray icon and the layout manager.

use crate::guard::{Away, Guard, Settled, Snapshot};
use crate::store::{Layout, Store};
use crate::topology::{self, Topology};
use crate::wins;
use crate::{TOOL, WINDOW_CLASS};
use lbf_core::AppPaths;
use lbf_i18n::{Arg, num, tr, tr_args};
use lbf_ui::dialogs::{self, Icon};
use lbf_ui::layout::Rect;
use lbf_ui::listview::Align;
use lbf_ui::theme::TextColor;
use lbf_ui::tray::{self, TrayIcon};
use lbf_ui::window::{self, WindowSpec};
use lbf_ui::{Ctl, EditOpts, Flow, Handler, ListView, NMHDR, Win};
use lbf_win::registry::{HKEY_CURRENT_USER, RegKey};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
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
const PBT_APMSUSPEND: usize = 0x4;
const PBT_APMRESUMEAUTOMATIC: usize = 0x12;
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "LBF Layout";

const M_OPEN: u16 = 900;
const M_RESTORE: u16 = 901;
const M_AUTOSTART: u16 = 902;
const M_ABOUT: u16 = 903;
const M_EXIT: u16 = 999;

static MAIN: AtomicIsize = AtomicIsize::new(0);
/// Somebody has just moved or resized a window with the mouse or the keyboard.
static USER_MOVED: AtomicBool = AtomicBool::new(false);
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
    store: Store,
    topo: Topology,
    ui: Option<Ui>,
    tray: Option<TrayIcon>,
    hooks: Vec<HWINEVENTHOOK>,
    guard: Guard,
    exiting: bool,
    pending_restore: Option<String>,
    /// What the rows of the list are ([`Layout::key`]).
    shown: Vec<(String, String)>,
    taskbar_created: u32,
}

pub fn run(paths: AppPaths, background: bool, restore: Option<String>) {
    let topo = topology::current();
    let app = App {
        store: Store::open(paths.data_dir.join("layouts.toml")),
        guard: Guard::new(&topo.id),
        topo,
        ui: None,
        tray: None,
        hooks: vec![],
        exiting: false,
        pending_restore: restore,
        shown: vec![],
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

fn now_text() -> String {
    // SAFETY: plain query.
    let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{}-{:02}-{:02} {:02}:{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute)
}

/// [`Layout::saved`] in the calendar and digits of the language.
fn show_time(saved: &str) -> String {
    let date = || {
        let (d, time) = saved.split_once(' ')?;
        let mut p = d.split('-').map(|n| n.parse::<i64>().ok());
        let jdn = lbf_calendar::gregorian_to_jdn(lbf_calendar::Date::new(p.next()??, p.next()?? as u32, p.next()?? as u32));
        let d = lbf_calendar::jdn_to_jalali(jdn);
        Some(format!("{}/{:02}/{:02} {time}", d.year, d.month, d.day))
    };
    num(if lbf_i18n::lang() == "fa" { date() } else { None }.unwrap_or_else(|| saved.to_string()))
}

unsafe extern "system" fn win_event(_hook: HWINEVENTHOOK, event: u32, hwnd: HWND, id_object: i32, id_child: i32, _thread: u32, _time: u32) {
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
            if event == EVENT_SYSTEM_MOVESIZEEND {
                USER_MOVED.store(true, Ordering::Relaxed);
            }
            SetTimer(Some(HWND(main as *mut _)), TIMER_SNAPSHOT, SNAPSHOT_DELAY, None);
        }
    }
}

impl App {
    /// Says so when the file could not be written.
    fn saved<T>(&self, r: std::io::Result<T>) -> Option<T> {
        r.map_err(|e| self.set_status(&tr_args("save-failed", &[("error", Arg::from(e.to_string()))]), Some(TextColor::Bad))).ok()
    }

    fn snapshot(&self, name: &str, topo: &Topology) -> Layout {
        Layout { name: name.into(), topology: topo.id.clone(), displays: topo.description.clone(), saved: now_text(), windows: wins::snapshot() }
    }

    fn snapshot_auto(&mut self, w: Win) {
        if USER_MOVED.swap(false, Ordering::Relaxed) {
            self.guard.user_moved();
        }
        let topo = topology::current();
        match self.guard.may_save(&topo.id) {
            Snapshot::Save => {}
            Snapshot::Wait => return,
            Snapshot::DisplaysChanged => return self.displays_changed(w),
        }
        let layout = self.snapshot("", &topo);
        // The displays may have changed while the windows were read.
        if layout.windows.is_empty() || topology::current().id != topo.id {
            return;
        }
        let r = self.store.save_layout(layout);
        if self.saved(r) == Some(true) {
            self.refresh_list();
        }
    }

    /// Saves nothing from now on; restores once things have settled.
    fn displays_changed(&mut self, w: Win) {
        self.guard.displays_changed();
        self.settle(w);
    }

    fn away(&mut self, why: Away) {
        // A window moved just before does not mean that somebody is here now.
        USER_MOVED.store(false, Ordering::Relaxed);
        self.guard.left(why);
    }

    fn settle(&self, w: Win) {
        w.kill_timer(TIMER_SNAPSHOT);
        w.set_timer(TIMER_DISPLAY, SETTLE_DELAY);
    }

    fn set_status(&self, text: &str, color: Option<TextColor>) {
        if let Some(ui) = &self.ui {
            ui.status.set_text(text);
            ui.status.set_color(color);
        }
    }

    fn restore_layout(&mut self, idx: usize) {
        let Some(l) = self.store.layouts().get(idx) else { return };
        let (ok, failed) = wins::restore(&l.windows);
        self.guard.restored();
        let mut msg = tr_args("restored", &[("count", Arg::from(ok))]);
        if failed > 0 {
            msg = format!("{msg} · {}", tr_args("restore-failed", &[("count", Arg::from(failed))]));
        }
        self.set_status(&msg, if failed > 0 { Some(TextColor::Bad) } else { Some(TextColor::Ok) });
    }

    /// Called once displays have settled after a change, resume or session reconnect.
    fn displays_settled(&mut self, w: Win) {
        let now = topology::current();
        let store = &self.store;
        let what = self.guard.settled(&now.id, store.auto_restore(), |t| store.automatic(t).is_some());
        if self.guard.topology() == now.id {
            self.topo = now;
            if let Some(ui) = &self.ui {
                ui.displays.set_text(&tr_args("displays-now", &[("displays", Arg::from(lbf_i18n::ltr(&topology::show(&self.topo.description))))]));
            }
            self.refresh_list();
        }
        match what {
            Settled::Restore => {
                if let Some(i) = self.store.automatic(&self.topo.id) {
                    self.restore_layout(i);
                }
            }
            Settled::New => self.set_status(&tr("new-setup"), None),
            Settled::Offer => self.set_status(&tr("offer"), None),
            Settled::Nothing => {}
        }
        // Snapshot the (restored) state a little later, once windows stop moving.
        w.set_timer(TIMER_SNAPSHOT, SNAPSHOT_DELAY * 2);
    }

    /// Shows the layouts; the same one stays selected, wherever it is now.
    fn refresh_list(&mut self) {
        let sel = self.selected().and_then(|i| self.shown.get(i).cloned());
        let Some(ui) = &self.ui else { return };
        ui.list.clear();
        self.shown.clear();
        for l in self.store.layouts() {
            let name = match (l.name.is_empty(), l.topology == self.topo.id) {
                (false, _) => l.name.clone(),
                (true, true) => tr("auto-current"),
                (true, false) => tr("auto-other"),
            };
            let r = ui.list.push_row(&[&name, &lbf_i18n::ltr(&topology::show(&l.displays)), &num(l.windows.len()), &show_time(&l.saved)]);
            if l.name.is_empty() {
                ui.list.set_row_color(r, TextColor::Muted);
            }
            let (name, topology) = l.key();
            let key = (name, topology.to_string());
            if sel.as_ref() == Some(&key) {
                ui.list.select_only(r);
            }
            self.shown.push(key);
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
        match self.store.named(name) {
            Some(i) => self.restore_layout(i),
            None => {
                let text = tr_args("no-such-layout", &[("name", Arg::from(name.to_string()))]);
                self.set_status(&text, Some(TextColor::Bad));
                // From a shortcut: the window is not open.
                if let Some(t) = &self.tray {
                    t.notify(&tr("app-title"), &text);
                }
            }
        }
    }

    fn show_window(&mut self, w: Win) {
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
                if let Some(i) = self.store.automatic(&self.topo.id) {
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
        let displays = Ctl::label(w, ID_DISPLAYS, &tr_args("displays-now", &[("displays", Arg::from(lbf_i18n::ltr(&topology::show(&self.topo.description))))]));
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
            auto: Ctl::checkbox(w, ID_AUTO, &tr("auto-restore"), self.store.auto_restore()),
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
                let r = self.store.set_auto_restore(self.ui.as_ref().is_some_and(|u| u.auto.checked()));
                self.saved(r);
            }
            ID_SAVE | 1 => {
                let Some(ui) = &self.ui else { return };
                let name = ui.name.text().trim().to_string();
                if name.is_empty() {
                    ui.name.focus();
                    return;
                }
                if let Some(old) = self.store.named(&name).and_then(|i| self.store.layouts().get(i))
                    && !dialogs::ask_yes_no(Some(w.hwnd), &tr_args("ask-replace", &[("name", Arg::from(old.name.clone()))]), &tr("app-title"))
                {
                    return;
                }
                let layout = self.snapshot(&name, &topology::current());
                let count = layout.windows.len();
                let r = self.store.save_layout(layout);
                self.refresh_list();
                if self.saved(r).is_some() {
                    if let Some(ui) = &self.ui {
                        ui.name.set_text("");
                    }
                    self.set_status(&tr_args("saved", &[("name", Arg::from(name)), ("count", Arg::from(count))]), Some(TextColor::Ok));
                }
            }
            ID_RESTORE => {
                if let Some(i) = self.selected() {
                    self.restore_layout(i);
                }
            }
            ID_DELETE => {
                let Some((i, l)) = self.selected().and_then(|i| self.store.layouts().get(i).map(|l| (i, l))) else { return };
                // The automatic ones come back by themselves.
                if l.name.is_empty() || dialogs::ask_yes_no(Some(w.hwnd), &tr_args("ask-delete", &[("name", Arg::from(l.name.clone()))]), &tr("app-title")) {
                    let r = self.store.delete(i);
                    self.saved(r);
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
            TIMER_SNAPSHOT => self.snapshot_auto(w),
            TIMER_DISPLAY => self.displays_settled(w),
            _ => {}
        }
    }

    fn on_message(&mut self, w: Win, msg: u32, wparam: WPARAM, _lparam: LPARAM) -> Option<LRESULT> {
        let back = match (msg, wparam.0) {
            (WM_DISPLAYCHANGE, _) => {
                self.displays_changed(w);
                return None;
            }
            // Windows is closing the programs one by one: what is left is no layout.
            (WM_QUERYENDSESSION, _) => {
                w.kill_timer(TIMER_SNAPSHOT);
                self.away(Away::Disconnected);
                return None;
            }
            // Somebody has cancelled that.
            (WM_ENDSESSION, 0) => Away::Disconnected,
            // Console or remote session: connected (1, 3), disconnected (2, 4); locked and unlocked.
            (WM_WTSSESSION_CHANGE, 0x1 | 0x3) => Away::Disconnected,
            (WM_WTSSESSION_CHANGE, 0x8) => Away::Locked,
            (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC) => Away::Asleep,
            (WM_WTSSESSION_CHANGE, 0x2 | 0x4) => {
                self.away(Away::Disconnected);
                return None;
            }
            (WM_WTSSESSION_CHANGE, 0x7) => {
                self.away(Away::Locked);
                return None;
            }
            (WM_POWERBROADCAST, PBT_APMSUSPEND) => {
                self.away(Away::Asleep);
                return None;
            }
            _ => return None,
        };
        self.guard.back(back);
        self.settle(w);
        None
    }

    fn on_app(&mut self, w: Win, msg: u32, _wparam: WPARAM, lparam: LPARAM) {
        if msg == MSG_TRAY {
            // For one click Windows sends both the mouse message and NIN_SELECT or WM_CONTEXTMENU: only the latter count.
            match (lparam.0 & 0xFFFF) as u32 {
                0x0400 | 0x0401 => self.show_window(w),
                0x007B => self.tray_menu(w),
                _ => {}
            }
        } else if msg == self.taskbar_created {
            // The old icon object goes first: dropping it later would remove the new icon.
            self.tray = None;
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
