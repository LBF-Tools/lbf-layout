app-title = LBF Layout
tray-tip = LBF Layout — remembering window positions
built-in-display = Built-in display
displays-now = This display setup: { $displays }
auto-restore = Restore window positions automatically when displays change
col-name = Layout
col-displays = Displays
col-windows = Windows
col-saved = Saved
auto-current = Automatic (this setup)
auto-other = Automatic (other setup)
name-cue = Name for a new layout…
save-layout = Save current
restore-layout = Restore
delete-layout = Delete
hint = Positions are saved automatically a moment after you move windows. Double-click a layout to restore it.
restore-failed = { $count } could not be moved (they may run as administrator)
new-setup = New display setup — positions will be remembered from now on.
menu-open = Open LBF Layout
menu-restore = Restore windows for this setup
menu-autostart = Start with Windows
menu-about = About LBF Layout
menu-exit = Exit
no-such-layout = There is no layout named “{ $name }”.
saved = { $count ->
    [one] Saved “{ $name }” with one window.
   *[other] Saved “{ $name }” with { $count } windows.
  }
restored = { $count ->
    [one] Restored one window.
   *[other] Restored { $count } windows.
  }
offer = Positions for these displays are remembered: “Restore” brings them back.
ask-replace = There is already a layout named “{ $name }”. Replace it?
ask-delete = Delete the layout “{ $name }”?
save-failed = The layouts could not be saved: { $error }
