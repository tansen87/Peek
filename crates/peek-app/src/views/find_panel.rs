//! Find / replace / go-to-line / encoding dialogs.
//!
//! The React build floated a `div` over the code area with hand-rolled focus
//! handling, and had a second, independent "goto" panel with the same styling
//! copied. `open_dialog` supplies the scrim, the focus trap, Esc and focus
//! restoration, so each panel is now only its fields.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::select::Select;
use gpui_kit::component::{
  ActiveTheme as _, Sizable as _, WindowExt as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::app::{Panel, PeekApp};

/// Everything a dialog needs from the view.
///
/// Passed as a value, never read back through `Entity::read`: the caller holds
/// `&mut PeekApp` while this runs, and reading the same entity inside would
/// trip GPUI's double-borrow check ("already being updated").
pub struct PanelContext {
  pub query: Entity<gpui_kit::component::input::InputState>,
  pub replacement: Entity<gpui_kit::component::input::InputState>,
  pub goto: Entity<gpui_kit::component::input::InputState>,
  pub encoding_select: Entity<
    gpui_kit::component::select::SelectState<
      gpui_kit::component::searchable_list::SearchableVec<crate::app::EncodingItem>,
    >,
  >,
  pub case_sensitive: bool,
  pub use_regex: bool,
}

/// Open the dialog for `panel`. Called from an action handler, so it has a
/// `Window` to attach the modal layer to.
pub fn open(
  panel: Panel,
  weak: WeakEntity<PeekApp>,
  ctx_data: PanelContext,
  window: &mut Window,
  cx: &mut App,
) {
  if panel == Panel::None {
    return;
  }

  let PanelContext {
    query,
    replacement,
    goto,
    encoding_select,
    case_sensitive,
    use_regex,
  } = ctx_data;

  let title = match panel {
    Panel::Find => "查找",
    Panel::Replace => "查找与替换",
    Panel::Goto => "转到行",
    Panel::Encoding => "用其它编码重新打开",
    Panel::None => return,
  };

  let weak_for_build = weak.clone();
  window.open_dialog(cx, move |dialog, _, cx| {
    let muted = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let dialog = dialog.title(title).w(px(480.));

    match panel {
      Panel::Find | Panel::Replace => {
        let weak = weak_for_build.clone();
        dialog.child(
          v_flex()
            .gap_3()
            .child(Input::new(&query).small().w_full())
            .when(panel == Panel::Replace, |this| {
              this.child(Input::new(&replacement).small().w_full())
            })
            .child(
              h_flex()
                .gap_5()
                .child(flag(
                  "peek-case",
                  "区分大小写",
                  case_sensitive,
                  muted,
                  weak.clone(),
                  |app, value, _, cx| {
                    app.case_sensitive = value;
                    cx.notify();
                  },
                ))
                .child(flag(
                  "peek-regex",
                  "正则表达式",
                  use_regex,
                  muted,
                  weak.clone(),
                  |app, value, _, cx| {
                    app.use_regex = value;
                    cx.notify();
                  },
                )),
            )
            .child(div().h(px(1.)).w_full().bg(border))
            .child(
              h_flex()
                .gap_2()
                .justify_end()
                .child(
                  Button::new("find-visible")
                    .small()
                    .label("当前窗口")
                    .on_click({
                      let weak = weak.clone();
                      move |_, window, cx| {
                        weak.update(cx, |app, cx| app.search_visible(cx)).ok();
                        window.close_all_dialogs(cx);
                      }
                    }),
                )
                .child(
                  Button::new("find-file")
                    .small()
                    .primary()
                    .label("整个文件")
                    .on_click({
                      let weak = weak.clone();
                      move |_, window, cx| {
                        weak
                          .update(cx, |app, cx| app.search_whole_file(window, cx))
                          .ok();
                        window.close_all_dialogs(cx);
                      }
                    }),
                )
                .when(panel == Panel::Replace, |this| {
                  this.child(
                    Button::new("replace-all")
                      .small()
                      .danger()
                      .label("替换全部")
                      .on_click({
                        let weak = weak.clone();
                        move |_, window, cx| {
                          weak
                            .update(cx, |app, cx| app.replace_matches(window, cx))
                            .ok();
                          window.close_all_dialogs(cx);
                        }
                      }),
                  )
                }),
            )
            .when(panel == Panel::Replace, |this| {
              this.child(
                Label::new("替换会写回磁盘：先备份为 .bak，再原子改名")
                  .text_xs()
                  .text_color(muted),
              )
            }),
        )
      }
      Panel::Goto => dialog.child(
        v_flex()
          .gap_2()
          .child(Input::new(&goto).small().w_full())
          .child(
            Label::new("输入行号后回车，Esc 取消")
              .text_xs()
              .text_color(muted),
          ),
      ),
      Panel::Encoding => dialog.child(
        v_flex()
          .gap_2()
          .child(Select::new(&encoding_select).small().w_full())
          .child(
            Label::new("换编码会丢弃当前会话并重建索引，滚动位置回到第一行")
              .text_xs()
              .text_color(muted),
          ),
      ),
      Panel::None => dialog,
    }
  });
}

fn flag(
  id: &'static str,
  text: &'static str,
  checked: bool,
  muted: Hsla,
  weak: WeakEntity<PeekApp>,
  on_change: impl Fn(&mut PeekApp, bool, &mut Window, &mut Context<PeekApp>) + 'static,
) -> impl IntoElement {
  h_flex()
    .gap_2()
    .items_center()
    .child(
      Checkbox::new(id)
        .xsmall()
        .checked(checked)
        .on_change(move |value, window, cx| {
          weak.update(cx, |app, cx| on_change(app, *value, window, cx)).ok();
        }),
    )
    .child(Label::new(text).text_xs().text_color(muted))
}
