//! The one panel that stays a dialog.
//!
//! Find, replace and go-to-line moved into the strip above the grid
//! (`find_bar.rs`): they are the same act — name something, jump to it —
//! performed constantly while reading, and a modal covers the very lines being
//! searched. Encoding is the opposite: it rewrites the whole session from a
//! list, happens once per file, and interrupting for it is right.
//!
//! `open_dialog` supplies the scrim, the focus trap, Esc and focus restoration,
//! so this file is only the field.

use gpui_kit::component::label::Label;
use gpui_kit::component::searchable_list::SearchableVec;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::{v_flex, ActiveTheme as _, Sizable as _, WindowExt as _};
use gpui_kit::*;

use crate::app::{EncodingItem, Panel, PeekApp};

/// Everything the dialog needs from the view.
///
/// Passed as a value, never read back through `Entity::read`: the caller holds
/// `&mut PeekApp` while this runs, and reading the same entity inside would
/// trip GPUI's double-borrow check ("already being updated").
pub struct PanelContext {
  pub encoding_select: Entity<SelectState<SearchableVec<EncodingItem>>>,
}

/// Open the dialog for `panel`. Called from an action handler, so it has a
/// `Window` to attach the modal layer to.
pub fn open(
  panel: Panel,
  _weak: WeakEntity<PeekApp>,
  data: PanelContext,
  window: &mut Window,
  cx: &mut App,
) {
  if panel != Panel::Encoding {
    return;
  }

  let encoding_select = data.encoding_select;
  window.open_dialog(cx, move |dialog, _, cx| {
    let muted = cx.theme().muted_foreground;
    dialog.title("用其它编码重新打开").w(px(480.)).child(
      v_flex()
        .gap_2()
        .child(Select::new(&encoding_select).small().w_full())
        .child(
          Label::new("换编码会丢弃当前会话并重建索引，滚动位置回到第一行")
            .text_xs()
            .text_color(muted),
        ),
    )
  });
}
