// SPDX-License-Identifier: MIT
//! Display-topology fingerprint: which monitors (by EDID-based device path) are active, and where.

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::ERROR_SUCCESS;

pub struct Topology {
    /// Stable id of this monitor arrangement (hex). Empty: Windows does not tell (no display at all).
    pub id: String,
    /// Human description in no language: "LG ULTRAGEAR 1920×1080, <built-in> 2560×1600". [`show`] makes it readable.
    pub description: String,
}

pub fn fnv64(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// The display of a laptop, in saved layouts.
const BUILT_IN: &str = "<built-in>";
/// What versions up to 0.1.0 saved for it, depending on the language at that time.
const BUILT_IN_OLD: [&str; 2] = ["Built-in display", "نمایشگر داخلی"];

fn size_text(name: &str, w: u32, h: u32) -> String {
    if name.is_empty() { format!("{w}×{h}") } else { format!("{name} {w}×{h}") }
}

/// The description in no language, also of a layout that an older version saved.
pub fn neutral(displays: &str) -> String {
    BUILT_IN_OLD.iter().fold(displays.replace('\u{200E}', ""), |s, old| s.replace(old, BUILT_IN))
}

/// The description in the language of the program.
pub fn show(displays: &str) -> String {
    show_in(displays, &lbf_i18n::tr("built-in-display"), lbf_i18n::is_rtl())
}

fn show_in(displays: &str, built_in: &str, rtl: bool) -> String {
    let one = |d: &str| match d.rsplit_once(' ') {
        // After a Persian name the two numbers would trade places without the mark.
        Some((name, size)) if rtl => format!("{} \u{200E}{size}", name.replace(BUILT_IN, built_in)),
        _ => d.replace(BUILT_IN, built_in),
    };
    displays.split(", ").map(one).collect::<Vec<_>>().join(", ")
}

pub fn current() -> Topology {
    let mut entries: Vec<(String, String)> = Vec::new();
    // SAFETY: buffers sized by GetDisplayConfigBufferSizes; device-info packets are local.
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) == ERROR_SUCCESS {
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
            if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) == ERROR_SUCCESS {
                paths.truncate(np as usize);
                for p in &paths {
                    let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
                    name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                    name.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
                    name.header.adapterId = p.targetInfo.adapterId;
                    name.header.id = p.targetInfo.id;
                    let _ = DisplayConfigGetDeviceInfo(&mut name.header);
                    let device = lbf_win::from_wide(&name.monitorDevicePath);
                    let mut friendly = lbf_win::from_wide(&name.monitorFriendlyDeviceName);
                    let internal = matches!(
                        name.outputTechnology,
                        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
                    );
                    if friendly.is_empty() || internal {
                        friendly = BUILT_IN.into();
                    }
                    let idx = p.sourceInfo.Anonymous.modeInfoIdx as usize;
                    let (pos, size) = match modes.get(idx) {
                        Some(m) if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE => {
                            let s = m.Anonymous.sourceMode;
                            ((s.position.x, s.position.y), (s.width, s.height))
                        }
                        _ => ((0, 0), (0, 0)),
                    };
                    entries.push((format!("{device}|{},{}|{}x{}", pos.0, pos.1, size.0, size.1), size_text(&friendly, size.0, size.1)));
                }
            }
        }
    }
    if entries.is_empty() {
        // Not available in every Remote Desktop session. The arrangement of the screens still tells setups apart.
        for m in crate::wins::monitors() {
            let [l, t, r, b] = m.all;
            entries.push((format!("|{l},{t}|{}x{}", r - l, b - t), size_text("", (r - l) as u32, (b - t) as u32)));
        }
    }
    if entries.is_empty() {
        return Topology { id: String::new(), description: String::new() };
    }
    entries.sort();
    let key = entries.iter().map(|e| e.0.as_str()).collect::<Vec<_>>().join(";");
    Topology { id: format!("{:016x}", fnv64(&key)), description: entries.iter().map(|e| e.1.as_str()).collect::<Vec<_>>().join(", ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_displays_follow_the_language() {
        let fa = "نمایشگر داخلی";
        let saved = format!("LG ULTRAGEAR 1920×1080, {}", size_text(BUILT_IN, 2560, 1600));
        assert_eq!(show_in(&saved, "Built-in display", false), "LG ULTRAGEAR 1920×1080, Built-in display 2560×1600");
        let persian = format!("LG ULTRAGEAR \u{200E}1920×1080, {fa} \u{200E}2560×1600");
        assert_eq!(show_in(&saved, fa, true), persian);
        // What 0.1.0 saved in either language is the same as what is saved now.
        assert_eq!(neutral("LG ULTRAGEAR 1920×1080, Built-in display 2560×1600"), saved);
        assert_eq!(neutral(&persian), saved);
        assert_eq!(neutral(&saved), saved);
        assert_eq!((show_in("1920×1080", fa, true), show_in("", fa, true)), ("1920×1080".into(), String::new()));
    }
}
