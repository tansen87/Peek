//! The strip above the grid: find, replace and go-to-line.
//!
//! These three were modal dialogs. They are the same act — name something, jump
//! to it — performed constantly while reading a log, and a modal is the one
//! shape that gets in the way: it covers the lines being searched, traps focus
//! so the grid cannot be scrolled or clicked, and makes every attempt a fresh
//! open-type-close cycle. Here they cost one row of height and change nothing
//! else about the grid.
//!
//! The bar is not a card and has no shadow: it is a 40px band of the same
//! raised surface as the tab strip, separated by the usual hairline. The only
//! colour in it is the amber of an engaged toggle and of the hit count when the
//! count is the thing to look at.

use gpui_kit::component::button::{Button, ButtonVariants, Toggle};
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::{
  h_flex, v_flex, ActiveTheme as _, Disableable as _, IconName, Sizable as _,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Panel, PeekApp};
use crate::theme;

/// One row of the strip. Two rows when replace is open.
const BAR_HEIGHT: f32 = 40.0;
/// Where the query field stops growing: a log line is long, the pattern is not.
const FIELD_WIDTH: f32 = 300.0;

impl PeekApp {
  /// The strip, or an empty element when no strip panel is open.
  pub fn find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    if !self.panel.is_strip() {
      return div().into_any_element();
    }

    let hairline = theme::hairline(cx);
    let surface = cx.theme().tab_bar;

    let mut bar = v_flex()
      .id("find-bar")
      .test_support()
      .w_full()
      .bg(surface)
      .border_b_1()
      .border_color(hairline)
      // The caret sits in the strip's input, and the input's own Escape binding
      // (its "Input" context) outranks anything scoped to this container — so
      // the close has to happen here, before the key reaches the field.
      .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
        let key = event.keystroke.key.as_str();
        if key == "escape" {
          cx.stop_propagation();
          this.close_panel(window, cx);
          return;
        }
        // `up`/`down` are caught here for the same reason: the field binds them
        // to `MoveUp`/`MoveDown`. While a strip panel is open they mean "walk
        // the hits", so they must not reach the field as caret motion.
        if (key == "up" || key == "down")
          && this.panel != Panel::Goto
          && this.panel != Panel::Filter
          && !event.keystroke.modifiers.modified()
        {
          cx.stop_propagation();
          this.step_match(if key == "up" { -1 } else { 1 }, window, cx);
        }
      }))
      .child(self.find_row(window, cx));

    if self.panel == Panel::Replace {
      bar = bar.child(self.replace_row(window, cx));
    }

    bar.into_any_element()
  }

  fn find_row(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let mono = cx.theme().mono_font_family.clone();

    match self.panel {
      Panel::Goto => h_flex()
        .h(px(BAR_HEIGHT))
        .px_3()
        .gap_2()
        .items_center()
        .child(div().w(px(160.)).child(Input::new(&self.goto_line).small().w_full()))
        .child(
          Label::new("输入行号后回车，Esc 收起")
            .text_xs()
            .text_color(muted),
        )
        .child(div().flex_1())
        .child(
          Button::new("goto-go")
            .small()
            .primary()
            .label("跳转")
            .on_click(cx.listener(|this, _, window, cx| this.goto_from_bar(window, cx))),
        )
        .child(self.close_button(cx))
        .into_any_element(),

      Panel::Filter => {
        let muted = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();
        let status: SharedString = if self.filter_scanning {
          "筛选中…".into()
        } else if let Some(filter) = &self.filter {
          format!("显示 {} / {} 行", filter.lines.len(), filter.total).into()
        } else {
          SharedString::default()
        };

        h_flex()
          .h(px(BAR_HEIGHT))
          .px_3()
          .gap_2()
          .items_center()
          // No mode button on this row: its field starts at the strip's own
          // padding instead of being indented to line up with the find row.
          .child(
            div()
              .id("filter-field")
              .test_support()
              .w(px(FIELD_WIDTH))
              .child(Input::new(&self.filter_query).small().w_full()),
          )
          .child(
            Label::new(status)
              .text_xs()
              .font_family(mono.clone())
              .text_color(muted),
          )
          .child(
            Label::new("列名:值 · 列名=值 · -列名:值")
              .text_xs()
              .text_color(muted.opacity(0.8)),
          )
          .child(div().flex_1())
          .child(self.close_button(cx))
          .into_any_element()
      }

      _ => {
        let total = self.total_matches;
        let current = self.current_match;
        // `total` is zero while the scan is still out, so "无匹配" there would
        // claim a result the engine has not produced yet — and the status bar
        // says "查找中" in the same frame. Say the same thing in both places.
        let scanning = self.searching;
        let count: SharedString = if scanning {
          "查找中".into()
        } else if total == 0 {
          if self.query.read(cx).value().is_empty() {
            SharedString::default()
          } else {
            "无匹配".into()
          }
        } else {
          format!("{} / {total}", (current + 1).min(total)).into()
        };
        let count_color = if total == 0 && !scanning {
          cx.theme().danger
        } else {
          muted
        };

        h_flex()
          .h(px(BAR_HEIGHT))
          .px_3()
          .gap_2()
          .items_center()
          // Which of the two rows this is, one click away. The toolbar opens the
          // strip in a mode; this is how to change your mind without leaving it.
          .child(self.mode_button(cx))
          .child(
            // The id exists for tests: clicking here must hand the caret back
            // to the field, whatever the click did elsewhere in between.
            div()
              .id("query-field")
              .test_support()
              .w(px(FIELD_WIDTH))
              .child(Input::new(&self.query).small().w_full()),
          )
          .child(
            Label::new(count)
              .text_xs()
              .font_family(mono.clone())
              .text_color(count_color),
          )
          .child(
            Button::new("find-prev")
              .ghost()
              .xsmall()
              .icon(IconName::ArrowUp)
              .tooltip("上一个  ↑")
              .disabled(total == 0)
              .on_click(cx.listener(|this, _, window, cx| this.step_match(-1, window, cx))),
          )
          .child(
            Button::new("find-next")
              .ghost()
              .xsmall()
              .icon(IconName::ArrowDown)
              .tooltip("下一个  ↓")
              .disabled(total == 0)
              .on_click(cx.listener(|this, _, window, cx| this.step_match(1, window, cx))),
          )
          .child(self.toggle("peek-case", "Aa", "区分大小写", self.case_sensitive, cx))
          .child(self.toggle("peek-regex", ".*", "正则表达式", self.use_regex, cx))
          .child(div().flex_1())
          .child(self.close_button(cx))
          .into_any_element()
      }
    }
  }

  /// Find ⇄ replace: the arrow points at the row the strip is in — right while
  /// the replace row is tucked away, down while it is open.
  ///
  /// The width is fixed, not the icon button's natural one: the replace row
  /// opens a matching spacer so the two fields start on the same pixel.
  fn mode_button(&self, cx: &mut Context<Self>) -> AnyElement {
    let replace = self.panel == Panel::Replace;

    Button::new("find-mode")
      .ghost()
      .xsmall()
      .w(px(24.))
      .icon(if replace { IconName::ChevronDown } else { IconName::ChevronRight })
      .tooltip(if replace { "切换到查找" } else { "切换到替换" })
      .on_click(cx.listener(move |this, _, window, cx| {
        let target = if replace { Panel::Find } else { Panel::Replace };
        this.toggle_panel(target, window, cx)
      }))
      .into_any_element()
  }

  fn replace_row(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
    let muted = cx.theme().muted_foreground;

    h_flex()
      .h(px(BAR_HEIGHT))
      .px_3()
      .gap_2()
      .items_center()
      // The width of the mode button above, so the two fields line up.
      .child(div().w(px(24.)))
      .child(
        div()
          .w(px(FIELD_WIDTH))
          .child(Input::new(&self.replacement).small().w_full()),
      )
      .child(
        Label::new("写回磁盘, 先备份 .bak; 正则可用 $1 引用分组")
          .text_xs()
          .text_color(muted),
      )
      .child(div().flex_1())
      .child(
        Button::new("replace-all")
          .small()
          .danger()
          .label("替换全部")
          .disabled(self.total_matches == 0)
          .on_click(cx.listener(|this, _, window, cx| this.replace_matches(window, cx))),
      )
      .into_any_element()
  }

  /// A square toggle for a search flag: engaged is amber on wash, idle is
  /// muted text with no fill, so the row stays quiet when neither is on.
  ///
  /// A `Toggle` rather than a bare `div` for the tooltip: the glyphs (`Aa`,
  /// `.*`) are a shorthand no first-time reader can decode, so each one has to
  /// name itself on hover — and it has to appear where the buttons' tooltips
  /// appear, above the strip. Only the component tooltip is anchored to its
  /// trigger; the native `div().tooltip()` follows the pointer instead.
  fn toggle(
    &self,
    id: &'static str,
    glyph: &'static str,
    tooltip: &'static str,
    active: bool,
    cx: &mut Context<Self>,
  ) -> AnyElement {
    let wash = theme::match_wash(cx);
    let accent = cx.theme().warning;
    let muted = cx.theme().muted_foreground;
    let mono = cx.theme().mono_font_family.clone();
    let weak = cx.entity().downgrade();

    Toggle::new(id)
      .xsmall()
      .w(px(24.))
      .h(px(20.))
      .rounded(px(4.))
      .cursor_pointer()
      .text_size(px(11.))
      .font_family(mono)
      .checked(active)
      .when(active, |this| this.bg(wash).text_color(accent))
      .when(!active, |this| this.text_color(muted))
      .tooltip(tooltip)
      .label(glyph)
      .on_click(move |next, window, cx| {
        if let Some(this) = weak.upgrade() {
          this.update(cx, |this, cx| this.set_flag(id, *next, window, cx));
        }
      })
      .into_any_element()
  }

  fn set_flag(
    &mut self,
    id: &'static str,
    on: bool,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    match id {
      "peek-case" => self.case_sensitive = on,
      "peek-regex" => self.use_regex = on,
      _ => return,
    }
    // A flag changes what counts as a hit, so the file has to be scanned again;
    // leaving the old set on screen would show hits the pattern no longer makes.
    self.search_whole_file(window, cx);
  }

  fn close_button(&self, cx: &mut Context<Self>) -> AnyElement {
    Button::new("find-close")
      .ghost()
      .xsmall()
      .icon(IconName::Close)
      .tooltip("关闭")
      .on_click(cx.listener(|this, _, window, cx| this.close_panel(window, cx)))
      .into_any_element()
  }

  fn goto_from_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let text = self.goto_line.read(cx).value().to_string();
    if let Ok(line) = text.trim().parse::<usize>() {
      self.goto_line_number(line, window, cx);
    }
  }
}
