//! Application entry point.
//!
//! All of the app lives in the library; this file only owns process setup —
//! logging, the GPUI application, key bindings, the first window — so the view
//! and engine code stays testable.

// Peek is a desktop app, not a console tool: Windows gives every
// console-subsystem process a console window, and double-clicking the exe then
// leaves a black rectangle sitting behind the viewer. A GUI-subsystem process
// still inherits the standard handles it was started with, so `cargo run` and
// any launch from a terminal keep printing `RUST_LOG` output.
#![windows_subsystem = "windows"]

use gpui_kit::*;

use peek::{
  CloseTab, Filter, Find, GotoLine, NextBookmark, OpenFile, PeekApp, PrevBookmark, Replace,
  ToggleBookmark, ToggleTheme, ToggleViewMode,
};

fn main() {
  env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn"))
    .format_timestamp_secs()
    .init();

  gpui_kit::application()
    .with_assets(peek::assets::Assets)
    // Closing the last window ends the process. The should-close hook still
    // flushes the workspace first; the tray's Quit is just a second exit.
    .with_quit_mode(QuitMode::LastWindowClosed)
    .run(|cx| {
      gpui_kit::init(cx);
      // Installers staged by an earlier run are debris once this launch starts.
      peek::update::clean_staging_dir();
      gpui_kit::component::set_locale("zh-CN");
      // Light is the default: it matches the rest of the desktop and reads as
      // the neutral choice. `Ctrl+T` still swaps to the dark palette (and the
      // choice is not persisted yet — every start comes back here).
      peek::theme::install(cx, gpui_kit::component::theme::ThemeMode::Light);

      cx.bind_keys([
        KeyBinding::new("ctrl-o", OpenFile, None),
        KeyBinding::new("ctrl-f", Find, None),
        KeyBinding::new("ctrl-h", Replace, None),
        KeyBinding::new("ctrl-g", GotoLine, None),
        KeyBinding::new("ctrl-l", Filter, None),
        KeyBinding::new("ctrl-w", CloseTab, None),
        KeyBinding::new("ctrl-t", ToggleTheme, None),
        KeyBinding::new("ctrl-f4", CloseTab, None),
        KeyBinding::new("escape", CloseTab, None),
        // Table-only actions. They are bound globally, so they can fire while
        // the caret sits in a find field; the handlers check for a table first.
        KeyBinding::new("ctrl-shift-t", ToggleViewMode, None),
        KeyBinding::new("alt-m", ToggleBookmark, None),
        KeyBinding::new("f2", NextBookmark, None),
        KeyBinding::new("shift-f2", PrevBookmark, None),
      ]);

      let bounds = Bounds::centered(None, size(px(960.), px(680.)), cx);
      let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // 840×660 was the Tauri minimum; this window starts a little wider
        // because a log line is longer than a dialog, and shrinks no further
        // than the point where the gutter and the toolbar both still fit.
        window_min_size: Some(size(px(560.), px(400.))),
        // The app draws its own title bar (see `title_bar` in main_view):
        // `appears_transparent` makes the Windows backend skip the
        // non-client title area, which is one 36px row for the document, the
        // actions, the two dropdowns and the window buttons. The frame stays,
        // so the edges still resize the window.
        titlebar: Some(TitlebarOptions {
          title: Some("Peek".into()),
          appears_transparent: true,
          ..Default::default()
        }),
        app_id: Some("com.tansen.peek".into()),
        ..Default::default()
      };

      // gpui-kit 0.13 opens windows asynchronously: the handle only exists once
      // the platform has created it. Everything that needs that handle — the
      // close hook, the tray, the first paint work — therefore runs in the task
      // that resolves it, not here.
      cx.spawn(async move |cx| {
        let opened = cx.update(|cx| {
          gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| PeekApp::new(window, cx)))
        });
        let (handle, view) = match opened.await {
          Ok(opened) => opened,
          // Nothing is on screen to report this, so the log is the only record.
          Err(e) => {
            log::error!("failed to open the main window: {e}");
            return;
          }
        };

        cx.update(|cx| {
          peek::platform::boot(handle, view.clone(), cx);

          // Defer the startup file until after the first frame, so the window
          // has a surface before a large memory map lands.
          cx.defer(move |cx| {
            if let Some(path) = peek::platform::take_pending_path(&view, cx) {
              let _ = handle.update(cx, |_, window, cx| {
                view.update(cx, |app, cx| app.open_path(path, window, cx));
              });
            } else {
              // No command-line file: put back the workspace from last time.
              let _ = handle.update(cx, |_, window, cx| {
                view.update(cx, |app, cx| app.restore_session(window, cx));
              });
            }
          });
        });
      })
      .detach();
    });
}
