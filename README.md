# LBF Layout

**Puts your windows back where they were when monitors change** — part of [LBF Tools](https://github.com/LBF-Tools).

[فارسی](README.fa.md)

Docking or undocking a laptop, switching a monitor input, waking from sleep or reconnecting a Remote Desktop session
often scrambles window positions. LBF Layout remembers where windows were **for each display setup** and restores
them automatically when that setup comes back.

- Display setups are identified by the monitors' EDID-based device IDs and arrangement (`QueryDisplayConfig`).
- Positions are saved automatically a couple of seconds after you move, resize, minimize or maximize a window
  (event-driven, no polling; paused while displays are changing and while the PC is locked or asleep).
- Windows are matched by window, then by app + class + title, then by app + class. Maximized, minimized and snapped
  windows and per-monitor DPI are handled. A window that would end up on a screen that is not connected goes to the
  nearest one.
- Only windows of the current virtual desktop are remembered and moved.
- Without automatic restoring, the positions of a setup are kept until you restore them or move a window yourself.
- Stored on this PC only: the program names, classes and positions. Of window titles just a checksum is kept.
- **Named layouts:** save the current arrangement under a name and restore it from the window, by double-click, or with
  `lbflayout --restore "Name"` (e.g. from a shortcut with a hotkey).
- Windows of apps running as administrator can't be moved by a normal app; LBF Layout reports how many it skipped.

## Install

Portable: download the zip from [Releases](https://github.com/LBF-Tools/lbf-layout/releases), extract it anywhere and run
`lbflayout.exe`. The program is not signed yet, so Windows SmartScreen may warn on first start; `SHA256SUMS` on the release
page lets you check the download.

## Uninstall

1. Right-click the tray icon, untick **Start with Windows** if it is ticked, then choose **Exit**.
2. Delete the folder you extracted it to.
3. To delete your settings and data too, delete `%APPDATA%\LBF\layout` and `%LOCALAPPDATA%\LBF\layout`, as far as they exist.

With a file named `portable` next to the program, its data is in the `data` folder there instead. Preferences shared by all LBF
tools are in `%APPDATA%\LBF\common.toml`.

[Code signing policy](https://github.com/LBF-Tools/.github/blob/main/CODE_SIGNING.md) · [Privacy](https://github.com/LBF-Tools/.github/blob/main/PRIVACY.md)

MIT License.
