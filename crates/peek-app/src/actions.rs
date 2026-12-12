//! Find, replace and go-to-line.
//!
//! The React build matched the visible window in JS with a fresh `RegExp` per
//! call and searched the whole file through a command that blocked the
//! WebView's IPC thread. Both paths now run off the same `SearchEngine`: there
//! is one search, the whole file, and it runs in `background_spawn`.

use std::ops::Range;

use gpui_kit::component::WindowExt as _;
use gpui_kit::*;

use crate::app::{BottomTab, Panel, PeekApp, StatusClaim};
use crate::text_ops;

impl PeekApp {
  /// Open or toggle a panel from a shortcut that has no `Window`.
  ///
  /// Global action listeners run with `&mut App` only. This records the intent
  /// and asks for a frame; the view opens the dialog on its next render, where
  /// a `Window` is available.
  pub fn request_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
    self.pending_panel = Some(panel);
    cx.notify();
  }

  /// Ask for the file picker on the next render.
  pub fn pick_file_dialog(&mut self, cx: &mut Context<Self>) {
    self.pending_file_dialog = true;
    cx.notify();
  }

  /// Show a panel.
  ///
  /// Panels are modal dialogs from `gpui_component`, so they bring their own
  /// scrim, focus trap and Esc handling; the shell only records which one it
  /// asked for.
  pub fn open_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
    self.panel = panel;
    if panel.is_strip() {
      // Opening the find strip re-opens the question it answers, so a reading
      // still in hand goes back on screen instead of the row count behind a
      // selection that was already there when the strip was last closed.
      if panel.is_find() && self.find_timing.has_reading() {
        self.claim_status_for_search();
      }
      // The strip is part of this view, so opening it is just focus: no dialog,
      // nothing to dismiss, the grid keeps its scroll position and stays live.
      let handle = match panel {
        Panel::Goto => self.goto_line.read(cx).focus_handle(cx),
        Panel::Filter => self.filter_query.read(cx).focus_handle(cx),
        _ => self.query.read(cx).focus_handle(cx),
      };
      handle.focus(window, cx);
      cx.notify();
      return;
    }

    self.preselect_encoding(window, cx);
    // Hand the dialog what it needs as values. Reading the entity back inside
    // `find_panel::open` would double-borrow this very `&mut self`.
    let data = crate::views::find_panel::PanelContext {
      encoding_select: self.encoding_select.clone(),
    };
    let weak = cx.entity().downgrade();
    crate::views::find_panel::open(panel, weak, data, window, cx);
    cx.notify();
  }

  pub fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    // `Esc` closes whatever is closest to the reader: a title-bar dropdown sits
    // above the strip and above the grid, so it goes first.
    if self.title_menu.is_some() {
      self.close_title_menu(window, cx);
      return;
    }
    if self.panel == Panel::None {
      return;
    }
    let was_strip = self.panel.is_strip();
    let was_filter = self.panel == Panel::Filter;
    self.panel = Panel::None;
    window.close_all_dialogs(cx);
    if was_filter {
      // Esc on the filter bar means "stop filtering", not "hide the input but
      // keep the narrowed grid".
      self.clear_filter(window, cx);
    }
    if was_strip {
      // The strip's input held the caret; with the strip gone the keyboard
      // belongs to the grid again, or the next Ctrl+F would land nowhere.
      self.focus_handle.focus(window, cx);
      // Putting the search away is itself the newest action, so a selection
      // that was being crowded out gets the left slot back. Without this a
      // reader who closes the strip still sees the old count, and the selected
      // rows they are looking at go unlabelled.
      self.status_claim = StatusClaim::Selection;
    }
    cx.notify();
  }

  /// Point the encoding picker at the encoding the file is currently read with.
  ///
  /// Without this the picker opens on its placeholder, which reads as "no
  /// encoding chosen" for a file that already has one.
  fn preselect_encoding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let Some(current) = self.active_tab().map(|t| t.encoding.clone()) else {
      return;
    };
    let index = crate::app::encoding_options()
      .iter()
      .position(|item| item.value == current);
    if let Some(row) = index {
      self.encoding_select.update(cx, |select, cx| {
        select.set_selected_index(Some(gpui_kit::component::IndexPath::new(row)), window, cx);
      });
    }
  }

  /// Ctrl+F on the panel that is already open closes it, the way a toggle
  /// should behave.
  ///
  /// The active dialog, not `self.panel`, decides: Esc dismisses a dialog
  /// without routing through this view, so a remembered panel could otherwise
  /// claim something is open that is already gone.
  pub fn toggle_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
    if self.panel == panel {
      self.close_panel(window, cx);
    } else {
      // Opening a different panel replaces the one on screen rather than
      // stacking: two modals over a log viewer is always a mistake.
      self.close_panel(window, cx);
      self.open_panel(panel, window, cx);
    }
  }

  /// Count and page through the whole file with the multithreaded engine.
  ///
  /// This is the only search there is. Matching just the loaded window was a
  /// second, cheaper path with its own hit counts and its own list, and the two
  /// disagreed the moment the reader scrolled; the engine is what makes a file
  /// of a gigabyte searchable at all, so it is used unconditionally.
  ///
  /// One scan at a time: the session store is moved into the running scan, and
  /// the grid cannot load either while it is out. A query change that arrives
  /// meanwhile therefore only returns here; the completion compares the pattern
  /// and the flags it ran with against the ones on screen and runs again, so the
  /// latest pattern always wins and the last scan is the one that sticks.
  pub fn search_whole_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let Some(path) = self.active_path().map(|p| p.to_path_buf()) else {
      return;
    };
    let query = self.query.read(cx).value().to_string();
    if query.is_empty() {
      self.clear_search(cx);
      return;
    }
    if self.searching {
      return;
    }

    let mut sessions = std::mem::take(&mut self.sessions);
    let case_sensitive = self.case_sensitive;
    let use_regex = self.use_regex;
    let scanned = query.clone();
    self.searching = true;
    self.busy = true;
    // The scan is the newest thing the reader asked for, so it takes the status
    // bar's left slot from a cell selection left over from an earlier click.
    self.claim_status_for_search();
    // Queue the live readout before the scan starts: the status bar shows the
    // elapsed time from here on, so a slow file says something while it works.
    self.find_timing.begin();
    self.pulse_timing(window, cx);
    cx.notify();

    cx.spawn_in(window, async move |this, cx| {
      let outcome = cx
        .background_spawn(async move {
          // Started here, not at the keystroke: the wait for the store is not
          // this scan's cost. Stopped before the continuation, so landing on the
          // UI thread is not billed either.
          let started = std::time::Instant::now();
          let result = text_ops::search_file(
            &mut sessions,
            &path,
            &query,
            case_sensitive,
            use_regex,
            1,
            crate::session::MAX_LINES_PER_REQUEST,
          );
          (sessions, result, started.elapsed())
        })
        .await;

      this
        .update_in(cx, move |this, window, cx| {
          this.sessions = outcome.0;
          this.searching = false;
          this.busy = false;
          // The scan just built an exact offset→line table; the tab still holds
          // the estimate it was opened with.
          this.sync_exact_line_count();
          let pattern = this.query.read(cx).value().to_string();
          let moved_on =
            pattern != scanned || this.case_sensitive != case_sensitive || this.use_regex != use_regex;
          if moved_on {
            // The scan that just finished is not the one on screen, so its
            // duration is not either. Do not record it; the re-run times itself.
            this.search_whole_file(window, cx);
            cx.notify();
            return;
          }
          let elapsed = outcome.2;
          match outcome.1 {
            Ok((total, matches)) => {
              this.total_matches = total;
              this.matches = matches;
              this.current_match = 0;
              this.bottom_open = true;
              this.bottom_tab = BottomTab::Matches;
              this.status = match total {
                0 => "整个文件没有匹配".into(),
                n => format!("{n} 处匹配").into(),
              };
              this.find_timing.finish(elapsed, false);
              this.focus_first_match(cx);
            }
            Err(e) => {
              this.status = format!("查找失败: {e}").into();
              // Nothing was scanned, so there is no duration to report — but a
              // stale count must not survive a failed pattern either.
              this.matches.clear();
              this.total_matches = 0;
              this.current_match = 0;
              this.find_timing.finish(elapsed, true);
            }
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  /// `search_whole_file` without the executor: same engine call, applied inline.
  ///
  /// A test that only cares about hit counts and ranges should not have to own a
  /// scheduler; production never calls this.
  #[doc(hidden)]
  pub fn search_whole_file_blocking(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
    let Some(path) = self.active_path().map(|p| p.to_path_buf()) else {
      return Ok(());
    };
    let query = self.query.read(cx).value().to_string();
    if query.is_empty() {
      self.clear_search(cx);
      return Ok(());
    }

    let mut sessions = std::mem::take(&mut self.sessions);
    self.claim_status_for_search();
    let started = self.find_timing.begin();
    let result = text_ops::search_file(
      &mut sessions,
      &path,
      &query,
      self.case_sensitive,
      self.use_regex,
      1,
      crate::session::MAX_LINES_PER_REQUEST,
    );
    let elapsed = started.elapsed();
    self.sessions = sessions;
    // Same reason as the async path: the scan left an exact table behind.
    self.sync_exact_line_count();

    match result {
      Ok((total, matches)) => {
        self.total_matches = total;
        self.matches = matches;
        self.current_match = 0;
        self.bottom_open = true;
        self.bottom_tab = BottomTab::Matches;
        self.status = match total {
          0 => "整个文件没有匹配".into(),
          n => format!("{n} 处匹配").into(),
        };
        self.find_timing.finish(elapsed, false);
        self.focus_first_match(cx);
        cx.notify();
        Ok(())
      }
      Err(e) => {
        self.status = format!("查找失败: {e}").into();
        // Matches from the previous pattern would outlive the failure and keep
        // highlighting lines the current pattern does not match.
        self.matches.clear();
        self.total_matches = 0;
        self.current_match = 0;
        self.find_timing.finish(elapsed, true);
        cx.notify();
        Err(e)
      }
    }
  }

  /// A hit is useless if it is off screen, so the first one is brought into view.
  fn focus_first_match(&mut self, _cx: &mut Context<Self>) {
    if let Some(first) = self.matches.first() {
      if first.line_number < 2 {
        return;
      }
      let row = first.line_number - 1;
      self.scroll.scroll_to_item(row, ScrollStrategy::Center);
    }
  }

  pub fn clear_search(&mut self, cx: &mut Context<Self>) {
    self.matches.clear();
    self.total_matches = 0;
    self.current_match = 0;
    // A duration without the hits it measured is a lie about a different run.
    self.find_timing.clear();
    self.status = SharedString::default();
    cx.notify();
  }

  pub fn goto_line_number(&mut self, line: usize, window: &mut Window, cx: &mut Context<Self>) {
    self.reveal_line(line, window, cx);
    self.panel = Panel::None;
    window.close_all_dialogs(cx);
    cx.notify();
  }

  /// The hit the strip is standing on, as the line it sits on and its byte
  /// range inside that line.
  ///
  /// The grid recomputes the ranges of every line it paints, so a hit is only
  /// recognisable there by its line plus its range: the same range on another
  /// line is a different hit.
  pub fn current_hit(&self) -> Option<(usize, Range<usize>)> {
    self
      .matches
      .get(self.current_match)
      .map(|m| (m.line_number, m.content_range()))
  }

  /// Move to the next (`delta > 0`) or previous hit and keep the bar open.
  ///
  /// Wraps at both ends: in a 40-hit search the useful motion is "keep going",
  /// not "stop at the last one and press the other arrow".
  pub fn step_match(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
    if self.matches.is_empty() {
      return;
    }
    let total = self.matches.len() as isize;
    let next = (self.current_match as isize + delta).rem_euclid(total);
    self.current_match = next as usize;
    let line = self.matches[self.current_match].line_number;
    self.reveal_line(line, window, cx);
  }

  pub fn apply_encoding(&mut self, encoding: SharedString, window: &mut Window, cx: &mut Context<Self>) {
    let Some(path) = self.active_path().map(|p| p.to_path_buf()) else {
      return;
    };
    let mut sessions = std::mem::take(&mut self.sessions);
    let encoding_string = encoding.to_string();
    self.busy = true;
    cx.notify();

    cx.spawn_in(window, async move |this, cx| {
      let loaded = cx
        .background_spawn(async move {
          let result = text_ops::open_file(&mut sessions, &path, Some(&encoding_string));
          (sessions, result)
        })
        .await;

      this
        .update_in(cx, move |this, window, cx| {
          this.sessions = loaded.0;
          this.busy = false;
          match loaded.1 {
            Ok(info) => {
              if let Some(ix) = this.active {
                this.tabs[ix] = crate::app::TabState::from_info(&info);
              }
              this.lines.clear();
              this.matches.clear();
              this.total_matches = 0;
              this.find_timing.clear();
              this.window_start = 0;
              this.panel = Panel::None;
              window.close_all_dialogs(cx);
              this.load_window(0, window, cx);
              this.sync_title(window);
              this.save_session_quiet(cx);
            }
            Err(e) => this.status = format!("重新打开失败: {e}").into(),
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }

  /// `replace_matches` without the executor: same steps, run inline.
  ///
  /// Kept beside the async version so a test can assert the file on disk and
  /// the reloaded grid without owning a live scheduler.
  #[doc(hidden)]
  pub fn replace_matches_blocking(
    &mut self,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> anyhow::Result<u32> {
    let path = self
      .active_path()
      .map(|p| p.to_path_buf())
      .ok_or_else(|| anyhow::anyhow!("no active file"))?;
    let query = self.query.read(cx).value().to_string();
    let replacement = self.replacement.read(cx).value().to_string();
    let encoding = self.active_tab().map(|t| t.encoding.to_string());

    let mut sessions = std::mem::take(&mut self.sessions);
    let replaced = text_ops::replace_text(
      &mut sessions,
      &path,
      &query,
      &replacement,
      true,
      self.case_sensitive,
      encoding.as_deref(),
      self.use_regex,
    );
    let count = match replaced {
      Ok(count) => count,
      Err(e) => {
        self.sessions = sessions;
        self.busy = false;
        self.status = format!("替换失败: {e}").into();
        cx.notify();
        return Err(e);
      }
    };
    let reopened = text_ops::open_file(&mut sessions, &path, encoding.as_deref());
    let first = reopened.as_ref().ok().and_then(|info| {
      text_ops::get_lines(&mut sessions, &info.path, 1, 1 + crate::session::MAX_LINES_PER_REQUEST, None).ok()
    });
    self.finish_open(sessions, reopened, first, window, cx);
    self.matches.clear();
    self.total_matches = 0;
    // The file's bytes changed under the scan that produced these hits.
    self.find_timing.clear();
    self.panel = Panel::None;
    window.close_all_dialogs(cx);
    self.status = format!("已替换 {count} 处").into();
    cx.notify();
    Ok(count)
  }

  /// `apply_encoding` without the executor.
  #[doc(hidden)]
  pub fn apply_encoding_blocking(
    &mut self,
    encoding: SharedString,
    window: &mut Window,
    cx: &mut Context<Self>,
  ) -> anyhow::Result<()> {
    let path = self
      .active_path()
      .map(|p| p.to_path_buf())
      .ok_or_else(|| anyhow::anyhow!("no active file"))?;
    let mut sessions = std::mem::take(&mut self.sessions);
    let result = text_ops::open_file(&mut sessions, &path, Some(encoding.as_ref()));
    let first = result.as_ref().ok().and_then(|info| {
      text_ops::get_lines(&mut sessions, &info.path, 1, 1 + crate::session::MAX_LINES_PER_REQUEST, None).ok()
    });
    let ok = result.is_ok();
    match result {
      Ok(info) => {
        self.sessions = sessions;
        if let Some(ix) = self.active {
          self.tabs[ix] = crate::app::TabState::from_info(&info);
        }
        self.window_start = 0;
        self.lines = first.unwrap_or_default();
        self.matches.clear();
        self.total_matches = 0;
        self.find_timing.clear();
        self.panel = Panel::None;
        window.close_all_dialogs(cx);
        self.sync_title(window);
        self.save_session_quiet(cx);
      }
      Err(e) => {
        self.sessions = sessions;
        self.status = format!("重新打开失败: {e}").into();
      }
    }
    cx.notify();
    if ok { Ok(()) } else { anyhow::bail!("reopen failed") }
  }

  pub fn replace_matches(&mut self, window: &mut Window, cx: &mut Context<Self>) {
    let Some(path) = self.active_path().map(|p| p.to_path_buf()) else {
      return;
    };
    let query = self.query.read(cx).value().to_string();
    if query.is_empty() {
      return;
    }
    let replacement = self.replacement.read(cx).value().to_string();
    let case_sensitive = self.case_sensitive;
    let use_regex = self.use_regex;
    let encoding = self.active_tab().map(|t| t.encoding.to_string());

    let mut sessions = std::mem::take(&mut self.sessions);
    self.busy = true;
    cx.notify();

    cx.spawn_in(window, async move |this, cx| {
      let outcome = cx
        .background_spawn(async move {
          let replaced = text_ops::replace_text(
            &mut sessions,
            &path,
            &query,
            &replacement,
            true,
            case_sensitive,
            encoding.as_deref(),
            use_regex,
          );
          if replaced.is_err() {
            return (sessions, replaced.map(|c| (c, None)));
          }
          // Reopen so the new bytes get a fresh mapping, as the React flow did.
          let reopened = text_ops::open_file(&mut sessions, &path, encoding.as_deref());
          (sessions, replaced.map(|count| (count, reopened.ok())))
        })
        .await;

      this
        .update_in(cx, move |this, window, cx| {
          this.sessions = outcome.0;
          this.busy = false;
          match outcome.1 {
            Ok((count, info)) => {
              if let (Some(info), Some(ix)) = (info, this.active) {
                this.tabs[ix] = crate::app::TabState::from_info(&info);
              }
              this.status = format!("已替换 {count} 处").into();
              this.matches.clear();
              this.total_matches = 0;
              this.find_timing.clear();
              this.panel = Panel::None;
              window.close_all_dialogs(cx);
              let start = this.window_start;
              this.load_window(start, window, cx);
              this.sync_title(window);
            }
            Err(e) => this.status = format!("替换失败: {e}").into(),
          }
          cx.notify();
        })
        .ok();
    })
    .detach();
  }
}

/// One compiled pattern, used for both the whole-file engine and window scans
/// so the two can never disagree about what counts as a match.
pub struct Matcher {
  regex: regex::Regex,
}

impl Matcher {
  pub fn new(query: &str, use_regex: bool, case_sensitive: bool) -> anyhow::Result<Self> {
    let pattern = match (use_regex, case_sensitive) {
      (true, true) => query.to_string(),
      (true, false) => format!("(?i){query}"),
      (false, true) => regex::escape(query),
      (false, false) => format!("(?i){}", regex::escape(query)),
    };
    Ok(Self {
      regex: regex::Regex::new(&pattern)?,
    })
  }

  pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
    self
      .regex
      .find_iter(text)
      .map(|m| m.start()..m.end())
      .collect()
  }
}
