//! Platform integration: tray, close-to-tray, and the startup file argument.

pub mod tray;
pub mod window;

use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt as _;
use gpui_kit::*;

use crate::app::PeekApp;

/// Wire the window's close button to "hide instead of quit", and bring up the
/// tray. Called once, from the `run` closure, after the window exists.
pub fn boot(handle: AnyWindowHandle, view: Entity<PeekApp>, cx: &mut App) {
  // Closing to the tray: return `false` from the should-close hook to keep the
  // window alive, and hide it through Win32 because GPUI has no `hide()`.
  let view_for_close = view.clone();
  let _ = handle.update(cx, |_, window, cx| {
    window.on_window_should_close(cx, move |window, cx| {
      close_to_tray(&view_for_close, window, cx);
      false
    });
  });

  // Tray. A failure here must not take the app down: without a tray the window
  // just behaves like a normal window that quits when closed... except the hook
  // above hides it, so log and carry on rather than panic.
  match tray::Tray::new(tray::tray_icon_rgba()) {
    Ok(tray) => {
      tray::spawn_menu_poll(handle, view.clone(), tray, cx).detach();
    }
    Err(e) => {
      log::error!("tray icon unavailable: {e}");
      // Without a tray there is no way back from a hidden window, so let the
      // close button actually close.
      let _ = handle.update(cx, |_, window, cx| {
        window.on_window_should_close(cx, |_, _| true);
      });
    }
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

/// Remember the workspace and hide the window instead of quitting.
///
/// Used by the system close button: Windows delivers it through
/// `on_window_should_close`, where no `&mut PeekApp` is held.
pub fn close_to_tray(view: &Entity<PeekApp>, window: &mut Window, cx: &mut App) {
  let _ = view.update(cx, |app, cx| close_to_tray_from(app, window, cx));
}

/// Close-to-tray for a view listener that already holds `&mut PeekApp`.
///
/// [`close_to_tray`] re-enters the entity through `Entity::update`; doing that
/// from the view's own listener leases `PeekApp` twice and panics (AGENTS §4.9),
/// which aborted the process when the title-bar close button was clicked. The
/// listener hands its `&mut self` over instead.
///
/// Windows also routes the same click through `on_window_should_close`, so the
/// second call finds the window already hidden and stops there: one save, one
/// notification.
pub fn close_to_tray_from(app: &mut PeekApp, window: &mut Window, cx: &mut App) {
  // The second invocation (Windows also sends WM_CLOSE) finds the window
  // already hidden; nothing left to save or announce.
  if !window.is_visible() {
    return;
  }
  // Hiding is the last moment the app is guaranteed a frame; remember the
  // workspace before the window goes away.
  app.save_session_now();
  // The headless test platform has no Win32 handle (and `minimize` is
  // unimplemented there); `save_session_now` skips itself under `cfg!(test)`
  // for the same reason.
  if !cfg!(test) {
    window::hide_window(window);
  }
  window.push_notification(
    Notification::info("Peek 仍在后台运行，可从托盘图标恢复"),
    cx,
  );
}

/// Consume the startup path, if any, once the view is rendered.
pub fn take_pending_path(view: &Entity<PeekApp>, cx: &mut App) -> Option<std::path::PathBuf> {
  view.update(cx, |app, _| app.pending_path.take())
}
