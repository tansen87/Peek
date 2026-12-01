//! The application's asset source.
//!
//! `gpui_kit::assets::Assets` embeds the default component icons only — about a
//! hundred of Lucide's 1800. The title bar asks for three that the default set
//! leaves out (a funnel, a bookmark, the corner arrow that stands for "go to
//! line", and the two arrows that stand for replace — the catalog's own
//! `replace` glyph is two overlapping squares and reads as speckle at 16px), and
//! a missing path draws *nothing* without a word, so the buttons looked empty.
//!
//! This source answers for those three and hands everything else to the kit,
//! which keeps the icon set one set: same grid, same 1.5 stroke, same author.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

/// Icons this crate ships itself, keyed by the path an [`gpui_kit::Icon`] asks
/// for. Keeping the key identical to the Lucide name means the call sites read
/// `IconName::Funnel` and never learn about the fallback.
const OWN_ICONS: [(&str, &[u8]); 4] = [
  (
    "icons/arrow-left-right.svg",
    include_bytes!("../icons/ui/arrow-left-right.svg"),
  ),
  (
    "icons/corner-down-right.svg",
    include_bytes!("../icons/ui/corner-down-right.svg"),
  ),
  (
    "icons/bookmark.svg",
    include_bytes!("../icons/ui/bookmark.svg"),
  ),
  ("icons/funnel.svg", include_bytes!("../icons/ui/funnel.svg")),
];

pub struct Assets;

impl AssetSource for Assets {
  fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
    if let Some((_, bytes)) = OWN_ICONS.iter().find(|(name, _)| *name == path) {
      return Ok(Some(Cow::Borrowed(*bytes)));
    }
    gpui_kit::assets::Assets.load(path)
  }

  fn list(&self, path: &str) -> Result<Vec<SharedString>> {
    let mut names: Vec<SharedString> = OWN_ICONS
      .iter()
      .map(|(name, _)| *name)
      .filter(|name| name.starts_with(path))
      .map(SharedString::from)
      .collect();
    let mut rest = gpui_kit::assets::Assets.list(path)?;
    names.append(&mut rest);
    Ok(names)
  }
}
