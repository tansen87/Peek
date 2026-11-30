//! Application state: one entity holding what zustand used to hold, plus the
//! tab list and the session table.
//!
//! The React build kept two truths for the same thing — a `useRef` for the
//! loaded window and a `setState` mirror for what was painted, kept in step by
//! `handleCodeScroll` and an `isSyncing` flag. Here the loaded window *is* the
//! state, and the only other holder of scroll position is the list's own
//! `UniformListScrollHandle`.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::searchable_list::SearchableVec;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::*;

use crate::session::{format_size, SearchMatch, SessionStore, MAX_LINES_PER_REQUEST};
use crate::text_ops;

/// One open file. `info` is the reopened truth after any replace.
pub struct TabState {
  pub path: PathBuf,
  pub filename: SharedString,
  pub size_text: SharedString,
  pub encoding: SharedString,
  pub line_count: usize,
}

impl TabState {
  pub fn from_info(info: &crate::session::FileInfo) -> Self {
    Self {
      path: info.path.clone(),
      filename: info.file_name().into(),
      size_text: format_size(info.size).into(),
      encoding: info.encoding.clone().into(),
      line_count: info.line_count,
    }
  }
}

/// Which panel is on screen. The React build had five independent booleans
/// (`showFloatingSearch`, `showReplaceFromMenu`, `showLineInput`,
/// `localShowEncodingDialog`, plus a separate `showFindDialog`) that could
/// disagree; one enum cannot.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Panel {
  #[default]
  None,
  Find,
  Replace,
  Goto,
  Encoding,
}

impl Panel {
  pub fn from_find(with_replace: bool) -> Self {
    if with_replace { Panel::Replace } else { Panel::Find }
  }

  pub fn is_find(self) -> bool {
    matches!(self, Panel::Find | Panel::Replace)
  }
}

#[derive(Clone)]
pub struct EncodingItem {
  pub label: SharedString,
  pub value: SharedString,
}

impl gpui_kit::component::searchable_list::SearchableListItem for EncodingItem {
  type Value = SharedString;

  fn title(&self) -> SharedString {
    self.label.clone()
  }

  fn value(&self) -> &Self::Value {
    &self.value
  }
}

/// The encodings the React build offered, in the same order and wording.
pub fn encoding_options() -> Vec<EncodingItem> {
  const LABELS: [(&str, &str); 19] = [
    ("UTF-8", "UTF-8"),
    ("UTF-16LE", "UTF-16LE"),
    ("UTF-16BE", "UTF-16BE"),
    ("简体中文 (GBK)", "GBK"),
    ("简体中文 (GB18030)", "GB18030"),
    ("繁体中文 (BIG5)", "BIG5"),
    ("中欧 (Windows-1250)", "Windows-1250"),
    ("西里尔 (Windows-1251)", "Windows-1251"),
    ("西欧 (Windows-1252)", "Windows-1252"),
    ("希腊 (Windows-1253)", "Windows-1253"),
    ("土耳其 (Windows-1254)", "Windows-1254"),
    ("希伯来 (Windows-1255)", "Windows-1255"),
    ("阿拉伯 (Windows-1256)", "Windows-1256"),
    ("波罗的海 (Windows-1257)", "Windows-1257"),
    ("越南 (Windows-1258)", "Windows-1258"),
    ("泰文 (Windows-874)", "Windows-874"),
    ("日文 (Shift_JIS)", "Shift_JIS"),
    ("日文 (EUC-JP)", "EUC-JP"),
    ("韩文 (EUC-KR)", "EUC-KR"),
  ];
  LABELS
    .into_iter()
    .map(|(label, value)| EncodingItem {
      label: label.into(),
      value: value.into(),
    })
    .collect()
}

pub struct PeekApp {
  pub tabs: Vec<TabState>,
  pub active: Option<usize>,

  /// Lines currently held for the active tab, starting at `window_start`.
  pub lines: Vec<String>,
  /// 0-based index of `lines[0]` within the file.
  pub window_start: usize,

  pub query: Entity<InputState>,
  pub replacement: Entity<InputState>,
  pub goto_line: Entity<InputState>,
  pub encoding_select: Entity<SelectState<SearchableVec<EncodingItem>>>,

  pub case_sensitive: bool,
  pub use_regex: bool,

  pub matches: Vec<SearchMatch>,
  pub total_matches: usize,
  /// Which hit the strip is standing on, 0-based. The find bar reads it for
  /// `3 / 40`, the grid draws it solid, and `↑`/`↓` move it.
  pub current_match: usize,

  pub panel: Panel,
  /// Row whose line number was clicked, as a 0-based grid row. It is the
  /// "selected line" of a text editor: drawn with the selection wash and copied
  /// by `Ctrl+C` when no text is selected. Clicking text clears it, because the
  /// window's own text selection is the more precise answer at that point.
  pub selected_row: Option<usize>,
  /// True while a background read, search or replace is in flight.
  pub busy: bool,
  /// True while a whole-file scan holds the session store. A query change that
  /// arrives meanwhile is picked up by the completion, which re-runs the scan for
  /// the latest pattern instead of letting two scans race for the same store.
  pub searching: bool,
  pub status: SharedString,

  pub sessions: SessionStore,
  pub scroll: UniformListScrollHandle,

  /// Set when a file was passed on the command line, consumed after boot.
  pub pending_path: Option<PathBuf>,

  /// A panel requested by a shortcut. Global action listeners have no `Window`,
  /// so the request is recorded here and honoured on the next render.
  pub pending_panel: Option<Panel>,
  /// The file picker was requested by a shortcut; opened on the next render.
  pub pending_file_dialog: bool,

  /// Focus target for the view itself.
  ///
  /// `Div::on_action` only receives an action when the element is on the focus
  /// path, and a window whose only focusable children are inputs routes
  /// keystrokes into those inputs instead. Giving the root its own handle means
  /// Ctrl+F/Ctrl+O reach the view no matter where the user last clicked.
  pub focus_handle: FocusHandle,

  /// Subscriptions that keep the panels in step with their inputs. Held so
  /// they live as long as the app rather than one render.
  _enter_query: Subscription,
  _change_query: Subscription,
  _enter_replace: Subscription,
  _enter_goto: Subscription,
  _encoding_pick: Subscription,
}

impl Panel {
  /// Whether this panel lives in the strip above the grid instead of a modal.
  ///
  /// Find, replace and go-to-line are the same act — name something and jump to
  /// it — performed constantly while reading. A modal covers the very lines
  /// being searched and traps focus, so they live in a bar that costs one row
  /// of height and leaves the grid usable. Encoding rewrites the whole session
  /// from a list, happens once per file, and stays a dialog.
  pub fn is_strip(self) -> bool {
    matches!(self, Panel::Find | Panel::Replace | Panel::Goto)
  }
}

impl PeekApp {
  pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    let query = cx.new(|cx| InputState::new(window, cx).placeholder("查找"));
    let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("替换"));
    let goto_line = cx.new(|cx| InputState::new(window, cx).placeholder("行号"));

    let encoding_select = cx.new(|cx| {
      SelectState::new(SearchableVec::new(encoding_options()), None, window, cx)
    });

    // Typing searches the whole file. The engine is what made a GB file
    // searchable at all, so there is no cheaper scope to fall back to; the scan
    // coalesces (`searching`), which keeps a burst of keystrokes to one scan.
    let change_query =
      cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| {
        if matches!(event, InputEvent::Change) {
          this.search_whole_file(window, cx);
        }
      });
    // Enter is the explicit commit of what typing already does. It deliberately
    // leaves the strip open: refining a pattern is a sequence of Enter presses,
    // and closing the bar after each one turns every refinement into a fresh
    // `Ctrl+F`.
    let enter_query = cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| {
      if matches!(event, InputEvent::PressEnter { .. }) {
        this.search_whole_file(window, cx);
      }
    });
    let enter_replace =
      cx.subscribe_in(&replacement, window, |this, _, event: &InputEvent, window, cx| {
        if matches!(event, InputEvent::PressEnter { .. }) {
          this.replace_matches(window, cx);
        }
      });
    let enter_goto =
      cx.subscribe_in(&goto_line, window, |this, _, event: &InputEvent, window, cx| {
        if matches!(event, InputEvent::PressEnter { .. }) {
          let text = this.goto_line.read(cx).value().to_string();
          if let Ok(line) = text.trim().parse::<usize>() {
            this.goto_line_number(line, window, cx);
          }
        }
      });
    let encoding_pick = cx.subscribe_in(
      &encoding_select,
      window,
      |this, _, event: &SelectEvent<SearchableVec<EncodingItem>>, window, cx| {
        if let SelectEvent::Confirm(Some(value)) = event {
          this.apply_encoding(value.clone(), window, cx);
        }
      },
    );

    Self {
      focus_handle: cx.focus_handle(),
      tabs: Vec::new(),
      active: None,
      lines: Vec::new(),
      window_start: 0,
      query,
      replacement,
      goto_line,
      encoding_select,
      case_sensitive: false,
      use_regex: false,
      matches: Vec::new(),
      total_matches: 0,
      current_match: 0,
      panel: Panel::None,
      selected_row: None,
      busy: false,
      searching: false,
      status: SharedString::default(),
      sessions: SessionStore::new(),
      scroll: UniformListScrollHandle::new(),
      pending_path: None,
      pending_panel: None,
      pending_file_dialog: false,
      _enter_query: enter_query,
      _change_query: change_query,
      _enter_replace: enter_replace,
      _enter_goto: enter_goto,
      _encoding_pick: encoding_pick,
    }
  }

  pub fn active_tab(&self) -> Option<&TabState> {
    self.active.and_then(|ix| self.tabs.get(ix))
  }

  pub fn active_path(&self) -> Option<&Path> {
    self.active_tab().map(|tab| tab.path.as_path())
  }

  pub fn has_document(&self) -> bool {
    self.active.is_some()
  }

  /// How many rows the list should claim.
  pub fn list_len(&self) -> usize {
    match self.active_tab() {
      Some(tab) => tab.line_count.max(self.window_start + self.lines.len()),
      None => 0,
    }
  }

  /// Line text by absolute index, if it is inside the loaded window.
  pub fn line_at(&self, ix: usize) -> Option<&str> {
    let local = ix.checked_sub(self.window_start)?;
    self.lines.get(local).map(|s| s.as_str())
  }

  /// Bring `line` (1-based) into view, loading its window if the list has
  /// scrolled away from it, and leave the open panel alone.
  ///
  /// Separate from `goto_line_number` because stepping through hits must not
  /// close the find bar the way a one-shot jump from the results list does.
  pub fn reveal_line(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
    let Some(total) = self.active_tab().map(|t| t.line_count) else {
      return;
    };
    // Moving the view elsewhere ends the picked line: the two are both "the
    // selection", so they cannot stay lit in different rows.
    self.selected_row = None;
    let target = line.clamp(1, total.max(1));
    let row = target - 1;
    self.scroll.scroll_to_item_strict(row, ScrollStrategy::Center);

    let covered = self.window_start..self.window_start + self.lines.len();
    if !covered.contains(&row) {
      let keep_matches = self.matches.clone();
      self.load_window(row.saturating_sub(MAX_LINES_PER_REQUEST / 4), window, cx);
      self.matches = keep_matches;
    }
    self.status = format!("第 {target} 行").into();
    cx.notify();
  }

  /// Row index of the longest line on screen.
  ///
  /// `uniform_list` scrolls sideways over the width of the one row it measures,
  /// so that row has to be the widest one — measuring row 0 would cut every
  /// longer line off at its own width. Lines outside the loaded window cannot
  /// be measured, and they are exactly the ones that scroll the window in.
  pub fn longest_line_row(&self) -> Option<usize> {
    self
      .lines
      .iter()
      .enumerate()
      .max_by_key(|(_, line)| line.chars().count())
      .map(|(ix, _)| self.window_start + ix)
  }

  /// Whether the loaded window already holds every line up to the end of the
  /// document.
  ///
  /// `LineIndexer` counts the position after a trailing newline as a line, but
  /// the reader has no bytes left to return for it — so at the end of a file
  /// `lines.len()` is legitimately one short of `line_count()`. That one row
  /// is why this is `+ 1` rather than an exact comparison.
  pub fn window_reaches_end(&self) -> bool {
    self.window_start + self.lines.len() + 1 >= self.list_len()
  }

  /// Keep the window covering `range` when the list paints a row outside it.
  ///
  /// The React build appended another 500 lines whenever the viewport came
  /// within two screens of an edge. Asking for exactly the missing window is
  /// simpler and still correct when the user jumps a long way.
  pub fn ensure_range(
    &mut self,
    range: std::ops::Range<usize>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    if self.busy || !self.has_document() || self.lines.is_empty() {
      return;
    }
    // `UniformList` sizes itself by building one item — it calls this same
    // builder with `ix..ix + 1` in layout and again in prepaint, every frame.
    // That is not a scroll request: treating it as one made the measurement of
    // row 0 fight the real viewport, so a window scrolled to the end reloaded
    // row 0 back into place on every frame, and vice versa.
    if range.end.saturating_sub(range.start) <= 1 {
      return;
    }
    let covered = self.window_start..self.window_start + self.lines.len();
    if range.start >= covered.start && range.end <= covered.end {
      return;
    }
    // A file shorter than the viewport asks for rows the reader cannot supply:
    // the grid wants the empty line after the last newline, the window ends one
    // row before it, and the reload below would return the same bytes — every
    // frame, forever. A window that already reaches the document's end has
    // nothing left to fetch for a range that starts inside it.
    if range.start >= covered.start && self.window_reaches_end() {
      return;
    }
    // Centre what was asked for: a jump feels like landing, not like scrolling
    // past an error.
    let target = range.start.saturating_sub(MAX_LINES_PER_REQUEST / 4);
    self.load_window(target, window, cx);
  }

  /// Load a window of lines for the active tab starting at `start` (0-based).
  pub fn load_window(&mut self, start: usize, window: &mut Window, cx: &mut Context<Self>) {
    let Some(path) = self.active_path().map(|p| p.to_path_buf()) else {
      return;
    };
    let encoding = self.active_tab().map(|t| t.encoding.to_string());
    let mut sessions = std::mem::take(&mut self.sessions);
    self.busy = true;
    cx.notify();

    cx.spawn_in(window, async move |this, cx| {
      let read = cx
        .background_spawn(async move {
          let result = text_ops::get_lines(
            &mut sessions,
            &path,
            start + 1,
            start + 1 + MAX_LINES_PER_REQUEST,
            encoding.as_deref(),
          );
          (sessions, result)
        })
        .await;

      this
        .update_in(cx, |this, _, cx| {
          this.sessions = read.0;
          this.busy = false;
          match read.1 {
            Ok(lines) => {
              this.window_start = start;
              this.lines = lines;
            }
            Err(e) => this.status = format!("加载行失败: {e}").into(),
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
    if let Some(ix) = self.tabs.iter().position(|t| t.path == path) {
      self.activate(ix, window, cx);
      return;
    }

    let mut sessions = std::mem::take(&mut self.sessions);
    self.busy = true;
    cx.notify();

    cx.spawn_in(window, async move |this, cx| {
      let path_for_read = path.clone();
      let loaded = cx
        .background_spawn(async move {
          let result = text_ops::open_file(&mut sessions, &path_for_read, None);
          // Read the first window in the same hop: one round trip, one place
          // that can fail, and the grid is complete when the state lands.
          let first = result
            .as_ref()
            .ok()
            .and_then(|info| text_ops::get_lines(&mut sessions, &info.path, 1, 1 + MAX_LINES_PER_REQUEST, None).ok());
          (sessions, result, first)
        })
        .await;

      this
        .update_in(cx, move |this, window, cx| {
          let (sessions, result, first) = loaded;
          this.finish_open(sessions, result, first, window, cx);
        })
        .ok();
    })
    .detach();
  }

  /// Apply a completed read: register the tab, reset the view, load the first
  /// window. Split out from the async body so the state transition can be
  /// exercised without a live executor.
  /// Register a freshly opened file as the active tab and clear the view state
  /// that belonged to the previous one. The caller supplies the first window of
  /// lines, because how it was obtained (background task or direct read) is the
  /// caller's business.
  pub(crate) fn finish_open(
    &mut self,
    sessions: SessionStore,
    result: anyhow::Result<crate::session::FileInfo>,
    first_window: Option<Vec<String>>,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    self.sessions = sessions;
    self.busy = false;
    match result {
      Ok(info) => {
        self.tabs.push(TabState::from_info(&info));
        self.active = Some(self.tabs.len() - 1);
        self.window_start = 0;
        self.lines = first_window.unwrap_or_default();
        self.matches.clear();
        self.total_matches = 0;
        self.selected_row = None;
        self.status = SharedString::default();
        self.sync_title(window);
      }
      Err(e) => self.status = format!("打开文件失败: {e}").into(),
    }
    cx.notify();
  }

  /// Open a file without going through an executor: read it, apply the state
  /// change, and read the first window synchronously.
  ///
  /// This is the whole of `open_path` minus the scheduling, and it exists so
  /// tests can assert the state machine without owning a dispatcher. The
  /// production path still runs the same steps on the background executor.
  #[doc(hidden)]
  pub fn open_path_blocking(
    &mut self,
    path: PathBuf,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> anyhow::Result<()> {
    if let Some(ix) = self.tabs.iter().position(|t| t.path == path) {
      self.activate_blocking(ix, window, cx);
      return Ok(());
    }
    let mut sessions = std::mem::take(&mut self.sessions);
    let result = text_ops::open_file(&mut sessions, &path, None);
    let first = result.as_ref().ok().and_then(|info| {
      text_ops::get_lines(&mut sessions, &info.path, 1, 1 + MAX_LINES_PER_REQUEST, None).ok()
    });
    let failed = result.is_err();
    self.finish_open(sessions, result, first, window, cx);
    if failed {
      anyhow::bail!("open failed");
    }
    Ok(())
  }

  /// `activate` without the executor: same state change, window read inline.
  #[doc(hidden)]
  pub fn activate_blocking(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
    if ix >= self.tabs.len() {
      return;
    }
    self.active = Some(ix);
    self.lines.clear();
    self.matches.clear();
    self.total_matches = 0;
    self.window_start = 0;
    self.sync_title(window);
    let lines = {
      let mut sessions = std::mem::take(&mut self.sessions);
      let read = self
        .active_path()
        .map(|p| text_ops::get_lines(&mut sessions, p, 1, 1 + MAX_LINES_PER_REQUEST, None));
      self.sessions = sessions;
      read.and_then(Result::ok).unwrap_or_default()
    };
    self.lines = lines;
    cx.notify();
  }

  pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
    if ix >= self.tabs.len() || self.active == Some(ix) {
      return;
    }
    self.active = Some(ix);
    self.lines.clear();
    self.matches.clear();
    self.total_matches = 0;
    self.window_start = 0;
    self.sync_title(window);
    self.load_window(0, window, cx);
    cx.notify();
  }

  pub fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
    if ix >= self.tabs.len() {
      return;
    }
    let removed = self.tabs.remove(ix);
    text_ops::close_file(&mut self.sessions, &removed.path);

    match self.active {
      Some(active) if active == ix => {
        if self.tabs.is_empty() {
          self.active = None;
          self.lines.clear();
          self.matches.clear();
          self.total_matches = 0;
          self.window_start = 0;
          text_ops::cleanup_sessions(&mut self.sessions);
        } else {
          self.active = Some(active.min(self.tabs.len() - 1));
          self.lines.clear();
          self.load_window(0, window, cx);
        }
      }
      Some(active) if active > ix => self.active = Some(active - 1),
      _ => {}
    }
    self.sync_title(window);
    cx.notify();
  }

  /// `"<path> - Peek"` or `"Peek"`, matching `set_window_title`.
  pub fn sync_title(&self, window: &mut Window) {
    let title = match self.active_path() {
      Some(path) => format!("{} - Peek", path.display()),
      None => "Peek".to_string(),
    };
    window.set_window_title(&title);
  }

  /// The status bar's right hand side, rebuilt from the active tab.
  pub fn meta_text(&self) -> SharedString {
    match self.active_tab() {
      Some(tab) => format!("{} · {} · {} 行", tab.encoding, tab.size_text, tab.line_count).into(),
      None => SharedString::default(),
    }
  }
}
