# LBF Layout

**Puts your windows back where they were when monitors change** — part of [LBF Tools](https://github.com/LBF-Tools).

[فارسی](README.fa.md)

Docking or undocking a laptop, switching a monitor input, waking from sleep or reconnecting a Remote Desktop session
often scrambles window positions. LBF Layout remembers where windows were **for each display setup** and restores
them automatically when that setup comes back.

- Display setups are identified by the monitors' EDID-based device IDs and arrangement (`QueryDisplayConfig`).
- Positions are saved automatically a couple of seconds after you move, resize, minimize or maximize a window
  (event-driven, no polling; paused while displays are changing).
- Windows are matched by window, then by app + class + title, then by app + class. Maximized/minimized states and
  per-monitor DPI are handled.
- **Named layouts:** save the current arrangement under a name and restore it from the window, by double-click, or with
  `lbflayout --restore "Name"` (e.g. from a shortcut with a hotkey).
- Windows of apps running as administrator can't be moved by a normal app; LBF Layout reports how many it skipped.

MIT License.
