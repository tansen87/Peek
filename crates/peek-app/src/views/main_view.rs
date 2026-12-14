//! The main view: one toolbar, a tab strip, the line grid, a results strip and
//! a status bar.
//!
//! Layout follows the product, not a template. A file viewer is read for hours,
//! so the chrome is 32px tall, the gutter is one fixed column, and every row is
//! the same 22px, which lets the eye track horizontally without a printed rule.
//! The only saturated surfaces are the amber rule under the active tab and the
//! wash behind a hit.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{
  ActiveTheme as _, Disableable as _, IconName, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode, ScrollableElement as _};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::assets::IconName as UiIcon;
use gpui_kit::component::Icon;
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::base::SelectableText;
use gpui_kit::base::input::Copy as CopyText;
use gpui_kit::*;

use crate::app::{Panel, PeekApp, StatusLeft, TitleMenu, UpdatePhase, ViewMode};
use crate::theme;

/// One row, in pixels. Every height in the grid derives from it, so the gutter
/// and the code column cannot drift apart. 24 keeps the 4px rhythm the rest of
/// the chrome follows and matches the `h-6` rows of the original view.
pub const ROW_HEIGHT: f32 = 24.0;
/// Gutter width: seven digits at 12px mono, right aligned, plus a 16px mark
/// lane for bookmarks, so the number column never shifts when a mark appears.
pub const GUTTER_WIDTH: f32 = 80.0;
/// Width of the bookmark lane inside the gutter.
const MARK_LANE: f32 = 16.0;
/// Rows in the results strip before it scrolls. The strip starts this tall and
/// the divider above it lets the reader drag it taller.
const RESULT_ROWS: usize = 6;
/// The strip's header row: tabs and the close button.
const RESULTS_HEADER: f32 = 28.0;
/// The title bar's height. The window's own title bar is hidden, so this is the
/// whole top of the frame: tall enough for a 24px control with air around it,
/// and the same 36px Windows uses for its caption buttons.
pub const TITLE_BAR_HEIGHT: f32 = 36.0;
/// Width of the update popup. Wide enough for a release note line without
/// turning into a dialog.
const UPDATE_PANEL_WIDTH: f32 = 320.0;
/// How tall the strip is when it first appears.
fn results_default_height() -> Pixels {
  px(RESULTS_HEADER + RESULT_ROWS as f32 * ROW_HEIGHT)
}

/// The five delimiters the table can be split on, in the order the menu lists
/// them.
const DELIMITERS: [char; 5] = [',', '\t', ';', '|', '^'];

/// The encodings offered in the title bar's menu. The full list is nineteen
/// long and lives in the dialog behind "更多编码…", which can be searched.
const COMMON_ENCODINGS: [(&str, &str); 6] = [
  ("UTF-8", "UTF-8"),
  ("UTF-16LE", "UTF-16LE"),
  ("UTF-16BE", "UTF-16BE"),
  ("GBK", "简体中文 (GBK)"),
  ("GB18030", "简体中文 (GB18030)"),
  ("BIG5", "繁体中文 (BIG5)"),
];

/// What the title bar prints for a delimiter: the character itself, with a tab
/// spelled out because it has no visible form.
fn delimiter_glyph(delimiter: char) -> &'static str {
  match delimiter {
    ',' => ",",
    '\t' => "\\t",
    ';' => ";",
    '|' => "|",
    '^' => "^",
    _ => "?",
  }
}

/// One of the three window buttons: a caption-button hitbox for the platform,
/// plus the handler that runs when the platform does not route non-client hit
/// tests (only Windows is verified).
fn window_button(
  id: &'static str,
  icon: UiIcon,
  area: WindowControlArea,
  danger: bool,
  cx: &App,
  handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
  let muted = cx.theme().muted_foreground;
  let text = cx.theme().foreground;
  // The close button turns red, the way every Windows title bar does. Both
  // colours come from the palette: a literal here would be the one hex value in
  // the whole view layer.
  let (hover_bg, hover_fg) = if danger {
    (cx.theme().danger, cx.theme().danger_foreground)
  } else {
    (cx.theme().list_hover, text)
  };
  div()
    .id(id)
    .test_support()
    .window_control_area(area)
    .w(px(46.))
    .h_full()
    .flex()
    .items_center()
    .justify_center()
    .text_color(muted)
    .hover(move |this| this.bg(hover_bg).text_color(hover_fg))
    .on_mouse_down(MouseButton::Left, handler)
    .child(Icon::new(icon).size(px(12.)))
    .into_any_element()
}

/// The small grey title above a dropdown's items.
fn menu_heading(label: &'static str, color: Hsla) -> AnyElement {
  div()
    .px(px(8.))
    .pt(px(6.))
    .pb(px(3.))
    .text_size(px(10.5))
    .text_color(color)
    .child(label)
    .into_any_element()
}

/// One row inside a dropdown: check, label, optional monospace value, and what
/// picking it does.
fn menu_row(
  id: impl Into<ElementId>,
  label: SharedString,
  value: Option<SharedString>,
  checked: bool,
  cx: &App,
  handler: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
  let text = cx.theme().foreground;
  let muted = cx.theme().muted_foreground;
  let accent = cx.theme().warning;
  let hover = cx.theme().list_hover;
  let mono = cx.theme().mono_font_family.clone();
  div()
    .id(id)
    .test_support()
    .h(px(28.))
    .px(px(8.))
    .rounded(px(4.))
    .flex()
    .items_center()
    .gap(px(8.))
    .hover(move |this| this.bg(hover))
    .child(
      div()
        .w(px(12.))
        .flex_shrink_0()
        .flex()
        .justify_center()
        .when(checked, |this| {
          this.child(Icon::new(UiIcon::Check).size(px(12.)).text_color(accent))
        }),
    )
    .child(div().text_size(px(12.)).text_color(text).child(label))
    .when_some(value, |this, value| {
      this.child(
        div()
          .ml_auto()
          .text_size(px(11.5))
          .font_family(mono)
          .text_color(muted)
          .child(value),
      )
    })
    .on_mouse_down(MouseButton::Left, handler)
    .into_any_element()
}

/// A quiet line of explanation inside the update card.
fn muted_line(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
  div()
    .text_size(px(11.))
    .text_color(color)
    .child(text.into())
    .into_any_element()
}

/// One icon + one sentence, for "up to date" / "downloaded".
fn update_status_line(icon: UiIcon, label: &str, color: Hsla) -> AnyElement {
  h_flex()
    .items_center()
    .gap(px(6.))
    .child(Icon::new(icon).size(px(14.)).text_color(color))
    .child(
      div()
        .text_size(px(12.))
        .text_color(color)
        .child(SharedString::from(label)),
    )
    .into_any_element()
}

fn download_percent(got: u64, total: Option<u64>) -> u32 {
  match total {
    Some(total) if total > 0 => ((got.min(total) as f64 / total as f64) * 100.0).round() as u32,
    _ => 0,
  }
}

fn human_bytes(bytes: u64) -> String {
  const MB: f64 = 1024.0 * 1024.0;
  if bytes as f64 >= MB {
    format!("{:.1} MB", bytes as f64 / MB)
  } else {
    format!("{:.0} KB", bytes as f64 / 1024.0)
  }
}

impl PeekApp {
  pub fn main_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    // Shortcuts arrive with only `&mut App`, so they leave a request behind and
    // it is honoured here, where a `Window` exists to attach a dialog to.
    if let Some(panel) = self.pending_panel.take() {
      // Open only. Toggling here raced the global action listener: one handler
      // opened the dialog and the other closed it in the same frame, leaving
      // nothing on screen.
      if self.panel != panel || !window.has_active_dialog(cx) {
        self.open_panel(panel, window, cx);
      }
    }
    if std::mem::take(&mut self.pending_file_dialog) {
      self.pick_file(window, cx);
    }

    let background = cx.theme().background;
    let foreground = cx.theme().foreground;
    let strip = self.panel.is_strip().then(|| self.find_bar(window, cx));

    v_flex()
      .size_full()
      .bg(background)
      .text_color(foreground)
      .track_focus(&self.focus_handle)
      // NOTE: no click-to-refocus here. A root mouse-down fires for clicks on
      // the find strip too, and it would steal the caret right back out of the
      // input the user just clicked. The hand-back lives on the grid, the one
      // surface where "I am done typing" is what a click means.
      // Capture, don't bubble: an `InputState` swallows Ctrl+F/Ctrl+H/Ctrl+G
      // during the bubble phase, so a bubbling handler would be dead whenever
      // the caret sits in a field — which, in this app, is most of the time.
      .on_action(cx.listener(|this, _: &crate::OpenFile, window, cx| {
        this.pick_file(window, cx)
      }))
      .on_action(cx.listener(|this, _: &crate::Find, window, cx| {
        this.toggle_panel(Panel::Find, window, cx)
      }))
      .on_action(cx.listener(|this, _: &crate::Replace, window, cx| {
        this.toggle_panel(Panel::Replace, window, cx)
      }))
      .on_action(cx.listener(|this, _: &crate::GotoLine, window, cx| {
        this.toggle_panel(Panel::Goto, window, cx)
      }))
      .on_action(cx.listener(|this, _: &crate::Filter, window, cx| {
        this.toggle_panel(Panel::Filter, window, cx)
      }))
      .on_action(cx.listener(|this, _: &crate::CloseTab, window, cx| {
        this.close_panel(window, cx)
      }))
      .on_action(cx.listener(|this, _: &crate::ToggleViewMode, _, cx| {
        this.toggle_view_mode(cx)
      }))
      .on_action(cx.listener(|this, _: &crate::ToggleBookmark, _, cx| {
        this.toggle_bookmark(cx)
      }))
      .on_action(cx.listener(|this, _: &crate::NextBookmark, window, cx| {
        this.step_bookmark(true, window, cx)
      }))
      .on_action(cx.listener(|this, _: &crate::PrevBookmark, window, cx| {
        this.step_bookmark(false, window, cx)
      }))
      // A real text selection is the precise answer, and the framework's copy
      // action (on the base `Root`) already handles it. This only covers the
      // other kind of selection: a whole line picked by clicking its number.
      // An action listener consumes what it sees, so every path that does not
      // copy has to hand the action on explicitly.
      .on_action(cx.listener(|this, _: &CopyText, window, cx| {
        if gpui_kit::base::TextSelection::has_selection(window, cx) {
          cx.propagate();
          return;
        }
        // The table's selection is a rectangle of cells, not a text range, so
        // it is copied as TSV before the line-pick fallback is considered.
        if let Some(tsv) = this.selection_tsv() {
          cx.write_to_clipboard(ClipboardItem::new_string(tsv));
          return;
        }
        let Some(text) = this.selected_row_text() else {
          cx.propagate();
          return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
      }))
      .on_action(cx.listener(|_, _: &crate::ToggleTheme, _, cx| {
        theme::toggle(cx);
        cx.notify();
      }))
      .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
        if let Some(path) = paths.paths().first() {
          this.open_path(path.clone(), window, cx);
        }
      }))
      .child(self.title_bar(window, cx))
      .child(self.tab_strip(window, cx))
      .when_some(strip, |this, bar| this.child(bar))
      .child(self.body(window, cx))
      .child(self.status_bar(window, cx))
      // A dropdown is drawn after everything else, in window coordinates: the
      // scrim catches the next click, the popup hangs under its trigger. Both are
      // absolute children of the root, so the later one paints on top. The scrim
      // occludes: without it the click that picks a menu row also lands on the
      // cell underneath (a table cell has a mouse-down handler), selecting it.
      .when(self.title_menu.is_some(), |this| {
        this.child(
          div()
            .id("title-menu-scrim")
            .absolute()
            .top(px(TITLE_BAR_HEIGHT))
            .left(px(0.))
            .right(px(0.))
            .bottom(px(0.))
            .occlude()
            .on_mouse_down(
              MouseButton::Left,
              cx.listener(|this, _, window, cx| this.close_title_menu(window, cx)),
            ),
        )
      })
      .when_some(self.title_menu, |this, menu| {
        this.child(self.title_popup(menu, window, cx))
      })
      .into_any_element()
  }

  /// The window's own title bar.
  ///
  /// The system title bar is hidden (`WindowOptions::titlebar.appears_transparent`),
  /// so this single row is all of the chrome above the tabs: the actions on the
  /// left, the document path centered in its drag band, then the table menu, the
  /// encoding dropdown, the theme and the window buttons. It replaces what used
  /// to be two rows — a system title repeating the tab's file name, and a toolbar
  /// of five equal text buttons.
  ///
  /// The centered band is also the drag surface: Windows routes presses on a
  /// `WindowControlArea::Drag` hitbox to `WM_NCHITTEST`/`HTCAPTION`, which is
  /// what makes dragging and double-click-to-maximize work with no code here.
  fn title_bar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let has_doc = self.has_document();
    let has_table = self.table().is_some();
    let is_dark = cx.theme().mode.is_dark();
    let hairline = theme::hairline(cx);
    let muted = cx.theme().muted_foreground;
    let faint = muted.opacity(0.72);
    let text = cx.theme().foreground;

    // A: the document, centered. `title_path` splits the folder chain from the
    // file name so the chain ellipsizes first and the name stays legible. The
    // whole band is the drag surface: Windows routes presses on a
    // `WindowControlArea::Drag` hitbox to `WM_NCHITTEST`/`HTCAPTION`, so the
    // empty space on either side of the path moves the window too.
    let (chain, leaf) = match self.title_path() {
      Some((chain, leaf)) => (Some(chain), leaf),
      None => (None, String::from("拖入文件，或按 Ctrl+O 打开")),
    };
    let empty = chain.is_none();
    let path = h_flex()
      .id("title-path-text")
      .test_support()
      .min_w_0()
      .items_center()
      .gap(px(0.))
      .when_some(chain, |this, chain| {
        this.child(
          div()
            .min_w_0()
            .flex_shrink(999.)
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(12.))
            .text_color(muted)
            .child(SharedString::from(chain)),
        )
        .child(div().flex_shrink_0().text_size(px(12.)).text_color(faint).child("/"))
      })
      .child(
        div()
          .min_w_0()
          .flex_shrink(1.)
          .overflow_hidden()
          .whitespace_nowrap()
          .text_ellipsis()
          .text_size(px(12.))
          .text_color(if empty { muted } else { text })
          .child(SharedString::from(leaf)),
      );

    let path_band = h_flex()
      .id("title-path")
      .test_support()
      .window_control_area(WindowControlArea::Drag)
      .flex_1()
      .min_w_0()
      .h_full()
      .justify_center()
      .items_center()
      .px_3()
      .child(path);

    // B: the document actions. Icons only — the tooltip carries the word and its
    // keycap, which is the whole point for a keyboard-first reader.
    let actions = h_flex()
      .flex_shrink_0()
      .items_center()
      .gap(px(2.))
      .pl_2()
      .pr_1()
      .child(
        Button::new("open")
          .ghost()
          .small()
          .icon(UiIcon::FolderOpen)
          .tooltip("打开 · Ctrl+O")
          .on_click(cx.listener(|this, _, window, cx| this.pick_file(window, cx))),
      )
      .child(
        Button::new("find")
          .ghost()
          .small()
          .icon(UiIcon::Search)
          .tooltip("查找 · Ctrl+F")
          .disabled(!has_doc)
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Find, window, cx)
          })),
      )
      .child(
        Button::new("replace")
          .ghost()
          .small()
          .icon(UiIcon::ArrowLeftRight)
          .tooltip("替换 · Ctrl+H")
          .disabled(!has_doc)
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Replace, window, cx)
          })),
      )
      .child(
        Button::new("goto")
          .ghost()
          .small()
          .icon(UiIcon::CornerDownRight)
          .tooltip("跳到行 · Ctrl+G")
          .disabled(!has_doc)
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Goto, window, cx)
          })),
      )
      .child(
        Button::new("filter")
          .ghost()
          .small()
          .icon(UiIcon::Funnel)
          .tooltip("列筛选 · Ctrl+L")
          .disabled(!has_doc || !has_table)
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Filter, window, cx)
          })),
      )
      .child(
        Button::new("bookmark")
          .ghost()
          .small()
          .icon(UiIcon::Bookmark)
          .tooltip("标记这一行 · Alt+M")
          .disabled(!has_doc)
          .on_click(cx.listener(|this, _, _, cx| this.toggle_bookmark(cx))),
      );

    // C: the table menu, the encoding dropdown and the theme. View mode and
    // delimiter are both table presentation, so they live in one menu; its
    // trigger names the presentation that is live now. It sits with the actions
    // (left of the path) so the path lands close to the window's centre: the
    // caption buttons on the right are far wider than the action cluster, and a
    // right-side table menu would push the path visibly left.
    let table_mode = self.is_table_mode();
    let table_label: SharedString = if table_mode { "表格".into() } else { "文本".into() };
    let table_slot = has_table.then(|| {
      h_flex()
        .flex_shrink_0()
        .items_center()
        .pl_1()
        .child(self.title_select("table-menu", table_label, TitleMenu::Table, cx))
        .into_any_element()
    });
    let encoding = self
      .active_tab()
      .map(|tab| tab.encoding.clone())
      .unwrap_or_else(|| SharedString::from("编码"));
    let encoding_select = self.title_select("encoding", encoding, TitleMenu::Encoding, cx);

    let settings = h_flex()
      .flex_shrink_0()
      .items_center()
      .gap(px(6.))
      .px_1p5()
      .child(encoding_select)
      .child(self.update_button(cx))
      .child(
        Button::new("theme")
          .ghost()
          .small()
          .icon(if is_dark { UiIcon::Moon } else { UiIcon::Sun })
          .tooltip("切换主题 · Ctrl+T")
          .on_click(cx.listener(|_, _, _, cx| {
            theme::toggle(cx);
            cx.notify();
          })),
      );

    // D: the window buttons. The hitbox is what Windows turns into the caption
    // buttons; the click handler is the fallback for a platform that does not
    // route non-client hit tests, so exactly one of the two ever runs.
    let window_buttons = h_flex()
      .flex_shrink_0()
      .h_full()
      .items_center()
      .child(window_button(
        "win-min",
        UiIcon::Minus,
        WindowControlArea::Min,
        false,
        cx,
        cx.listener(|_, _, window, _| window.minimize_window()),
      ))
      .child(window_button(
        "win-max",
        UiIcon::Square,
        WindowControlArea::Max,
        false,
        cx,
        cx.listener(|_, _, window, _| window.zoom_window()),
      ))
      .child(window_button(
        "win-close",
        UiIcon::Close,
        WindowControlArea::Close,
        true,
        cx,
        // Closing quits: flush the workspace, then let the window go.
        // `QuitMode::LastWindowClosed` turns that into a process exit. The
        // listener already holds `&mut PeekApp`, so nothing re-enters the
        // entity (AGENTS §4.9).
        cx.listener(|this, _, window, _cx| {
          this.save_session_now();
          window.remove_window();
        }),
      ));

    h_flex()
      .h(px(TITLE_BAR_HEIGHT))
      .w_full()
      .items_center()
      .bg(cx.theme().title_bar)
      .border_b_1()
      .border_color(hairline)
      .child(actions)
      .when_some(table_slot, |this, slot| {
        this
          .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
          .child(slot)
      })
      .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
      .child(path_band)
      .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().bg(hairline))
      .child(settings)
      .child(div().w(px(1.)).h(px(16.)).flex_shrink_0().mx_1().bg(hairline))
      .child(window_buttons)
      .into_any_element()
  }

  /// One title-bar dropdown trigger. The menu is a `deferred` child anchored to
  /// this trigger, so it paints over the grid rather than under it.
  fn title_select(
    &mut self,
    id: &'static str,
    value: SharedString,
    menu: TitleMenu,
    cx: &mut Context<Self>,
  ) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let text = cx.theme().foreground;
    let hover = cx.theme().list_hover;
    let mono = cx.theme().mono_font_family.clone();
    let open = self.title_menu == Some(menu);
    let slot = menu.index();
    let weak = cx.entity().downgrade();

    div()
      .id(id)
      .test_support()
      .h(px(24.))
      .flex_shrink_0()
      .px(px(6.))
      .rounded(px(4.))
      .flex()
      .items_center()
      .gap(px(4.))
      .when(open, |this| this.bg(hover))
      .when(!open, |this| this.hover(move |this| this.bg(hover)))
      .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, _, window, cx| this.toggle_title_menu(menu, window, cx)),
      )
      .child(
        div()
          .text_size(px(11.5))
          .font_family(mono)
          .text_color(text)
          .child(value),
      )
      .child(div().flex().items_center().text_color(muted).child(
        Icon::new(UiIcon::ChevronDown).size(px(12.)),
      ))
      // Remember where this trigger sits, so the popup can hang under it. Paint
      // runs every frame; the write is skipped unless the box actually moved,
      // which is what keeps it from re-entering the frame loop.
      .child(
        canvas(
          move |bounds, _, cx| {
            let Some(app) = weak.upgrade() else { return };
            let moved = app.read(cx).title_anchors[slot] != Some(bounds);
            if moved {
              app.update(cx, |app, cx| {
                app.title_anchors[slot] = Some(bounds);
                cx.notify();
              });
            }
          },
          |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
      )
      .into_any_element()
  }

  /// The open dropdown, hanging under the trigger it belongs to.
  fn title_popup(
    &mut self,
    menu: TitleMenu,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> AnyElement {
    let anchor = self.title_anchors[menu.index()]
      .map(|bounds| bounds.origin.x)
      .unwrap_or(px(8.));
    // The update surface is wider than a menu and its trigger sits near the
    // right edge, so it is clamped to the window instead of hanging off it.
    let left = match menu {
      TitleMenu::Update => {
        let width = px(UPDATE_PANEL_WIDTH);
        let limit = (window.bounds().size.width - width - px(8.)).max(px(8.));
        anchor.min(limit).max(px(8.))
      }
      _ => anchor,
    };
    div()
      .id("title-popup")
      .test_support()
      // Without this the scrim's hitbox is still "hovered" under the card, so
      // its mouse-down closes the popup on the way to a button inside it: the
      // button then sees its mouse-up over nothing and no `on_click` fires.
      .occlude()
      .absolute()
      .left(left)
      .top(px(TITLE_BAR_HEIGHT + 2.))
      .child(match menu {
        TitleMenu::Update => self.update_panel_body(cx),
        _ => self.title_menu_body(menu, cx),
      })
      .into_any_element()
  }

  /// The title bar's update entry: one icon that says what the updater is
  /// doing, with a dot while a release is waiting.
  fn update_button(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let accent = cx.theme().warning;
    let muted = cx.theme().muted_foreground;
    let (icon, tooltip) = match self.update.phase {
      UpdatePhase::Idle => (UiIcon::RefreshCw, SharedString::from("检查更新")),
      UpdatePhase::Checking => (UiIcon::LoaderCircle, SharedString::from("正在检查更新…")),
      UpdatePhase::UpToDate => (UiIcon::CircleCheck, SharedString::from("已是最新版本")),
      UpdatePhase::Available(ref info) => (
        UiIcon::RefreshCw,
        SharedString::from(format!("发现新版本 v{}", info.version)),
      ),
      UpdatePhase::Downloading { got, total, .. } => (
        UiIcon::LoaderCircle,
        SharedString::from(format!(
          "正在下载更新 {}%",
          download_percent(got, total)
        )),
      ),
      UpdatePhase::Ready { ref info, .. } => (
        UiIcon::CircleCheck,
        SharedString::from(format!("v{} 已下载，等待安装", info.version)),
      ),
      UpdatePhase::Failed(_) => (
        UiIcon::RefreshCw,
        SharedString::from("更新检查失败，点击查看"),
      ),
    };
    let badge = matches!(
      self.update.phase,
      UpdatePhase::Available(_) | UpdatePhase::Ready { .. }
    );
    let icon_color = if badge { accent } else { muted };
    let weak = cx.entity().downgrade();

    div()
      .id("update")
      .test_support()
      .relative()
      .flex_shrink_0()
      // Remember where the trigger sits, so the card hangs under it. The write
      // is skipped unless the box moved, which keeps it from re-entering the
      // frame loop. It is painted before the button, so the click still lands
      // on the button itself.
      .child(
        canvas(
          move |bounds, _, cx| {
            let Some(app) = weak.upgrade() else { return };
            let moved = app.read(cx).title_anchors[TitleMenu::Update.index()] != Some(bounds);
            if moved {
              app.update(cx, |app, cx| {
                app.title_anchors[TitleMenu::Update.index()] = Some(bounds);
                cx.notify();
              });
            }
          },
          |_, _, _, _| {},
        )
        .absolute()
        .inset_0(),
      )
      .child(
        Button::new("update-button")
          .ghost()
          .small()
          .icon(Icon::new(icon).text_color(icon_color))
          .tooltip(tooltip)
          .on_click(cx.listener(|this, _, window, cx| this.toggle_update_panel(window, cx))),
      )
      .when(badge, |this| {
        this.child(
          div()
            .absolute()
            .top(px(2.))
            .right(px(2.))
            .size(px(6.))
            .rounded_full()
            .bg(accent),
        )
      })
      .into_any_element()
  }

  /// The body of the update popup: one card, one action per phase.
  fn update_panel_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let bg = cx.theme().popover;
    let border = cx.theme().border;
    let hairline = theme::hairline(cx);
    let muted = cx.theme().muted_foreground;
    let text = cx.theme().foreground;
    let accent = cx.theme().warning;
    let danger = cx.theme().danger;

    let phase = self.update.phase.clone();
    let mut rows: Vec<AnyElement> = vec![
      h_flex()
        .items_center()
        .gap(px(6.))
        .child(div().text_size(px(12.)).text_color(text).child("软件更新"))
        .child(
          div()
            .ml_auto()
            .text_size(px(10.5))
            .text_color(muted)
            .child(SharedString::from(format!(
              "当前 v{}",
              crate::update::running_version()
            ))),
        )
        .into_any_element(),
    ];

    match phase {
      UpdatePhase::Idle => {
        rows.push(muted_line("点“检查更新”获取最新版本", muted));
        rows.push(self.update_check_button("检查更新", cx));
      }
      UpdatePhase::Checking => {
        rows.push(
          h_flex()
            .items_center()
            .gap(px(8.))
            .child(Spinner::new().small().color(accent))
            .child(muted_line("正在检查更新…", muted))
            .into_any_element(),
        );
      }
      UpdatePhase::UpToDate => {
        rows.push(update_status_line(
          UiIcon::CircleCheck,
          "已是最新版本",
          muted,
        ));
        rows.push(self.update_check_button("再次检查", cx));
      }
      UpdatePhase::Available(info) => {
        rows.push(
          h_flex()
            .items_center()
            .gap(px(6.))
            .child(Icon::new(UiIcon::RefreshCw).size(px(14.)).text_color(accent))
            .child(
              div()
                .text_size(px(12.))
                .text_color(text)
                .child(SharedString::from(format!("发现新版本 v{}", info.version))),
            )
            .into_any_element(),
        );
        if !info.notes.trim().is_empty() {
          rows.push(
            div()
              .max_h(px(72.))
              .overflow_hidden()
              .text_size(px(11.))
              .text_color(muted)
              .child(SharedString::from(info.notes.clone()))
              .into_any_element(),
          );
        }
        rows.push(
          h_flex()
            .gap(px(8.))
            .pt(px(2.))
            .child(
              Button::new("update-download")
                .primary()
                .small()
                .label("下载更新")
                .on_click(cx.listener(|this, _, _, cx| this.download_update(cx))),
            )
            .child(
              Button::new("update-later")
                .ghost()
                .small()
                .label("稍后")
                .on_click(cx.listener(|this, _, window, cx| this.close_title_menu(window, cx))),
            )
            .into_any_element(),
        );
      }
      UpdatePhase::Downloading {
        info,
        got,
        total,
      } => {
        let percent = download_percent(got, total);
        let title = if self.update.cancelling {
          format!("正在取消 v{}…", info.version)
        } else {
          format!("正在下载 v{}", info.version)
        };
        rows.push(muted_line(title, muted));
        rows.push(
          Progress::new("update-progress")
            .small()
            .value(percent as f32)
            .loading(total.is_none())
            .into_any_element(),
        );
        rows.push(
          h_flex()
            .items_center()
            .gap(px(8.))
            .child(
              div()
                .text_size(px(10.5))
                .text_color(muted)
                .child(SharedString::from(match total {
                  Some(total) => format!("{} / {}", human_bytes(got), human_bytes(total)),
                  None => format!("{} 已下载", human_bytes(got)),
                })),
            )
            .child(
              div()
                .ml_auto()
                .child(
                  Button::new("update-cancel")
                    .ghost()
                    .small()
                    .label(if self.update.cancelling {
                      "正在取消…"
                    } else {
                      "取消"
                    })
                    .disabled(self.update.cancelling)
                    .on_click(
                      cx.listener(|this, _, _, cx| this.cancel_update_download(cx)),
                    ),
                ),
            )
            .into_any_element(),
        );
      }
      UpdatePhase::Ready { info, bytes, .. } => {
        rows.push(update_status_line(
          UiIcon::CircleCheck,
          &format!("v{} 已下载（{}）", info.version, human_bytes(bytes)),
          text,
        ));
        rows.push(muted_line(
          "安装时 Peek 会退出，安装器会覆盖当前版本。",
          muted,
        ));
        rows.push(
          h_flex()
            .gap(px(8.))
            .pt(px(2.))
            .child(
              Button::new("update-install")
                .primary()
                .small()
                .label("安装并退出")
                .on_click(cx.listener(|this, _, _, cx| {
                  this.install_update(cx);
                })),
            )
            .child(
              Button::new("update-later")
                .ghost()
                .small()
                .label("稍后")
                .on_click(cx.listener(|this, _, window, cx| this.close_title_menu(window, cx))),
            )
            .into_any_element(),
        );
      }
      UpdatePhase::Failed(message) => {
        rows.push(
          h_flex()
            .items_start()
            .gap(px(6.))
            .child(Icon::new(UiIcon::CircleAlert).size(px(14.)).text_color(danger))
            .child(
              div()
                .flex_1()
                .min_w_0()
                .max_h(px(96.))
                .overflow_hidden()
                .text_size(px(11.))
                .text_color(muted)
                .child(SharedString::from(message)),
            )
            .into_any_element(),
        );
        rows.push(self.update_check_button("重试", cx));
      }
    }

    rows.push(div().h(px(1.)).bg(hairline).into_any_element());
    rows.push(
      div()
        .text_size(px(10.))
        .text_color(muted)
        .child("更新源：github.com/tansen87/Peek")
        .into_any_element(),
    );

    v_flex()
      .id("update-panel")
      .test_support()
      .w(px(UPDATE_PANEL_WIDTH))
      .gap(px(8.))
      .p(px(12.))
      .bg(bg)
      .border_1()
      .border_color(border)
      .rounded(px(6.))
      .shadow_lg()
      .children(rows)
      .into_any_element()
  }

  fn update_check_button(&mut self, label: &'static str, cx: &mut Context<Self>) -> AnyElement {
    Button::new("update-check")
      .primary()
      .small()
      .label(label)
      .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx)))
      .into_any_element()
  }

  /// The open dropdown, anchored below its trigger.
  fn title_menu_body(&mut self, menu: TitleMenu, cx: &mut Context<Self>) -> AnyElement {
    let bg = cx.theme().popover;
    let border = cx.theme().border;
    let hairline = theme::hairline(cx);
    let label_color = cx.theme().muted_foreground;

    let mut rows: Vec<AnyElement> = Vec::new();
    match menu {
      TitleMenu::Table => {
        let table_mode = self.is_table_mode();
        rows.push(menu_heading("视图", label_color));
        for (ix, (mode, name)) in [(ViewMode::Table, "表格"), (ViewMode::Text, "文本")]
          .into_iter()
          .enumerate()
        {
          rows.push(menu_row(
            ("menu-view", ix),
            SharedString::from(name),
            None,
            table_mode == (mode == ViewMode::Table),
            cx,
            cx.listener(move |this, _, window, cx| {
              this.close_title_menu(window, cx);
              this.set_view_mode(mode, cx);
            }),
          ));
        }

        rows.push(div().h(px(1.)).mx_1().my_1().bg(hairline).into_any_element());
        rows.push(menu_heading("分隔符", label_color));
        let active = self.table().map(|table| table.delimiter).unwrap_or(',');
        for (ix, delimiter) in DELIMITERS.iter().copied().enumerate() {
          let on = delimiter == active;
          rows.push(menu_row(
            ("menu-delimiter", ix),
            SharedString::from(crate::app::delimiter_label(delimiter)),
            Some(SharedString::from(delimiter_glyph(delimiter))),
            on,
            cx,
            cx.listener(move |this, _, window, cx| this.set_delimiter(delimiter, window, cx)),
          ));
        }
      }
      TitleMenu::Encoding => {
        let active = self
          .active_tab()
          .map(|tab| tab.encoding.to_string())
          .unwrap_or_default();
        rows.push(menu_heading("编码", label_color));
        for (ix, (value, name)) in COMMON_ENCODINGS.iter().enumerate() {
          let on = *value == active;
          let picked: SharedString = (*value).into();
          rows.push(menu_row(
            ("menu-encoding", ix),
            SharedString::from(*name),
            None,
            on,
            cx,
            cx.listener(move |this, _, window, cx| {
              this.close_title_menu(window, cx);
              this.apply_encoding(picked.clone(), window, cx);
            }),
          ));
        }
        rows.push(div().h(px(1.)).mx_1().my_1().bg(hairline).into_any_element());
        rows.push(menu_row(
          ("menu-encoding", COMMON_ENCODINGS.len()),
          SharedString::from("更多编码…"),
          None,
          false,
          cx,
          cx.listener(|this, _, window, cx| {
            this.close_title_menu(window, cx);
            this.toggle_panel(Panel::Encoding, window, cx);
          }),
        ));
      }
      // The update surface is a card, not a menu list; `title_popup` routes it
      // to `update_panel_body`.
      TitleMenu::Update => {}
    }

    v_flex()
      .id("title-menu")
      .test_support()
      .min_w(px(132.))
      .p(px(4.))
      .bg(bg)
      .border_1()
      .border_color(border)
      .rounded(px(6.))
      .shadow_lg()
      .children(rows)
      .into_any_element()
  }

  fn tab_strip(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let hairline = theme::hairline(cx);
    let muted = cx.theme().muted_foreground;

    div()
      .h(px(32.))
      .bg(cx.theme().tab_bar)
      .border_b_1()
      .border_color(hairline)
      .when(self.tabs.is_empty(), |this| {
        this.child(
          h_flex()
            .h(px(32.))
            .px_3()
            .items_center()
            .child(
              Label::new("拖入文件，或按 Ctrl+O 打开")
                .text_xs()
                .text_color(muted),
            ),
        )
      })
      .when(!self.tabs.is_empty(), |this| {
        this.child(
          TabBar::new("peek-tabs")
            .selected_index(self.active.unwrap_or(0))
            .on_click(cx.listener(|this, ix, window, cx| this.activate(*ix, window, cx)))
            .children(self.tabs.iter().enumerate().map(|(ix, tab)| {
              Tab::new()
                .label(tab.filename.clone())
                .suffix(
                  Button::new(("tab-close", ix))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Close)
                    .on_click(cx.listener(move |this, _, window, cx| {
                      this.close_tab(ix, window, cx)
                    })),
                )
            })),
        )
      })
      .into_any_element()
  }

  /// The line grid over the results strip, split by a divider the reader can
  /// drag: five rows of hits is a peek, not a list, and the only other way to
  /// see more was to click each hit and scroll the file.
  fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let grid = if self.is_table_mode() {
      self.table_area(window, cx)
    } else {
      self.grid_area(window, cx)
    };
    let results = self.has_bottom_panel().then(|| self.bottom_panel(window, cx));

    let mut split = v_resizable("peek-split").child(resizable_panel().child(grid));
    if let Some(results) = results {
      split = split.child(
        resizable_panel()
          .size(results_default_height())
          .size_range(px(RESULTS_HEADER + ROW_HEIGHT)..px(RESULTS_HEADER + 20. * ROW_HEIGHT))
          .child(results),
      );
    }

    div().flex_1().min_h_0().child(split).into_any_element()
  }

  /// The line grid plus the two scrollbars that belong to it.
  ///
  /// `uniform_list` paints no scrollbars of its own: a wheel was the only way to
  /// move, and a line wider than the window could not be read at all. Both bars
  /// share the list's handle, which is where both axes' offsets and limits live.
  fn grid_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let grid = self.line_grid(window, cx);
    let handle = self.scroll.0.borrow().base_handle.clone();
    let empty = self.list_len() == 0;

    // The gutter sits outside the horizontally scrolling list, and the frozen
    // overlay below paints the numbers at a fixed x. The scrollbar's hitbox is
    // the whole area (it includes that gutter strip), so its content size is
    // widened by the gutter; otherwise the bar tops out a gutter-width short,
    // exactly the way the table's bar did.
    let content = handle.max_offset();
    let bounds = handle.bounds().size;
    let scroll_size = size(
      content.x + bounds.width + px(GUTTER_WIDTH),
      content.y + bounds.height,
    );
    let body = if empty {
      grid
    } else {
      div()
        .relative()
        .w_full()
        .flex_1()
        .min_h_0()
        .child(
          h_flex()
            .size_full()
            .child(div().w(px(GUTTER_WIDTH)).h_full().flex_shrink_0())
            .child(div().flex_1().min_w_0().h_full().child(grid)),
        )
        .child(self.text_gutter(cx))
        .into_any_element()
    };

    v_flex()
      .w_full()
      .flex_1()
      .min_h_0()
      .relative()
      .track_focus(&self.focus_handle)
      .on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _, window, cx| {
          this.focus_handle.focus(window, cx);
        }),
      )
      .child(body)
      // Always, not on-scroll: an auto-hiding bar is invisible at rest, which
      // reads exactly like "this view has no scrollbars" to someone who has not
      // scrolled yet — the complaint that produced this.
      .child(
        Scrollbar::vertical(&handle)
          .scroll_size(scroll_size)
          .viewport_from_layout()
          .mode(ScrollbarMode::Always),
      )
      .child(
        Scrollbar::horizontal(&handle)
          .scroll_size(scroll_size)
          .viewport_from_layout()
          .mode(ScrollbarMode::Always),
      )
      .into_any_element()
  }

  /// The text view's row numbers, frozen at the left edge while the lines
  /// scroll sideways. Mirrors [`Self::table_gutter`] but without the table's
  /// hidden header line.
  fn text_gutter(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let total = self.list_len();
    let handle = self.scroll.0.borrow().base_handle.clone();
    let scroll_top = f32::from((-handle.offset().y).max(px(0.)));
    let rows_scrolled = scroll_top / ROW_HEIGHT;
    let first = rows_scrolled.floor() as usize;
    let frac = scroll_top - first as f32 * ROW_HEIGHT;
    let visible =
      (((f32::from(handle.bounds().size.height) / ROW_HEIGHT).ceil() as usize) + 2).max(60);
    let marks = self
      .active_tab()
      .map(|tab| tab.marks.clone())
      .unwrap_or_default();
    let picked = self.selected_row;
    let matched: std::collections::HashSet<usize> =
      self.matches.iter().map(|m| m.line_number).collect();

    let gutter_bg = theme::gutter(cx);
    let muted = cx.theme().muted_foreground;
    let hit_color = theme::match_wash(cx);
    let accent = cx.theme().warning;
    let hairline = theme::hairline(cx);
    let mono = cx.theme().mono_font_family.clone();
    let mono_size = cx.theme().mono_font_size;
    let picked_wash = theme::selection_wash(cx);

    let rows = (0..visible)
      .filter_map(|index| {
        let list_ix = first + index;
        if list_ix >= total {
          return None;
        }
        let line = self.line_number_at(list_ix).unwrap_or(list_ix + 1);
        let is_hit = matched.contains(&line);
        let marked = marks.binary_search(&line).is_ok();
        let is_picked = picked == Some(list_ix);
        Some(
          h_flex()
            .id(("gutter", list_ix))
            .test_support()
            .h(px(ROW_HEIGHT))
            .w_full()
            .items_center()
            .when(is_picked, |this| this.bg(picked_wash))
            .when(!is_picked, |this| this.bg(gutter_bg))
            .border_r_1()
            .border_color(hairline)
            .on_click(cx.listener(move |this, _, _, cx| {
              this.selected_row = Some(list_ix);
              cx.notify();
            }))
            .child(
              div()
                .w(px(MARK_LANE))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when(marked, |this| {
                  this.child(div().w(px(2.)).h(px(12.)).bg(accent))
                }),
            )
            .child(
              div()
                .flex_1()
                .pr_3()
                .text_right()
                .font_family(mono.clone())
                .text_size(mono_size)
                .text_color(if is_hit { hit_color } else { muted })
                .child(SharedString::from(line.to_string())),
            )
            .into_any_element(),
        )
      })
      .collect::<Vec<_>>();

    div()
      .absolute()
      .left(px(0.))
      .top(px(0.))
      .h_full()
      .w(px(GUTTER_WIDTH))
      // An opaque base: the rows paint their own fills, but the strip must not
      // let the scrolled text show through if a row is narrower than the lane.
      .bg(gutter_bg)
      .overflow_hidden()
      .child(v_flex().w_full().mt(px(-frac)).children(rows))
      .into_any_element()
  }

  fn line_grid(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let total = self.list_len();

    if total == 0 {
      return self.empty_state(cx).into_any_element();
    }

    let wash = theme::match_wash(cx);
    let line_wash = theme::match_line_wash(cx);
    let selection_wash = theme::selection_wash(cx);
    // The hit the strip is standing on is drawn solid instead of washed: with
    // thirty pale hits on screen, "which one did the arrows move to" is the only
    // question the grid has to answer.
    let focus_bg = cx.theme().warning;
    let focus_fg = cx.theme().warning_foreground;
    let code_fg = cx.theme().foreground;
    let mono = cx.theme().mono_font_family.clone();
    let mono_size = cx.theme().mono_font_size;
    let row_hover = cx.theme().list_hover;

    let query = self.query.read(cx).value().to_string();
    let matcher = crate::actions::Matcher::new(&query, self.use_regex, self.case_sensitive).ok();
    let matched_lines: std::collections::HashSet<usize> =
      self.matches.iter().map(|m| m.line_number).collect();
    let current = self.current_hit();
    let current_line = current.as_ref().map(|(line, _)| *line);
    let current_range = current.map(|(_, range)| range);
    let selected_row = self.selected_row;

    uniform_list(
      "peek-lines",
      total,
      cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
        this.ensure_range(range.clone(), window, cx);
        let base = this.window_start;
        let lines = &this.lines;

        range
          .map(|ix| {
            let text: SharedString = ix
              .checked_sub(base)
              .and_then(|local| lines.get(local))
              .map(|s| s.as_str())
              .unwrap_or("")
              .into();
            let line_number = this.line_number_at(ix).unwrap_or(ix + 1);
            let is_hit = matched_lines.contains(&line_number);

            let highlights = if query.is_empty() {
              Vec::new()
            } else {
              matcher
                .as_ref()
                .map(|m| {
                  m.ranges(&text)
                    .into_iter()
                    .map(|range| {
                      let focused = current_line == Some(line_number)
                        && current_range.as_ref() == Some(&range);
                      let style = if focused {
                        HighlightStyle {
                          background_color: Some(focus_bg),
                          color: Some(focus_fg),
                          ..Default::default()
                        }
                      } else {
                        HighlightStyle {
                          background_color: Some(wash),
                          ..Default::default()
                        }
                      };
                      (range, style)
                    })
                    .collect::<Vec<_>>()
                })
                .unwrap_or_default()
            };

            let picked = selected_row == Some(ix);

            h_flex()
              .id(("row", ix))
              .test_support()
              .h(px(ROW_HEIGHT))
              .when(is_hit, |this| this.bg(line_wash))
              .when(picked, |this| this.bg(selection_wash))
              // A hover style paints over the row's own background, so a picked
              // row that is still under the pointer (which it is right after
              // clicking its number) would look unpicked until the next
              // keypress cleared the hover. The pick wins while hovered.
              .hover(move |this| {
                if picked { this } else { this.bg(row_hover) }
              })
              .child(
                div()
                  .id(("line-text", ix))
                  .test_support()
                  .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                      if this.selected_row.take().is_some() {
                        cx.notify();
                      }
                    }),
                  )
                  .h(px(ROW_HEIGHT))
                  .flex()
                  .items_center()
                  .pl_3()
                  .flex_1()
                  .overflow_hidden()
                  .font_family(mono.clone())
                  .text_size(mono_size)
                  .text_color(code_fg)
                  .whitespace_nowrap()
                  // A row is selectable text, not just painted glyphs: dragging
                  // across the grid selects what the pointer crosses (and
                  // double/triple-click take a word and a line), which is what
                  // makes `Ctrl+C` mean anything here. The line index is the
                  // element id, so a row keeps its identity while scrolling.
                  .child(
                    SelectableText::new(("line", ix), text)
                      .highlights(highlights)
                      .selection_color(selection_wash),
                  ),
              )
              .into_any_element()
          })
          .collect::<Vec<_>>()
      }),
    )
    .track_scroll(&self.scroll)
    // No wrapping: a long line runs past the viewport and the grid scrolls
    // sideways instead. The list decides how far by measuring one row, so it is
    // handed the widest line on screen rather than always row 0.
    .with_width_from_item(self.longest_line_row())
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .size_full()
    .into_any_element()
  }

  /// The table presentation of the same loaded window: a fixed header, the
  /// column cells, and a gutter overlay that does not move when the columns
  /// scroll sideways.
  fn table_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let header = self.table_header(cx);
    let handle = self.scroll.0.borrow().base_handle.clone();
    // The scrollbars are laid over the whole table area, but the list sits to
    // the right of the 80px gutter and below the header. Their own viewport is
    // therefore larger than the list's by exactly those two strips; without
    // compensation the bars top out that much short and the last column can
    // never be dragged fully into view.
    let content = handle.max_offset();
    let bounds = handle.bounds().size;
    let scroll_size = size(
      content.x + bounds.width + px(GUTTER_WIDTH),
      content.y + bounds.height + px(RESULTS_HEADER),
    );

    v_flex()
      .w_full()
      .flex_1()
      .min_h_0()
      .relative()
      .track_focus(&self.focus_handle)
      .on_mouse_down(
        MouseButton::Left,
        cx.listener(|this, _, window, cx| {
          this.focus_handle.focus(window, cx);
        }),
      )
      .child(header)
      .child(
        div()
          .flex_1()
          .min_h_0()
          .relative()
          .child(
            h_flex()
              .h_full()
              .w_full()
              .child(div().w(px(GUTTER_WIDTH)).h_full().flex_shrink_0())
              .child(
                div()
                  .flex_1()
                  .min_w_0()
                  .h_full()
                  .child(self.table_list(window, cx)),
              ),
          )
          .child(self.table_gutter(cx)),
      )
      .child(
        Scrollbar::vertical(&handle)
          .scroll_size(scroll_size)
          .viewport_from_layout()
          .mode(ScrollbarMode::Always),
      )
      .child(
        Scrollbar::horizontal(&handle)
          .scroll_size(scroll_size)
          .viewport_from_layout()
          .mode(ScrollbarMode::Always),
      )
      .into_any_element()
  }

  /// The frozen header. It is translated by the list's horizontal offset so the
  /// names stay above their columns while the gutter stays put.
  fn table_header(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let Some(table) = self.table() else {
      return div().into_any_element();
    };
    let names = table.names.clone();
    let widths = table.widths.clone();
    let numeric = table.numeric.clone();
    // `offset()` is already the translation the list applies to its items, so
    // it is the value to use here, not its negation. With the sign reversed the
    // header walked right while the columns walked left, which reads as "the
    // header moves along" when the horizontal bar is dragged.
    let scroll_x = f32::from(self.scroll.0.borrow().base_handle.offset().x);

    let hairline = theme::hairline(cx);
    let bg = cx.theme().muted;
    let muted = cx.theme().muted_foreground;

    let headers = names.iter().enumerate().map(|(col, name)| {
      let width = widths.get(col).copied().unwrap_or(96.0);
      let is_numeric = numeric.get(col).copied().unwrap_or(false);
      h_flex()
        .id(("th", col))
        .test_support()
        .h_full()
        .w(px(width))
        .flex_shrink_0()
        .relative()
        .px_2()
        .when(is_numeric, |this| this.justify_end())
        .border_r_1()
        .border_color(hairline)
        .child(
          div()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(12.))
            .text_color(muted)
            .child(name.clone()),
        )
    });

    h_flex()
      .h(px(RESULTS_HEADER))
      .w_full()
      .bg(bg)
      .border_b_1()
      .border_color(hairline)
      .child(
        div()
          .w(px(GUTTER_WIDTH))
          .h_full()
          .flex_shrink_0()
          .border_r_1()
          .border_color(hairline),
      )
      .child(
        div()
          .flex_1()
          .min_w_0()
          .h_full()
          .overflow_hidden()
          // The same trailing gap the rows carry, so the header's scroll
          // width matches the cells' and the last header aligns with its
          // column at the right edge.
          .child(
            h_flex()
              .h_full()
              .ml(px(scroll_x))
              .pr(Scrollbar::width())
              .children(headers),
          ),
      )
      .into_any_element()
  }

  fn table_list(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let offset = self.table_header_offset();
    let total = self.list_len().saturating_sub(offset);
    let Some(table) = self.table() else {
      return div().into_any_element();
    };
    let widths = table.widths.clone();
    let numeric = table.numeric.clone();
    let delimiter = table.delimiter;
    let selection = table.selection;
    // A trailing gap the width of the vertical scrollbar. The scrollbar is an
    // overlay on the table's right edge; without the gap the horizontal range
    // ends with the last column's right edge still under the track. Putting it
    // in the content (rather than insetting the viewport) keeps the scrollbar's
    // own viewport equal to the list's, so dragging the bar to the end really
    // reaches the last column.
    let total_width: f32 = widths.iter().sum::<f32>() + f32::from(Scrollbar::width());

    let mono = cx.theme().mono_font_family.clone();
    let mono_size = cx.theme().mono_font_size;
    let code_fg = cx.theme().foreground;
    let selection_wash = theme::selection_wash(cx);
    let row_hover = cx.theme().list_hover;
    let column_color = cx.theme().foreground.opacity(0.06);

    uniform_list(
      "peek-table",
      total,
      cx.processor(move |this, range: std::ops::Range<usize>, window, cx| {
        this.ensure_range(range.start + offset..range.end + offset, window, cx);
        let base = this.window_start;
        let lines = &this.lines;

        range
          .map(|ix| {
            let row = ix + offset;
            let text: SharedString = row
              .checked_sub(base)
              .and_then(|local| lines.get(local))
              .map(|line| line.as_str())
              .unwrap_or("")
              .into();
            let cells = crate::csv::split_line(&text, delimiter);
            let row_selected = selection
              .map(|selection| row >= selection.top() && row <= selection.bottom())
              .unwrap_or(false);

            let mut row_builder = h_flex()
              .id(("trow", row))
              .test_support()
              .h(px(ROW_HEIGHT))
              .w(px(total_width));

            for (col, width) in widths.iter().enumerate() {
              let value: SharedString = cells
                .get(col)
                .map(|cell| cell.text.as_ref())
                .unwrap_or("")
                .into();
              let is_numeric = numeric.get(col).copied().unwrap_or(false);
              let selected = selection
                .map(|selection| selection.contains(row, col))
                .unwrap_or(false);
              row_builder = row_builder.child(
                div()
                  .id(("cell", ((row as u64) * 1024 + col as u64)))
                  .test_support()
                  .h(px(ROW_HEIGHT))
                  .w(px(*width))
                  .flex_shrink_0()
                  .px_2()
                  .flex()
                  .items_center()
                  .overflow_hidden()
                  .when(is_numeric, |this| this.justify_end())
                  .border_r_1()
                  .border_color(column_color)
                  .when(selected, |this| this.bg(selection_wash))
                  // A press selects the cell; Shift extends the rectangle. A
                  // drag over cells keeps extending from the same anchor.
                  .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &gpui_kit::MouseDownEvent, window, cx| {
                      this.select_cell(row, col, event.modifiers.shift, cx);
                      this.focus_handle.focus(window, cx);
                    }),
                  )
                  .on_mouse_move(cx.listener(move |this, event: &gpui_kit::MouseMoveEvent, _, cx| {
                    if event.dragging() {
                      this.select_cell(row, col, true, cx);
                    }
                  }))
                  .child(
                    div()
                      .overflow_hidden()
                      .whitespace_nowrap()
                      .text_ellipsis()
                      .font_family(mono.clone())
                      .text_size(mono_size)
                      .text_color(code_fg)
                      .child(value),
                  ),
              );
            }

            row_builder
              // The wash is a background too, and hover paints over it; skip
              // hover for any row that belongs to the rectangle.
              .when(!row_selected, |this| {
                this.hover(move |this| this.bg(row_hover))
              })
              .into_any_element()
          })
          .collect::<Vec<_>>()
      }),
    )
    .track_scroll(&self.scroll)
    .with_width_from_item(Some(0))
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .size_full()
    .into_any_element()
  }

  /// Row numbers, drawn above the list at a fixed x so horizontal scrolling
  /// never carries them away. Only layout data is read here (scroll offset and
  /// window start), never the file.
  fn table_gutter(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let offset = self.table_header_offset();
    let total = self.list_len().saturating_sub(offset);
    let handle = self.scroll.0.borrow().base_handle.clone();
    // The list paints its items at `origin + offset`, so the offset is negative
    // once it has scrolled down. Turning it into a row index with a plain cast
    // saturated at 0 (negative floats clamp to zero), which pinned the numbers
    // to the file's first rows while the cells scrolled away — the numbers then
    // sat one row under their content and drifted further with every notch.
    let scroll_top = f32::from((-handle.offset().y).max(px(0.)));
    let rows_scrolled = scroll_top / ROW_HEIGHT;
    let first = rows_scrolled.floor() as usize;
    // Whatever is left over is the sub-row part of the scroll, and the strip is
    // pulled up by it so the numbers track the rows pixel for pixel.
    let frac = scroll_top - first as f32 * ROW_HEIGHT;
    // Enough rows to fill the viewport at any window size, plus one at each end
    // for the two half-visible ones. A fixed 60 ran out of numbers on a tall
    // display, and the column then ended mid-screen; the floor keeps the first
    // frame (before the list has reported its viewport) from painting a stub.
    let visible =
      (((f32::from(handle.bounds().size.height) / ROW_HEIGHT).ceil() as usize) + 2).max(60);
    let marks = self
      .active_tab()
      .map(|tab| tab.marks.clone())
      .unwrap_or_default();
    let selection = self.table().and_then(|table| table.selection);

    let gutter_bg = theme::gutter(cx);
    let muted = cx.theme().muted_foreground;
    let accent = cx.theme().warning;
    let hairline = theme::hairline(cx);
    let mono = cx.theme().mono_font_family.clone();
    let mono_size = cx.theme().mono_font_size;
    let picked_wash = theme::selection_wash(cx);

    let filtered = self.filter.is_some();
    // `(list_ix, row, line)`: `row` is the key a selection stores — the same
    // number a cell reports to `select_cell` (`ix + offset`, which collapses to
    // the kept-row index under a filter) — and `line` is what the number column
    // prints. Handing `list_ix` to `select_row` was one short of `row` whenever
    // the header hid a physical line, so a click on "4" selected line 3's cells.
    let visibles: Vec<(usize, usize, usize)> = (0..visible)
      .filter_map(|index| {
        let list_ix = first + index;
        if list_ix >= total {
          return None;
        }
        let row = list_ix + offset;
        let line = if filtered {
          self.absolute_row(list_ix)? + 1
        } else {
          row + 1
        };
        Some((list_ix, row, line))
      })
      .collect();

    let rows = visibles
      .into_iter()
      .map(|(list_ix, row, line)| {
        let marked = marks.binary_search(&line).is_ok();
        let picked = selection
          .map(|selection| row >= selection.top() && row <= selection.bottom())
          .unwrap_or(false);
        h_flex()
          .id(("tgutter", list_ix))
          .test_support()
          .h(px(ROW_HEIGHT))
          .w_full()
          .items_center()
          .when(picked, |this| this.bg(picked_wash))
          .when(!picked, |this| this.bg(gutter_bg))
          .border_r_1()
          .border_color(hairline)
          .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
              this.select_row(row, cx);
              this.focus_handle.focus(window, cx);
            }),
          )
            .child(
              div()
                .w(px(MARK_LANE))
                .h_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .when(marked, |this| {
                  this.child(div().w(px(2.)).h(px(12.)).bg(accent))
                }),
            )
            .child(
              div()
                .flex_1()
                .pr_3()
                .text_right()
                .font_family(mono.clone())
                .text_size(mono_size)
                .text_color(muted)
                .child(SharedString::from(line.to_string())),
            )
            .into_any_element()
      })
      .collect::<Vec<_>>();

    div()
      .absolute()
      .left(px(0.))
      .top(px(0.))
      .h_full()
      .w(px(GUTTER_WIDTH))
      .overflow_hidden()
      .child(v_flex().mt(px(-frac)).children(rows))
      .into_any_element()
  }

  /// The whole line picked by its number, ready for the clipboard.
  fn selected_row_text(&self) -> Option<String> {
    self.line_at(self.selected_row?).map(str::to_string)
  }

  fn empty_state(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let recent = self.recent.clone();

    v_flex()
      .size_full()
      .items_center()
      .justify_center()
      .gap_3()
      .child(
        div()
          .text_2xl()
          .text_color(cx.theme().foreground.opacity(0.14))
          .child(IconName::FileText),
      )
      .child(Label::new("还没有打开文件").text_sm().text_color(muted))
      .child(
        Label::new("Ctrl+O 打开，或把文件拖进窗口")
          .text_xs()
          .text_color(muted.opacity(0.85)),
      )
      .when(!recent.is_empty(), |this| {
        this.child(
          div()
            .mt_2()
            .text_xs()
            .text_color(muted.opacity(0.7))
            .child(SharedString::from("最近打开")),
        )
        .child(
          v_flex()
            .w(px(460.))
            .gap_1()
            .children(recent.into_iter().take(8).enumerate().map(|(ix, path)| {
              let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.display().to_string());
              let dir = path
                .parent()
                .map(|parent| parent.display().to_string())
                .unwrap_or_default();
              let open_path = path.clone();
              h_flex()
                .id(("recent", ix))
                .h(px(28.))
                .px_2()
                .gap_3()
                .items_center()
                .rounded(px(4.))
                .hover(|this| this.bg(cx.theme().list_hover))
                .on_click(cx.listener(move |this, _, window, cx| {
                  this.open_path(open_path.clone(), window, cx)
                }))
                .child(
                  div()
                    .flex_shrink_0()
                    .text_size(px(12.))
                    .text_color(cx.theme().foreground)
                    .child(SharedString::from(name)),
                )
                .child(div().flex_1())
                .child(
                  div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(11.))
                    .text_color(muted.opacity(0.7))
                    .child(SharedString::from(dir)),
                )
            })),
        )
      })
      .into_any_element()
  }

  /// The bottom strip: matches and bookmarks share one header and one
  /// resizable panel, because they answer the same question — "what else is in
  /// this file" — and never need to be open together.
  fn bottom_panel(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let fg = cx.theme().foreground;
    let hover = cx.theme().list_hover;
    let accent = cx.theme().warning;
    let hairline = theme::hairline(cx);

    let active = self.resolved_bottom_tab();
    let matches_count = self.total_matches;
    let has_matches = !self.matches.is_empty();
    let marks_count = self
      .active_tab()
      .map(|tab| tab.marks.len())
      .unwrap_or(0);
    let has_marks = marks_count > 0;

    let body = match active {
      crate::app::BottomTab::Matches => self.matches_body(cx),
      crate::app::BottomTab::Marks => self.marks_body(cx),
    };

    v_flex()
      .id("results-strip")
      .w_full()
      .h_full()
      .border_t_1()
      .border_color(hairline)
      .child(
        h_flex()
          .h(px(RESULTS_HEADER))
          .w_full()
          .px_2()
          .gap_1()
          .items_center()
          .when(has_matches, |this| {
            this.child(
              div()
                .id("btab-matches")
                .h_full()
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .text_size(px(12.))
                .text_color(if active == crate::app::BottomTab::Matches {
                  fg
                } else {
                  muted
                })
                .when(active == crate::app::BottomTab::Matches, |this| {
                  this.bg(hover).border_b_1().border_color(accent)
                })
                .on_click(cx.listener(|this, _, _, cx| {
                  this.bottom_tab = crate::app::BottomTab::Matches;
                  this.bottom_open = true;
                  cx.notify();
                }))
                .child(SharedString::from(format!("匹配 {matches_count}"))),
            )
          })
          .when(has_marks, |this| {
            this.child(
              div()
                .id("btab-marks")
                .h_full()
                .px_2()
                .flex()
                .items_center()
                .text_size(px(12.))
                .text_color(if active == crate::app::BottomTab::Marks {
                  fg
                } else {
                  muted
                })
                .when(active == crate::app::BottomTab::Marks, |this| {
                  this.bg(hover).border_b_1().border_color(accent)
                })
                .on_click(cx.listener(|this, _, _, cx| {
                  this.bottom_tab = crate::app::BottomTab::Marks;
                  this.bottom_open = true;
                  cx.notify();
                }))
                .child(SharedString::from(format!("书签 {marks_count}"))),
            )
          })
          .child(div().flex_1())
          .child(
            Button::new("clear-search")
              .ghost()
              .xsmall()
              .icon(IconName::Delete)
              .tooltip("关闭底部面板")
              .on_click(cx.listener(|this, _, _, cx| {
                this.bottom_open = false;
                this.clear_search(cx);
              })),
          ),
      )
      .child(
        div()
          .flex_1()
          .min_h_0()
          .overflow_hidden()
          .child(body),
      )
      .into_any_element()
  }

  fn matches_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let mono = cx.theme().mono_font_family.clone();
    let matches = self.matches.clone();
    let current_match = self.current_match;
    let line_wash = theme::match_line_wash(cx);

    div()
      .flex_1()
      .min_h_0()
      .h_full()
      .overflow_y_scrollbar()
      .children(matches.into_iter().take(200).enumerate().map(|(ix, hit)| {
        let line = hit.line_number;
        let source = hit.line_content.trim_end().to_string();
        let start = hit.match_start;
        h_flex()
          .id(("hit", ix))
          .h(px(ROW_HEIGHT))
          .px_3()
          .gap_3()
          .items_center()
          // The row the arrows are standing on is the same hit as the grid's
          // solid block, so the two views have to agree on which one that is.
          .when(ix == current_match, |this| this.bg(line_wash))
          .hover(|this| this.bg(cx.theme().list_hover))
          // The strip stays open while the reader browses hits: jumping is
          // `reveal`, not a one-shot `goto`, which would close the bar.
          .on_click(cx.listener(move |this, _, window, cx| {
            this.current_match = ix;
            this.reveal_line(line, window, cx)
          }))
          .child(
            div()
              .w(px(48.))
              .text_size(mono_font_size(cx))
              .font_family(mono.clone())
              .text_right()
              .text_color(muted)
              .child(SharedString::from(line.to_string())),
          )
          .child(
            div()
              .w(px(40.))
              .text_size(mono_font_size(cx))
              .font_family(mono.clone())
              .text_color(muted.opacity(0.7))
              .child(SharedString::from(format!("+{start}"))),
          )
          .child(
            div()
              .flex_1()
              .overflow_hidden()
              .whitespace_nowrap()
              .text_size(mono_font_size(cx))
              .font_family(mono.clone())
              .child(SharedString::from(source)),
          )
      }))
      .into_any_element()
  }

  fn marks_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let mono = cx.theme().mono_font_family.clone();
    let marks = self
      .active_tab()
      .map(|tab| tab.marks.clone())
      .unwrap_or_default();

    div()
      .flex_1()
      .min_h_0()
      .h_full()
      .overflow_y_scrollbar()
      .children(marks.into_iter().enumerate().map(|(ix, line)| {
        let preview: String = self
          .view_index_of_absolute(line.saturating_sub(1))
          .and_then(|view| self.line_at(view))
          .unwrap_or("")
          .chars()
          .take(200)
          .collect();
        h_flex()
          .id(("mark", ix))
          .test_support()
          .h(px(ROW_HEIGHT))
          .px_3()
          .gap_3()
          .items_center()
          .hover(|this| this.bg(cx.theme().list_hover))
          .on_click(cx.listener(move |this, _, window, cx| {
            this.reveal_line(line, window, cx)
          }))
          .child(
            div()
              .w(px(64.))
              .text_right()
              .font_family(mono.clone())
              .text_size(mono_font_size(cx))
              .text_color(muted)
              .child(SharedString::from(line.to_string())),
          )
          .child(
            div()
              .flex_1()
              .overflow_hidden()
              .whitespace_nowrap()
              .text_ellipsis()
              .text_size(mono_font_size(cx))
              .text_color(muted)
              .child(SharedString::from(preview)),
          )
      }))
      .into_any_element()
  }


  fn status_bar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let mono = cx.theme().mono_font_family.clone();
    let size = cx.theme().mono_font_size;
    let window_start = self.window_start;
    let loaded = self.lines.len();
    // Filtered rows keep their original numbers, so the range is translated
    // rather than derived from the list index.
    let first_line = self.line_number_at(window_start).unwrap_or(window_start + 1);
    let last_line = self
      .line_number_at(window_start + loaded.saturating_sub(1))
      .unwrap_or(window_start + loaded);
    // The status bar has one left slot and more than one claimant: a cell
    // selection, the scan readout, a plain message. `status_left` resolves that
    // precedence (asserted in `views::tests::the_status_slot_follows_the_newest_action`),
    // so the view only has to render what it picks.
    //
    // The scan line is one sentence with two halves: how many hits, then how
    // long the scan took. The duration is a measurement, so it gets the mono
    // face and full foreground while the count stays prose — that is the whole
    // visual difference, and it is why this is a pair of labels and not a
    // `format!`.
    let (status_text, search_figure): (SharedString, Option<SharedString>) =
      match self.status_left() {
        StatusLeft::Selection(summary) => (summary.into(), None),
        StatusLeft::Search(line) => {
          let figure = (!line.after.is_empty()).then(|| line.after.into());
          (line.before.into(), figure)
        }
        StatusLeft::Message(text) => (text.into(), None),
      };
    let figure_color = if self.find_timing.failed {
      cx.theme().danger
    } else {
      cx.theme().foreground
    };

    h_flex()
      .h(px(28.))
      .px_3()
      .gap_3()
      .items_center()
      .bg(cx.theme().status_bar)
      .border_t_1()
      .border_color(theme::hairline(cx))
      .child(
        // "how many · how long" is one sentence, so it is one group: the bar's
        // own 12px gap would read as two unrelated facts, and it is reserved
        // for separating this slot from the flexible gap after it.
        h_flex()
          .gap(px(7.))
          .items_center()
          .child(
            Label::new(status_text)
              .text_xs()
              .text_color(muted),
          )
          .when_some(search_figure, |this, figure| {
            this
              .child(div().text_xs().text_color(muted).child("·"))
              .child(
                Label::new(figure)
                  .text_xs()
                  .font_family(mono.clone())
                  .text_color(figure_color),
              )
          }),
      )
      .child(div().flex_1())
      .when(loaded > 0, |this| {
        this.child(
          Label::new(format!("{first_line}-{last_line}"))
            .text_xs()
            .font_family(mono.clone())
            .text_color(muted),
        )
      })
      .when_some(self.active_tab(), |this, tab| {
        let size_text = tab.size_text.clone();
        let lines = tab.line_count;
        // The encoding lives in the title bar now, where it is always visible
        // and editable; repeating it here would be a second, dead copy.
        this.child(
          Label::new(size_text)
            .text_xs()
            .font_family(mono.clone())
            .text_color(muted),
        )
        .child(
          Label::new(format!("{lines} 行"))
            .text_xs()
            .font_family(mono.clone())
            .text_size(size)
            .text_color(muted),
        )
      })
      .into_any_element()
  }

  /// Open the platform picker. `prompt_for_paths` returns a oneshot whose value
  /// is `Result<Result<Option<Vec<PathBuf>>, _>, _>`; every layer is flattened
  /// here so no caller has to know that.
  pub fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
      files: true,
      directories: false,
      multiple: false,
      prompt: Some("打开文件".into()),
    });

    cx.spawn_in(window, async move |this, cx| {
      let picked = receiver.await.ok().and_then(|r| r.ok()).flatten();
      if let Some(path) = picked.and_then(|mut paths| paths.pop()) {
        this
          .update_in(cx, |this, window, cx| this.open_path(path, window, cx))
          .ok();
      }
    })
    .detach();
  }
}

fn mono_font_size(cx: &Context<PeekApp>) -> Pixels {
  cx.theme().mono_font_size
}
