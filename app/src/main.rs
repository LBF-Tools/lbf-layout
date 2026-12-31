// SPDX-License-Identifier: MIT
//! LBF Layout — remembers window positions per monitor arrangement and restores them
//! when monitors are connected, disconnected or rearranged.
#![windows_subsystem = "windows"]

mod guard;
mod gui;
mod store;
mod topology;
mod wins;

use lbf_core::{AppPaths, CommonSettings, ToolInfo, settings as cfg, single_instance};

pub const TOOL: ToolInfo = ToolInfo { id: "layout", name: "LBF Layout", version: env!("CARGO_PKG_VERSION") };
pub const WINDOW_CLASS: &str = "LBF.Layout.Main";
const FTL: &[(&str, &str)] = &[("en", include_str!("../i18n/en/lbflayout.ftl")), ("fa", include_str!("../i18n/fa/lbflayout.ftl"))];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = AppPaths::new(TOOL.id);
    let mut common: CommonSettings = cfg::load(&paths.common_file);
    if let Ok(l) = std::env::var("LBF_LANG") {
        common.language = Some(l);
    }
    match std::env::var("LBF_THEME").as_deref() {
        Ok("dark") => common.theme = lbf_core::ThemePref::Dark,
        Ok("light") => common.theme = lbf_core::ThemePref::Light,
        _ => {}
    }
    lbf_i18n::init(FTL, common.language.as_deref());
    lbf_core::crash::install(TOOL, &paths);
    let instance = single_instance::SingleInstance::acquire(TOOL.id);
    if !instance.is_primary() {
        let fwd = if args.is_empty() { vec!["--show".to_string()] } else { args };
        single_instance::forward_to_primary(WINDOW_CLASS, &fwd);
        return;
    }
    let _com = lbf_win::com::ComGuard::sta();
    lbf_ui::init(common.theme);
    let restore = args.iter().position(|a| a == "--restore").and_then(|i| args.get(i + 1)).cloned();
    gui::run(paths, args.iter().any(|a| a == "--background") || restore.is_some(), restore);
}
