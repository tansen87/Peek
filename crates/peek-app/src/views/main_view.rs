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
use gpui_kit::component::resizable::{resizable_panel, v_resizable};
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode, ScrollableElement as _};
use gpui_kit::StatefulInteractiveElement as _;
use gpui_kit::base::SelectableText;
use gpui_kit::base::input::Copy as CopyText;
use gpui_kit::*;

use crate::app::{Panel, PeekApp};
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
/// How tall the strip is when it first appears.
fn results_default_height() -> Pixels {
  px(RESULTS_HEADER + RESULT_ROWS as f32 * ROW_HEIGHT)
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
      .child(self.toolbar(window, cx))
      .child(self.tab_strip(window, cx))
      .when_some(strip, |this, bar| this.child(bar))
      .child(self.body(window, cx))
      .child(self.status_bar(window, cx))
      .into_any_element()
  }

  fn toolbar(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let has_doc = self.has_document();
    let is_dark = cx.theme().mode.is_dark();

    h_flex()
      .h(px(32.))
      .px_2()
      .gap_1()
      .items_center()
      .bg(cx.theme().title_bar)
      .border_b_1()
      .border_color(theme::hairline(cx))
      .child(
        Button::new("open")
          .ghost()
          .small()
          .label("打开")
          .tooltip("Ctrl+O")
          .on_click(cx.listener(|this, _, window, cx| this.pick_file(window, cx))),
      )
      .child(
        Button::new("find")
          .ghost()
          .small()
          .label("查找")
          .tooltip("Ctrl+F")
          .disabled(!has_doc)
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Find, window, cx)
          })),
      )
      .child(
        Button::new("replace")
          .ghost()
          .small()
          .label("替换")
          .tooltip("Ctrl+H")
          .disabled(!has_doc)
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Replace, window, cx)
          })),
      )
      .child(
        Button::new("goto")
          .ghost()
          .small()
          .label("跳转")
          .tooltip("Ctrl+G")
          .disabled(!has_doc)
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Goto, window, cx)
          })),
      )
      .child(
        Button::new("filter")
          .ghost()
          .small()
          .label("筛选")
          .tooltip("Ctrl+L")
          .disabled(!has_doc || self.table().is_none())
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Filter, window, cx)
          })),
      )
      .when_some(self.table().map(|table| table.delimiter), |this, delimiter| {
        this.child(
          Button::new("delimiter")
            .ghost()
            .small()
            .label(crate::app::delimiter_label(delimiter))
            .tooltip("切换分隔符")
            .on_click(cx.listener(|this, _, _, cx| this.cycle_delimiter(cx))),
        )
        .child(
          Button::new("view-mode")
            .ghost()
            .small()
            .label(if self.is_table_mode() { "表格" } else { "文本" })
            .tooltip("表格 / 文本（Ctrl+Shift+T）")
            .on_click(cx.listener(|this, _, _, cx| this.toggle_view_mode(cx))),
        )
      })
      .child(div().flex_1())
      .child(
        Button::new("encoding")
          .ghost()
          .small()
          .label(
            self
              .active_tab()
              .map(|t| t.encoding.clone())
              .unwrap_or_else(|| SharedString::from("编码")),
          )
          .tooltip("用其它编码重新打开")
          .disabled(!has_doc)
          .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_panel(Panel::Encoding, window, cx)
          })),
      )
      .child(
        Button::new("theme")
          .ghost()
          .small()
          .icon(if is_dark { IconName::Sun } else { IconName::Moon })
          .tooltip(if is_dark { "Ctrl+T" } else { "Ctrl+T" })
          .on_click(cx.listener(|_, _, _, cx| {
            theme::toggle(cx);
            cx.notify();
          })),
      )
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
      .child(grid)
      // Always, not on-scroll: an auto-hiding bar is invisible at rest, which
      // reads exactly like "this view has no scrollbars" to someone who has not
      // scrolled yet — the complaint that produced this.
      .child(Scrollbar::vertical(&handle).viewport_from_layout().mode(ScrollbarMode::Always))
      .child(Scrollbar::horizontal(&handle).viewport_from_layout().mode(ScrollbarMode::Always))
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
    let gutter_bg = theme::gutter(cx);
    let gutter_fg = cx.theme().muted_foreground;
    let code_fg = cx.theme().foreground;
    let hairline = theme::hairline(cx);
    let mono = cx.theme().mono_font_family.clone();
    let mono_size = cx.theme().mono_font_size;
    let row_hover = cx.theme().list_hover;
    let mark_color = cx.theme().warning;
    let marks = self
      .active_tab()
      .map(|tab| tab.marks.clone())
      .unwrap_or_default();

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
            let marked = marks.binary_search(&line_number).is_ok();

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
                h_flex()
                  .id(("gutter", ix))
                  .test_support()
                  // The number is the line's handle: clicking it selects the
                  // whole line, the way a text editor's gutter does. The text
                  // column clears that pick, because a drag there selects a
                  // precise range instead — see the mouse-down below.
                  .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_row = Some(ix);
                    cx.notify();
                  }))
                  .w(px(GUTTER_WIDTH))
                  .h(px(ROW_HEIGHT))
                  .items_center()
                  // The grab-handle column keeps its own surface at rest; on a
                  // picked row it steps aside so the wash runs unbroken from the
                  // number to the text.
                  .when(!picked, |this| this.bg(gutter_bg))
                  .border_r_1()
                  .border_color(hairline)
                  .child(
                    div()
                      .w(px(MARK_LANE))
                      .h_full()
                      .flex()
                      .items_center()
                      .justify_center()
                      .when(marked, |this| {
                        this.child(div().w(px(2.)).h(px(12.)).bg(mark_color))
                      }),
                  )
                  .child(
                    div()
                      .flex_1()
                      .pr_3()
                      .text_right()
                      .font_family(mono.clone())
                      .text_size(mono_size)
                      .text_color(if is_hit { wash } else { gutter_fg })
                      .child(SharedString::from(line_number.to_string())),
                  ),
              )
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
      .child(Scrollbar::vertical(&handle).viewport_from_layout().mode(ScrollbarMode::Always))
      .child(Scrollbar::horizontal(&handle).viewport_from_layout().mode(ScrollbarMode::Always))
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
    let selected = table.stats_col;
    // `offset()` is already the translation the list applies to its items, so
    // it is the value to use here, not its negation. With the sign reversed the
    // header walked right while the columns walked left, which reads as "the
    // header moves along" when the horizontal bar is dragged.
    let scroll_x = f32::from(self.scroll.0.borrow().base_handle.offset().x);

    let hairline = theme::hairline(cx);
    let bg = cx.theme().muted;
    let muted = cx.theme().muted_foreground;
    let fg = cx.theme().foreground;
    let hover = cx.theme().list_hover;
    let accent = cx.theme().warning;

    let headers = names.iter().enumerate().map(|(col, name)| {
      let width = widths.get(col).copied().unwrap_or(96.0);
      let is_numeric = numeric.get(col).copied().unwrap_or(false);
      let on = selected == Some(col);
      h_flex()
        .id(("th", col))
        .test_support()
        .h_full()
        .w(px(width))
        .flex_shrink_0()
        .relative()
        .px_2()
        .when(is_numeric, |this| this.justify_end())
        .when(on, |this| this.bg(hover))
        .border_r_1()
        .border_color(hairline)
        // The picked column is marked by a rule under its name, and by nothing
        // else. `border_color` colours all four edges at once, so asking for an
        // accent `border_b` also turned the column separator orange: a vertical
        // highlight down the right edge that read as a second, wrong marker. The
        // rule is a child instead, which also keeps the cell from losing a pixel
        // of content box (a border eats into it) the moment it is picked.
        .when(on, |this| {
          this.child(
            div()
              .id(("th-rule", col))
              .test_support()
              .absolute()
              .left_0()
              .right_0()
              .bottom_0()
              .h(px(1.))
              .bg(accent),
          )
        })
        .on_mouse_down(
          MouseButton::Left,
          cx.listener(move |this, _, window, cx| this.select_column(col, window, cx)),
        )
        .child(
          div()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(12.))
            .text_color(if on { fg } else { muted })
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
          .child(h_flex().h_full().ml(px(scroll_x)).children(headers)),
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
    let total_width: f32 = widths.iter().sum();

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

  /// The bottom strip: matches, column statistics and bookmarks share one
  /// header and one resizable panel, because they answer the same question —
  /// "what else is in this file" — and never need to be open together.
  fn bottom_panel(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let fg = cx.theme().foreground;
    let hover = cx.theme().list_hover;
    let accent = cx.theme().warning;
    let hairline = theme::hairline(cx);

    let active = self.resolved_bottom_tab();
    let matches_count = self.total_matches;
    let has_matches = !self.matches.is_empty();
    let has_stats =
      self.stats_scanning || self.table().and_then(|table| table.stats.as_ref()).is_some();
    let marks_count = self
      .active_tab()
      .map(|tab| tab.marks.len())
      .unwrap_or(0);
    let has_marks = marks_count > 0;

    let body = match active {
      crate::app::BottomTab::Matches => self.matches_body(cx),
      crate::app::BottomTab::Stats => self.stats_body(cx),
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
          .when(has_stats, |this| {
            this.child(
              div()
                .id("btab-stats")
                .h_full()
                .px_2()
                .flex()
                .items_center()
                .text_size(px(12.))
                .text_color(if active == crate::app::BottomTab::Stats {
                  fg
                } else {
                  muted
                })
                .when(active == crate::app::BottomTab::Stats, |this| {
                  this.bg(hover).border_b_1().border_color(accent)
                })
                .on_click(cx.listener(|this, _, _, cx| {
                  this.bottom_tab = crate::app::BottomTab::Stats;
                  this.bottom_open = true;
                  cx.notify();
                }))
                .child(SharedString::from("统计")),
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

  fn stats_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let fg = cx.theme().foreground;
    let mono = cx.theme().mono_font_family.clone();
    let track = cx.theme().foreground.opacity(0.06);
    let bar = cx.theme().warning.opacity(0.55);
    let hairline = theme::hairline(cx);

    let Some(table) = self.table() else {
      return div().into_any_element();
    };
    let title = table
      .names
      .get(table.stats_col.unwrap_or(0))
      .cloned()
      .unwrap_or_default();
    let Some(stats) = table.stats.clone() else {
      return div()
        .h_full()
        .px_3()
        .flex()
        .items_center()
        .child(
          div()
            .text_size(px(12.))
            .text_color(muted)
            .child(SharedString::from("统计中…")),
        )
        .into_any_element();
    };

    match stats {
      crate::csv::ColumnStats::Text {
        non_empty,
        total,
        distinct,
        distinct_truncated,
        top,
      } => {
        let distinct_text = if distinct_truncated {
          format!("{distinct}+")
        } else {
          distinct.to_string()
        };
        let summary = format!(
          "{title} · 非空 {non_empty} / {total} · 唯一 {distinct_text} · 空值 {}",
          total.saturating_sub(non_empty)
        );
        let max_count = top.iter().map(|(_, count)| *count).max().unwrap_or(1).max(1);
        let rows = top.into_iter().enumerate().map(|(ix, (value, count))| {
          let ratio = count as f32 / max_count as f32;
          let share = if total == 0 {
            0.0
          } else {
            count as f32 * 100.0 / total as f32
          };
          h_flex()
            .id(("stat", ix))
            .test_support()
            .h(px(ROW_HEIGHT))
            .px_3()
            .gap_3()
            .items_center()
            .child(
              div()
                .w(px(120.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .child(SharedString::from(value)),
            )
            .child(
              div().w(px(240.)).h(px(4.)).bg(track).child(
                div()
                  .w(px(240.0 * ratio))
                  .h(px(4.))
                  .bg(bar),
              ),
            )
            .child(
              div()
                .w(px(88.))
                .text_right()
                .font_family(mono.clone())
                .text_size(px(11.5))
                .text_color(fg)
                .child(SharedString::from(count.to_string())),
            )
            .child(
              div()
                .w(px(48.))
                .text_right()
                .font_family(mono.clone())
                .text_size(px(11.5))
                .text_color(muted)
                .child(SharedString::from(format!("{share:.1}%"))),
            )
            .into_any_element()
        });

        v_flex()
          .w_full()
          .h_full()
          .child(
            h_flex()
              .h(px(ROW_HEIGHT))
              .px_3()
              .items_center()
              .child(
                div()
                  .text_size(px(11.))
                  .text_color(muted)
                  .child(SharedString::from(summary)),
              ),
          )
          .children(rows)
          .into_any_element()
      }
      crate::csv::ColumnStats::Number {
        non_empty,
        total,
        min,
        median,
        median_approx,
        mean,
        max,
        buckets,
      } => {
        let summary = format!(
          "{title} · 非空 {non_empty} / {total} · 最小 {min:.2} · 中位 {}{median:.2} · 平均 {mean:.2} · 最大 {max:.2}",
          if median_approx { "≈" } else { "" }
        );
        let max_bucket = buckets.iter().copied().max().unwrap_or(0).max(1);
        let bars = buckets.iter().enumerate().map(|(ix, count)| {
          let height = (*count as f32 / max_bucket as f32) * 64.0;
          v_flex()
            .id(("bucket", ix))
            .test_support()
            .flex_1()
            .h_full()
            .justify_end()
            .items_center()
            .child(
              div()
                .w(px(8.))
                .h(px(height.max(1.0)))
                .bg(bar),
            )
        });
        let mid = (min + max) / 2.0;

        v_flex()
          .w_full()
          .h_full()
          .child(
            h_flex()
              .h(px(ROW_HEIGHT))
              .px_3()
              .items_center()
              .child(
                div()
                  .text_size(px(11.))
                  .text_color(muted)
                  .child(SharedString::from(summary)),
              ),
          )
          .child(
            h_flex()
              .h(px(72.))
              .px_3()
              .items_end()
              .gap_1()
              .border_b_1()
              .border_color(hairline)
              .children(bars),
          )
          .child(
            h_flex()
              .h(px(18.))
              .px_3()
              .items_center()
              .child(
                div()
                  .flex_1()
                  .text_size(px(10.))
                  .font_family(mono.clone())
                  .text_color(muted)
                  .child(SharedString::from(format!("{min:.0}"))),
              )
              .child(
                div()
                  .flex_1()
                  .text_center()
                  .text_size(px(10.))
                  .font_family(mono.clone())
                  .text_color(muted)
                  .child(SharedString::from(format!("{mid:.0}"))),
              )
              .child(
                div()
                  .flex_1()
                  .text_right()
                  .text_size(px(10.))
                  .font_family(mono.clone())
                  .text_color(muted)
                  .child(SharedString::from(format!("{max:.0}"))),
              ),
          )
          .into_any_element()
      }
    }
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
    let status = self.status.clone();
    let window_start = self.window_start;
    let loaded = self.lines.len();
    let busy = self.busy;
    // Filtered rows keep their original numbers, so the range is translated
    // rather than derived from the list index.
    let first_line = self.line_number_at(window_start).unwrap_or(window_start + 1);
    let last_line = self
      .line_number_at(window_start + loaded.saturating_sub(1))
      .unwrap_or(window_start + loaded);
    // A cell selection is the most specific state on screen, so it takes the
    // left slot while it exists; the status message returns when it is cleared.
    let status_text: SharedString = match self.selection_summary() {
      Some(summary) => summary.into(),
      None if self.stats_scanning => "统计中".into(),
      None if busy => "查找中".into(),
      None => status,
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
        Label::new(status_text)
          .text_xs()
          .text_color(muted),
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
        let encoding = tab.encoding.clone();
        let lines = tab.line_count;
        this.child(
          Label::new(encoding)
            .text_xs()
            .font_family(mono.clone())
            .text_color(muted),
        )
        .child(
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
