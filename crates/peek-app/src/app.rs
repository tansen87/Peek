//! Application state: one entity holding what zustand used to hold, plus the
//! tab list and the session table.
//!
//! The React build kept two truths for the same thing — a `useRef` for the
//! loaded window and a `setState` mirror for what was painted, kept in step by
//! `handleCodeScroll` and an `isSyncing` flag. Here the loaded window *is* the
//! state, and the only other holder of scroll position is the list's own
//! `UniformListScrollHandle`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::searchable_list::SearchableVec;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::*;

use crate::csv;
use crate::session::{format_size, SearchMatch, SessionStore, MAX_LINES_PER_REQUEST};
use crate::session_state::{TabSnapshot, WorkspaceSnapshot};
use crate::text_ops;
use crate::update::{
  self, DownloadOutcome, DownloadProgress, UpdateInfo, UpdateService, UpdateStatus,
};

/// One open file. `info` is the reopened truth after any replace.
pub struct TabState {
  pub path: PathBuf,
  pub filename: SharedString,
  pub size_text: SharedString,
  pub encoding: SharedString,
  pub line_count: usize,
  /// Present when the file was opened as a table. `None` means the plain text
  /// grid, which is also what a non-CSV file always uses.
  pub csv: Option<CsvTable>,
  /// Bookmarked lines, 1-based, sorted ascending. A mark is a row, not a cell:
  /// in a CSV one row is one record.
  pub marks: Vec<usize>,
}

impl TabState {
  pub fn from_info(info: &crate::session::FileInfo) -> Self {
    Self {
      path: info.path.clone(),
      filename: info.file_name().into(),
      size_text: format_size(info.size).into(),
      encoding: info.encoding.clone().into(),
      line_count: info.line_count,
      csv: None,
      marks: Vec::new(),
    }
  }
}

/// How the grid paints the loaded window.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ViewMode {
  #[default]
  Text,
  Table,
}

/// One cell address in the grid. `row` is the absolute 0-based line index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellPos {
  pub row: usize,
  pub col: usize,
}

/// A rectangular cell selection: the cell the drag started on and the one it
/// ended on. Either corner may be the top-left, so everything goes through
/// `top/left/bottom/right`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellRange {
  pub anchor: CellPos,
  pub focus: CellPos,
}

impl CellRange {
  pub fn new(anchor: CellPos, focus: CellPos) -> Self {
    Self { anchor, focus }
  }

  pub fn top(&self) -> usize {
    self.anchor.row.min(self.focus.row)
  }
  pub fn bottom(&self) -> usize {
    self.anchor.row.max(self.focus.row)
  }
  pub fn left(&self) -> usize {
    self.anchor.col.min(self.focus.col)
  }
  pub fn right(&self) -> usize {
    self.anchor.col.max(self.focus.col)
  }
  pub fn rows(&self) -> usize {
    self.bottom() - self.top() + 1
  }
  pub fn cols(&self) -> usize {
    self.right() - self.left() + 1
  }
  pub fn contains(&self, row: usize, col: usize) -> bool {
    row >= self.top() && row <= self.bottom() && col >= self.left() && col <= self.right()
  }
}

/// The table half of a tab: what the header says, how wide each column is, and
/// which cells are selected. Parsing is not cached here — rows are split from
/// the loaded window on demand.
#[derive(Clone)]
pub struct CsvTable {
  pub delimiter: char,
  pub has_header: bool,
  pub names: Vec<SharedString>,
  pub widths: Vec<f32>,
  pub numeric: Vec<bool>,
  pub selection: Option<CellRange>,
}

/// Which list the bottom strip is showing.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BottomTab {
  #[default]
  Matches,
  Marks,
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
  Filter,
  Encoding,
}

/// The two dropdowns that live in the title bar. The window hides its own title
/// bar, so these open as a popup under their trigger instead of a dialog - one
/// field is the whole state, and opening one closes the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleMenu {
  /// Presentation for a file with columns: 表格 / 文本 plus the delimiter.
  Table,
  Encoding,
  /// Software update: the check/download/install surface.
  Update,
}

impl TitleMenu {
  /// Slot in `title_anchors`. One per trigger, because all are measured on
  /// every frame and only one of them is the popup's anchor.
  pub fn index(self) -> usize {
    match self {
      TitleMenu::Table => 0,
      TitleMenu::Encoding => 1,
      TitleMenu::Update => 2,
    }
  }
}

/// How often the automatic check runs: once shortly after start, then daily.
const AUTO_CHECK_DELAY: Duration = Duration::from_secs(30);
const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// A failed automatic check waits this long before trying again, so a laptop
/// waking from sleep does not stack retries.
const AUTO_RETRY_BACKOFF: Duration = Duration::from_secs(10 * 60);

/// The update surface's state machine. One enum instead of a handful of
/// booleans, so the panel cannot show "downloading" and "up to date" at once.
#[derive(Clone, Debug, Default)]
pub enum UpdatePhase {
  #[default]
  Idle,
  Checking,
  UpToDate,
  Available(UpdateInfo),
  Downloading {
    info: UpdateInfo,
    got: u64,
    total: Option<u64>,
  },
  Ready {
    info: UpdateInfo,
    installer: PathBuf,
    bytes: u64,
  },
  Failed(String),
}

/// Runtime state of the update machinery. Not persisted: the check runs again
/// on the next start.
pub struct UpdateState {
  pub phase: UpdatePhase,
  pub last_check: Option<Instant>,
  /// When the last check failed; drives the automatic retry backoff.
  pub last_failure: Option<Instant>,
  /// True after Cancel was pressed, until the download thread reports back.
  pub cancelling: bool,
  /// Only one automatic loop per process.
  pub auto_running: bool,
  pub cancel: Arc<AtomicBool>,
}

impl Default for UpdateState {
  fn default() -> Self {
    Self {
      phase: UpdatePhase::Idle,
      last_check: None,
      last_failure: None,
      cancelling: false,
      auto_running: false,
      cancel: Arc::new(AtomicBool::new(false)),
    }
  }
}

/// One column-filter result: which rows survived, and where their bytes start.
///
/// The rows keep their original 0-based line numbers; `offsets` is what lets a
/// window load without an exact line index. The filter is view state, not file
/// state, so it is not persisted.
pub struct FilterView {
  pub query: String,
  pub lines: Vec<u32>,
  pub offsets: Vec<u64>,
  pub total: usize,
}

/// The status bar's search line, split so the count and the duration can carry
/// different type: prose, then a measured figure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindTimingLine {
  pub before: String,
  /// Empty when there is no duration to report (a failed pattern).
  pub after: String,
}

/// What occupies the status bar's single left slot this frame.
///
/// Exactly one of these is true at a time, which is why it is an enum rather
/// than three optional fields: the slot holding a selection summary *and* a
/// scan line was the bug that made searches look silent in the table view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusLeft {
  /// `已选 3 行 × 5 列 · 15 单元格`: a cell selection has the slot.
  Selection(String),
  /// `1,284 处匹配 · 632 ms`, or `查找中 · 0.42 s` while the scan runs.
  Search(FindTimingLine),
  /// Anything else the app has to say, including the bare `查找中` fallback.
  Message(String),
}

/// Which of the status bar's two claimants spoke last.
///
/// A cell selection can outlive the search that followed it, so "a selection
/// exists" is not the same as "the reader is selecting". The slot follows the
/// most recent intent instead: click a cell and the summary shows, type in the
/// find strip and the scan readout takes over until the next cell click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusClaim {
  Selection,
  Search,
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
  pub filter_query: Entity<InputState>,
  pub encoding_select: Entity<SelectState<SearchableVec<EncodingItem>>>,

  pub case_sensitive: bool,
  pub use_regex: bool,

  pub matches: Vec<SearchMatch>,
  pub total_matches: usize,
  /// How long the scan that produced `matches` took, and whether one is
  /// running. Shown in the status bar beside the count; cleared with it.
  pub find_timing: crate::find_timing::FindTiming,
  /// Which hit the strip is standing on, 0-based. The find bar reads it for
  /// `3 / 40`, the grid draws it solid, and `↑`/`↓` move it.
  pub current_match: usize,

  pub panel: Panel,
  /// Which of the status bar's two claimants spoke last. The slot itself holds
  /// one sentence; this is the tie-break when both have something to say.
  pub status_claim: StatusClaim,
  /// Which title-bar dropdown is open, if any. The window draws its own title
  /// bar (the system one is hidden), so the delimiter and encoding pickers are
  /// popups anchored under their trigger rather than dialogs.
  pub title_menu: Option<TitleMenu>,
  /// Window-space bounds of each title-bar trigger, written during prepaint.
  /// A popup has to sit under the thing that opened it, and GPUI gives a view no
  /// other way to learn where its own child ended up.
  pub title_anchors: [Option<Bounds<Pixels>>; 3],
  /// Update check / download / install state. Owned here so the title bar can
  /// render it and the background tasks can land results in one place.
  pub update: UpdateState,
  /// Grid presentation for the active tab. CSV files open in `Table`; the
  /// title bar's two-segment switch is the escape hatch back to raw lines.
  pub view_mode: ViewMode,
  /// Which list the bottom strip shows, and whether it is open at all.
  pub bottom_tab: BottomTab,
  pub bottom_open: bool,
  /// Active column filter, if any. `window_start` then indexes kept rows
  /// instead of file rows; `absolute_row` is the only translation.
  pub filter: Option<FilterView>,
  /// True while a filter scan holds the session store.
  pub filter_scanning: bool,
  /// Latest query typed during a scan; it runs when the current one finishes.
  pub filter_pending: Option<String>,

  /// Recently opened paths, newest first, restored from the workspace file.
  pub recent: Vec<PathBuf>,
  /// A tab to put back after its file opens (marks, line, view mode).
  pub pending_restore: Option<TabSnapshot>,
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
  _change_filter: Subscription,
  _enter_filter: Subscription,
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
    matches!(
      self,
      Panel::Find | Panel::Replace | Panel::Goto | Panel::Filter
    )
  }
}

impl PeekApp {
  pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
    let query = cx.new(|cx| InputState::new(window, cx).placeholder("查找"));
    let replacement = cx.new(|cx| InputState::new(window, cx).placeholder("替换"));
    let goto_line = cx.new(|cx| InputState::new(window, cx).placeholder("行号"));
    let filter_query = cx.new(|cx| InputState::new(window, cx).placeholder("筛选：列名:值"));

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
    // Typing narrows the grid as it goes; Enter is the explicit commit. A scan
    // already in flight records the newest query and reruns it when it returns.
    let change_filter =
      cx.subscribe_in(&filter_query, window, |this, _, event: &InputEvent, window, cx| {
        if matches!(event, InputEvent::Change) {
          this.start_filter(window, cx);
        }
      });
    let enter_filter =
      cx.subscribe_in(&filter_query, window, |this, _, event: &InputEvent, window, cx| {
        if matches!(event, InputEvent::PressEnter { .. }) {
          this.start_filter(window, cx);
        }
      });

    Self {
      focus_handle: cx.focus_handle(),
      tabs: Vec::new(),
      active: None,
      lines: Vec::new(),
      window_start: 0,
      query,
      replacement,
      goto_line,
      filter_query,
      encoding_select,
      case_sensitive: false,
      use_regex: false,
      matches: Vec::new(),
      total_matches: 0,
      find_timing: crate::find_timing::FindTiming::new(),
      current_match: 0,
      panel: Panel::None,
      status_claim: StatusClaim::Selection,
      title_menu: None,
      title_anchors: [None, None, None],
      update: UpdateState::default(),
      view_mode: ViewMode::Text,
      bottom_tab: BottomTab::Matches,
      bottom_open: false,
      filter: None,
      filter_scanning: false,
      filter_pending: None,
      recent: Vec::new(),
      pending_restore: None,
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
      _change_filter: change_filter,
      _enter_filter: enter_filter,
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

  /// How many rows the list should claim. With a filter it is the number of
  /// kept rows; otherwise the file's line count.
  pub fn list_len(&self) -> usize {
    if let Some(filter) = &self.filter {
      return filter.lines.len();
    }
    match self.active_tab() {
      Some(tab) => tab.line_count.max(self.window_start + self.lines.len()),
      None => 0,
    }
  }

  /// Line text by index **in the current list** (a kept-row index while a
  /// filter is active, otherwise the 0-based file row), if loaded.
  pub fn line_at(&self, ix: usize) -> Option<&str> {
    let local = ix.checked_sub(self.window_start)?;
    self.lines.get(local).map(|s| s.as_str())
  }

  /// The original 0-based file row for a list index. This is the only place
  /// that knows how a filter renumbers the view.
  pub fn absolute_row(&self, list_ix: usize) -> Option<usize> {
    match &self.filter {
      Some(filter) => filter.lines.get(list_ix).map(|line| *line as usize),
      None => Some(list_ix),
    }
  }

  /// The 1-based number painted in the gutter for a list index.
  pub fn line_number_at(&self, list_ix: usize) -> Option<usize> {
    self.absolute_row(list_ix).map(|row| row + 1)
  }

  /// The list index for an original file row, when the filter kept it.
  pub fn view_index_of_absolute(&self, absolute: usize) -> Option<usize> {
    match &self.filter {
      Some(filter) => filter
        .lines
        .binary_search(&(absolute as u32))
        .ok(),
      None => Some(absolute),
    }
  }

  /// Refresh the tab's cached line count after something built an exact index.
  ///
  /// `FileInfo.line_count` is captured when the file opens, which for anything
  /// over 10 MB is the sparse index's estimate. The first search leaves an exact
  /// table behind, so the status bar and the "jump to line" clamp should stop
  /// quoting the estimate.
  pub fn sync_exact_line_count(&mut self) {
    let Some(path) = self.active_path().map(|p| p.to_path_buf()) else {
      return;
    };
    let Some(session) = self.sessions.get(&path) else {
      return;
    };
    let total = session.line_count();
    if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.path == path) {
      tab.line_count = total;
    }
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
    // The list may be filtered (kept-row index) or a table (which hides the
    // header line above it). Both are translations of the same file row.
    let (list_row, filter_row) = match &self.filter {
      Some(filter) => match filter.lines.binary_search(&(row as u32)) {
        Ok(view) => (view, true),
        Err(_) => {
          self.status = format!("第 {target} 行已被筛选隐藏").into();
          cx.notify();
          return;
        }
      },
      None => (row.saturating_sub(self.table_header_offset()), false),
    };
    self.scroll.scroll_to_item_strict(list_row, ScrollStrategy::Center);

    let covered = self.window_start..self.window_start + self.lines.len();
    if !covered.contains(&list_row) {
      let keep_matches = self.matches.clone();
      let load_from = if filter_row { list_row } else { row };
      let start = load_from.saturating_sub(MAX_LINES_PER_REQUEST / 4);
      if filter_row {
        self.load_filtered_window(start, window, cx);
      } else {
        self.load_window(start, window, cx);
      }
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
    if self.busy || !self.has_document() {
      return;
    }
    // A filter starts from an empty window (the kept offsets are loaded on the
    // first paint), so "nothing loaded" is not a reason to bail then.
    if self.lines.is_empty() && self.filter.is_none() {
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
    if self.filter.is_some() {
      self.load_filtered_window(target, window, cx);
    } else {
      self.load_window(target, window, cx);
    }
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
              // Encoding changes and replaces throw the tab's column model
              // away; rebuild it once the new bytes are loaded instead of
              // asking every caller to remember.
              if this.table().is_none() {
                if let Some(path) = this.active_path().map(|p| p.to_path_buf()) {
                  let mode = this.view_mode;
                  if is_csv_path(&path) {
                    this.build_csv_from_window();
                    if mode == ViewMode::Text {
                      this.view_mode = ViewMode::Text;
                    }
                  }
                }
              }
            }
            Err(e) => this.status = format!("加载行失败: {e}").into(),
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  /// Load a window of kept rows by byte offset. This is the filtered twin of
  /// `load_window`: the filter already knows each row's start, so no line index
  /// (and none of its rounding) is involved.
  pub fn load_filtered_window(
    &mut self,
    start: usize,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    let Some(path) = self.active_path().map(|p| p.to_path_buf()) else {
      return;
    };
    let encoding = self.active_tab().map(|tab| tab.encoding.to_string());
    let offsets: Vec<u64> = match &self.filter {
      Some(filter) => {
        let end = (start + MAX_LINES_PER_REQUEST).min(filter.offsets.len());
        if start >= end {
          return;
        }
        filter.offsets[start..end].to_vec()
      }
      None => return,
    };
    let mut sessions = std::mem::take(&mut self.sessions);
    self.busy = true;
    cx.notify();

    cx.spawn_in(window, async move |this, cx| {
      let read = cx
        .background_spawn(async move {
          let result =
            text_ops::read_lines_at_offsets(&mut sessions, &path, encoding.as_deref(), &offsets);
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
            Err(e) => this.status = format!("加载筛选窗口失败: {e}").into(),
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  pub fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {    if let Some(ix) = self.tabs.iter().position(|t| t.path == path) {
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
        self.reset_filter(window, cx);
        self.window_start = 0;
        self.lines = first_window.unwrap_or_default();
        self.matches.clear();
        self.total_matches = 0;
        self.find_timing.clear();
        self.selected_row = None;
        self.bottom_open = false;
        self.bottom_tab = BottomTab::Matches;
        self.status = SharedString::default();
        if is_csv_path(&info.path) {
          self.build_csv_from_window();
        } else {
          self.view_mode = ViewMode::Text;
        }
        self.sync_title(window);
        self.remember_recent(&info.path);
        self.apply_pending_restore(&info.path, window, cx);
        self.save_session_quiet(cx);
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
    self.reset_filter(window, cx);
    self.lines.clear();
    self.matches.clear();
    self.total_matches = 0;
    self.find_timing.clear();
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
    self.sync_view_mode_to_tab();
    self.save_session_quiet(cx);
    cx.notify();
  }

  pub fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
    if ix >= self.tabs.len() || self.active == Some(ix) {
      return;
    }
    self.active = Some(ix);
    self.reset_filter(window, cx);
    self.lines.clear();
    self.matches.clear();
    self.total_matches = 0;
    self.find_timing.clear();
    self.window_start = 0;
    self.sync_view_mode_to_tab();
    self.sync_title(window);
    self.load_window(0, window, cx);
    self.save_session_quiet(cx);
    cx.notify();
  }

  /// The tab decides the presentation: a tab with a column model may still be
  /// in text mode because the reader toggled it, so an explicit toggle wins.
  fn sync_view_mode_to_tab(&mut self) {
    if self.table().is_some() {
      self.view_mode = ViewMode::Table;
    } else {
      self.view_mode = ViewMode::Text;
    }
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
          self.reset_filter(window, cx);
          self.lines.clear();
          self.matches.clear();
          self.total_matches = 0;
          self.find_timing.clear();
          self.window_start = 0;
          text_ops::cleanup_sessions(&mut self.sessions);
        } else {
          self.active = Some(active.min(self.tabs.len() - 1));
          self.reset_filter(window, cx);
          self.lines.clear();
          self.sync_view_mode_to_tab();
          self.load_window(0, window, cx);
        }
      }
      Some(active) if active > ix => self.active = Some(active - 1),
      _ => {}
    }
    self.sync_title(window);
    self.save_session_quiet(cx);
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

  /// The table half of the active tab, when it has one.
  pub fn table(&self) -> Option<&CsvTable> {
    self.active_tab()?.csv.as_ref()
  }

  pub fn table_mut(&mut self) -> Option<&mut CsvTable> {
    let ix = self.active?;
    self.tabs.get_mut(ix)?.csv.as_mut()
  }

  pub fn is_table_mode(&self) -> bool {
    self.view_mode == ViewMode::Table && self.table().is_some()
  }

  /// Rows the table hides above the first data row. The header is fixed above
  /// the list, so its physical line must not be painted again as a data row.
  /// A filter scan already skips the header, so there is nothing to hide then.
  pub fn table_header_offset(&self) -> usize {
    if self.filter.is_some() {
      return 0;
    }
    if self.is_table_mode()
      && self
        .table()
        .map(|table| table.has_header)
        .unwrap_or(false)
    {
      1
    } else {
      0
    }
  }

  /// Whether the bottom strip has anything to show and was not dismissed.
  pub fn has_bottom_panel(&self) -> bool {
    if !self.bottom_open {
      return false;
    }
    let marks = self
      .active_tab()
      .map(|tab| !tab.marks.is_empty())
      .unwrap_or(false);
    !self.matches.is_empty() || marks
  }

  /// The tab that can actually be drawn: a selected tab whose content is gone
  /// falls back to whatever still exists.
  pub fn resolved_bottom_tab(&self) -> BottomTab {
    let has_matches = !self.matches.is_empty();
    let has_marks = self
      .active_tab()
      .map(|tab| !tab.marks.is_empty())
      .unwrap_or(false);
    match self.bottom_tab {
      BottomTab::Matches if has_matches => BottomTab::Matches,
      BottomTab::Marks if has_marks => BottomTab::Marks,
      _ if has_matches => BottomTab::Matches,
      _ => BottomTab::Marks,
    }
  }

  /// Build the column model from the window that was just loaded. Called once
  /// per open (and after a rebuild), never from a paint.
  pub fn build_csv_from_window(&mut self) {
    let Some(ix) = self.active else { return };
    let sample: Vec<String> = self.lines.iter().take(500).cloned().collect();
    let columns = csv::analyze(&sample);
    match columns {
      Some(columns) => {
        let table = CsvTable {
          delimiter: columns.delimiter,
          has_header: columns.has_header,
          names: columns.names.iter().map(|name| name.as_str().into()).collect(),
          widths: columns.widths,
          numeric: columns.numeric,
          selection: None,
        };
        if let Some(tab) = self.tabs.get_mut(ix) {
          tab.csv = Some(table);
        }
        self.view_mode = ViewMode::Table;
      }
      None => {
        if let Some(tab) = self.tabs.get_mut(ix) {
          tab.csv = None;
        }
        self.view_mode = ViewMode::Text;
      }
    }
  }

  /// Re-run the column model after an encoding change or a replace, keeping the
  /// marks only when the line numbering is unchanged (a replace invalidates it).
  pub fn rebuild_csv_after_reload(&mut self, keep_marks: bool) {
    if let Some(ix) = self.active {
      if let Some(tab) = self.tabs.get_mut(ix) {
        if !keep_marks {
          tab.marks.clear();
        }
      }
    }
    self.build_csv_from_window();
  }

  pub fn toggle_view_mode(&mut self, cx: &mut Context<Self>) {
    let next = match self.view_mode {
      ViewMode::Table => ViewMode::Text,
      ViewMode::Text => ViewMode::Table,
    };
    self.set_view_mode(next, cx);
  }

  /// Pick a presentation outright. The table menu lists both modes with the
  /// current one checked, so it says which one was clicked instead of leaving
  /// it to "the other one".
  pub fn set_view_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
    if self.table().is_none() {
      self.status = "这个文件没有可识别的列".into();
      cx.notify();
      return;
    }
    if self.view_mode == mode {
      return;
    }
    self.view_mode = mode;
    self.save_session_quiet(cx);
    cx.notify();
  }

  /// Select one cell, or extend the rectangle from the existing anchor.
  pub fn select_cell(&mut self, row: usize, col: usize, extend: bool, cx: &mut Context<Self>) {
    let Some(table) = self.table_mut() else { return };
    let focus = CellPos { row, col };
    let anchor = if extend {
      table
        .selection
        .map(|selection| selection.anchor)
        .unwrap_or(focus)
    } else {
      focus
    };
    table.selection = Some(CellRange::new(anchor, focus));
    self.selected_row = None;
    // The click is the newest thing the reader did, so the summary gets the
    // status bar's left slot back from whatever search readout was there.
    self.status_claim = StatusClaim::Selection;
    cx.notify();
  }

  /// Clicking a row number selects the whole record, the table's version of
  /// "this line is the unit".
  pub fn select_row(&mut self, row: usize, cx: &mut Context<Self>) {
    let Some(table) = self.table_mut() else { return };
    let last = table.names.len().saturating_sub(1);
    table.selection = Some(CellRange::new(
      CellPos { row, col: 0 },
      CellPos { row, col: last },
    ));
    self.selected_row = Some(row);
    self.status_claim = StatusClaim::Selection;
    cx.notify();
  }

  /// The crossing rows and columns, clamped to what is loaded.
  fn selected_block(&self) -> Option<(usize, usize, usize, usize, &CsvTable)> {
    let table = self.table()?;
    let selection = table.selection?;
    let loaded_end = self.window_start + self.lines.len();
    let top = selection.top().max(self.window_start);
    let bottom = selection.bottom().min(loaded_end.saturating_sub(1));
    if top > bottom {
      return None;
    }
    Some((top, bottom, selection.left(), selection.right(), table))
  }

  /// `Ctrl+C` payload for the table: rows of tabs, no header, no trailing row.
  pub fn selection_tsv(&self) -> Option<String> {
    let (top, bottom, left, right, table) = self.selected_block()?;
    let mut out = String::new();
    for row in top..=bottom {
      let Some(line) = self.line_at(row) else { continue };
      let cells = csv::split_line(line, table.delimiter);
      for col in left..=right {
        if col > left {
          out.push('\t');
        }
        if let Some(cell) = cells.get(col) {
          out.push_str(cell.text.as_ref());
        }
      }
      if row < bottom {
        out.push('\n');
      }
    }
    Some(out)
  }

  /// `已选 3 行 × 5 列 · 15 单元格`, shown in the status bar.
  pub fn selection_summary(&self) -> Option<String> {
    let (top, bottom, left, right, table) = self.selected_block()?;
    let rows = bottom - top + 1;
    let cols = right - left + 1;
    let cells = rows * cols;
    // Counting characters walks the selected rows, and the status bar repaints
    // on every frame. A short selection is exact; a window-sized one reports
    // the shape without paying for a 1000-line parse per frame.
    let mut chars = 0usize;
    if rows <= 200 {
      for row in top..=bottom {
        let Some(line) = self.line_at(row) else { continue };
        let parsed = csv::split_line(line, table.delimiter);
        for col in left..=right {
          if let Some(cell) = parsed.get(col) {
            chars += cell.text.chars().count();
          }
        }
      }
    }
    let chars_text = if rows <= 200 {
      format!(" · {chars} 字符")
    } else {
      String::new()
    };
    Some(format!(
      "已选 {rows} 行 × {cols} 列 · {cells} 单元格{chars_text}"
    ))
  }

  /// The row a bookmark shortcut applies to: the table's focus cell, the picked
  /// line, or the first visible row — translated back to a file row.
  pub fn bookmark_target(&self) -> usize {
    let list_row = if let Some(table) = self.table() {
      if let Some(selection) = table.selection {
        selection.focus.row
      } else {
        self.selected_row.unwrap_or(self.window_start)
      }
    } else {
      self.selected_row.unwrap_or(self.window_start)
    };
    self
      .absolute_row(list_row)
      .unwrap_or(list_row)
      .max(self.table_header_offset())
  }

  pub fn toggle_bookmark(&mut self, cx: &mut Context<Self>) {
    let row = self.bookmark_target();
    let line = row + 1;
    let Some(tab) = self.active else { return };
    let Some(active) = self.tabs.get_mut(tab) else { return };
    match active.marks.binary_search(&line) {
      Ok(index) => {
        active.marks.remove(index);
        self.status = format!("已取消标记第 {line} 行").into();
      }
      Err(index) => {
        active.marks.insert(index, line);
        self.status = format!("已标记第 {line} 行").into();
      }
    }
    self.bottom_tab = BottomTab::Marks;
    self.save_session_quiet(cx);
    cx.notify();
  }

  pub fn step_bookmark(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
    let Some(tab) = self.active_tab() else { return };
    if tab.marks.is_empty() {
      self.status = "还没有书签".into();
      cx.notify();
      return;
    }
    let marks = tab.marks.clone();
    let current = self.bookmark_target() + 1;
    let target = if forward {
      marks
        .iter()
        .copied()
        .find(|mark| *mark > current)
        .or_else(|| marks.first().copied())
    } else {
      marks
        .iter()
        .rev()
        .copied()
        .find(|mark| *mark < current)
        .or_else(|| marks.last().copied())
    };
    if let Some(target) = target {
      self.reveal_line(target, window, cx);
    }
  }

  /// Pick a delimiter from the title bar; a manual choice wins over detection
  /// until the tab is reopened.
  pub fn set_delimiter(&mut self, next: char, window: &mut Window, cx: &mut Context<Self>) {
    if self.table().map(|table| table.delimiter) == Some(next) {
      self.close_title_menu(window, cx);
      return;
    }
    let Some(table) = self.table_mut() else { return };
    table.delimiter = next;
    table.selection = None;
    let sample: Vec<String> = self.lines.iter().take(500).cloned().collect();
    if let Some(columns) = csv::analyze_with(&sample, Some(next)) {
      let Some(table) = self.table_mut() else { return };
      table.names = columns.names.iter().map(|name| name.as_str().into()).collect();
      table.widths = columns.widths;
      table.numeric = columns.numeric;
      table.has_header = columns.has_header;
    }
    // Said even when the new delimiter yields no table at all: the choice took
    // effect, and the status bar is where the reader sees which one is live.
    self.status = format!("分隔符：{}", delimiter_label(next)).into();
    self.close_title_menu(window, cx);
  }

  /// Open one title-bar dropdown, or close it when it is the open one.
  pub fn toggle_title_menu(
    &mut self,
    menu: TitleMenu,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    if self.title_menu == Some(menu) {
      self.close_title_menu(window, cx);
      return;
    }
    self.title_menu = Some(menu);
    // The dropdown owns the keyboard while it is open. Without this the caret
    // can sit in the find field, and `Esc` would be swallowed by that field's
    // own binding instead of reaching `close_panel`.
    self.focus_handle.focus(window, cx);
    cx.notify();
  }

  pub fn close_title_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if self.title_menu.take().is_none() {
      return;
    }
    // The dropdown took the keyboard; give it back to the grid, which is where
    // a reader's next keystroke belongs.
    self.focus_handle.focus(window, cx);
    cx.notify();
  }

  /// The window title split into the folder chain and the file name.
  ///
  /// The path answers the question the tab cannot ("where is this file"), and
  /// the two halves are styled apart, so a long path can give up its left end
  /// while the file name stays readable.
  pub fn title_path(&self) -> Option<(String, String)> {
    let path = self.active_path()?;
    let leaf = path
      .file_name()
      .map(|name| name.to_string_lossy().to_string())
      .unwrap_or_else(|| path.display().to_string());
    let chain = path
      .parent()
      .map(|parent| {
        // A slash, not a chevron: this is still a path, and the separators are
        // what the eye uses to find the folder it wants.
        parent.display().to_string().replace('\\', "/")
      })
      .unwrap_or_default();
    Some((chain, leaf))
  }

  /// Run the filter in the strip. Empty input restores the full file; a scan
  /// already in flight records the newest query and reruns it on completion.
  pub fn start_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let query = self.filter_query.read(cx).value().trim().to_string();
    if query.is_empty() {
      self.clear_filter(window, cx);
      return;
    }
    if self.filter_scanning {
      self.filter_pending = Some(query);
      return;
    }
    let Some(tab) = self.active_tab() else { return };
    let Some(table) = tab.csv.as_ref() else {
      self.status = "只有 CSV 表格支持列筛选".into();
      cx.notify();
      return;
    };
    let names: Vec<String> = table.names.iter().map(|name| name.to_string()).collect();
    let conditions = match csv::parse_filter(&query, &names) {
      Ok(conditions) => conditions,
      Err(message) => {
        self.status = message.into();
        cx.notify();
        return;
      }
    };
    let path = tab.path.clone();
    let encoding = tab.encoding.to_string();
    let delimiter = table.delimiter;
    let has_header = table.has_header;

    let mut sessions = std::mem::take(&mut self.sessions);
    self.filter_scanning = true;
    self.busy = true;
    self.status = "筛选中".into();
    cx.notify();
    let scanned = query;

    cx.spawn_in(window, async move |this, cx| {
      let done = cx
        .background_spawn(async move {
          let cancel = std::sync::atomic::AtomicBool::new(false);
          let result = text_ops::filter_file(
            &mut sessions,
            &path,
            Some(&encoding),
            &conditions,
            has_header,
            delimiter,
            &cancel,
          );
          (sessions, result)
        })
        .await;

      this
        .update_in(cx, |this, window, cx| {
          this.sessions = done.0;
          this.filter_scanning = false;
          this.busy = false;
          match done.1 {
            Ok(rows) => {
              let total = rows.total;
              let kept = rows.lines.len();
              this.apply_filter(scanned.clone(), rows);
              this.status = format!("筛选：显示 {kept} / {total} 行").into();
            }
            Err(e) => this.status = format!("筛选失败: {e}").into(),
          }
          if this.filter_pending.take().is_some() {
            this.start_filter(window, cx);
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  /// `start_filter` without the executor, for tests.
  #[doc(hidden)]
  pub fn filter_blocking(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
    let query = self.filter_query.read(cx).value().trim().to_string();
    let Some(tab) = self.active_tab() else {
      return Ok(());
    };
    let table = tab
      .csv
      .as_ref()
      .ok_or_else(|| anyhow::anyhow!("only tables can be filtered"))?;
    let names: Vec<String> = table.names.iter().map(|name| name.to_string()).collect();
    let conditions = csv::parse_filter(&query, &names).map_err(anyhow::Error::msg)?;
    let path = tab.path.clone();
    let encoding = tab.encoding.to_string();
    let delimiter = table.delimiter;
    let has_header = table.has_header;

    let mut sessions = std::mem::take(&mut self.sessions);
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let result = text_ops::filter_file(
      &mut sessions,
      &path,
      Some(&encoding),
      &conditions,
      has_header,
      delimiter,
      &cancel,
    );
    self.sessions = sessions;
    let rows = result?;
    let total = rows.total;
    let kept = rows.lines.len();
    self.apply_filter(query, rows);
    self.status = format!("筛选：显示 {kept} / {total} 行").into();
    cx.notify();
    Ok(())
  }

  fn apply_filter(&mut self, query: String, rows: text_ops::FilterRows) {
    self.filter = Some(FilterView {
      query,
      lines: rows.lines,
      offsets: rows.offsets,
      total: rows.total,
    });
    self.window_start = 0;
    self.lines.clear();
    self.selected_row = None;
    self.matches.clear();
    self.total_matches = 0;
    self.find_timing.clear();
    if let Some(table) = self.table_mut() {
      table.selection = None;
    }
    // The statistics in the panel describe the whole file, so they would lie
    // next to a narrowed grid; close the panel and let the header reopen it.
    self.bottom_open = false;
    self
      .scroll
      .scroll_to_item_strict(0, ScrollStrategy::Top);
  }

  /// Drop the filter, returning the view to the file row it was standing on.
  pub fn clear_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let Some(filter) = &self.filter else { return };
    let restore = filter
      .lines
      .get(self.window_start)
      .map(|line| *line as usize)
      .unwrap_or(0);
    self.filter = None;
    self.filter_pending = None;
    self.window_start = 0;
    self.lines.clear();
    self.selected_row = None;
    if let Some(table) = self.table_mut() {
      table.selection = None;
    }
    let start = restore.saturating_sub(MAX_LINES_PER_REQUEST / 4);
    self.load_window(start, window, cx);
    self
      .scroll
      .scroll_to_item_strict(restore, ScrollStrategy::Top);
    self.status = "已退出筛选".into();
    cx.notify();
  }

  /// Clear filter state when the tab changes; the strip's text is emptied too,
  /// so a new file never inherits the previous query.
  pub fn reset_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    self.filter = None;
    self.filter_scanning = false;
    self.filter_pending = None;
    self.filter_query.update(cx, |state, cx| {
      state.set_value("", window, cx);
    });
  }

  /// Remember a file for the empty state's recent list.
  pub fn remember_recent(&mut self, path: &Path) {
    self.recent.retain(|candidate| candidate != path);
    self.recent.insert(0, path.to_path_buf());
    self.recent.truncate(8);
  }

  /// The workspace as it should be written to disk.
  pub fn session_snapshot(&self) -> WorkspaceSnapshot {
    let tabs = self
      .tabs
      .iter()
      .enumerate()
      .map(|(ix, tab)| {
        let active = self.active == Some(ix);
        let line = if active {
          self.line_number_at(self.window_start).unwrap_or(1)
        } else {
          1
        };
        TabSnapshot {
          path: tab.path.clone(),
          encoding: tab.encoding.to_string(),
          line,
          marks: tab.marks.clone(),
          table: tab.csv.is_some() && (!active || self.view_mode == ViewMode::Table),
        }
      })
      .collect();
    WorkspaceSnapshot {
      tabs,
      active: self.active.unwrap_or(0),
      recent: self.recent.clone(),
    }
  }

  /// Write the workspace synchronously. Used on hide and quit, where the
  /// process may not get another frame.
  pub fn save_session_now(&self) {
    if cfg!(test) {
      return;
    }
    crate::session_state::save(&self.session_snapshot());
  }

  /// Write in the background after a state change; the file is tiny, but the
  /// UI thread still does not touch the disk.
  pub fn save_session_quiet(&mut self, _cx: &mut Context<Self>) {
    if cfg!(test) {
      return;
    }
    let snapshot = self.session_snapshot();
    std::thread::spawn(move || crate::session_state::save(&snapshot));
  }

  // ---------------------------------------------------------------- updates

  /// Start the automatic update check: once 30 s after boot, then daily.
  ///
  /// Called once from `platform::boot`. Re-reading the phase each tick means a
  /// check that is already running is never stacked, and a failure backs off
  /// for [`AUTO_RETRY_BACKOFF`] instead of hammering the endpoint.
  pub fn start_auto_update_loop(&mut self, cx: &mut Context<Self>) {
    if self.update.auto_running {
      return;
    }
    self.update.auto_running = true;

    cx.spawn(async move |this, cx| {
      // Let session restore and the first frame finish before competing for
      // the network.
      cx.background_executor().timer(AUTO_CHECK_DELAY).await;

      loop {
        let keep = this.update(cx, |app, cx| {
          if app.auto_check_allowed() {
            app.check_updates(cx);
          }
          true
        });
        if !matches!(keep, Ok(true)) {
          break;
        }
        cx.background_executor()
          .timer(AUTO_CHECK_INTERVAL)
          .await;
      }

      let _ = this.update(cx, |app, _| app.update.auto_running = false);
    })
    .detach();
  }

  /// Whether the automatic tick may start a check now.
  fn auto_check_allowed(&self) -> bool {
    matches!(
      self.update.phase,
      UpdatePhase::Idle | UpdatePhase::UpToDate | UpdatePhase::Failed(_)
    ) && self
      .update
      .last_failure
      .is_none_or(|at| at.elapsed() >= AUTO_RETRY_BACKOFF)
  }

  /// Fetch the manifest on the background executor and land the result.
  pub fn check_updates(&mut self, cx: &mut Context<Self>) {
    if matches!(
      self.update.phase,
      UpdatePhase::Checking | UpdatePhase::Downloading { .. }
    ) {
      return;
    }
    self.update.phase = UpdatePhase::Checking;
    cx.notify();

    cx.spawn(async move |this, cx| {
      let result = cx
        .background_executor()
        .spawn(async move { UpdateService::new().check() })
        .await;
      let _ = this.update(cx, |app, cx| app.finish_check(result, cx));
    })
    .detach();
  }

  fn finish_check(&mut self, result: anyhow::Result<UpdateStatus>, cx: &mut Context<Self>) {
    self.update.last_check = Some(Instant::now());
    self.update.phase = match result {
      Ok(UpdateStatus::UpToDate) => UpdatePhase::UpToDate,
      Ok(UpdateStatus::Available(info)) => {
        log::info!("发现新版本 {}", info.version);
        UpdatePhase::Available(info)
      }
      Ok(UpdateStatus::NoPackageForPlatform) => {
        UpdatePhase::Failed("这个版本没有发布 Windows 安装包".to_string())
      }
      Err(err) => {
        self.update.last_failure = Some(Instant::now());
        log::warn!("检查更新失败: {err:#}");
        UpdatePhase::Failed(format!("{err:#}"))
      }
    };
    cx.notify();
  }

  /// Download the installer in the background, moving progress into the panel
  /// on a 100 ms heartbeat.
  pub fn download_update(&mut self, cx: &mut Context<Self>) {
    let UpdatePhase::Available(info) = self.update.phase.clone() else {
      return;
    };
    self.update.cancelling = false;
    self.update.cancel = Arc::new(AtomicBool::new(false));
    let cancel = self.update.cancel.clone();
    self.update.phase = UpdatePhase::Downloading {
      info: info.clone(),
      got: 0,
      total: None,
    };
    cx.notify();

    let (sender, receiver) = std::sync::mpsc::channel::<DownloadProgress>();

    cx.spawn(async move |this, cx| {
      let result = cx
        .background_executor()
        .spawn(async move {
          let dir = update::staging_dir()?;
          UpdateService::new().download_with_progress(&info, &dir, &cancel, &mut |progress| {
            let _ = sender.send(progress);
          })
        })
        .await;
      let _ = this.update(cx, |app, cx| app.finish_download(result, cx));
    })
    .detach();

    // Sample the channel instead of repainting per chunk: the transfer must
    // not become the frame-rate bottleneck.
    cx.spawn(async move |this, cx| {
      loop {
        cx.background_executor()
          .timer(Duration::from_millis(100))
          .await;

        let mut latest = None;
        while let Ok(progress) = receiver.try_recv() {
          latest = Some(progress);
        }

        let keep = this.update(cx, |app, cx| {
          let UpdatePhase::Downloading { got, total, .. } = &mut app.update.phase else {
            return false;
          };
          if let Some(progress) = latest {
            *got = progress.got;
            *total = progress.total;
            cx.notify();
          }
          true
        });
        if !matches!(keep, Ok(true)) {
          break;
        }
      }
    })
    .detach();
  }

  /// Land a download. Cancellation returns to [`UpdatePhase::Available`] so
  /// the user can retry without re-checking.
  fn finish_download(&mut self, result: anyhow::Result<DownloadOutcome>, cx: &mut Context<Self>) {
    self.update.cancelling = false;
    let info = match &self.update.phase {
      UpdatePhase::Downloading { info, .. } => info.clone(),
      _ => return,
    };

    self.update.phase = match result {
      Ok(DownloadOutcome::Completed(downloaded)) => UpdatePhase::Ready {
        info,
        installer: downloaded.path,
        bytes: downloaded.bytes,
      },
      Ok(DownloadOutcome::Cancelled) => UpdatePhase::Available(info),
      Err(err) => {
        log::warn!("下载更新失败: {err:#}");
        UpdatePhase::Failed(format!("{err:#}"))
      }
    };
    cx.notify();
  }

  /// Ask the download to stop. The panel stays on "downloading" until the
  /// background thread reports back, showing "正在取消…" instead of pretending
  /// the partial file is already gone.
  pub fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
    if !matches!(self.update.phase, UpdatePhase::Downloading { .. }) || self.update.cancelling {
      return;
    }
    self.update.cancelling = true;
    self.update.cancel.store(true, Ordering::Relaxed);
    cx.notify();
  }

  /// Start the verified installer. Returns whether the app is quitting.
  ///
  /// The session is flushed first: "updated and my tabs are gone" is the
  /// failure users remember.
  pub fn install_update(&mut self, cx: &mut Context<Self>) -> bool {
    let UpdatePhase::Ready { installer, .. } = &self.update.phase else {
      return false;
    };
    let installer = installer.clone();

    match update::hand_off_installer(&installer) {
      Ok(()) => {
        self.save_session_now();
        cx.quit();
        true
      }
      Err(err) => {
        self.update.phase = UpdatePhase::Failed(format!("{err:#}"));
        cx.notify();
        false
      }
    }
  }

  /// Open the update popup, starting a check when it has nothing to show.
  pub fn toggle_update_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let opening = self.title_menu != Some(TitleMenu::Update);
    self.toggle_title_menu(TitleMenu::Update, window, cx);
    if opening
      && matches!(
        self.update.phase,
        UpdatePhase::Idle | UpdatePhase::Failed(_)
      )
    {
      self.check_updates(cx);
    }
  }

  /// Read the last workspace and reopen its active tab. Called once, after the
  /// first frame, only when no file was passed on the command line.
  pub fn restore_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    if cfg!(test) {
      return;
    }
    cx.spawn_in(window, async move |this, cx| {
      let loaded = cx
        .background_spawn(async move { crate::session_state::load() })
        .await;
      this
        .update_in(cx, |this, window, cx| {
          let Some(snapshot) = loaded else { return };
          this.recent = snapshot.recent.clone();
          if let Some(tab) = snapshot.tabs.get(snapshot.active).cloned() {
            this.pending_restore = Some(tab.clone());
            this.open_path(tab.path, window, cx);
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  /// Put marks, line and view mode back after a restored file finishes opening.
  fn apply_pending_restore(
    &mut self,
    path: &Path,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) {
    let Some(restore) = self
      .pending_restore
      .clone()
      .filter(|restore| restore.path == path)
    else {
      return;
    };
    self.pending_restore = None;
    if let Some(ix) = self.active {
      if let Some(tab) = self.tabs.get_mut(ix) {
        tab.marks = restore.marks;
      }
    }
    if !restore.table {
      self.view_mode = ViewMode::Text;
    }
    if restore.line > 1 {
      self.reveal_line(restore.line, window, cx);
    }
  }

  /// The status bar's left slot when a search is involved: how many hits, and
  /// how long the scan that found them took.
  ///
  /// One sentence with two halves, so it is built as a pair rather than a
  /// string: the view puts `before` in the UI face and `after` in mono, which
  /// is what makes the figure read as a measurement instead of prose. `None`
  /// when there is nothing to say — no query, or a scan that has not finished.
  pub fn status_bar_left(&self) -> Option<FindTimingLine> {
    let timing = &self.find_timing;
    if let Some(ms) = timing.running_ms() {
      return Some(FindTimingLine {
        before: "查找中".into(),
        after: crate::find_timing::format_duration(
          std::time::Duration::from_millis(ms as u64),
          true,
        ),
      });
    }
    if timing.failed {
      // A failed pattern reports no duration: nothing was scanned.
      return Some(FindTimingLine {
        before: self.status.to_string(),
        after: String::new(),
      });
    }
    if !timing.finished {
      return None;
    }
    if self.status.is_empty() {
      return None;
    }
    Some(FindTimingLine {
      before: self.status.to_string(),
      after: crate::find_timing::format_duration(timing.elapsed, false),
    })
  }

  /// Whether a cell selection may keep the status bar's left slot to itself.
  ///
  /// The slot holds one sentence, and a selection summary and a scan readout
  /// both want it. A selection used to win unconditionally, which was fine
  /// until the timing landed: clicking one table cell then made every later
  /// search silent for the rest of the session, because a click leaves a 1×1
  /// selection behind and nothing in the search path clears it.
  ///
  /// So the rule follows the most recent action rather than specificity: a
  /// running scan always owns the slot, otherwise whichever of the two spoke
  /// last does. The selection is not destroyed either way — click a cell and it
  /// comes straight back.
  pub fn selection_owns_status_bar(&self) -> bool {
    if self.find_timing.is_running() {
      return false;
    }
    self.status_claim == StatusClaim::Selection
  }

  /// Hand the status bar's left slot to the search. Called whenever the reader
  /// types in the find strip or a scan lands, so a 1×1 cell selection left over
  /// from an earlier click cannot keep muting the readout.
  pub fn claim_status_for_search(&mut self) {
    self.status_claim = StatusClaim::Search;
  }

  /// What the status bar's left slot says this frame: one slot, resolved once.
  ///
  /// The view used to make this call inline, asking for the selection summary
  /// twice per frame and the scan line once. It lives here instead so the rule
  /// can be asserted without a window — the harness cannot read painted text
  /// back, and this is exactly the kind of precedence that silently regresses.
  pub fn status_left(&self) -> StatusLeft {
    let search = self.status_bar_left();
    let selection = self.selection_summary();
    match (search, selection) {
      (Some(line), _) if !self.selection_owns_status_bar() => StatusLeft::Search(line),
      (_, Some(summary)) => StatusLeft::Selection(summary),
      (Some(line), None) => StatusLeft::Search(line),
      (None, None) if self.busy => StatusLeft::Message("查找中".into()),
      (None, None) => StatusLeft::Message(self.status.to_string()),
    }
  }

  /// Repaint the live readout while a scan runs.
  ///
  /// Ten ticks a second is enough for the hundredths to look like they move and
  /// cheap enough to ignore; the loop ends by itself as soon as the scan does,
  /// so there is no timer to cancel and nothing that can outlive its scan.
  pub fn pulse_timing(&self, window: &mut Window, cx: &mut Context<Self>) {
    let weak = cx.entity().downgrade();
    cx.spawn_in(window, async move |_this, cx| {
      loop {
        cx.background_executor()
          .timer(std::time::Duration::from_millis(100))
          .await;
        let keep = weak
          .update_in(cx, |app, _window, cx| {
            if app.find_timing.is_running() {
              cx.notify();
              true
            } else {
              false
            }
          })
          .unwrap_or(false);
        if !keep {
          break;
        }
      }
    })
    .detach();
  }

  /// The status bar's right hand side, rebuilt from the active tab.
  pub fn meta_text(&self) -> SharedString {    match self.active_tab() {
      Some(tab) => format!("{} · {} · {} 行", tab.encoding, tab.size_text, tab.line_count).into(),
      None => SharedString::default(),
    }
  }
}

/// User-facing name of a delimiter for the toolbar.
pub fn delimiter_label(delimiter: char) -> &'static str {
  match delimiter {
    ',' => "逗号",
    '\t' => "制表符",
    ';' => "分号",
    '|' => "竖线",
    '^' => "尖号",
    _ => "分隔符",
  }
}

/// Only these extensions open in the table. A `.log` stays plain text even when
/// some lines happen to contain commas.
pub fn is_csv_path(path: &Path) -> bool {
  path
    .extension()
    .and_then(|extension| extension.to_str())
    .map(|extension| {
      let extension = extension.to_ascii_lowercase();
      extension == "csv" || extension == "tsv"
    })
    .unwrap_or(false)
}
