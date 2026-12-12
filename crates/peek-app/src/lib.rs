//! Peek — a fast viewer for very large text files.
//!
//! Replaces the Tauri 2 shell and the React view with a single GPUI process:
//! no IPC boundary, no WebView, no Node build chain. The file engine
//! (`large-text-core`) is untouched.
//!
//! The library holds everything; `main.rs` only starts the application. Keeping
//! the view types in a lib target is also what lets the GPUI test harness
//! compile them — the generic instantiation of a whole view tree overflows the
//! stack when rustc builds it as a binary test target.

// `#[gpui_kit::test]` re-exports `gpui::test`; a glob import of the crate in a
// test module shadows `#[test]` with it, so each expansion produces another
// `#[test]` and rustc reports "recursion limit reached". Test modules therefore
// import what they use by name. The margin below is only for the view tree.
#![recursion_limit = "256"]

use gpui_kit::*;

pub mod actions;
pub mod app;
pub mod assets;
pub mod csv;
pub mod find_timing;
pub mod mem;
pub mod platform;
pub mod session;
pub mod session_state;
pub mod text_ops;
pub mod theme;
pub mod update;
pub mod views;

pub use app::PeekApp;

actions!(
  peek,
  [
    OpenFile,
    Find,
    Replace,
    GotoLine,
    CloseTab,
    ToggleTheme,
    ToggleViewMode,
    ToggleBookmark,
    NextBookmark,
    PrevBookmark,
    Filter
  ]
);

impl Focusable for PeekApp {
  fn focus_handle(&self, _cx: &App) -> FocusHandle {
    self.focus_handle.clone()
  }
}

impl Render for PeekApp {
  fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
    self.main_view(window, cx)
  }
}
