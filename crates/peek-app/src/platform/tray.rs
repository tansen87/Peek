//! System tray.
//!
//! `tray-icon` needs a thread that owns a message loop; GPUI's Windows backend
//! runs `GetMessageW`, and the tray is created inside the `run` closure, so the
//! requirement is met. Menu events arrive on a channel from another thread, so
//! they are polled on the foreground executor rather than touched directly.


use gpui_kit::*;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::app::PeekApp;

pub struct Tray {
  _icon: TrayIcon,
  show_id: String,
  quit_id: String,
}

impl Tray {
  /// Build the tray. The icon is the app's own 32px PNG, decoded at startup.
  pub fn new(icon_rgba: Option<(Vec<u8>, u32, u32)>) -> anyhow::Result<Self> {
    let menu = Menu::new();
    let show = MenuItem::new("显示 Peek", true, None);
    let quit = MenuItem::new("退出", true, None);
    menu.append_items(&[&show, &PredefinedMenuItem::separator(), &quit])?;

    let mut builder = TrayIconBuilder::new()
      .with_menu(Box::new(menu))
      .with_tooltip("Peek")
      // A left click should reveal the window, not open the menu; the menu is
      // one right click away.
      .with_menu_on_left_click(false);

    if let Some((rgba, width, height)) = icon_rgba {
      if let Ok(icon) = Icon::from_rgba(rgba, width, height) {
        builder = builder.with_icon(icon);
      }
    }

    let icon = builder.build()?;
    Ok(Self {
      _icon: icon,
      show_id: show.id().0.clone(),
      quit_id: quit.id().0.clone(),
    })
  }

  pub fn show_id(&self) -> &str {
    &self.show_id
  }

  pub fn quit_id(&self) -> &str {
    &self.quit_id
  }
}

/// Decode `crates/peek-app/icons/32x32.png` into raw RGBA for the tray.
///
/// The bytes are compiled in, so the tray never depends on the working
/// directory or on an install step.
pub fn tray_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
  let bytes = include_bytes!("../../icons/32x32.png");
  let decoder = png::Decoder::new(std::io::Cursor::new(bytes.as_slice()));
  let mut reader = decoder.read_info().ok()?;
  let mut buf = vec![0; reader.output_buffer_size()?];
  let info = reader.next_frame(&mut buf).ok()?;
  buf.truncate(info.buffer_size());

  let rgba = match info.color_type {
    png::ColorType::Rgba => buf,
    png::ColorType::Rgb => buf
      .chunks_exact(3)
      .flat_map(|p| [p[0], p[1], p[2], 255])
      .collect(),
    _ => return None,
  };

  Some((rgba, info.width, info.height))
}

/// Poll the tray menu channel on the foreground executor.
///
/// Returns a receiver task handle; dropping it stops the polling.
pub fn spawn_menu_poll(
  window: AnyWindowHandle,
  view: Entity<PeekApp>,
  tray: Tray,
  cx: &mut App,
) -> Task<()> {
  let menu_events = MenuEvent::receiver().clone();
  let show_id = tray.show_id().to_string();
  let quit_id = tray.quit_id().to_string();

  cx.spawn(async move |cx: &mut AsyncApp| {
    loop {
      // A short sleep keeps this off the hot path while staying responsive;
      // the channel has no async receiver in this version of tray-icon.
      let events: Vec<MenuEvent> = menu_events.try_iter().collect();
      for event in events {
        if event.id.0 == quit_id {
          // Remember the workspace before the process goes away; this is the
          // only quit path, so it is the last reliable save.
          let _ = cx.update(|cx| {
            let _ = view.update(cx, |app, _| app.save_session_now());
            cx.quit();
          });
          return;
        }
        if event.id.0 == show_id {
          let _ = window.update(cx, |_, window, _| {
            super::window::show_window(window);
          });
        }
      }
      cx.background_executor()
        .timer(std::time::Duration::from_millis(120))
        .await;
    }
  })
}
