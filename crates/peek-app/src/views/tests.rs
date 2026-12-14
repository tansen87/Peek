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
  AppContext as _, Bounds, Entity, TaskExt as _, TestAppContext, VisualTestContext, WindowBounds,
  WindowOptions, px, size,
};

use crate::app::{Panel, PeekApp, StatusLeft, TitleMenu};
use crate::views::main_view::{GUTTER_WIDTH, TITLE_BAR_HEIGHT};
use gpui_kit::assets::IconName as UiIcon;

/// Build the window the way the application does.
///
/// `gpui_kit::open_window` mounts the view under `base::Root`, which registers
/// the per-window component state that dialogs and notifications need.
/// `TestAppContext::add_window_view` skips that, and every dialog would panic
/// with "component window state is missing".
fn boot(cx: &mut TestAppContext) -> (Entity<PeekApp>, VisualTestContext) {
  cx.update(gpui_kit::init);
  // `open_window` is asynchronous: the build closure runs after the call
  // returns, so the window and the view come back through a shared slot and the
  // dispatcher is ticked until it is filled. Blocking on the task itself is not
  // an option — the test scheduler forbids parking.
  let built: std::rc::Rc<std::cell::RefCell<Option<(gpui_kit::AnyWindowHandle, Entity<PeekApp>)>>> =
    Default::default();
  let slot = built.clone();
  cx.update(|cx| {
    gpui_kit::open_window(
      WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
          origin: Default::default(),
          size: size(px(960.), px(680.)),
        })),
        ..Default::default()
      },
      cx,
      move |window, cx| {
        let app = cx.new(|cx| PeekApp::new(window, cx));
        *slot.borrow_mut() = Some((window.window_handle(), app.clone()));
        app
      },
    )
    .detach_and_log_err(cx);
  });

  let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
  while built.borrow().is_none() {
    assert!(
      std::time::Instant::now() < deadline,
      "the test window never opened"
    );
    cx.dispatcher.tick(false);
    std::thread::sleep(std::time::Duration::from_millis(1));
  }

  let (handle, app) = built.borrow_mut().take().expect("the test window opened");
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
/// A `Checkbox` is a controlled element: it paints `checked` and reports the
/// *opposite* on click — the dialog version painted from a captured `false` and
/// looked dead. In the strip the flags live as toggles that recount on every
/// flip, because a flag changes what counts as a hit.
#[gpui_kit::test]
fn the_strip_flags_toggle_and_recount(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("flags.txt");
  std::fs::write(&path, "Needle\nneedle\nneedle\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update_in(&mut cx, |app, window, cx| {
    app.open_panel(Panel::Find, window, cx)
  });

  // Typing searches as you go: real keystrokes emit `Change`, which the
  // subscription turns into a file scan. (`set_value` is programmatic and
  // emits no events, so the scan is run by hand here.)
  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
    app.search_whole_file_blocking(cx).ok();
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.total_matches, 3, "the scan ran without a button");
  });

  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  cx.update(|window, cx| window.click("peek-case", cx));
  // The flag flips a lot of state: the recount goes through the engine on a
  // background thread, so the result arrives a tick or two later.
  settle(&app, &mut cx, |app| !app.busy);
  app.update(&mut cx, |app, _| {
    assert!(app.case_sensitive, "the toggle flips the flag");
    assert_eq!(app.total_matches, 2, "and the hits are recounted: 2 of 3 lines are lowercase");
  });

  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  cx.update(|window, cx| window.click("peek-case", cx));
  settle(&app, &mut cx, |app| !app.busy);
  app.update(&mut cx, |app, _| {
    assert!(!app.case_sensitive, "a second click clears it");
    assert_eq!(app.total_matches, 3, "and the hits come back");
  });

  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  cx.update(|window, cx| window.click("peek-regex", cx));
  settle(&app, &mut cx, |app| !app.busy);
  app.update(&mut cx, |app, _| {
    assert!(app.use_regex, "the pattern toggle is independent");
    assert!(!app.case_sensitive, "and does not drag the other flag with it");
  });
  teardown(&mut cx);
}

/// Enter commits the search and leaves the strip up: refining a pattern is a
/// run of Enter presses, and closing the bar after each one makes every
/// refinement start with another `Ctrl+F`.
#[gpui_kit::test]
fn enter_in_the_query_keeps_the_strip_open(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("enter.txt");
  sample(&path, 30);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let handle = app.read(cx).focus_handle.clone();
    handle.focus(window, cx);
  });
  cx.dispatch_action(crate::Find);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
  });
  cx.simulate_keystrokes("enter");
  // The scan runs on a background thread; wait for its continuation instead of
  // trusting a frame to have drained it.
  settle(&app, &mut cx, |app| !app.busy && app.total_matches == 6);

  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::Find, "Enter keeps the strip open");
    assert_eq!(app.total_matches, 6, "and still runs the search");
  });
  assert!(
    cx.update(|window, _| window.try_find("peek-case")).is_some(),
    "the field and its toggles stay on screen"
  );
  teardown(&mut cx);
}

/// The strip has to say which hit it stands on, and the only handle the grid
/// has is the hit's line plus its byte range: it recomputes the ranges of every
/// line it paints and marks the one that matches. A range in another unit
/// (chars, say) would quietly leave every hit looking alike, so pin it against
/// the same per-line matcher the grid uses — with a multi-byte char in front of
/// the hit, so bytes and chars differ.
#[gpui_kit::test]
fn the_current_hit_is_the_range_the_grid_highlights(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("current.txt");
  std::fs::write(&path, "α needle one\nfiller\nneedle two\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
    app.search_whole_file_blocking(cx).ok();
  });
  let matcher = crate::actions::Matcher::new("needle", false, false).unwrap();

  app.update(&mut cx, |app, _| {
    let (line, range) = app.current_hit().expect("the first hit is current");
    assert_eq!(line, 1);
    assert_eq!(
      matcher.ranges(&app.lines[0]).first().cloned(),
      Some(range),
      "the current hit is one of the ranges the grid recomputes"
    );
  });

  app.update_in(&mut cx, |app, window, cx| app.step_match(1, window, cx));
  app.update(&mut cx, |app, _| {
    let (line, range) = app.current_hit().expect("stepping selects the next hit");
    assert_eq!(line, 3, "Down moved to the second hit's line");
    assert_eq!(matcher.ranges(&app.lines[2]).first().cloned(), Some(range));
  });
  teardown(&mut cx);
}

/// Up/Down, not Enter, walk the hits: Enter is the search itself, the arrows
/// only move the current hit and keep the strip where it is.
#[gpui_kit::test]
fn arrow_keys_step_through_the_matches(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("arrows.txt");
  sample(&path, 40);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update(&mut cx, |app, cx| app.request_panel(Panel::Find, cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
    app.search_whole_file_blocking(cx).ok();
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.total_matches, 8, "eight hits in the loaded window");
    assert_eq!(app.current_match, 0);
  });

  cx.simulate_keystrokes("down");
  app.update(&mut cx, |app, _| {
    assert_eq!(app.current_match, 1, "Down moves to the next hit");
    assert_eq!(app.panel, Panel::Find, "and leaves the strip open");
  });

  cx.simulate_keystrokes("up");
  app.update(&mut cx, |app, _| {
    assert_eq!(app.current_match, 0, "Up walks back");
  });
  teardown(&mut cx);
}

/// The grid used to paint glyphs that could not be selected, so `Ctrl+C` had
/// nothing to copy. Rows are selectable text now: a drag selects what the
/// pointer crosses and the root's copy action puts it on the clipboard.
#[gpui_kit::test]
fn dragging_over_the_grid_selects_and_copies_text(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("select.txt");
  std::fs::write(&path, "alpha beta gamma\nsecond line\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let handle = app.read(cx).focus_handle.clone();
    handle.focus(window, cx);
    let _ = window.draw(cx);
  });

  let first = cx.update(|window, _| window.find(("line-text", 0usize)).bounds());
  let from = gpui_kit::point(first.left() + px(2.), first.center().y);
  let to = gpui_kit::point(first.left() + px(80.), first.center().y);
  cx.update(|window, cx| window.drag(from, to, cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let selected = cx.update(|window, cx| gpui_kit::base::TextSelection::selected_text(window, cx));
  assert!(
    selected.trim_start().starts_with("alpha"),
    "the drag must select the text it crossed, got {selected:?}"
  );
  assert!(
    !selected.contains("second line"),
    "a drag inside one row must not reach the next, got {selected:?}"
  );

  cx.simulate_keystrokes("ctrl-c");
  let copied = cx.update(|_, cx| {
    cx.read_from_clipboard()
      .and_then(|item| item.text())
  });
  assert_eq!(
    copied.as_deref().map(str::trim),
    Some(selected.trim()),
    "Ctrl+C copies exactly the selected text"
  );
  teardown(&mut cx);
}

/// The line number is the row's handle: clicking it picks the whole line and
/// `Ctrl+C` copies it. Pressing in the text column gives that up, because a drag
/// there selects an exact range instead — the two highlights must never both be
/// on screen claiming to be "the selection".
#[gpui_kit::test]
fn clicking_a_line_number_selects_and_copies_the_line(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("gutter.txt");
  std::fs::write(&path, "first line\nsecond line\nthird line\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let handle = app.read(cx).focus_handle.clone();
    handle.focus(window, cx);
    let _ = window.draw(cx);
  });

  cx.update(|window, cx| window.click(("gutter", 1usize), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.selected_row, Some(1), "the clicked number picks its line")
  });

  cx.simulate_keystrokes("ctrl-c");
  let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
  assert_eq!(
    copied.as_deref(),
    Some("second line"),
    "Ctrl+C copies the picked line"
  );

  let text_bounds = cx.update(|window, _| window.find(("line-text", 1usize)).bounds());
  let at = gpui_kit::point(text_bounds.left() + px(6.), text_bounds.center().y);
  cx.update(|window, cx| window.drag(at, at, cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(
      app.selected_row, None,
      "a press in the text column hands the selection back to the text"
    )
  });
  teardown(&mut cx);
}

/// The row fill a painted frame put on `row`: the widest quad starting at its
/// top edge. Hover and pick are both painted as that one quad.
fn painted_row_background(
  window: &mut gpui_kit::Window,
  row: Bounds<gpui_kit::Pixels>,
) -> Option<gpui_kit::Background> {
  // `painted_quads` is in device pixels; the layout bounds are logical ones.
  let scale = window.scale_factor();
  let top = f32::from(row.origin.y) * scale;
  let left = f32::from(row.origin.x) * scale;
  let width = f32::from(row.size.width) * scale;
  let painted = window.painted_quads();
  painted
    .iter()
    .filter(|quad| {
      (quad.bounds.origin.y.0 - top).abs() < 0.5
        && (quad.bounds.origin.x.0 - left).abs() < 1.
        && quad.bounds.size.width.0 >= width - 1.
    })
    .map(|quad| quad.background)
    .next_back()
}

/// The complaint: clicking a number painted nothing, and the row only darkened
/// after `Ctrl+C`. Both halves had one cause — a hover style paints over the
/// row's own background, and the pointer is still on the row it just clicked;
/// the keypress merely cleared the hover and let the pick show through.
#[gpui_kit::test]
fn a_picked_row_shows_its_wash_while_hovered(cx: &mut TestAppContext) {
  use gpui_kit::component::ActiveTheme as _;

  let dir = temp_dir();
  let path = dir.path().join("picked.txt");
  std::fs::write(&path, "first\nsecond\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let row = cx.update(|window, _| window.find(("row", 1usize)).bounds());
  cx.simulate_mouse_move(row.center(), None, gpui_kit::Modifiers::default());
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  let hover = cx.update(|_, cx| gpui_kit::Background::from(cx.theme().list_hover));
  assert_eq!(
    cx.update(|window, _| painted_row_background(window, row)),
    Some(hover),
    "precondition: the pointer is over the row"
  );

  cx.update(|window, cx| window.click(("gutter", 1usize), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let wash = cx.update(|_, cx| gpui_kit::Background::from(crate::theme::selection_wash(cx)));
  assert_eq!(
    cx.update(|window, _| painted_row_background(window, row)),
    Some(wash),
    "the picked row keeps its wash under the pointer"
  );
  teardown(&mut cx);
}

#[gpui_kit::test]
fn toolbar_buttons_open_the_strip(cx: &mut TestAppContext) {
  let (app, mut cx) = boot(cx);
  // Open a file first: the find/replace/goto buttons are disabled without one.
  let dir = temp_dir();
  let path = dir.path().join("buttons.txt");
  sample(&path, 20);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  cx.update(|window, cx| window.click("goto", cx));
  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::Goto, "the goto button opens go-to-line")
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  assert!(
    cx.update(|window, _| window.try_find("goto-go")).is_some(),
    "the strip is part of this view, not a dialog"
  );
  assert!(
    !cx.update(|window, cx| window.has_active_dialog(cx)),
    "a search field must not be modal"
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
  app.update(&mut cx, |app, _| assert_eq!(app.panel, Panel::Goto));
  assert!(
    cx.update(|window, _| window.try_find("goto-go")).is_some(),
    "the render that follows the request draws the strip"
  );
  teardown(&mut cx);
}

#[gpui_kit::test]
fn find_action_opens_the_strip_and_escape_closes_it(cx: &mut TestAppContext) {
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
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| assert_eq!(app.panel, Panel::Find));
  assert!(
    cx.update(|window, _| window.try_find("peek-case")).is_some(),
    "Ctrl+F draws the find strip"
  );
  assert!(
    !cx.update(|window, cx| window.has_active_dialog(cx)),
    "and raises no dialog"
  );

  cx.simulate_keystrokes("escape");
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::None, "Escape puts the strip away")
  });
  assert!(
    cx.update(|window, _| window.try_find("peek-case")).is_none(),
    "and takes its controls with it"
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
  app.update(&mut cx, |app, _| assert_eq!(app.panel, Panel::Find));

  // The strip's input took focus when it opened; a user's second Ctrl+F comes
  // from the caret sitting in that field, so the action has to work from there.
  cx.dispatch_action(crate::Find);
  cx.dispatcher.run_until_parked();
  app.update(&mut cx, |app, _| {
    assert_eq!(
      app.panel,
      Panel::None,
      "the second Ctrl+F closes the strip it opened"
    )
  });
  teardown(&mut cx);
}

/// The one search there is: the whole file, even when the hits are outside the
/// loaded window. A window-only count was a second, cheaper path whose numbers
/// disagreed with the file the moment the reader scrolled.
#[gpui_kit::test]
fn search_counts_hits_in_the_whole_file(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("hits.txt");
  sample(&path, 3000);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app
      .query
      .update(cx, |state, cx| state.set_value("needle", window, cx));
  });
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());
  app.update(&mut cx, |app, _| {
    // 3000 lines, every fifth carries the needle: 600 hits, and the file is far
    // longer than the 1000-line window the grid holds.
    assert_eq!(app.total_matches, 600);
    assert_eq!(app.matches[0].line_number, 1);
    assert_eq!(app.matches[1].line_number, 6);
    assert!(app.lines.len() <= 1000, "the grid still holds one window");
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn search_respects_case_sensitivity(cx: &mut TestAppContext) {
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
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());
  app.update(&mut cx, |app, _| {
    assert_eq!(app.total_matches, 3, "case insensitive finds all three")
  });

  app.update(&mut cx, |app, _| app.case_sensitive = true);
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());
  app.update(&mut cx, |app, _| {
    assert_eq!(app.total_matches, 1, "case sensitive finds the lowercase only");
    assert_eq!(app.matches[0].line_number, 2);
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn a_search_on_a_big_file_replaces_the_estimated_line_count(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("wide.log");
  // Over 10 MB with 10x different line widths: the shape where the sparse index
  // estimates line numbers thousands of rows away from the truth.
  let mut body = String::with_capacity(12 << 20);
  for i in 0..100_000usize {
    body.push_str(&format!("narrow {i:06} {}\n", "a".repeat(40)));
  }
  for i in 0..10_000usize {
    let hit = i % 2_000 == 0;
    body.push_str(&format!(
      "wide {i:06} {}{}\n",
      "b".repeat(570),
      if hit { " needle" } else { "" }
    ));
  }
  std::fs::write(&path, &body).unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  let opened = app.read_with(&mut cx, |app, _| {
    app.active_tab().map(|tab| tab.line_count).unwrap_or(0)
  });
  assert_ne!(opened, 110_001, "a sparse index cannot know the real count");

  app.update_in(&mut cx, |app, window, cx| {
    app
      .query
      .update(cx, |state, cx| state.set_value("needle", window, cx));
    app.case_sensitive = true;
  });
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());

  app.update(&mut cx, |app, _| {
    let hits: Vec<usize> = app.matches.iter().map(|m| m.line_number).collect();
    assert_eq!(hits, vec![100_001, 102_001, 104_001, 106_001, 108_001]);
    assert_eq!(
      app.active_tab().map(|tab| tab.line_count),
      Some(110_001),
      "the search's exact table replaces the estimate the tab opened with"
    );
  });
  teardown(&mut cx);
}

#[gpui_kit::test]
fn search_supports_regex(cx: &mut TestAppContext) {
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
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());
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

/// The text view's numbers are a frozen gutter: scrolling the lines sideways
/// must move the text under it, not carry the numbers off the left edge.
#[gpui_kit::test]
fn the_text_gutter_stays_put_when_the_lines_scroll_sideways(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("frozen.txt");
  {
    use std::io::Write as _;
    let filler: String = std::iter::repeat_n("abcdefghij", 30).collect();
    let mut file = std::fs::File::create(&path).unwrap();
    writeln!(file, "first line {filler}").unwrap();
    writeln!(file, "second line {filler}").unwrap();
  }

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let gutter_before = cx.update(|window, _| window.find(("gutter", 1usize)).bounds());
  let text_before = cx.update(|window, _| window.find(("line-text", 1usize)).bounds());

  app.update(&mut cx, |app, cx| {
    app.scroll
      .0
      .borrow()
      .base_handle
      .set_offset(gpui_kit::point(px(-200.), px(0.)));
    cx.notify();
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let gutter_after = cx.update(|window, _| window.find(("gutter", 1usize)).bounds());
  let text_after = cx.update(|window, _| window.find(("line-text", 1usize)).bounds());
  assert_eq!(gutter_before.size.width, px(GUTTER_WIDTH));
  assert!(
    text_before.origin.x >= px(GUTTER_WIDTH),
    "the text starts to the right of the gutter: {text_before:?}"
  );
  assert!(
    gutter_after.origin.x <= px(1.),
    "the number column must stay at the left edge: {gutter_after:?}"
  );
  assert_eq!(
    gutter_after.origin.x, gutter_before.origin.x,
    "scrolling sideways must not move the gutter"
  );
  assert!(
    text_after.origin.x < px(GUTTER_WIDTH),
    "the text must slide under the frozen gutter: {text_after:?}"
  );
  assert!(
    text_after.origin.x < text_before.origin.x - px(100.),
    "the text itself must scroll: {text_before:?} -> {text_after:?}"
  );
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

/// Replace is a second row of the strip, and the button at the left of the
/// field is what grows it: `Ctrl+F`/`Ctrl+H` choose the mode from outside, this
/// switches inside without leaving the strip. There is no scope pair — every
/// search and every replace is the whole file.
#[gpui_kit::test]
fn the_strip_grows_a_replace_row_only_when_asked(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("scope.txt");
  sample(&path, 40);
  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app.open_panel(Panel::Find, window, cx)
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  assert!(
    cx.update(|window, _| window.try_find("replace-all")).is_none(),
    "find alone carries no replace action"
  );
  assert!(
    cx.update(|window, _| window.try_find("peek-case")).is_some(),
    "the flags live in the find row"
  );
  assert!(
    cx.update(|window, _| window.try_find("find-mode")).is_some(),
    "the find/replace switch sits at the left of the field"
  );
  assert!(
    cx.update(|window, _| window.try_find("find-whole-file")).is_none(),
    "no scope choice: the only search is the whole file"
  );

  cx.update(|window, cx| window.click("find-mode", cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::Replace, "the switch turns find into replace")
  });
  assert!(
    cx.update(|window, _| window.try_find("replace-all")).is_some(),
    "and grows the replace row"
  );

  cx.update(|window, cx| window.click("find-mode", cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::Find, "the same switch goes back")
  });
  assert!(
    cx.update(|window, _| window.try_find("replace-all")).is_none(),
    "and takes the replace row with it"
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
    app.search_whole_file_blocking(cx).ok();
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
    app.search_whole_file_blocking(cx).ok();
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

/// The complaint this test pins: type a query, click somewhere else, then click
/// back into the field — the caret has to come back. The old root handler
/// refocused the view on every left click, including the one that landed in the
/// strip's input, so the field could never be clicked back into.
#[gpui_kit::test]
fn clicking_back_into_the_field_restores_the_caret(cx: &mut TestAppContext) {
  use gpui_kit::{App, Focusable as _, Window};

  let dir = temp_dir();
  let path = dir.path().join("carets.txt");
  sample(&path, 30);
  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app.open_panel(Panel::Find, window, cx)
  });
  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("err", window, cx));
    app.search_whole_file_blocking(cx).ok();
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let query_focused = |app: &Entity<PeekApp>, window: &mut Window, cx: &mut App| {
    window
      .focused(cx)
      .map(|h| h == app.read(cx).query.read(cx).focus_handle(cx))
      .unwrap_or(false)
  };
  assert!(
    cx.update(|window, cx| query_focused(&app, window, cx)),
    "opening the strip puts the caret in the field"
  );

  // Click the strip's background: the field blurs (a click outside is a click
  // outside), and focus falls back to the grid.
  let bar = cx.update(|window, _| window.find("find-bar").bounds());
  let at = gpui_kit::point(bar.origin.x + px(500.), bar.origin.y + px(20.));
  cx.update(|window, cx| window.drag(at, at, cx));
  assert!(
    !cx.update(|window, cx| query_focused(&app, window, cx)),
    "a background click blurs the field"
  );

  // Click back into the field: the caret returns, and typing works again.
  cx.update(|window, cx| {
    window.click_at("query-field", gpui_kit::point(px(60.), px(12.)), cx);
  });
  assert!(
    cx.update(|window, cx| query_focused(&app, window, cx)),
    "clicking the field brings the caret back"
  );
  cx.update(|window, cx| window.input("o", cx));
  app.update(&mut cx, |app, cx| {
    let value = app.query.read(cx).value().to_string();
    assert_eq!(value, "erro", "and the next keystroke lands in the field");
  });
  teardown(&mut cx);
}

/// The status bar's left slot has two claimants and only one seat. The rule is
/// "the newest action wins", and this pins the hand-offs that make it work: a
/// cell click takes the slot, a started scan takes it back, closing the strip
/// returns it, and reopening the strip shows a reading still in hand.
///
/// The reported bug lived exactly here: clicking a table cell once meant the
/// slot answered `已选 1 行 × 1 列` forever, so every later search looked like it
/// had produced nothing even though the count had landed.
#[gpui_kit::test]
fn the_status_slot_follows_the_newest_action(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("slot.csv");
  std::fs::write(
    &path,
    "id,city
1,上海
2,杭州
3,上海
",
  )
  .unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  // Nothing searched, nothing selected: whatever the app has to say, not a
  // selection summary and not a scan line.
  app.update(&mut cx, |app, _| {
    assert!(
      matches!(app.status_left(), StatusLeft::Message(_)),
      "a fresh file has neither claimant"
    );
  });

  app.update_in(&mut cx, |app, _, cx| app.select_cell(1, 1, false, cx));
  app.update(&mut cx, |app, _| {
    assert!(matches!(app.status_left(), StatusLeft::Selection(_)));
  });

  app.update_in(&mut cx, |app, window, cx| {
    app.open_panel(Panel::Find, window, cx);
    app.query.update(cx, |state, cx| state.set_value("上海", window, cx));
    app.search_whole_file_blocking(cx).ok();
  });
  app.update(&mut cx, |app, _| match app.status_left() {
    StatusLeft::Search(line) => assert_eq!(line.before, "2 处匹配"),
    other => panic!("the scan took the slot from the selection: {other:?}"),
  });

  // Closing the strip hands the seat back: the selection is still there and
  // the reader is now looking at the grid again.
  app.update_in(&mut cx, |app, window, cx| app.close_panel(window, cx));
  app.update(&mut cx, |app, _| {
    assert!(
      matches!(app.status_left(), StatusLeft::Selection(_)),
      "closing the strip returns the slot to the selection"
    );
  });

  // Reopening it puts the finished reading back, without re-running anything.
  app.update_in(&mut cx, |app, window, cx| app.open_panel(Panel::Find, window, cx));
  app.update(&mut cx, |app, _| match app.status_left() {
    StatusLeft::Search(line) => assert_eq!(line.before, "2 处匹配"),
    other => panic!("reopening the strip shows the reading in hand: {other:?}"),
  });

  // And a new cell click is newer than the strip, so it wins again.
  app.update_in(&mut cx, |app, _, cx| app.select_cell(2, 2, false, cx));
  app.update(&mut cx, |app, _| {
    assert!(matches!(app.status_left(), StatusLeft::Selection(_)));
  });
  teardown(&mut cx);
}

/// A `.csv` opens as a table: names from the first row, widths from the sample,
/// and the amount column recognised as numeric so it can be right aligned.
#[gpui_kit::test]
fn opening_a_csv_builds_a_table_with_a_header(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("orders.csv");
  std::fs::write(
    &path,
    "id,city,amount\n1,上海,12.00\n2,杭州,30.50\n3,上海,9.00\n",
  )
  .unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  app.update(&mut cx, |app, _| {
    assert!(app.is_table_mode(), "a CSV opens in the table view");
    let table = app.table().expect("a column model");
    assert_eq!(table.delimiter, ',');
    assert_eq!(table.names.len(), 3);
    assert_eq!(table.names[1].as_ref(), "city");
    assert!(table.numeric[0], "id is numeric");
    assert!(table.numeric[2], "amount is numeric");
    assert!(!table.numeric[1], "city is text");
    assert!(table.widths.iter().all(|width| *width >= 72.0));
  });
  assert!(
    cx.update(|window, _| window.try_find(("th", 1usize)).is_some()),
    "the header cell for the second column is painted"
  );
  teardown(&mut cx);
}

/// A rectangle of cells copies as TSV, the paste format a spreadsheet expects.
#[gpui_kit::test]
fn selecting_a_rectangle_copies_tsv(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("orders.csv");
  std::fs::write(
    &path,
    "id,city,amount\n1,上海,12.00\n2,杭州,30.50\n3,上海,9.00\n",
  )
  .unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update_in(&mut cx, |app, _, cx| {
    app.select_cell(1, 1, false, cx);
    app.select_cell(2, 2, true, cx);
  });

  let tsv = app
    .read_with(&mut cx, |app, _| app.selection_tsv())
    .expect("a selected block");
  assert_eq!(tsv, "上海\t12.00\n杭州\t30.50");

  let summary = app
    .read_with(&mut cx, |app, _| app.selection_summary())
    .expect("a selection summary");
  assert!(
    summary.starts_with("已选 2 行 × 2 列"),
    "status bar reports the rectangle, got {summary:?}"
  );

  cx.update(|window, cx| {
    let handle = app.read(cx).focus_handle.clone();
    handle.focus(window, cx);
    let _ = window.draw(cx);
  });
  cx.simulate_keystrokes("ctrl-c");
  let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
  assert_eq!(
    copied.as_deref(),
    Some("上海\t12.00\n杭州\t30.50"),
    "Ctrl+C copies the rectangle, not the raw line"
  );
  teardown(&mut cx);
}

/// Bookmarks are row-level: the shortcut marks the focused cell's row, and the
/// gutter paints a bar for it.
#[gpui_kit::test]
fn bookmarks_mark_a_row_and_step_between_marks(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("bookmarks.csv");
  std::fs::write(
    &path,
    "id,city\n1,上海\n2,杭州\n3,成都\n4,北京\n5,深圳\n",
  )
  .unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update_in(&mut cx, |app, _, cx| {
    app.select_cell(2, 0, false, cx);
    app.toggle_bookmark(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.tabs[0].marks, vec![3], "row index 2 is line 3");
  });

  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  assert!(
    cx.update(|window, _| window.try_find(("tgutter", 2usize)).is_some()),
    "the gutter paints the marked row"
  );

  app.update_in(&mut cx, |app, window, cx| {
    app.step_bookmark(true, window, cx);
    assert!(app.status.contains("第 3 行"), "stepping lands on the mark");
  });

  app.update_in(&mut cx, |app, _, cx| {
    app.select_cell(2, 0, false, cx);
    app.toggle_bookmark(cx);
  });
  app.update(&mut cx, |app, _| {
    assert!(app.tabs[0].marks.is_empty(), "the same shortcut removes it");
  });
  teardown(&mut cx);
}

/// Filtering narrows the grid but keeps the file's line numbers, and closing
/// the strip restores the full file instead of leaving a half-view.
#[gpui_kit::test]
fn filtering_keeps_original_line_numbers_and_restores(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("filter.csv");
  std::fs::write(
    &path,
    "id,city,amount\n1,上海,10\n2,杭州,20\n3,上海,30\n4,杭州,40\n5,上海,50\n6,杭州,60\n",
  )
  .unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  app.update_in(&mut cx, |app, window, cx| {
    app.open_panel(Panel::Filter, window, cx);
    app.filter_query
      .update(cx, |state, cx| state.set_value("city=上海", window, cx));
    // The blocking twin runs the same scan without owning the executor.
    app.filter_blocking(cx).expect("filter should succeed");
  });

  // The filter row has no mode button, so its field starts at the strip's own
  // left padding rather than being indented under the find row's mode button.
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  let field = cx.update(|window, _| window.find("filter-field").bounds());
  assert_eq!(
    field.origin.x,
    px(12.),
    "the filter field starts at the strip's left padding: {field:?}"
  );

  app.update(&mut cx, |app, _| {
    assert_eq!(app.filter.as_ref().map(|filter| filter.total), Some(6));
    assert_eq!(app.list_len(), 3, "three rows kept");
    assert_eq!(
      app.line_number_at(0),
      Some(2),
      "the first kept row is still file line 2"
    );
    assert_eq!(app.absolute_row(1), Some(3), "then line 4's row index");
    assert_eq!(app.view_index_of_absolute(5), Some(2));
    assert_eq!(app.view_index_of_absolute(2), None, "a hidden row has no view index");
  });

  // The kept window loads by offset, without the exact line index.
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  settle(&app, &mut cx, |app| !app.lines.is_empty());
  app.update(&mut cx, |app, _| {
    assert_eq!(app.lines[0], "1,上海,10");
    assert_eq!(app.lines[1], "3,上海,30");
  });

  // A search hit on a filtered-out row cannot be revealed, and says so.
  app.update_in(&mut cx, |app, window, cx| {
    app.reveal_line(3, window, cx);
    assert!(app.status.contains("已被筛选隐藏"), "got {:?}", app.status);
  });

  app.update_in(&mut cx, |app, window, cx| app.close_panel(window, cx));
  app.update(&mut cx, |app, _| {
    assert!(app.filter.is_none(), "closing the strip clears the filter");
    // Seven written lines plus the position after the trailing newline, which
    // `LineIndexer` has always counted (docs/index.md §6).
    assert_eq!(app.list_len(), 8, "the whole file is back");
  });
  teardown(&mut cx);
}

/// A wide, tall `.csv` for the frozen-layer tests: the columns overflow the
/// window (so the table can scroll sideways) and the rows overflow it too.
fn wide_csv(path: &std::path::Path, rows: usize) {
  use std::io::Write;
  let mut file = std::fs::File::create(path).unwrap();
  writeln!(file, "id,alpha,beta,gamma,delta,epsilon").unwrap();
  for i in 0..rows {
    writeln!(
      file,
      "{i},{},{},{},{},{}",
      "a".repeat(60),
      "b".repeat(60),
      "c".repeat(60),
      "d".repeat(60),
      "e".repeat(60)
    )
    .unwrap();
  }
}

/// Scroll the table's list to `(x, y)` and paint one frame.
fn scroll_table(app: &Entity<PeekApp>, cx: &mut VisualTestContext, x: f32, y: f32) {
  app.update(cx, |app, cx| {
    app.scroll
      .0
      .borrow()
      .base_handle
      .set_offset(gpui_kit::point(px(x), px(y)));
    cx.notify();
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
}

/// The frozen row numbers must sit on the rows they number, at every scroll
/// position, down to the sub-row pixel.
///
/// The offset the list paints with is negative, and casting it to a row index
/// with `as usize` clamps at zero: the numbers stayed on the file's first rows
/// (so they read as "one line under their content") while the cells scrolled
/// away, and the leftover pixels were subtracted instead of added.
#[gpui_kit::test]
fn the_frozen_numbers_track_their_rows_while_the_table_scrolls(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("tall.csv");
  wide_csv(&path, 200);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  scroll_table(&app, &mut cx, 0., 0.);

  // Not a multiple of the row height: the fractional part is the half of the
  // bug that a whole-row-only test would miss.
  for (scroll_y, first_data_row) in [(0., 0usize), (-24., 1), (-100., 4), (-1036., 43)] {
    scroll_table(&app, &mut cx, 0., scroll_y);

    let mut checked = 0;
    for list_ix in first_data_row..first_data_row + 8 {
      let gutter = cx.update(|window, _| {
        window
          .try_find(("tgutter", list_ix))
          .map(|element| element.bounds())
      });
      // The list's item ids are absolute file rows, and the header's row is
      // hidden above the list, so row `n` of the list is file row `n + 1`.
      let row = cx.update(|window, _| {
        window
          .try_find(("trow", list_ix + 1))
          .map(|element| element.bounds())
      });
      let (Some(gutter), Some(row)) = (gutter, row) else {
        continue;
      };
      assert!(
        (f32::from(gutter.origin.y) - f32::from(row.origin.y)).abs() < 0.5,
        "at scroll {scroll_y} the number for list row {list_ix} is at {:?} \
         but its cells are at {:?}",
        gutter.origin.y,
        row.origin.y
      );
      checked += 1;
    }
    assert!(checked >= 5, "at scroll {scroll_y} only {checked} rows lined up");
  }
  teardown(&mut cx);
}

/// Dragging the horizontal bar moves the columns left; the frozen header has to
/// move with them, or the names stop being above their columns.
///
/// It applied the offset negated, so the strip walked the other way: the cells
/// went left while the names went right, and the misalignment doubled with the
/// scroll.
#[gpui_kit::test]
fn the_frozen_header_follows_the_columns_sideways(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("wide.csv");
  wide_csv(&path, 40);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  scroll_table(&app, &mut cx, 0., 0.);

  for scroll_x in [0., -50., -140., -400.] {
    scroll_table(&app, &mut cx, scroll_x, 0.);

    for col in 0..5usize {
      let header = cx.update(|window, _| {
        window
          .try_find(("th", col))
          .map(|element| element.bounds())
      });
      // The first data row is file row 1, so its cells are `1 * 1024 + col`.
      let cell = cx.update(|window, _| {
        window
          .try_find(("cell", 1024 + col as u64))
          .map(|element| element.bounds())
      });
      let (Some(header), Some(cell)) = (header, cell) else {
        // Scrolled far enough that the header left the clipped strip.
        continue;
      };
      assert!(
        (f32::from(header.origin.x) - f32::from(cell.origin.x)).abs() < 0.5,
        "at scroll {scroll_x} header {col} is at {:?} but its column starts at {:?}",
        header.origin.x,
        cell.origin.x
      );
    }
  }
  teardown(&mut cx);
}

/// The vertical scrollbar is an overlay pinned to the right edge, so the table
/// content carries a trailing gap its width. Without that gap the horizontal
/// offset tops out when the last column's right edge is still under the track,
/// and its rightmost characters can never be read.
#[gpui_kit::test]
fn the_last_table_column_scrolls_clear_of_the_scrollbar(cx: &mut TestAppContext) {
  use gpui_kit::component::scroll::Scrollbar;

  let dir = temp_dir();
  let path = dir.path().join("tail.csv");
  wide_csv(&path, 20);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  // Far past the end: the list clamps the offset to its maximum.
  scroll_table(&app, &mut cx, -100_000., 0.);

  let last_col = 5usize; // id, alpha, beta, gamma, delta, epsilon
  let header = cx
    .update(|window, _| {
      window
        .try_find(("th", last_col))
        .map(|element| element.bounds())
    })
    .expect("the last header is laid out");
  let cell = cx
    .update(|window, _| {
      window
        .try_find(("cell", 1024 + last_col as u64))
        .map(|element| element.bounds())
    })
    .expect("the last cell of the first data row is laid out");

  let limit = px(960.) - Scrollbar::width();
  assert!(
    header.right() <= limit,
    "the last header must clear the scrollbar: {header:?} vs {limit:?}"
  );
  assert!(
    cell.right() <= limit,
    "the last column must clear the scrollbar: {cell:?} vs {limit:?}"
  );
  teardown(&mut cx);
}

/// Whether a quad painted at `element`'s own origin is filled with `colour`.
///
/// The wash is a background, so a state assertion cannot see it: the selected
/// row's cells and the number column each paint their own rect, and they are
/// the two halves that disagreed.
fn washed_at(
  window: &mut gpui_kit::Window,
  element: Bounds<gpui_kit::Pixels>,
  colour: gpui_kit::Background,
) -> bool {
  // `painted_quads` is in device pixels; the layout bounds are logical ones.
  let scale = window.scale_factor();
  let left = f32::from(element.origin.x) * scale;
  let top = f32::from(element.origin.y) * scale;
  window.painted_quads().iter().any(|quad| {
    (quad.bounds.origin.x.0 - left).abs() < 0.5
      && (quad.bounds.origin.y.0 - top).abs() < 0.5
      && quad.background == colour
  })
}

/// Clicking a number in the table's frozen column selects that record.
///
/// The number column handed its own list index to `select_row` while the cells
/// report `ix + header offset` (the header line is hidden above the list), so a
/// click on "4" selected line 3's cells and the wash sat one row under the
/// number.
#[gpui_kit::test]
fn clicking_a_table_row_number_picks_that_row(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("picked.csv");
  std::fs::write(
    &path,
    "id,city,amount\n1,上海,10\n2,杭州,20\n3,成都,30\n4,北京,40\n",
  )
  .unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  // List row 2 is the third record — printed as line 4, "3,成都,30".
  cx.update(|window, cx| window.click(("tgutter", 2usize), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  app.update(&mut cx, |app, _| {
    let selection = app.table().and_then(|table| table.selection);
    assert_eq!(
      selection.map(|selection| selection.focus.row),
      Some(3),
      "the pick is stored as the file row under the number, header included"
    );
    assert_eq!(
      app.selection_tsv().as_deref(),
      Some("3\t成都\t30"),
      "Ctrl+C copies the record the number is printed next to"
    );
  });

  let wash = cx.update(|_, cx| gpui_kit::Background::from(crate::theme::selection_wash(cx)));
  let picked_line = |cx: &mut VisualTestContext, row: usize| {
    let bounds = cx.update(|window, _| {
      window
        .try_find(("trow", row))
        .map(|element| element.bounds())
    });
    bounds.expect("the row is on screen")
  };

  // File rows: 2 = the third record (line 3), 3 = the fourth (line 4).
  let third = picked_line(&mut cx, 2);
  let fourth = picked_line(&mut cx, 3);
  assert!(
    cx.update(|window, _| washed_at(window, fourth, wash)),
    "the wash is on the row the number belongs to"
  );
  assert!(
    !cx.update(|window, _| washed_at(window, third, wash)),
    "the row above it must stay unselected"
  );

  let numbers = |cx: &mut VisualTestContext, list_ix: usize| {
    cx.update(|window, _| {
      window
        .try_find(("tgutter", list_ix))
        .map(|element| element.bounds())
    })
    .expect("the number is on screen")
  };
  let picked_number = numbers(&mut cx, 2);
  let number_above = numbers(&mut cx, 1);
  assert!(
    cx.update(|window, _| washed_at(window, picked_number, wash)),
    "the number itself is picked"
  );
  assert!(
    !cx.update(|window, _| washed_at(window, number_above, wash)),
    "the number above it is not"
  );
  teardown(&mut cx);
}

/// The title bar is one row: six actions, the path centered in its drag band,
/// the table menu, the encoding dropdown, the theme and the window buttons —
/// all inside 36px, with nothing spilling into the tab strip below it.
#[gpui_kit::test]
fn the_title_bar_holds_everything_in_one_row(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("title.csv");
  std::fs::write(&path, "id,city,amount\n1,上海,10\n2,杭州,20\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let row = |cx: &mut VisualTestContext, id: &'static str| {
    cx.update(|window, _| window.find(id).bounds())
  };
  let path_band = row(&mut cx, "title-path");
  let path_text = row(&mut cx, "title-path-text");
  let open = row(&mut cx, "open");
  let bookmark = row(&mut cx, "bookmark");
  let table = row(&mut cx, "table-menu");
  let encoding = row(&mut cx, "encoding");
  let theme = row(&mut cx, "theme");
  let close = row(&mut cx, "win-close");

  for (name, bounds) in [
    ("open", open),
    ("bookmark", bookmark),
    ("table-menu", table),
    ("encoding", encoding),
    ("theme", theme),
  ] {
    assert!(
      bounds.origin.y >= px(0.) && bounds.bottom() <= px(TITLE_BAR_HEIGHT),
      "{name} escaped the row: {bounds:?}"
    );
  }
  assert_eq!(open.size.width, px(24.), "an action is one 24px target");
  assert_eq!(close.size.width, px(46.), "a caption button is 46 wide");
  assert_eq!(table.size.height, px(24.));
  assert!(
    path_band.origin.x > table.right() && path_band.right() < encoding.origin.x,
    "the path band sits between the table menu and the encoding dropdown: {path_band:?} {table:?}"
  );
  assert!(
    path_band.size.width > px(300.),
    "the drag surface is the wide part: {path_band:?}"
  );
  let band_center = path_band.origin.x + path_band.size.width / 2.0;
  let text_center = path_text.origin.x + path_text.size.width / 2.0;
  assert!(
    (f32::from(band_center) - f32::from(text_center)).abs() < 1.0,
    "the path is centered in its band: band {path_band:?} text {path_text:?}"
  );
  assert!(
    table.origin.x > bookmark.origin.x
      && path_band.origin.x > table.origin.x
      && encoding.origin.x > path_band.origin.x
      && theme.origin.x > encoding.origin.x,
    "reading order: actions, table menu, path, encoding, theme"
  );
  assert!(
    close.right() <= px(960.),
    "the close button sits inside the window: {close:?}"
  );
  teardown(&mut cx);
}

/// The title-bar close button must really close: no hide-to-tray notice, and
/// the window is handed to `QuitMode::LastWindowClosed`, which ends the
/// process. The listener already holds `&mut PeekApp`, so it must not re-enter
/// the entity (AGENTS §4.9) — the old `Entity::update` path panicked here and
/// aborted the process on a real click.
#[gpui_kit::test]
fn clicking_the_close_button_quits_without_hiding(cx: &mut TestAppContext) {
  let (_app, mut cx) = boot(cx);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  // Read the notices in the same update: `remove_window` marks the last window
  // for removal, and the harness removes it when this update finishes, so a
  // second `cx.update` would have no window to hand out.
  let notes = cx.update(|window, cx| {
    window.click("win-close", cx);
    window.notifications(cx).len()
  });
  assert_eq!(notes, 0, "closing must not leave a hide-to-tray notice");

  // No `teardown`: the click already closed the only window, which is the
  // whole point of the test.
}

/// Every update phase has a card: none of them may panic while painting, and
/// the panel always offers the action that belongs to the current step.
#[gpui_kit::test]
fn the_update_panel_renders_every_phase(cx: &mut TestAppContext) {
  use crate::app::{TitleMenu, UpdatePhase};
  use crate::update::UpdateInfo;

  let (app, mut cx) = boot(cx);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  let info = UpdateInfo {
    version: semver::Version::new(0, 2, 0),
    notes: "修复标题栏关闭卡顿。".to_string(),
    pub_date: None,
    url: "https://example.com/Peek_0.2.0_x64-setup.exe".to_string(),
    signature: "sig".to_string(),
  };
  let phases = [
    UpdatePhase::Idle,
    UpdatePhase::Checking,
    UpdatePhase::UpToDate,
    UpdatePhase::Available(info.clone()),
    UpdatePhase::Downloading {
      info: info.clone(),
      got: 1024,
      total: Some(4096),
    },
    UpdatePhase::Ready {
      info: info.clone(),
      installer: std::path::PathBuf::from(r"C:\tmp\Peek_0.2.0_x64-setup.exe"),
      bytes: 4096,
    },
    UpdatePhase::Failed("网络错误".to_string()),
  ];

  for phase in phases {
    app.update(&mut cx, |app, _| {
      app.title_menu = Some(TitleMenu::Update);
      app.update.phase = phase;
    });
    cx.update(|window, cx| {
      let _ = window.draw(cx);
    });
    assert!(
      cx.update(|window, _| window.try_find("update-panel").is_some()),
      "every phase paints the update card"
    );
  }
  teardown(&mut cx);
}

/// The table menu holds the presentation and the delimiter: it opens under its
/// trigger, sits over the grid, and choosing an entry re-splits the table.
#[gpui_kit::test]
fn the_table_menu_rehangs_and_resplits_the_table(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("delim.csv");
  std::fs::write(&path, "id;city;amount\n1;上海;10\n2;杭州;20\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  // Detection picks the semicolon on its own.
  app.update(&mut cx, |app, _| {
    assert_eq!(app.table().expect("a table").delimiter, ';')
  });

  cx.update(|window, cx| window.click("table-menu", cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.title_menu, Some(TitleMenu::Table), "the list is open")
  });
  for ix in 0..2usize {
    assert!(
      cx.update(|window, _| window.try_find(("menu-view", ix)).is_some()),
      "view entry {ix} is missing"
    );
  }

  let trigger = cx.update(|window, _| window.find("table-menu").bounds());
  let menu = cx.update(|window, _| window.find("title-menu").bounds());
  assert_eq!(menu.origin.x, trigger.origin.x, "the list hangs off its trigger");
  assert_eq!(menu.origin.y, px(TITLE_BAR_HEIGHT + 2.), "and under the row");

  // "逗号" is the first delimiter; the semicolon table re-splits on it.
  cx.update(|window, cx| window.click(("menu-delimiter", 0usize), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.table().expect("a table").delimiter, ',');
    assert_eq!(app.title_menu, None, "picking one closes the list");
    assert_eq!(app.status.as_ref(), "分隔符：逗号", "and says so");
  });
  teardown(&mut cx);
}

/// The same menu is the only way between the table and the raw lines now.
#[gpui_kit::test]
fn the_table_menu_switches_between_table_and_text(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("view.csv");
  std::fs::write(&path, "id,city\n1,上海\n2,杭州\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| assert!(app.is_table_mode()));

  cx.update(|window, cx| window.click("table-menu", cx));
  cx.update(|window, cx| window.click(("menu-view", 1usize), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert!(!app.is_table_mode(), "文本 picked from the menu");
    assert_eq!(app.title_menu, None, "and the menu closed");
  });

  cx.update(|window, cx| window.click("table-menu", cx));
  cx.update(|window, cx| window.click(("menu-view", 0usize), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| assert!(app.is_table_mode(), "表格 brings it back"));
  teardown(&mut cx);
}

/// The encoding dropdown lists the six common encodings and ends with the
/// searchable dialog for the other thirteen.
#[gpui_kit::test]
fn the_encoding_dropdown_links_to_the_full_dialog(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("enc.csv");
  std::fs::write(&path, "id,city\n1,上海\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  cx.update(|window, cx| window.click("encoding", cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  for ix in 0..6usize {
    assert!(
      cx.update(|window, _| window.try_find(("menu-encoding", ix)).is_some()),
      "entry {ix} is missing"
    );
  }
  let more = cx.update(|window, _| window.find(("menu-encoding", 6usize)).bounds());
  assert!(more.origin.y > px(TITLE_BAR_HEIGHT), "the dialog link is the last row");

  cx.update(|window, cx| window.click(("menu-encoding", 6usize), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::Encoding);
    assert_eq!(app.title_menu, None);
  });
  teardown(&mut cx);
}

/// `Esc` belongs to whatever is closest: the dropdown sits over the strip, so it
/// closes first and the find bar stays open.
#[gpui_kit::test]
fn escape_closes_the_dropdown_before_the_strip(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("esc.csv");
  std::fs::write(&path, "id,city\n1,上海\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  cx.update(|window, cx| window.click("find", cx));
  cx.update(|window, cx| window.click("table-menu", cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::Find, "precondition: the strip is open");
    assert_eq!(app.title_menu, Some(TitleMenu::Table));
  });

  // The key table lives in `main.rs`, which this harness does not run, so the
  // test drives the action the key is bound to. What it pins is the order in
  // `close_panel`: the dropdown goes before the strip.
  cx.dispatch_action(crate::CloseTab);
  app.update(&mut cx, |app, _| {
    assert_eq!(app.title_menu, None, "Esc closed the dropdown");
    assert_eq!(app.panel, Panel::Find, "and left the strip alone");
  });
  cx.dispatch_action(crate::CloseTab);
  app.update(&mut cx, |app, _| {
    assert_eq!(app.panel, Panel::None, "the second Esc closes the strip");
  });
  teardown(&mut cx);
}

/// Every icon the title bar asks for has to be in the bundled set: a missing
/// path draws nothing and GPUI does not log it outside debug builds.
#[gpui_kit::test]
fn the_title_bar_icons_are_bundled(_cx: &mut TestAppContext) {
  use gpui_kit::AssetSource as _;
  for icon in [
      UiIcon::FolderOpen,
      UiIcon::Search,
      UiIcon::ArrowLeftRight,
      UiIcon::CornerDownRight,
      UiIcon::Funnel,
      UiIcon::Bookmark,
      UiIcon::Sun,
      UiIcon::Moon,
      UiIcon::Minus,
      UiIcon::Square,
      UiIcon::Close,
      UiIcon::ChevronDown,
      UiIcon::Check,
  ] {
    let path = gpui_kit::component::IconNamed::path(icon);
    assert!(
      crate::assets::Assets.load(&path).unwrap().is_some(),
      "{path} is not served"
    );
  }
}

/// Picking a delimiter from the title-bar dropdown must stop at the menu: the
/// click used to reach the table cell underneath it, leaving a selection wash
/// on that cell (the "content lights up after switching delimiter" report).
#[gpui_kit::test]
fn picking_a_delimiter_does_not_press_the_cell_beneath_the_menu(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("menu-click.csv");
  // Wide columns: the menu rows hang over real cells, not over the empty area
  // to the right of a narrow table.
  let long = "x".repeat(90);
  let header: Vec<String> = (0..12).map(|ix| format!("c{ix}")).collect();
  let mut body = header.join(",") + "\n";
  for row in 1..=4 {
    let cells: Vec<String> = (0..12)
      .map(|ix| if ix == 0 { row.to_string() } else { long.clone() })
      .collect();
    body.push_str(&cells.join(","));
    body.push('\n');
  }
  std::fs::write(&path, body).unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  cx.update(|window, cx| window.click("table-menu", cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  cx.update(|window, cx| window.click(("menu-delimiter", 1usize), cx));
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  app.update(&mut cx, |app, _| {
    let table = app.table().expect("still a table");
    assert_eq!(table.delimiter, '\t', "the pick took effect");
    assert_eq!(table.selection, None, "the click ended at the menu, not the cell");
  });

  let wash = cx.update(|_, cx| gpui_kit::Background::from(crate::theme::selection_wash(cx)));
  let painted = cx.update(|window, _| {
    window
      .painted_quads()
      .iter()
      .filter(|quad| quad.background == wash)
      .count()
  });
  assert_eq!(painted, 0, "no cell carries a selection wash after the pick");
  teardown(&mut cx);
}


// ---------------------------------------------------------------- timing ----

/// The timing slot belongs to the *result*, not to the strip: a scan that was
/// superseded while it ran is thrown away, so its duration must be thrown away
/// with it. Reporting it would attach one pattern's duration to another's hits.
#[gpui_kit::test]
fn an_abandoned_scan_reports_no_duration(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("timing.txt");
  sample(&path, 400);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
    app.search_whole_file(window, cx);
    // Same frame, before the background task can return: the reader keeps
    // typing. The first scan is now obsolete.
    app.query.update(cx, |state, cx| state.set_value("filler", window, cx));
    app.search_whole_file(window, cx);
  });

  settle(&app, &mut cx, |app| !app.searching && app.total_matches > 0);

  app.update(&mut cx, |app, _| {
    assert_eq!(app.matches[0].line_number % 5, 2, "the last pattern won");
    assert!(
      app.find_timing.finished,
      "the winning scan still reports its duration"
    );
    assert!(
      !app.find_timing.failed,
      "a superseded failure must not stick to the winning result"
    );
    // The duration must belong to the winning scan, not merely be present: a
    // superseded run finishing later would otherwise leave its number next to
    // the other pattern's hits. The second scan starts after the first, so its
    // duration is strictly shorter only for identical work — instead assert the
    // invariant directly: one duration per completed, shown scan.
    assert_eq!(
      app.find_timing.running_ms(),
      None,
      "no scan may still be in flight once the shown result has landed"
    );
    let line = app.status_bar_left().expect("a finished scan has a line");
    assert!(
      line.before.ends_with("处匹配"),
      "the slot describes the winning hits: {}",
      line.before
    );
    assert!(line.after.ends_with("ms") || line.after.ends_with("s"));
  });
  teardown(&mut cx);
}

/// The status bar's left slot is one sentence: how many, then how long. A blank
/// query must leave it blank rather than showing `0 处匹配 · <1 ms`, and a
/// selection takes the slot for itself without destroying the measurement.
#[gpui_kit::test]
fn the_timing_line_reads_as_one_sentence(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("sentence.txt");
  sample(&path, 20);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  // Nothing searched yet: no count, no duration.
  app.update(&mut cx, |app, _| {
    assert_eq!(app.status_bar_left(), None);
  });

  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
  });
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());

  app.update(&mut cx, |app, _| {
    let line = app.status_bar_left().expect("a finished scan has a line");
    assert_eq!(line.before, "4 处匹配");
    assert!(line.after.ends_with("ms"), "duration in ms here: {}", line.after);
  });

  // A stale duration next to a new, unrelated file is the bug this guards: the
  // file's own open clears it.
  let other = dir.path().join("other.txt");
  sample(&other, 8);
  open(&app, &mut cx, &other);
  app.update(&mut cx, |app, _| {
    assert_eq!(
      app.status_bar_left(),
      None,
      "opening another file must not inherit the previous file's duration"
    );
    // Asserted on the state, not only on the rendered line: a blank `status`
    // would hide a stale duration behind `status_bar_left`'s early return, and
    // the guard would look green for the wrong reason.
    assert!(
      !app.find_timing.finished && !app.find_timing.failed,
      "the measurement itself must be dropped with the hits"
    );
    assert!(
      app.find_timing.running_ms().is_none(),
      "and no scan may be left running for the closed file"
    );
  });
  teardown(&mut cx);
}

/// Replacing rewrites the file, so the previous scan's duration describes text
/// that no longer exists. Same for an encoding switch: the bytes are re-read.
#[gpui_kit::test]
fn a_rewritten_file_drops_the_previous_duration(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("rewrite.txt");
  sample(&path, 60);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
  });
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());
  app.update(&mut cx, |app, _| {
    assert!(app.find_timing.finished, "a duration is on screen first");
  });

  // Replacing closes the search: the hits it found are gone with the old text.
  app.update_in(&mut cx, |app, window, cx| {
    app
      .replacement
      .update(cx, |state, cx| state.set_value("straw", window, cx));
    app.replace_matches_blocking(window, cx).ok();
  });
  app.update(&mut cx, |app, _| {
    assert!(
      !app.find_timing.finished,
      "the duration described the text before the rewrite"
    );
    assert_eq!(app.status_bar_left(), None);
  });

  // And the encoding path: a re-decoded file must not inherit it either.
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());
  app.update(&mut cx, |app, _| assert!(app.find_timing.finished));
  app.update_in(&mut cx, |app, window, cx| {
    app.apply_encoding_blocking("UTF-8".into(), window, cx).ok();
  });
  app.update(&mut cx, |app, _| {
    assert!(
      !app.find_timing.finished,
      "re-decoding the file invalidates the previous scan"
    );
  });
  teardown(&mut cx);
}

/// The status bar's left slot and its right hand facts describe different
/// things — this scan, that file — and both have to survive on one row. The
/// layout rule is the existing `h_flex().gap_3()` with a flexible gap, so what
/// is worth pinning is that the two halves stay independent: the facts are
/// rebuilt from the tab, never from the search.
#[gpui_kit::test]
fn the_timing_line_does_not_own_the_file_facts(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("wide.txt");
  sample(&path, 400);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  let facts_before = app.update(&mut cx, |app, _| app.meta_text());

  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
  });
  app.update(&mut cx, |app, cx| app.search_whole_file_blocking(cx).ok());

  app.update(&mut cx, |app, _| {
    let line = app.status_bar_left().expect("a line");
    assert!(line.before.contains("处匹配"));
    assert!(!line.after.is_empty());
    assert_eq!(
      app.meta_text(),
      facts_before,
      "a scan must not rewrite the file's own facts"
    );
  });
  teardown(&mut cx);
}

/// While a scan is out, the count is still zero. The strip said "无匹配" then —
/// in danger red — while the status bar said "查找中", two contradictory claims
/// one row apart. Both now say the same thing, and neither claims a result the
/// engine has not produced.
///
/// This pins the status-bar half. The strip's half is a label rendered from the
/// same `searching` flag in `find_bar.rs`; the harness has no way to read
/// painted text back, so it is verified by hand (a 36 MB file, one-letter query:
/// both readouts reported the scan was running).
#[gpui_kit::test]
fn a_running_scan_says_so_in_both_places(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("pending.txt");
  sample(&path, 500);

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  app.update_in(&mut cx, |app, window, cx| {
    app.query.update(cx, |state, cx| state.set_value("needle", window, cx));
    app.search_whole_file(window, cx);
  });

  // Before the background task can land: both readouts must agree that a scan
  // is running, and neither may report "no matches" yet.
  app.update(&mut cx, |app, _| {
    assert!(app.searching, "the scan is in flight");
    let line = app.status_bar_left().expect("the status bar has something to say");
    assert_eq!(line.before, "查找中");
    assert!(line.after.ends_with('s'), "a live readout: {}", line.after);
  });

  settle(&app, &mut cx, |app| !app.searching);
  app.update(&mut cx, |app, _| {
    let line = app.status_bar_left().expect("a result now");
    assert!(line.before.ends_with("处匹配"), "{}", line.before);
  });
  teardown(&mut cx);
}

/// Clicking one table cell leaves a 1×1 selection behind, and nothing in the
/// search path clears it. While a selection owned the status bar's left slot
/// unconditionally, that one click muted every later search: the scan ran, the
/// count landed, and the slot still read `已选 1 行 × 1 列`.
///
/// The slot now follows what the reader is using: an open find strip (and any
/// scan it started) outranks a selection, and the selection comes back once
/// the strip closes.
#[gpui_kit::test]
fn a_selected_cell_does_not_hide_the_scan_readout(cx: &mut TestAppContext) {
  let dir = temp_dir();
  let path = dir.path().join("cells.csv");
  std::fs::write(
    &path,
    "id,city,amount\n1,上海,12.00\n2,杭州,30.50\n3,上海,9.00\n",
  )
  .unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });

  // The click that used to poison the slot.
  app.update_in(&mut cx, |app, _, cx| {
    app.select_cell(1, 1, false, cx);
  });
  app.update(&mut cx, |app, _| {
    assert!(app.selection_summary().is_some(), "precondition: a cell is picked");
    assert!(
      matches!(app.status_left(), StatusLeft::Selection(_)),
      "with no search open the selection keeps the slot"
    );
  });

  // Open the strip and search, the way a reader would.
  app.update_in(&mut cx, |app, window, cx| {
    app.open_panel(Panel::Find, window, cx);
    app.query.update(cx, |state, cx| state.set_value("上海", window, cx));
    app.search_whole_file(window, cx);
  });

  // In flight: the slot must already say so, despite the selection.
  app.update(&mut cx, |app, _| {
    assert!(app.selection_summary().is_some(), "the cell is still selected");
    match app.status_left() {
      StatusLeft::Search(line) => {
        assert_eq!(line.before, "查找中", "the scan, not the selection");
        assert!(line.after.ends_with('s'), "and a live figure: {}", line.after);
      }
      other => panic!("a running scan must own the slot, got {other:?}"),
    }
  });

  settle(&app, &mut cx, |app| !app.searching);
  // Draw it: the state is right, and the status bar has to lay the two halves
  // out without panicking on a slot that changed owner mid-frame.
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| match app.status_left() {
    StatusLeft::Search(line) => {
      assert_eq!(line.before, "2 处匹配", "the landed count is visible");
      assert!(!line.after.is_empty(), "with its duration: {line:?}");
    }
    other => panic!("a finished scan must own the slot, got {other:?}"),
  });

  // Closing the strip hands the slot back to the selection, which is still
  // there — the scan must not have eaten it.
  app.update_in(&mut cx, |app, window, cx| {
    app.close_panel(window, cx);
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  app.update(&mut cx, |app, _| {
    assert!(
      matches!(app.status_left(), StatusLeft::Selection(_)),
      "with the strip gone the selection is all there is to say"
    );
  });

  teardown(&mut cx);
}

/// A `Button` inside the title popup must receive its own click.
///
/// The scrim used to stay "hovered" underneath the card, so its mouse-down
/// closed the popup before the button ever saw a mouse-up: every button in the
/// update card looked dead (`on_click` fires on release, over the same hitbox).
/// The card now occludes the mouse, and the assertions below are the user's
/// two halves of that bug: the button works, and clicking outside still closes.
#[gpui_kit::test]
fn a_button_inside_the_title_popup_receives_the_click(cx: &mut TestAppContext) {
  use crate::app::UpdatePhase;
  use crate::update::UpdateInfo;

  let dir = temp_dir();
  let path = dir.path().join("popup.txt");
  std::fs::write(&path, "one\ntwo\nthree\n").unwrap();

  let (app, mut cx) = boot(cx);
  open(&app, &mut cx, &path);

  let info = UpdateInfo {
    version: semver::Version::new(0, 2, 0),
    notes: String::new(),
    pub_date: None,
    url: "http://127.0.0.1:9/Peek_0.2.0_x64-setup.exe".to_string(),
    signature: "sig".to_string(),
  };
  let restore = info.clone();
  app.update(&mut cx, |app, _| {
    app.title_menu = Some(TitleMenu::Update);
    app.update.phase = UpdatePhase::Available(info);
  });
  cx.update(|window, cx| {
    let _ = window.draw(cx);
  });
  assert!(
    cx.update(|window, _| window.try_find("update-download").is_some()),
    "the download button is painted"
  );
  cx.update(|window, cx| window.click("update-download", cx));
  app.update(&mut cx, |app, _| {
    assert!(
      matches!(app.update.phase, UpdatePhase::Downloading { .. }),
      "点击「下载更新」必须真的开始下载, phase = {:?}",
      app.update.phase
    );
    assert_eq!(
      app.title_menu,
      Some(TitleMenu::Update),
      "点卡片内部的按钮不能把卡片一起关掉"
    );
  });

  // Blank space inside the card is not a close target either.
  cx.update(|window, cx| {
    window.click_at("update-panel", gpui_kit::point(px(10.), px(10.)), cx)
  });
  app.update(&mut cx, |app, _| {
    assert_eq!(
      app.title_menu,
      Some(TitleMenu::Update),
      "卡片内部的空白也不该关掉卡片"
    )
  });

  // Outside the card the scrim still closes it: the grid row under it is the
  // click target a user would hit, and it must not leak into the row either.
  cx.update(|window, cx| window.click(("line-text", 0usize), cx));
  app.update(&mut cx, |app, _| {
    assert_eq!(app.title_menu, None, "点卡片以外的地方仍然关掉卡片")
  });

  // Park the phase so the background attempt lands as a no-op and the 100 ms
  // heartbeat stops before the window goes away.
  app.update(&mut cx, |app, _| app.update.phase = UpdatePhase::Available(restore));
  std::thread::sleep(std::time::Duration::from_millis(150));
  cx.dispatcher.tick(false);
  teardown(&mut cx);
}
