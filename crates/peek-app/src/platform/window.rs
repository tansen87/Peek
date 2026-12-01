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

/// Remove the compositor's accent outline around the window.
///
/// With "accent colour on title bars and window borders" enabled, Windows
/// outlines every framed window with a 1px line in the accent colour. Peek
/// fills its own frame, so the line survives as a stray blue hairline down the
/// left, right and bottom edges.
///
/// Windows 11 can recolour that outline per window (`DWMWA_BORDER_COLOR` with
/// `DWMWA_COLOR_NONE`). The attribute does not exist on Windows 10, where the
/// call fails; there the fallback is to switch DWM's non-client rendering off,
/// which is where the accent line comes from. The app draws its own title bar
/// and handles resize hit-testing itself, so nothing on screen depended on it —
/// the only cost is DWM's drop shadow.
pub fn remove_os_border(window: &Window) {
  #[cfg(windows)]
  {
    use raw_window_handle::HasWindowHandle;

    if let Ok(handle) = HasWindowHandle::window_handle(window) {
      if let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dwm::{
          DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
          DWMWA_NCRENDERING_POLICY,
        };

        let hwnd = HWND(win32.hwnd.get() as *mut core::ffi::c_void);
        let color = DWMWA_COLOR_NONE;
        // SAFETY: the handle comes from GPUI's own platform window and is valid
        // for the lifetime of the window we are holding a `&` to; `color` outlives
        // the call.
        let border = unsafe {
          DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &color as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
          )
        };

        if border.is_err() {
          let policy = DWMNCRP_DISABLED.0;
          // SAFETY: same handle as above; `policy` outlives the call.
          unsafe {
            let _ = DwmSetWindowAttribute(
              hwnd,
              DWMWA_NCRENDERING_POLICY,
              &policy as *const i32 as *const core::ffi::c_void,
              std::mem::size_of::<i32>() as u32,
            );
          }
        }
      }
    }
  }

  #[cfg(not(windows))]
  {
    let _ = window;
  }
}
