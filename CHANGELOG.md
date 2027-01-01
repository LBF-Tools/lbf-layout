# Changelog

## 0.1.1 — 2027-01-01

- Fixed: after changing the language, saved layouts still showed the name of the built-in display in the old one. Layouts that are
  already saved are corrected too.

## 0.1.0 — 2027-01-01

- Display-setup fingerprint (QueryDisplayConfig + monitor device paths), automatic event-driven snapshots per setup.
- Automatic restore after display change, resume and session reconnect; max/min states, DPI-safe double placement, elevated-window reporting.
- Named layouts (save/restore/delete, `--restore NAME`), tray menu, start with Windows, English and Persian UI.
- Checked before the first release (2027-01-01), fixed:
  - when a monitor was away only for a moment (sleep, switching its input), nothing was restored and the scrambled positions
    were saved over the good ones; the same when windows were moved before Windows reported the change, and while the PC was
    locked;
  - without automatic restoring, the good positions were overwritten seconds after the displays changed, before one could
    restore them;
  - saving under a name that exists and deleting a layout happened without a question;
  - a file of layouts that was in use at the start was replaced by an empty one; failed saving was not reported;
  - snapped windows were not remembered, minimised windows forgot that they were maximised, and a maximised window stayed on
    the wrong monitor;
  - windows could be put on a screen that is not connected;
  - after a restart of the PC windows of one program could be mixed up, and Store apps got each other's places;
  - window titles were stored as text, now only a checksum;
  - the file was written again after every event although nothing had moved; automatic layouts piled up without end;
  - the tray menu came twice, and the icon was lost when Explorer restarted; `--restore` with an unknown name said nothing;
  - Persian: width and height of the built-in display were swapped.
- Not yet: per-app rules, hotkeys inside the app, virtual desktops, launching missing apps.
