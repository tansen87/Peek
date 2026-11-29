//! Embed the window icon.
//!
//! On Windows the titlebar and taskbar icon come from the executable's own
//! resources, not from anything the app sets at runtime (`WindowOptions::icon`
//! is X11-only). Without a resource the shell falls back to a generic icon, so
//! the icon has to be linked in at build time.

fn main() {
  if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
    return;
  }

  // A cosmetic resource: if the toolchain has no `rc.exe` or `windres`, the
  // build should still succeed and produce an icon-less binary rather than
  // fail outright.
  embed_resource::compile("peek.rc", embed_resource::NONE)
    .manifest_optional()
    .expect("compile peek.rc");
}
