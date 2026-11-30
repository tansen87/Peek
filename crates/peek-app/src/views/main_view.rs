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
/// Gutter width: seven digits at 12px mono, right aligned, with room to breathe.
pub const GUTTER_WIDTH: f32 = 64.0;
/// Rows in the results strip before it scrolls. The strip starts this tall and
/// the divider above it lets the reader drag it taller.
const RESULT_ROWS: usize = 5;
/// The strip's header row: the hit count and the clear button.
const RESULTS_HEADER: f32 = 24.0;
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
      .on_action(cx.listener(|this, _: &crate::CloseTab, window, cx| {
        this.close_panel(window, cx)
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
    let grid = self.grid_area(window, cx);
    let results = (!self.matches.is_empty()).then(|| self.results_strip(window, cx));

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
            let line_number = ix + 1;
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
                  .flex()
                  .items_center()
                  .justify_end()
                  .pr_2()
                  // The grab-handle column keeps its own surface at rest; on a
                  // picked row it steps aside so the wash runs unbroken from the
                  // number to the text.
                  .when(!picked, |this| this.bg(gutter_bg))
                  .border_r_1()
                  .border_color(hairline)
                  .font_family(mono.clone())
                  .text_size(mono_size)
                  .text_color(if is_hit { wash } else { gutter_fg })
                  .child(SharedString::from(line_number.to_string())),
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

  /// The whole line picked by its number, ready for the clipboard.
  fn selected_row_text(&self) -> Option<String> {
    self.line_at(self.selected_row?).map(str::to_string)
  }

  fn empty_state(&self, cx: &Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;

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
      .into_any_element()
  }

  fn results_strip(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let mono = cx.theme().mono_font_family.clone();
    let total = self.total_matches;
    let matches = self.matches.clone();
    let current_match = self.current_match;
    let hairline = theme::hairline(cx);
    let line_wash = theme::match_line_wash(cx);

    v_flex()
      .id("results-strip")
      .w_full()
      .h_full()
      .border_t_1()
      .border_color(hairline)
      .child(
        h_flex()
          .h(px(RESULTS_HEADER))
          .px_3()
          .gap_2()
          .items_center()
          .child(
            Label::new(format!("{total} 处匹配"))
              .text_xs()
              .text_color(muted),
          )
          .child(div().flex_1())
          .child(
            Button::new("clear-search")
              .ghost()
              .xsmall()
              .icon(IconName::Delete)
              .tooltip("清除匹配")
              .on_click(cx.listener(|this, _, _, cx| this.clear_search(cx))),
          ),
      )
      .child(
        div()
          .flex_1()
          .min_h_0()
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
          })),
      )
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

    h_flex()
      .h(px(28.))
      .px_3()
      .gap_3()
      .items_center()
      .bg(cx.theme().status_bar)
      .border_t_1()
      .border_color(theme::hairline(cx))
      .child(
        Label::new(if busy { "查找中".into() } else { status })
          .text_xs()
          .text_color(muted),
      )
      .child(div().flex_1())
      .when(loaded > 0, |this| {
        this.child(
          Label::new(format!("{}-{}", window_start + 1, window_start + loaded))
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
