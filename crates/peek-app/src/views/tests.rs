//! View-level tests: real window, real key dispatch, real dialogs.
//!
//! These cover what a unit test cannot: that `Ctrl+F` reaches the action
//! handler, that the dialog opens, that `Esc` closes it, and that the grid and
//! tab strip follow the session table.

// Named imports, never `gpui_kit::*`: the glob brings GPUI's own `test` macro
// into scope, which shadows `#[test]` so that `#[gpui_kit::test]` expands into
// itself without bound and rustc reports "recursion limit reached".
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
  AppContext as _, Bounds, Entity, TestAppContext, VisualTestContext, WindowBounds, WindowOptions,
  px, size,
};

use crate::app::{Panel, PeekApp};

/// Build the window the way the application does.
///
/// `gpui_kit::open_window` mounts the view under `base::Root`, which registers
/// the per-window component state that dialogs and notifications need.
/// `TestAppContext::add_window_view` skips that, and every dialog would panic
/// with "component window state is missing".
fn boot(cx: &mut TestAppContext) -> (Entity<PeekApp>, VisualTestContext) {
  cx.update(gpui_kit::init);
  let mut built: Option<Entity<PeekApp>> = None;
  let handle = cx.update(|cx| {
    gpui_kit::open_window(
      WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
          origin: Default::default(),
          size: size(px(960.), px(680.)),
        })),
        ..Default::default()
      },
      cx,
      |window, cx| {
        let app = cx.new(|cx| PeekApp::new(window, cx));
        built = Some(app.clone());
        app
      },
    )
    .expect("test window")
    .0
  });

  let app = built.expect("the view was built");
  (app, VisualTestContext::from_window(handle, cx))
}

/// Run the foreground and background queues until `done(app)` holds.
///
/// `TestDispatcher::run_until_parked` ticks both queues (it is `while tick()`),
/// whereas `drain_tasks` only drops queued runnables without polling them and
/// `VisualTestContext::run_until_parked` parks only the background executor.
/// A file open is two dependent hops — the read on the background executor,
/// its continuation on the foreground one — so it needs the ticking loop.
fn settle(
  app: &Entity<PeekApp>,
  cx: &mut VisualTestContext,
  mut done: impl FnMut(&PeekApp) -> bool,
) {
  // Poll on the real clock. The read and map run on a real thread and their
  // continuation is queued to the foreground executor, so the only thing that
  // has to happen here is giving the scheduler wall-clock time to run it; a
  // fixed number of queue ticks would race that.
  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
  loop {
    // One *bounded* tick instead of `run_until_parked`: under `allow_parking`
    // that call can block on a task waiting for wall-clock time, and the loop
    // would never regain control to check the predicate.
    cx.dispatcher.tick(false);
    if app.read_with(cx, |app, _| done(app)) {
      return;
    }
    assert!(
      std::time::Instant::now() < deadline,
      "state did not settle within 10s"
    );
    std::thread::sleep(std::time::Duration::from_millis(5));
  }
}

/// Close the window before the harness tears the app down.
///
/// A live window keeps deferred work and the composition loop alive, and the
/// test process then never exits; closing it is the explicit end of the test's
/// object graph.
fn teardown(cx: &mut VisualTestContext) {
  cx.update(|window, _cx| window.remove_window());
  cx.dispatcher.run_until_parked();
}

/// A file whose every fifth line contains `needle`.
fn sample(path: &std::path::Path, lines: usize) {
  use std::io::Write;
  let mut file = std::fs::File::create(path).unwrap();
  for i in 0..lines {
    if i % 5 == 0 {
      writeln!(file, "line {i} needle here").unwrap();
    } else {
      writeln!(file, "line {i} filler").unwrap();
    }
  }
}

fn temp_dir() -> tempfile::TempDir {
  tempfile::tempdir().unwrap()
}

/// Open a path through the same state transition production uses, minus the
/// executor. See `PeekApp::open_path_blocking`.
fn open(app: &Entity<PeekApp>, cx: &mut VisualTestContext, path: &std::path::Path) {
  let path = path.to_path_buf();
  app.update_in(cx, |app, window, cx| {
    app
      .open_path_blocking(path, window, cx)
      .expect("open should succeed for a readable file")
  });
}

#[gpui_kit::test]
fn opens_a_file_into_the_grid(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("log.txt");
  sample(&path, 40);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update(&mut cx, |app, _| {
    assert_eq!(app.tabs.len(), 1, "one tab for one file");
    // 40 written lines plus the trailing newline: `LineIndexer` records the
    // position after the final newline as the start of an empty last line,
    // which is how the engine has always counted and how the original build
    // reported it. Asserting 41 pins that behaviour rather than papering it.
    assert_eq!(app.tabs[0].line_count, 41);
    assert_eq!(app.window_start, 0);
    // `line_count` counts the position after the final newline; `get_lines`
    // stops when the mapping ends, so it yields the 40 real lines. Both come
    // from `large-text-core` and both are unchanged by this migration.
    assert_eq!(app.lines.len(), 40, "the whole file fits one window");
    assert!(app.lines[0].starts_with("line 0"));
    assert_eq!(app.list_len(), 41);
  });
  teardown(&mut cx);
}

/// Tick until the queue goes quiet, with a ceiling: a livelock has to fail the
/// test instead of hanging the suite the way an unbounded `run_until_parked`
/// did. Returns how many ticks did work.
fn drain(cx: &mut VisualTestContext) -> usize {
  for worked in 0..300 {
    if !cx.dispatcher.tick(false) {
      return worked;
    }
  }
  300
}

/// A file shorter than the viewport is the case that livelocked: the grid asks
/// for the empty row after the last newline, `get_lines` cannot produce it, so
/// the window never covers the request and every frame re-read the same bytes.
/// The queue must go quiet right after the file lands.
#[gpui_kit::test]
fn a_file_shorter_than_the_viewport_settles(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("short.txt");
  sample(&path, 20);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  // Render once: the visible range is what `ensure_range` reacts to.
  cx.update(|window, _| window.refresh());

  let worked = drain(&mut cx);
  assert!(
    worked < 300,
    "an idle 20-line file kept scheduling work: {worked} ticks never drained"
  );

  app.update(&mut cx, |app, _| {
    assert_eq!(app.lines.len(), 20, "still the whole file, read once");
    assert!(app.window_reaches_end());
  });
  teardown(&mut cx);
}

/// The same guard has to hold when the window lands on the end of a long file,
/// where `window_start` is not zero and the grid asks one row past the last.
#[gpui_kit::test]
fn jumping_to_the_last_line_settles(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("long.txt");
  sample(&path, 3000);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update_in(&mut cx, |app, window, cx| {
    app.goto_line_number(3000, window, cx)
  });
  // The jump's read goes through a real thread; `settle` gives it wall-clock
  // time, which plain ticks do not.
  settle(&app, &mut cx, |app| !app.busy);

  let worked = drain(&mut cx);
  assert!(
    worked < 300,
    "the queue never drained after jumping to the last line: {worked} ticks"
  );

  app.update(&mut cx, |app, _| {
    assert!(app.window_reaches_end(), "the window ends at the file's end");
    assert_eq!(app.line_at(2999).map(|s| s.to_string()), Some("line 2999 filler".to_string()));
  });
  teardown(&mut cx);
}

/// The two guards above must not freeze loading: a real viewport outside the
/// window still fetches the next one, while the one-item measurement pass —
/// which arrives as `0..1` from the list's own sizing — is ignored.
#[gpui_kit::test]
fn a_viewport_beyond_the_window_loads_but_a_measurement_does_not(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("paging.txt");
  sample(&path, 3000);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update(&mut cx, |app, _| assert_eq!(app.lines.len(), 1000));

  // What `UniformList::measure_item` asks for on every frame.
  app.update_in(&mut cx, |app, window, cx| app.ensure_range(0..1, window, cx));
  app.update(&mut cx, |app, _| {
    assert_eq!(app.window_start, 0, "a measurement is not a scroll");
    assert!(!app.busy, "a measurement must not start a read");
  });

  // What a real viewport below the loaded window asks for. The read starts:
  // the guard ignores the one-item measurement, not the viewport.
  app.update_in(&mut cx, |app, window, cx| app.ensure_range(1500..1530, window, cx));
  app.update(&mut cx, |app, _| {
    assert!(app.busy, "a viewport below the window must start a read")
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn opening_the_same_path_twice_activates_instead_of_duplicating(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("a.txt");
  sample(&path, 5);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  open(&app, &mut cx, &path);

  app.update(&mut cx, |app, _| assert_eq!(app.tabs.len(), 1));
  teardown(&mut cx);
}

/// A `Checkbox` is a controlled element: it paints `checked` and reports the
/// *opposite* on click. Painting the two flags from the values captured when
/// the dialog opened left the box unticked forever and made every click report
/// `true` again — the flag looked dead however often it was pressed.
#[gpui_kit::test]
fn the_find_flags_toggle_from_live_state(cx: &mut TestAppContext) {
  let (app, mut cx) = boot(cx);
  app.update_in(&mut cx, |app, window, cx| {
    app.open_panel(Panel::Find, window, cx)
  });
  // One frame so the dialog's elements exist and are hit-testable.
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  assert!(!app.update(&mut cx, |app, _| app.case_sensitive));

  cx.update(|window, cx| window.click("peek-case", cx));
  assert!(
    app.update(&mut cx, |app, _| app.case_sensitive),
    "one click turns case sensitivity on"
  );

  // The dialog has to paint from the new state; a stale tick makes the next
  // click report `true` yet again.
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  cx.update(|window, cx| window.click("peek-case", cx));
  assert!(
    !app.update(&mut cx, |app, _| app.case_sensitive),
    "a second click turns it off again"
  );

  cx.update(|window, cx| window.click("peek-regex", cx));
  app.update(&mut cx, |app, _| {
    assert!(app.use_regex, "the regex flag toggles too");
    assert!(!app.case_sensitive, "and does not drag the other flag with it");
  });

  // The text is part of the control: clicking the words toggles the box, the
  // same way clicking the box does.
  cx.update(|window, cx| window.click("peek-case-label", cx));
  assert!(
    app.update(&mut cx, |app, _| app.case_sensitive),
    "the label ticks the box"
  );
  cx.update(|window, cx| window.click("peek-case-label", cx));
  assert!(
    !app.update(&mut cx, |app, _| app.case_sensitive),
    "and a second click on the label clears it"
  );
  teardown(&mut cx);
}

#[gpui_kit::test]
fn toolbar_buttons_open_their_dialogs(cx: &mut TestAppContext) {
  let (app, mut cx) = boot(cx);
  // Open a file first: the find/replace/goto buttons are disabled without one.
  let dir = temp_dir();
  let path = dir.path().join("buttons.txt");
  sample(&path, 20);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| window.refresh());
  cx.dispatcher.run_until_parked();

  // A real click on the button, through the same hit-testing a user's mouse
  // goes through. This is the path that decides whether the toolbar works.
  // `click` lives on `Window` and needs a frame with registered ids first.
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  cx.update(|window, cx| window.refresh());
  cx.update(|window, cx| window.click("goto", cx));
  cx.dispatcher.run_until_parked();
  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::Goto, "the goto button opens the goto panel")
  });
  assert!(
    cx.update(|window, cx| window.has_active_dialog(cx)),
    "clicking goto must raise a dialog"
  );
  teardown(&mut cx);
}

#[gpui_kit::test]
fn requested_panel_opens_on_the_next_render(cx: &mut TestAppContext) {
  let (app, mut cx) = boot(cx);
  // This is the path a global shortcut takes: no `Window`, only a request.
  app.update(&mut cx, |app, cx| app.request_panel(Panel::Goto, cx));
  // Rendering is what honours the request.
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  cx.update(|window, _cx| window.refresh());
  app.update(&mut cx, |app, _| assert_eq!(app.panel, Panel::Goto));
  assert!(
    cx.update(|window, cx| window.has_active_dialog(cx)),
    "the requested panel is opened by the render that follows"
  );
  teardown(&mut cx);
}

#[gpui_kit::test]
fn find_action_opens_the_dialog_and_escape_closes_it(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("search.txt");
  sample(&path, 30);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  // Loading the first window focuses the query input, not the view, so the
  // action path has to be re-established before a keystroke.
  cx.update(|window, cx| {
    let handle = app.read(cx).focus_handle.clone();
    handle.focus(window, cx);
  });

  cx.dispatch_action(crate::Find);
  cx.dispatcher.run_until_parked();

  app.update(&mut cx, |app, _| assert_eq!(app.panel, Panel::Find));
  assert!(
    cx.update(|window, cx| window.has_active_dialog(cx)),
    "Ctrl+F must raise a dialog"
  );

  cx.simulate_keystrokes("escape");
  cx.dispatcher.run_until_parked();
  assert!(
    !cx.update(|window, cx| window.has_active_dialog(cx)),
    "Escape must dismiss the dialog"
  );
  teardown(&mut cx);
}

#[gpui_kit::test]
fn pressing_find_twice_closes_the_panel(cx: &mut TestAppContext) {
  let (app, mut cx) = boot(cx);
  // The root owns a focus handle; `on_action` only fires along the focus path.
  cx.update(|window, cx| {
    let handle = app.read(cx).focus_handle.clone();
    handle.focus(window, cx);
  });

  cx.dispatch_action(crate::Find);
  assert!(cx.update(|window, cx| window.has_active_dialog(cx)));

  // The dialog took focus when it opened, so refocus the view before the
  // second keystroke — that is what a user's Ctrl+F does in practice.
  cx.update(|window, cx| {
    let handle = app.read(cx).focus_handle.clone();
    handle.focus(window, cx);
  });
  cx.dispatch_action(crate::Find);
  cx.dispatcher.run_until_parked();
  app.update(&mut cx, |app, _| {
    assert_eq!(
      app.panel,
      Panel::None,
      "the second Ctrl+F closes the panel it opened"
    )
  });
  assert!(
    !cx.update(|window, cx| window.has_active_dialog(cx)),
    "closing the panel removes the dialog layer"
  );
  teardown(&mut cx);
}

#[gpui_kit::test]
fn visible_search_counts_hits_in_the_loaded_window(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("hits.txt");
  sample(&path, 40);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app
      .query
      .update(cx, |state, cx| state.set_value("needle", window, cx));
  });
  app.update(&mut cx, |app, cx| app.search_visible(cx));
  app.update(&mut cx, |app, _| {
    // 40 lines, every fifth carries the needle: hits on lines 1, 6, 11, … 36.
    assert_eq!(app.total_matches, 8);
    assert_eq!(app.matches.len(), 8);
    assert_eq!(app.matches[0].line_number, 1);
    assert_eq!(app.matches[1].line_number, 6);
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn visible_search_respects_case_sensitivity(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("case.txt");
  std::fs::write(&path, "Needle
needle
NEEDLE
").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  // Each step is its own update: one search and one assertion per frame, so a
  // failing assertion cannot be confused with a stuck render.
  app.update_in(&mut cx, |app, window, cx| {
    app
      .query
      .update(cx, |state, cx| state.set_value("needle", window, cx));
    app.case_sensitive = false;
  });
  app.update(&mut cx, |app, cx| app.search_visible(cx));
  app.update(&mut cx, |app, _| {
    assert_eq!(app.total_matches, 3, "case insensitive finds all three")
  });

  app.update(&mut cx, |app, _| app.case_sensitive = true);
  app.update(&mut cx, |app, cx| app.search_visible(cx));
  app.update(&mut cx, |app, _| {
    assert_eq!(app.total_matches, 1, "case sensitive finds the lowercase only");
    assert_eq!(app.matches[0].line_number, 2);
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn visible_search_supports_regex(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("regex.txt");
  std::fs::write(&path, "id=42\nid=7\nno digits\nid=1000\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app
      .query
      .update(cx, |state, cx| state.set_value(r"id=\d+", window, cx));
    app.use_regex = true;
  });
  app.update(&mut cx, |app, cx| app.search_visible(cx));
  app.update(&mut cx, |app, _| {
    assert_eq!(app.total_matches, 3)
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn a_second_page_starts_on_the_requested_line(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("long.txt");
  sample(&path, 3000);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| app.load_window(1000, window, cx));
  settle(&app, &mut cx, |app| app.window_start == 1000 && !app.lines.is_empty());

  app.update(&mut cx, |app, _| {
    assert_eq!(app.window_start, 1000);
    assert_eq!(app.lines.len(), 1000);
    assert!(
      app.lines[0].starts_with("line 1000"),
      "the window must start at the requested 0-based line, got {:?}",
      app.lines[0]
    );
    assert_eq!(app.line_at(1000), Some(app.lines[0].as_str()));
    assert_eq!(app.line_at(0), None, "outside the loaded window");
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn closing_the_last_tab_returns_to_the_empty_state(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("close.txt");
  sample(&path, 3);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| app.close_tab(0, window, cx));
  // No `run_until_parked` here: closing the last tab issues no IO, and letting
  // the queue run would only invite a queued load from the open to land on the
  // now-empty view.
  app.update(&mut cx, |app, _| {
    assert!(app.tabs.is_empty());
    assert!(app.active.is_none());
    assert!(app.lines.is_empty());
    assert_eq!(app.list_len(), 0);
    assert!(app.sessions.is_empty(), "sessions are released with the tab");
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn closing_a_background_tab_keeps_the_surviving_one_active(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let first = dir.path().join("first.txt");
  let second = dir.path().join("second.txt");
  sample(&first, 4);
  sample(&second, 4);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &first);
  open(&app, &mut cx, &second);

  app.update(&mut cx, |app, _| assert_eq!(app.active, Some(1)));
  app.update_in(&mut cx, |app, window, cx| app.close_tab(0, window, cx));
  settle(&app, &mut cx, |app| !app.lines.is_empty());

  app.update(&mut cx, |app, _| {
    assert_eq!(app.tabs.len(), 1);
    assert_eq!(
      app.active,
      Some(0),
      "the surviving tab becomes active after its neighbour closes"
    );
  });
  teardown(&mut cx);
}

/// The regex switch now reaches the replace path: capture groups expand in the
/// replacement, and the whole-file rewrite happens through the same streaming
/// pass the literal replace uses.
#[gpui_kit::test]
fn regex_replace_rewrites_capture_groups(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("regex-replace.txt");
  std::fs::write(&path, "user=ana\nnote\ndate=2026-11-29\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app
      .query
      .update(cx, |state, cx| state.set_value(r"user=(\w+)", window, cx));
    app
      .replacement
      .update(cx, |state, cx| state.set_value("name:$1", window, cx));
    app.use_regex = true;
    app.case_sensitive = true;
    app
      .replace_matches_blocking(window, cx)
      .expect("a valid pattern should replace");
  });

  assert_eq!(
    std::fs::read_to_string(&path).unwrap(),
    "name:ana\nnote\ndate=2026-11-29\n",
    "only the matching line changed, and the group expanded"
  );
  app.update(&mut cx, |app, _| {
    assert!(app.status.contains('1'), "status: {:?}", app.status);
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn replace_rewrites_the_file_and_reloads_the_grid(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("replace.txt");
  std::fs::write(&path, "alpha\nbeta\nalpha\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app
      .query
      .update(cx, |state, cx| state.set_value("alpha", window, cx));
    app
      .replacement
      .update(cx, |state, cx| state.set_value("omega", window, cx));
    app.case_sensitive = true;
    app
      .replace_matches_blocking(window, cx)
      .expect("replace should succeed");
  });

  assert_eq!(
    std::fs::read_to_string(&path).unwrap(),
    "omega\nbeta\nomega\n",
    "the file on disk is rewritten"
  );
  app.update(&mut cx, |app, _| {
    assert!(
      app.status.contains('2'),
      "the count of replacements is reported, got {:?}",
      app.status
    );
    assert_eq!(app.panel, Panel::None, "the panel closes on success");
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn switching_encoding_reopens_the_file(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("utf16.txt");
  // UTF-16LE with BOM, two lines.
  let mut bytes = vec![0xFF, 0xFE];
  for unit in "one\ntwo\n".encode_utf16() {
    bytes.extend_from_slice(&unit.to_le_bytes());
  }
  std::fs::write(&path, bytes).unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update(&mut cx, |app, _| {
    assert_eq!(app.active_tab().unwrap().encoding.as_ref(), "UTF-8");
  });

  app.update_in(&mut cx, |app, window, cx| {
    app
      .apply_encoding_blocking("UTF-16LE".into(), window, cx)
      .expect("reopen with a new encoding should succeed")
  });

  app.update(&mut cx, |app, _| {
    let tab = app.active_tab().expect("the tab survives the reopen");
    assert_eq!(tab.encoding.as_ref(), "UTF-16LE");
    assert!(
      app.lines.first().is_some_and(|line| line.contains("one")),
      "the reloaded window shows decoded text, got {:?}",
      app.lines.first()
    );
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn goto_clamps_to_the_last_line(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("goto.txt");
  sample(&path, 50);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| app.goto_line_number(9999, window, cx));

  app.update(&mut cx, |app, _| {
    // 50 written lines, and the indexer counts the position after the final
    // newline, so the last addressable line is 51. 9999 clamps to it.
    assert!(
      app.status.contains("51"),
      "clamped to the last addressable line, got {:?}",
      app.status
    );
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn status_reflects_the_active_tab(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("meta.txt");
  sample(&path, 12);

  let (app, mut cx) = boot(cx);
  app.update(&mut cx, |app, _| assert_eq!(app.meta_text().as_ref(), ""));

  open(&app, &mut cx, &path);

  app.update(&mut cx, |app, _| {
    let meta = app.meta_text();
    assert!(meta.contains("UTF-8"), "encoding in the status bar: {meta}");
    // 12 written lines plus the entry the indexer records after the final
    // newline, which is how `large-text-core` has always counted.
    assert!(meta.contains("13 行"), "line count in the status bar: {meta}");
  });
  teardown(&mut cx);
}

/// A theme swap is a palette *and* a mode: the mode is what the toolbar icon,
/// the base appearance and the per-mode opacities read. Installing a palette
/// while leaving the mode behind made `Ctrl+T` repaint dark over dark — the
/// second press did nothing and the icon never changed.
#[gpui_kit::test]
fn toggling_the_theme_flips_the_mode_and_the_palette(cx: &mut TestAppContext) {
  cx.update(gpui_kit::init);
  cx.update(|cx| {
    crate::theme::install(cx, ThemeMode::Dark);
    assert_eq!(Theme::global(cx).mode, ThemeMode::Dark);
    let dark = Theme::global(cx).background;

    assert_eq!(crate::theme::toggle(cx), ThemeMode::Light);
    assert_eq!(Theme::global(cx).mode, ThemeMode::Light);
    let light = Theme::global(cx).background;
    assert_ne!(dark, light, "the palette did not follow the mode");

    assert_eq!(crate::theme::toggle(cx), ThemeMode::Dark);
    assert_eq!(
      Theme::global(cx).background,
      dark,
      "toggling back must restore the dark page"
    );
  });
}

/// The app boots light, and `ThemeMode::default()` is already `Light` — so the
/// install at startup has no mode change to ride on. It still has to replace
/// the palette; comparing against the palette's own page colours is what
/// catches an install that silently kept the component default.
#[gpui_kit::test]
fn installing_light_lands_on_a_light_page(cx: &mut TestAppContext) {
  // The two page colours from `theme.rs`: PAPER_000 and INK_950.
  let light_page: gpui_kit::Hsla = gpui_kit::rgb(0xFD_FC_FA).into();
  let dark_page: gpui_kit::Hsla = gpui_kit::rgb(0x14_13_11).into();

  cx.update(gpui_kit::init);
  cx.update(|cx| {
    assert_eq!(
      Theme::global(cx).mode,
      ThemeMode::Light,
      "the default the app boots into"
    );

    crate::theme::install(cx, ThemeMode::Light);
    assert_eq!(Theme::global(cx).mode, ThemeMode::Light);
    assert_eq!(Theme::global(cx).background, light_page);

    crate::theme::install(cx, ThemeMode::Dark);
    assert_eq!(Theme::global(cx).mode, ThemeMode::Dark);
    assert_eq!(Theme::global(cx).background, dark_page);
  });
}

/// The grid has to scroll on both axes: a log line is routinely wider than the
/// window, and before this there was no way to reach its tail at all.
#[gpui_kit::test]
fn the_grid_scrolls_sideways_over_the_widest_line(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("wide.txt");
  {
    use std::io::Write as _;
    let mut file = std::fs::File::create(&path).unwrap();
    let filler: String = std::iter::repeat_n("abcdefghij", 30).collect();
    // 30 rows of short text plus one long line, so the measured row is not 0.
    for i in 0..30 {
      writeln!(file, "line {i}").unwrap();
    }
    writeln!(file, "line 30 {filler}").unwrap();
    for i in 31..60 {
      writeln!(file, "line {i}").unwrap();
    }
  }

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  app.update(&mut cx, |app, _| {
    assert_eq!(app.longest_line_row(), Some(30), "the wide line is the one measured");
    let max = app.scroll.0.borrow().base_handle.max_offset();
    assert!(
      max.x > px(100.),
      "a line wider than the viewport must give the grid something to scroll: {max:?}"
    );
  });

  // The vertical axis is still the list's: a long file keeps its own range.
  let tall = dir.path().join("tall.txt");
  sample(&tall, 3000);
  open(&app, &mut cx, &tall);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    let max = app.scroll.0.borrow().base_handle.max_offset();
    assert!(max.y > px(10_000.), "a 3000-line file scrolls down: {max:?}");
  });

  // A file that fits the window keeps both bars at zero.
  let narrow = dir.path().join("narrow.txt");
  sample(&narrow, 5);
  open(&app, &mut cx, &narrow);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    let max = app.scroll.0.borrow().base_handle.max_offset();
    assert_eq!(max.x, px(0.), "nothing to scroll sideways: {max:?}");
  });
  teardown(&mut cx);
}

/// The four text buttons are one row of peers and must read as one row: an
/// extra `div().w(px(8.))` between "打开" and "查找" — a leftover from when the
/// buttons were icons — made that single gap three times the others.
#[gpui_kit::test]
fn the_toolbar_buttons_are_evenly_spaced(cx: &mut TestAppContext) {
  let (app, mut cx) = boot(cx);
  let dir = temp_dir();
  let path = dir.path().join("spacing.txt");
  sample(&path, 20);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let gaps = cx.update(|window, _| {
    let mut gaps = Vec::new();
    let mut previous: Option<gpui_kit::Bounds<gpui_kit::Pixels>> = None;
    for id in ["open", "find", "replace", "goto"] {
      let bounds = window.find(id).bounds();
      if let Some(prev) = previous {
        gaps.push(bounds.origin.x - (prev.origin.x + prev.size.width));
      }
      previous = Some(bounds);
    }
    gaps
  });

  assert_eq!(gaps.len(), 3, "three gaps between four buttons");
  for (ix, gap) in gaps.iter().enumerate() {
    assert!(
      (*gap - gaps[0]).abs() < gpui_kit::px(0.51),
      "gap {ix} is {gap:?}, gap 0 is {:?}; the row is uneven",
      gaps[0]
    );
  }
  teardown(&mut cx);
}

/// Every button style paints its own token group, so a token left at the
/// palette's transparent default is a button-shaped hole that still takes
/// space. `Button::danger` was exactly that.
#[gpui_kit::test]
fn every_button_style_has_a_visible_colour(cx: &mut TestAppContext) {
  cx.update(gpui_kit::init);
  for mode in [ThemeMode::Light, ThemeMode::Dark] {
    cx.update(|cx| crate::theme::install(cx, mode));
    cx.update(|cx| {
      let theme = Theme::global(cx);
      let groups = [
        ("button", theme.button),
        ("button_hover", theme.button_hover),
        ("button_active", theme.button_active),
        ("button_foreground", theme.button_foreground),
        ("button_primary", theme.button_primary),
        ("button_primary_hover", theme.button_primary_hover),
        ("button_primary_active", theme.button_primary_active),
        ("button_primary_foreground", theme.button_primary_foreground),
        ("button_secondary", theme.button_secondary),
        ("button_secondary_hover", theme.button_secondary_hover),
        ("button_secondary_active", theme.button_secondary_active),
        ("button_secondary_foreground", theme.button_secondary_foreground),
        ("button_danger", theme.button_danger),
        ("button_danger_hover", theme.button_danger_hover),
        ("button_danger_active", theme.button_danger_active),
        ("button_danger_foreground", theme.button_danger_foreground),
        ("button_warning", theme.button_warning),
        ("button_warning_hover", theme.button_warning_hover),
        ("button_warning_active", theme.button_warning_active),
        ("button_warning_foreground", theme.button_warning_foreground),
        ("button_success", theme.button_success),
        ("button_success_hover", theme.button_success_hover),
        ("button_success_active", theme.button_success_active),
        ("button_success_foreground", theme.button_success_foreground),
        ("button_info", theme.button_info),
        ("button_info_hover", theme.button_info_hover),
        ("button_info_active", theme.button_info_active),
        ("button_info_foreground", theme.button_info_foreground),
      ];
      for (name, color) in groups {
        assert!(
          color.a > 0.0,
          "{name} is transparent in {mode:?}; a button drawn with it is invisible"
        );
      }
    });
  }
}

/// "当前窗口 / 整个文件" answer where to search; a replace always rewrites the
/// whole file (`text_ops::replace_text(.., replace_all = true, ..)`), so the
/// scope pair has nothing to change in that dialog. The two flags it keeps do
/// apply: case sensitivity and, since the streaming replace gained a regex
/// path, patterns.
#[gpui_kit::test]
fn the_replace_dialog_offers_only_the_replace_action(cx: &mut TestAppContext) {
  let (app, mut cx) = boot(cx);

  app.update_in(&mut cx, |app, window, cx| {
    app.open_panel(Panel::Find, window, cx)
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  let find_right = cx.update(|window, _| {
    let bounds = window.find("find-file").bounds();
    bounds.origin.x + bounds.size.width
  });

  app.update_in(&mut cx, |app, window, cx| {
    app.toggle_panel(Panel::Replace, window, cx)
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let (replace_right, scope_present, regex_present, case_present) =
    cx.update(|window, _| {
      let replace = window.find("replace-all").bounds();
      (
        replace.origin.x + replace.size.width,
        window.try_find("find-visible").is_some() || window.try_find("find-file").is_some(),
        window.try_find("peek-regex").is_some(),
        window.try_find("peek-case").is_some(),
      )
    });

  assert!(!scope_present, "a replace has no scope to choose");
  assert!(regex_present, "patterns apply to replace");
  assert!(case_present, "case sensitivity does apply to replace");
  assert_eq!(
    replace_right, find_right,
    "the single action sits where the find dialog's last button sits"
  );
  teardown(&mut cx);
}

/// The divider above the results strip drags. Five rows is a peek, and the only
/// other way to reach the tenth hit was to click through the first five.
#[gpui_kit::test]
fn the_results_strip_drags_taller(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("hits.txt");
  sample(&path, 200);
  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
    app.search_visible(cx);
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let divider = gpui_kit::ElementId::NamedInteger("resizable-handle".into(), 0);
  let (handle, before) = cx.update(|window, _| {
    (window.find(divider.clone()).bounds(), window.find("clear-search").bounds())
  });
  let from = gpui_kit::point(
    handle.origin.x + handle.size.width / 2.0,
    handle.origin.y + handle.size.height / 2.0,
  );
  cx.update(|window, cx| window.drag(from, from - gpui_kit::point(px(0.), px(120.)), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let after = cx.update(|window, _| window.find("clear-search").bounds());
  let grew = before.origin.y - after.origin.y;
  assert!(
    (grew - px(120.)).abs() <= px(2.),
    "the strip should grow by the drag distance, grew {grew:?}"
  );
  assert_eq!(
    before.origin.x, after.origin.x,
    "the strip stays full width while its height changes"
  );
  teardown(&mut cx);
}

/// Without hits there is nothing to split, and the grid keeps the whole body.
#[gpui_kit::test]
fn the_divider_only_exists_with_results(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("quiet.txt");
  sample(&path, 40);
  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let divider = gpui_kit::ElementId::NamedInteger("resizable-handle".into(), 0);
  assert!(
    cx.update(|window, _| window.try_find(divider.clone())).is_none(),
    "no results, no divider"
  );

  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
    app.search_visible(cx);
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  assert!(
    cx.update(|window, _| window.try_find(divider)).is_some(),
    "the divider appears with the first hit"
  );
  teardown(&mut cx);
}
