//! A quiet palette for a log reader.
//!
//! The direction, derived from what Peek is (a tool for standing in a 1 GB
//! text file at 3am and finding one line): **calm, exact, unlit**. The world is
//! a terminal — ink-dark surfaces for the night shift, warm paper for daylight,
//! one amber accent borrowed from the cursor block, and text that never
//! competes with the bytes it shows. The light palette is the default; the dark
//! one is a `Ctrl+T` away.
//!
//! Why not the component defaults: gpui-component ships a light/dark pair with
//! a blue selection and a pure neutral ramp. A blue selection inside a file of
//! plain text reads as a browser, and pure neutral surfaces make a code area
//! look like a spreadsheet. Everything here is tinted a few degrees toward
//! amber-grey so the chrome recedes and the content carries the contrast.
//!
//! The palette is the only place a color is defined. Views ask the theme, they
//! never hold a hex value.

use gpui_kit::component::theme::{Theme, ThemeColor, ThemeMode};
use gpui_kit::*;

/// Amber, the accent. Used for the match wash, the active tab's rule and the
/// primary action — nothing else.
const AMBER_LIGHT: u32 = 0xB4_5D_00;
const AMBER_DARK: u32 = 0xE8_9B_3C;

/// Ink-tinted neutrals. Low saturation, a couple of degrees warm, so nothing on
/// screen reads as "blue-grey admin panel".
const INK_950: u32 = 0x14_13_11;
const INK_900: u32 = 0x1B_19_16;
const INK_850: u32 = 0x22_20_1C;
const INK_800: u32 = 0x2A_27_22;
const INK_700: u32 = 0x3A_36_30;
const INK_600: u32 = 0x5A_55_4D;

const PAPER_000: u32 = 0xFD_FC_FA;
const PAPER_050: u32 = 0xF7_F5_F1;
const PAPER_100: u32 = 0xEF_EC_E6;
const PAPER_200: u32 = 0xE3_DE_D6;
const PAPER_300: u32 = 0xD2_CC_C1;
const PAPER_600: u32 = 0x6E_67_5C;

/// Replace the global palette, keeping the radii and fonts the components ship.
///
/// `Theme::change` — not `update` — because it loads the registered theme for
/// `mode` even when that mode is already current. That load is what supplies
/// the fonts and radii both modes should share, and it is skipped by `update`;
/// at startup the mode always equals the default, so `update` alone would leave
/// the first palette built on a different base than every later one. The load
/// also replaces `colors` wholesale, so the palette goes on in a second pass.
pub fn install(cx: &mut App, mode: ThemeMode) {
  Theme::change(mode, None, cx);
  Theme::update(cx, |theme| {
    theme.colors = match mode {
      ThemeMode::Dark => dark(),
      ThemeMode::Light => light(),
    };
    // Tighter than the default 6: a text row is a control-sized object, not a
    // card. Dialogs step up by the padding between them, per nested radii.
    theme.radius = px(4.);
    theme.radius_lg = px(10.);
    // Line numbers and stats read better with the code face than the UI face.
    theme.mono_font_size = px(12.);
  });
}

pub fn toggle(cx: &mut App) -> ThemeMode {
  let next = match Theme::global(cx).mode {
    ThemeMode::Dark => ThemeMode::Light,
    ThemeMode::Light => ThemeMode::Dark,
  };
  install(cx, next);
  next
}

fn dark() -> ThemeColor {
  let mut colors = ThemeColor::default();
  let base = rgb(INK_950).into();
  let raised = rgb(INK_900).into();
  let hover = rgb(INK_850).into();
  let active = rgb(INK_800).into();
  let hairline: Hsla = rgb(INK_800).into();
  let text: Hsla = rgb(0xEC_E8_E1).into();
  let muted: Hsla = rgb(0x9A_93_88).into();
  let accent: Hsla = rgb(AMBER_DARK).into();

  colors.background = base;
  colors.foreground = text;
  colors.muted = hover;
  colors.muted_foreground = muted;
  colors.border = hairline;
  colors.input = hairline;
  colors.ring = accent;
  colors.selection = rgb(AMBER_DARK).into();

  colors.primary = accent;
  colors.primary_foreground = rgb(INK_950).into();
  colors.primary_hover = rgb(0xF2_AA_52).into();
  colors.primary_active = rgb(0xCF_85_2B).into();

  colors.secondary = active;
  colors.secondary_foreground = text;
  colors.secondary_hover = hover;
  colors.secondary_active = hover;

  colors.accent = hover;
  colors.accent_foreground = text;

  colors.button = raised;
  colors.button_hover = hover;
  colors.button_active = active;
  colors.button_foreground = text;
  colors.button_primary = accent;
  colors.button_primary_hover = rgb(0xF2_AA_52).into();
  colors.button_primary_active = rgb(0xCF_85_2B).into();
  colors.button_primary_foreground = rgb(INK_950).into();

  colors.title_bar = raised;
  colors.title_bar_border = hairline;
  colors.status_bar = raised;
  colors.status_bar_border = hairline;
  colors.tab_bar = raised;
  colors.tab = raised;
  colors.tab_active = active;
  colors.tab_active_foreground = text;
  colors.tab_foreground = muted;

  colors.list = base;
  colors.list_active = active;
  colors.list_active_border = accent;
  colors.list_hover = hover;
  colors.list_head = raised;
  colors.list_even = base;
  colors.list_highlight_foreground = accent;

  colors.popover = raised;
  colors.popover_foreground = text;
  colors.overlay = Hsla::from(rgb(INK_950)).alpha(0.55);
  colors.window_border = hairline;

  colors.scrollbar = base;
  colors.scrollbar_thumb = rgb(INK_700).into();
  colors.scrollbar_thumb_hover = rgb(INK_600).into();
  colors.caret = accent;

  colors.danger = rgb(0xC9_5A_4A).into();
  colors.danger_hover = rgb(0xD9_6E_5E).into();
  colors.danger_active = rgb(0xB4_4A_3C).into();
  colors.danger_foreground = rgb(0xFD_FC_FA).into();
  colors.success = rgb(0x6E_9E_5C).into();
  colors.success_hover = rgb(0x7F_AE_6C).into();
  colors.success_active = rgb(0x5E_8A_4E).into();
  colors.success_foreground = rgb(INK_950).into();
  colors.warning = accent;
  colors.warning_hover = rgb(0xF2_AA_52).into();
  colors.warning_active = rgb(0xCF_85_2B).into();
  colors.warning_foreground = rgb(INK_950).into();
  colors.info = rgb(0x5C_87_9E).into();
  colors.info_hover = rgb(0x6D_97_AE).into();
  colors.info_active = rgb(0x4E_75_89).into();
  colors.info_foreground = text;

  // A button style reads its own tokens, not the semantic colour it is named
  // after: `Button::danger` paints `button_danger` and falls back to nothing,
  // so a token left at its transparent default draws an invisible button that
  // still takes space in the row. Every variant we can reach gets its group.
  colors.button = raised;
  colors.button_hover = hover;
  colors.button_active = active;
  colors.button_foreground = text;

  colors.button_primary = accent;
  colors.button_primary_hover = rgb(0xF2_AA_52).into();
  colors.button_primary_active = rgb(0xCF_85_2B).into();
  colors.button_primary_foreground = rgb(INK_950).into();

  colors.button_secondary = active;
  colors.button_secondary_hover = hover;
  colors.button_secondary_active = hover;
  colors.button_secondary_foreground = text;

  colors.button_danger = colors.danger;
  colors.button_danger_hover = colors.danger_hover;
  colors.button_danger_active = colors.danger_active;
  colors.button_danger_foreground = colors.danger_foreground;

  colors.button_warning = colors.warning;
  colors.button_warning_hover = colors.warning_hover;
  colors.button_warning_active = colors.warning_active;
  colors.button_warning_foreground = colors.warning_foreground;

  colors.button_success = colors.success;
  colors.button_success_hover = colors.success_hover;
  colors.button_success_active = colors.success_active;
  colors.button_success_foreground = colors.success_foreground;

  colors.button_info = colors.info;
  colors.button_info_hover = colors.info_hover;
  colors.button_info_active = colors.info_active;
  colors.button_info_foreground = colors.info_foreground;

  colors
}

fn light() -> ThemeColor {
  let mut colors = ThemeColor::default();
  let base: Hsla = rgb(PAPER_000).into();
  let raised = base;
  let sunken: Hsla = rgb(PAPER_050).into();
  let hover: Hsla = rgb(PAPER_100).into();
  let active: Hsla = rgb(PAPER_200).into();
  let hairline: Hsla = rgb(PAPER_300).into();
  let text: Hsla = rgb(INK_950).into();
  let muted: Hsla = rgb(PAPER_600).into();
  let accent: Hsla = rgb(AMBER_LIGHT).into();

  colors.background = base;
  colors.foreground = text;
  colors.muted = sunken;
  colors.muted_foreground = muted;
  colors.border = hairline;
  colors.input = hairline;
  colors.ring = accent;
  colors.selection = rgb(AMBER_LIGHT).into();

  colors.primary = accent;
  colors.primary_foreground = base;
  colors.primary_hover = rgb(0x99_4F_00).into();
  colors.primary_active = rgb(0x85_45_00).into();

  colors.secondary = active;
  colors.secondary_foreground = text;
  colors.secondary_hover = hover;
  colors.secondary_active = hover;

  colors.accent = hover;
  colors.accent_foreground = text;

  colors.button = raised;
  colors.button_hover = hover;
  colors.button_active = active;
  colors.button_foreground = text;
  colors.button_primary = accent;
  colors.button_primary_hover = rgb(0x99_4F_00).into();
  colors.button_primary_active = rgb(0x85_45_00).into();
  colors.button_primary_foreground = base;

  colors.title_bar = sunken;
  colors.title_bar_border = hairline;
  colors.status_bar = sunken;
  colors.status_bar_border = hairline;
  colors.tab_bar = sunken;
  colors.tab = sunken;
  colors.tab_active = base;
  colors.tab_active_foreground = text;
  colors.tab_foreground = muted;

  colors.list = base;
  colors.list_active = active;
  colors.list_active_border = accent;
  colors.list_hover = hover;
  colors.list_head = sunken;
  colors.list_even = base;
  colors.list_highlight_foreground = accent;

  colors.popover = base;
  colors.popover_foreground = text;
  colors.overlay = Hsla::from(rgb(INK_950)).alpha(0.35);
  colors.window_border = hairline;

  colors.scrollbar = sunken;
  colors.scrollbar_thumb = rgb(PAPER_300).into();
  colors.scrollbar_thumb_hover = rgb(0xBB_B4_A8).into();
  colors.caret = accent;

  colors.danger = rgb(0xA8_3D_2E).into();
  colors.danger_hover = rgb(0xB8_4C_3C).into();
  colors.danger_active = rgb(0x8F_30_23).into();
  colors.danger_foreground = base;
  colors.success = rgb(0x4A_77_3C).into();
  colors.success_hover = rgb(0x58_8A_48).into();
  colors.success_active = rgb(0x3D_63_31).into();
  colors.success_foreground = base;
  colors.warning = accent;
  colors.warning_hover = rgb(0x99_4F_00).into();
  colors.warning_active = rgb(0x85_45_00).into();
  colors.warning_foreground = base;
  colors.info = rgb(0x3F_66_7C).into();
  colors.info_hover = rgb(0x4C_7A_91).into();
  colors.info_active = rgb(0x33_53_63).into();
  colors.info_foreground = base;

  // See `dark()`: a button style paints its own token group, so anything left
  // at the transparent default is a button-shaped hole in the layout.
  colors.button = raised;
  colors.button_hover = hover;
  colors.button_active = active;
  colors.button_foreground = text;

  colors.button_primary = accent;
  colors.button_primary_hover = rgb(0x99_4F_00).into();
  colors.button_primary_active = rgb(0x85_45_00).into();
  colors.button_primary_foreground = base;

  colors.button_secondary = active;
  colors.button_secondary_hover = hover;
  colors.button_secondary_active = hover;
  colors.button_secondary_foreground = text;

  colors.button_danger = colors.danger;
  colors.button_danger_hover = colors.danger_hover;
  colors.button_danger_active = colors.danger_active;
  colors.button_danger_foreground = colors.danger_foreground;

  colors.button_warning = colors.warning;
  colors.button_warning_hover = colors.warning_hover;
  colors.button_warning_active = colors.warning_active;
  colors.button_warning_foreground = colors.warning_foreground;

  colors.button_success = colors.success;
  colors.button_success_hover = colors.success_hover;
  colors.button_success_active = colors.success_active;
  colors.button_success_foreground = colors.success_foreground;

  colors.button_info = colors.info;
  colors.button_info_hover = colors.info_hover;
  colors.button_info_active = colors.info_active;
  colors.button_info_foreground = colors.info_foreground;

  colors
}

/// The wash behind a search hit inside a line. Kept as a derived token so a
/// theme swap cannot leave a stale hard-coded highlight behind.
pub fn match_wash(cx: &App) -> Hsla {
  let theme = Theme::global(cx);
  theme.warning.opacity(if theme.mode == ThemeMode::Dark { 0.30 } else { 0.28 })
}

/// The wash behind a whole line that contains a hit — fainter than the match
/// itself so the eye lands on the substring first.
pub fn match_line_wash(cx: &App) -> Hsla {
  let theme = Theme::global(cx);
  theme.warning.opacity(if theme.mode == ThemeMode::Dark { 0.10 } else { 0.12 })
}

/// The wash behind text the reader selected, and behind a line picked by its
/// number. `selection` is a solid amber — laying it down flat would read as
/// another *current search hit*, which is the one thing this app already draws
/// solid, so the selection is the same colour at a third of the weight.
pub fn selection_wash(cx: &App) -> Hsla {
  Theme::global(cx).selection.opacity(0.35)
}

/// A hairline that does not compete with the grid of text.
pub fn hairline(cx: &App) -> Hsla {
  let theme = Theme::global(cx);
  theme.foreground.opacity(if theme.mode == ThemeMode::Dark { 0.10 } else { 0.08 })
}

/// Gutter surface, one step away from the page so the numbers read as margin.
pub fn gutter(cx: &App) -> Hsla {
  Theme::global(cx).muted
}
