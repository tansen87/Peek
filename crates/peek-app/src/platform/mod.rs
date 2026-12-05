//! Platform integration: tray, close-to-tray, and the startup file argument.

pub mod tray;
pub mod window;

use gpui_kit::*;

use crate::app::PeekApp;

/// Wire the window's close button to "save and quit", and bring up the tray.
/// Called once, from the `run` closure, after the window exists.
pub fn boot(handle: AnyWindowHandle, view: Entity<PeekApp>, cx: &mut App) {
  // Closing really closes: the workspace is flushed in the should-close hook,
  // `true` lets the window go, and `QuitMode::LastWindowClosed` turns the last
  // window's disappearance into a process exit.
  let view_for_close = view.clone();
  let _ = handle.update(cx, |_, window, cx| {
    window.on_window_should_close(cx, move |_, cx| {
      let _ = view_for_close.update(cx, |app, _| app.save_session_now());
      true
    });
  });

  // The tray is a convenience while the window is open (show / quit); closing
  // no longer hides into it, so a failure only means one less shortcut.
  match tray::Tray::new(tray::tray_icon_rgba()) {
    Ok(tray) => {
      tray::spawn_menu_poll(handle, view.clone(), tray, cx).detach();
    }
    Err(e) => log::error!("tray icon unavailable: {e}"),
  }

  // Windows 11 outlines a focused window in the system accent colour. The app
  // fills the frame itself, so that line is just a blue hairline on three
  // edges; ask DWM to drop it before the first frame.
  let _ = handle.update(cx, |_, window, _| window::remove_os_border(window));

  // Automatic update check: one loop per process, 30 s after this point, then
  // once a day. The panel's manual entry shares the same state.
  let _ = view.update(cx, |app, cx| app.start_auto_update_loop(cx));

  // Start with focus on the view so the very first keystroke has an owner.
  let focus_handle = view.read(cx).focus_handle.clone();
  let _ = handle.update(cx, |_, window, cx| {
    focus_handle.focus(window, cx);
  });

  // A file passed on the command line opens as soon as the window is up.
  if let Some(path) = std::env::args().nth(1).map(|arg| crate::text_ops::resolve_path(&arg)) {
    let _ = view.update(cx, |app, cx| {
      app.pending_path = Some(path);
      cx.notify();
    });
  }
}

/// Consume the startup path, if any, once the view is rendered.
pub fn take_pending_path(view: &Entity<PeekApp>, cx: &mut App) -> Option<std::path::PathBuf> {
  view.update(cx, |app, _| app.pending_path.take())
}
