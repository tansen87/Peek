//! Find / replace / go-to-line / encoding dialogs.
//!
//! The React build floated a `div` over the code area with hand-rolled focus
//! handling, and had a second, independent "goto" panel with the same styling
//! copied. `open_dialog` supplies the scrim, the focus trap, Esc and focus
//! restoration, so each panel is now only its fields.

use std::rc::Rc;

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
    Panel::Replace => "替换",
    Panel::Goto => "跳转到行",
    Panel::Encoding => "用其它编码重新打开",
    Panel::None => return,
  };

  let weak_for_build = weak.clone();
  window.open_dialog(cx, move |dialog, _, cx| {
    let muted = cx.theme().muted_foreground;
    let border = cx.theme().border;
    let dialog = dialog.title(title).w(px(480.));

    // The flags are painted from the view's current state, not from what they
    // were when the dialog opened. A `Checkbox` is a controlled element: it
    // renders `checked` and reports the opposite on click, so a captured
    // `false` would show an unchecked box and report `true` on every click —
    // the box would look dead no matter how often it was pressed.
    let (case_sensitive, use_regex) = weak_for_build
      .upgrade()
      .map(|app| {
        let app = app.read(cx);
        (app.case_sensitive, app.use_regex)
      })
      .unwrap_or((case_sensitive, use_regex));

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
                  "peek-case-label",
                  "区分大小写",
                  case_sensitive,
                  muted,
                  weak.clone(),
                  |app, value, _, cx| {
                    app.case_sensitive = value;
                    cx.notify();
                  },
                ))
                // Only the search understands patterns: `replace_text` streams
                // literal matches through the file, so a regex box here would
                // promise something the replace path cannot do.
                .when(panel == Panel::Find, |this| {
                  this.child(flag(
                    "peek-regex",
                    "peek-regex-label",
                    "正则表达式",
                    use_regex,
                    muted,
                    weak.clone(),
                    |app, value, _, cx| {
                      app.use_regex = value;
                      cx.notify();
                    },
                  ))
                }),
            )
            .child(div().h(px(1.)).w_full().bg(border))
            .child(
              // Destructive first, the two ways to run the search last: the
              // pair the user reaches for sits on the right edge, and the one
              // that writes to disk is kept away from them.
              h_flex()
                .gap_2()
                .justify_end()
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
                })
                // "当前窗口 / 整个文件" choose where to *search*; replace always
                // rewrites the whole file, so offering a scope here would be a
                // choice that changes nothing.
                .when(panel == Panel::Find, |this| {
                  this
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
                }),
            )
            .when(panel == Panel::Replace, |this| {
              this.child(
                Label::new("替换会写回磁盘：先备份为 .bak, 再原子改名")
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
            Label::new("输入行号后回车, Esc 取消")
              .text_xs()
              .text_color(muted),
          ),
      ),
      Panel::Encoding => dialog.child(
        v_flex()
          .gap_2()
          .child(Select::new(&encoding_select).small().w_full())
          .child(
            Label::new("换编码会丢弃当前会话并重建索引, 滚动位置回到第一行")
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
  label_id: &'static str,
  text: &'static str,
  checked: bool,
  muted: Hsla,
  weak: WeakEntity<PeekApp>,
  on_change: impl Fn(&mut PeekApp, bool, &mut Window, &mut Context<PeekApp>) + 'static,
) -> impl IntoElement {
  let on_change: Rc<dyn Fn(&mut PeekApp, bool, &mut Window, &mut Context<PeekApp>)> =
    Rc::new(on_change);

  let from_box = {
    let weak = weak.clone();
    let on_change = on_change.clone();
    move |value: &bool, window: &mut Window, cx: &mut App| {
      weak.update(cx, |app, cx| on_change(app, *value, window, cx)).ok();
    }
  };

  let from_label = {
    let weak = weak.clone();
    let on_change = on_change.clone();
    // The label is part of the control, not decoration next to it: a flag whose
    // text does nothing reads as broken, and the text is the bigger target.
    // Toggling from the current value is the same gesture the box performs.
    move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
      weak.update(cx, |app, cx| on_change(app, !checked, window, cx)).ok();
    }
  };

  h_flex()
    .gap_2()
    .items_center()
    .child(
      Checkbox::new(id)
        .xsmall()
        .checked(checked)
        .on_change(from_box),
    )
    .child(
      // The wrapper carries the id, which is also what keeps the `Label` inside
      // from sharing an element id with the other flag's label. `test_support`
      // is what lets a test click the words the way a mouse would; it is the
      // same call the shipped components make on themselves.
      div()
        .id(label_id)
        .test_support()
        .cursor_pointer()
        .on_click(from_label)
        .child(Label::new(text).text_xs().text_color(muted)),
    )
}
