//! Window hide, which GPUI does not expose.
//!
//! `Window::hide()` does not exist and `Platform::hide()` is a no-op on
//! Windows, so closing to the tray needs the Win32 call directly. Everything
//! funnels through [`hide_window`] so the platform branch lives in one place.

use gpui_kit::*;

/// Hide the window without closing it. The process keeps running and the tray
/// icon stays; this is the whole of "close to tray".
pub fn hide_window(window: &mut Window) {
  #[cfg(windows)]
  {
    use raw_window_handle::HasWindowHandle;

    if let Ok(handle) = HasWindowHandle::window_handle(window as &Window) {
      if let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};

        // SAFETY: the handle comes from GPUI's own platform window and is valid
        // for the lifetime of the window we are holding a `&mut` to.
        unsafe {
          let _ = ShowWindow(HWND(win32.hwnd.get() as *mut core::ffi::c_void), SW_HIDE);
        }
        return;
      }
    }
    // No usable native handle: fall back to minimizing, which keeps the
    // process alive even though the taskbar entry stays.
    window.minimize_window();
  }

  #[cfg(not(windows))]
  {
    // macOS and Linux both have a real minimize, and neither will be verified
    // on this machine; a minimized window is the honest fallback.
    window.minimize_window();
  }
}

/// Bring a hidden or minimized window back to the front.
pub fn show_window(window: &mut Window) {
  window.activate_window();
}
