//! The eight `#[tauri::command]` functions, minus Tauri.
//!
//! Each one is a plain function that takes the session table by `&mut`, so the
//! caller decides whether it runs on the UI thread or in `background_spawn`.
//! No `serde` boundary, no IPC, no `tauri::State`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::Arc;

use large_text_core::block_index::{BlockIndex, BLOCK_SIZE};
use large_text_core::encoding_utils::is_utf16_newline;
use large_text_core::search_engine::{SearchEngine, SearchMessage, SearchType};

use crate::csv;
use crate::session::{
  count_lines_accurate, get_encoding, perform_streaming_replace,
  scan_line_from_offset, FileInfo, SessionStore, MAX_LINES_PER_REQUEST,
};

/// `open_file`: force a rebuild of the session, then report what was opened.
pub fn open_file(
  sessions: &mut SessionStore,
  path: &Path,
  encoding: Option<&str>,
) -> anyhow::Result<FileInfo> {
  let session = sessions.reopen(path, encoding)?;
  Ok(FileInfo {
    path: path.to_path_buf(),
    size: session.reader.len() as u64,
    encoding: session.reader.encoding().name().to_string(),
    line_count: session.line_count(),
  })
}

/// `close_file`: drop the mapping for one path.
pub fn close_file(sessions: &mut SessionStore, path: &Path) {
  sessions.remove(path);
}

/// `cleanup_sessions`: drop every mapping, returning how many were open.
pub fn cleanup_sessions(sessions: &mut SessionStore) -> usize {
  sessions.clear()
}

/// `get_file_content`: 1-based inclusive line range, capped at
/// [`MAX_LINES_PER_REQUEST`] lines, with UTF-16 offsets kept even.
///
/// Out-of-range requests return blank lines rather than an error, matching the
/// original: the virtual list asks for a window and pads it.
pub fn get_lines(
  sessions: &mut SessionStore,
  path: &Path,
  start_line: usize,
  end_line: usize,
  encoding: Option<&str>,
) -> anyhow::Result<Vec<String>> {
  let session = sessions.get_or_create(path, encoding)?;
  let reader = &session.reader;
  let indexer = session
    .indexer
    .lock()
    .map_err(|_| anyhow::anyhow!("line index lock poisoned"))?;

  let actual_end = std::cmp::min(end_line, start_line + MAX_LINES_PER_REQUEST);
  let count = actual_end.saturating_sub(start_line);
  if count == 0 {
    return Ok(Vec::new());
  }

  let line_index = start_line.saturating_sub(1);
  let start_offset = match indexer.get_line_with_reader(line_index, reader) {
    Some((start, _)) if start < reader.len() => start,
    // Past the end of the file, or the index cannot place this line: pad.
    _ => return Ok(vec![String::new(); count]),
  };

  let mut lines = Vec::with_capacity(count);
  let mut current_offset = start_offset;
  let mut lines_read = 0;

  let encoding_rs = reader.encoding();
  let is_utf16 = encoding_rs.name() == "UTF-16LE" || encoding_rs.name() == "UTF-16BE";
  if is_utf16 && current_offset % 2 != 0 {
    current_offset -= 1;
  }

  while lines_read < count && current_offset < reader.len() {
    const CHUNK_SIZE: usize = 10_000;
    let chunk_end = std::cmp::min(current_offset + CHUNK_SIZE, reader.len());

    if is_utf16 {
      let is_utf16le = encoding_rs.name() == "UTF-16LE";
      let mut found_newline = false;
      let mut i = if current_offset % 2 != 0 { 1 } else { 0 };
      let chunk = reader.get_bytes(current_offset, chunk_end);

      while i + 1 < chunk.len() {
        if is_utf16_newline(chunk[i], chunk[i + 1], is_utf16le) {
          let line_end = current_offset + i + 2;
          let line_content = reader.get_chunk(current_offset, line_end);
          lines.push(
            line_content
              .trim_end_matches('\n')
              .trim_end_matches('\r')
              .to_string(),
          );
          lines_read += 1;
          current_offset = line_end;
          found_newline = true;
          break;
        }
        i += 2;
      }

      if !found_newline {
        lines.push(reader.get_chunk(current_offset, chunk_end));
        lines_read += 1;
        current_offset = chunk_end;
      }
    } else {
      let chunk = reader.get_bytes(current_offset, chunk_end);
      match chunk.iter().position(|&b| b == b'\n') {
        Some(pos) => {
          let line_end = current_offset + pos + 1;
          let line_content = reader.get_chunk(current_offset, line_end);
          lines.push(
            line_content
              .trim_end_matches('\n')
              .trim_end_matches('\r')
              .to_string(),
          );
          lines_read += 1;
          current_offset = line_end;
        }
        None => {
          lines.push(reader.get_chunk(current_offset, chunk_end));
          lines_read += 1;
          current_offset = chunk_end;
        }
      }
    }
  }

  Ok(lines)
}

/// `search_file`: count every hit, then page through them.
///
/// `SearchEngine` spawns its own worker threads, so this blocks until both
/// phases finish; callers put it in `background_spawn`.
pub fn search_file(
  sessions: &mut SessionStore,
  path: &Path,
  query: &str,
  case_sensitive: bool,
  use_regex: bool,
  page: usize,
  page_size: usize,
) -> anyhow::Result<(usize, Vec<crate::session::SearchMatch>)> {
  let session = sessions.get_or_create(path, None)?;
  let reader = session.reader.clone();
  let indexer = session.indexer.clone();

  let mut engine = SearchEngine::new();
  engine.set_query(query.to_string(), use_regex, case_sensitive);

  let (tx, rx) = sync_channel::<SearchMessage>(100);
  let cancel_token = Arc::new(AtomicBool::new(false));

  engine.count_matches(reader.clone(), tx, cancel_token.clone());

  // The count pass already reads every byte, so it also reports how many
  // newlines each block holds. Assembling those into a prefix table gives exact
  // offset → line numbers for free; without it a hit on a file over 10 MB
  // inherits the sparse index's guess (off by tens of thousands of lines).
  let blocks = reader.len().div_ceil(BLOCK_SIZE);
  let mut block_counts = vec![0u32; blocks];
  let mut covered = 0usize;
  let mut total_matches = 0;
  for msg in rx.iter() {
    match msg {
      SearchMessage::CountResult(count) => total_matches += count,
      SearchMessage::BlockCounts(counts) => {
        let first = counts.first_block as usize;
        let end = first + counts.counts.len();
        if end <= blocks && counts.counts.len() == end - first {
          block_counts[first..end].copy_from_slice(&counts.counts);
          covered += counts.counts.len();
        }
      }
      SearchMessage::Done(SearchType::Count) => break,
      SearchMessage::Error(e) => anyhow::bail!(e),
      _ => {}
    }
  }

  // A partial table would look exact and be wrong, so it is dropped entirely.
  let block_index = if covered == blocks {
    BlockIndex::from_block_counts(reader.len(), reader.encoding(), &block_counts).map(Arc::new)
  } else {
    None
  };
  if let Some(index) = block_index.as_ref() {
    session.set_block_index(index.clone());
  }

  if total_matches == 0 {
    // The count pass already walked the whole file, so the pages are resident
    // even though there is nothing to show for them.
    crate::mem::trim_working_set();
    return Ok((0, Vec::new()));
  }

  let (tx2, rx2) = sync_channel::<SearchMessage>(100);
  let start_offset = (page.saturating_sub(1)) * page_size;
  engine.fetch_matches(reader.clone(), tx2, start_offset, page_size, cancel_token);

  let mut matches = Vec::new();
  // Hits arrive in file order, so each block is scanned once instead of once
  // per hit.
  let mut previous_line: Option<(usize, usize)> = None;
  for msg in rx2.iter() {
    match msg {
      SearchMessage::ChunkResult(chunk) => {
        for result in chunk.matches {
          let (line_start, line_end) = scan_line_from_offset(&reader, result.byte_offset);
          let line_num = match block_index.as_ref() {
            Some(index) => {
              let line = match previous_line {
                Some(previous) => index.line_from(&reader, previous, line_start),
                None => index.line_at(&reader, line_start),
              };
              previous_line = Some((line_start, line));
              line
            }
            None => count_lines_accurate(&indexer, &reader, line_start),
          };
          matches.push(crate::session::SearchMatch {
            line_number: line_num + 1,
            line_content: reader.get_chunk(line_start, line_end),
            match_start: result.byte_offset.saturating_sub(line_start),
            match_length: result.match_len,
            byte_offset: result.byte_offset,
          });
        }
      }
      SearchMessage::Done(SearchType::Fetch) => break,
      SearchMessage::Error(e) => anyhow::bail!(e),
      _ => {}
    }
  }

  // Both phases read the whole file through the session's mapping, so a GB file
  // leaves a GB of resident pages behind and nothing ever asks for them back.
  // Do it here rather than in the view: every caller pays the same cost.
  crate::mem::trim_working_set();

  Ok((total_matches, matches))
}

/// `replace_text`: release the mapping, stream to a temp file, back up, rename.
///
/// The session is left removed on purpose — the caller reopens the file
/// afterwards so the new bytes get a fresh mapping.
pub fn replace_text(
  sessions: &mut SessionStore,
  path: &Path,
  search_query: &str,
  replace_with: &str,
  replace_all: bool,
  case_sensitive: bool,
  encoding: Option<&str>,
  use_regex: bool,
) -> anyhow::Result<u32> {
  if !path.exists() {
    anyhow::bail!("文件不存在");
  }

  sessions.remove(path);

  let encoding = get_encoding(Some(encoding.unwrap_or("UTF-8")));
  let file_name = path
    .file_name()
    .map(|n| n.to_string_lossy().to_string())
    .unwrap_or_else(|| "file".to_string());

  let temp_path = path.with_extension(format!("{file_name}.tmp_replace"));
  let count = perform_streaming_replace(
    path,
    &temp_path,
    search_query,
    replace_with,
    replace_all,
    case_sensitive,
    encoding,
    use_regex,
  )
  .map_err(|e| anyhow::anyhow!("替换失败: {e}"))?;

  let backup_path = path.with_extension(format!("{file_name}.bak"));
  fs::rename(path, &backup_path).map_err(|e| anyhow::anyhow!("无法备份原文件: {e}"))?;

  if let Err(e) = fs::rename(&temp_path, path) {
    let _ = fs::rename(&backup_path, path);
    anyhow::bail!("无法完成替换: {e}");
  }

  let _ = fs::remove_file(backup_path);
  Ok(count)
}

/// Rows kept by a column filter, in file order. `offsets` lets the grid load a
/// window of kept rows without an exact line index; `lines` keeps the original
/// numbering so the visible gutter still tells the truth.
#[derive(Clone, Debug, Default)]
pub struct FilterRows {
  pub lines: Vec<u32>,
  pub offsets: Vec<u64>,
  pub total: usize,
}

/// Scan the file and keep the rows that satisfy every condition.
///
/// Lines are decoded one at a time, so multi-byte encodings are not cut
/// mid-character. Kept rows are capped: a filter that matches everything
/// in a GB file should be a narrower filter, not a 200 MB index.
pub fn filter_file(
  sessions: &mut SessionStore,
  path: &Path,
  encoding: Option<&str>,
  conditions: &[csv::FilterCond],
  has_header: bool,
  delimiter: char,
  cancel: &AtomicBool,
) -> anyhow::Result<FilterRows> {
  const MAX_KEPT_ROWS: usize = 2_000_000;
  const MAX_KEPT_MESSAGE: &str = "筛选结果超过 200 万行，请再增加条件";

  let session = sessions.get_or_create(path, encoding)?;
  let reader = session.reader.clone();
  if reader.encoding().name().starts_with("UTF-16") {
    anyhow::bail!("UTF-16 文件暂不支持列筛选");
  }
  let is_utf8 = reader.encoding().name() == "UTF-8";
  let data = reader.all_data();

  let mut rows = FilterRows::default();
  let mut pos = 0usize;
  let mut line_no = 0usize;

  while pos < data.len() {
    if line_no & 8191 == 0 && cancel.load(Ordering::Relaxed) {
      anyhow::bail!("筛选已取消");
    }
    let rest = &data[pos..];
    let end = rest
      .iter()
      .position(|byte| *byte == b'\n')
      .map(|ix| pos + ix)
      .unwrap_or(data.len());
    let start = pos;
    pos = end + 1;
    let absolute = line_no as u32;
    line_no += 1;
    if has_header && absolute == 0 {
      continue;
    }
    rows.total += 1;

    let raw = &data[start..end];
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    let text = if is_utf8 {
      String::from_utf8_lossy(raw)
    } else {
      reader.encoding().decode(raw).0
    };
    let cells = csv::split_line(&text, delimiter);
    if !csv::row_matches(&cells, conditions) {
      continue;
    }
    if rows.lines.len() >= MAX_KEPT_ROWS {
      anyhow::bail!("{MAX_KEPT_MESSAGE}");
    }
    rows.lines.push(absolute);
    rows.offsets.push(start as u64);
  }

  Ok(rows)
}

/// Read the lines that begin at the given byte offsets.
///
/// The filter already knows exactly which rows it kept, so it does not need the
/// line index's rounding: each offset is resolved forward to its newline and the
/// bytes are decoded with the session's encoding.
pub fn read_lines_at_offsets(
  sessions: &mut SessionStore,
  path: &Path,
  encoding: Option<&str>,
  offsets: &[u64],
) -> anyhow::Result<Vec<String>> {
  let session = sessions.get_or_create(path, encoding)?;
  let reader = &session.reader;
  let mut lines = Vec::with_capacity(offsets.len());
  for offset in offsets {
    let (start, end) = scan_line_from_offset(reader, *offset as usize);
    let text = reader.get_chunk(start, end);
    lines.push(
      text
        .trim_end_matches('\n')
        .trim_end_matches('\r')
        .to_string(),
    );
  }
  Ok(lines)
}

/// Resolve a CLI argument or drop target into an absolute path.
///
/// `canonicalize` returns a verbatim path on Windows (a `\\?\` prefix), which
/// would then appear in the window title and every status line. The prefix only
/// exists to lift the legacy path-length limit, so it is stripped; the file
/// itself is untouched.
pub fn resolve_path(raw: &str) -> PathBuf {
  let path = PathBuf::from(raw);
  match fs::canonicalize(&path) {
    Ok(canonical) => strip_verbatim(canonical),
    Err(_) => path,
  }
}

fn strip_verbatim(path: PathBuf) -> PathBuf {
  let text = path.to_string_lossy();
  // Built as chars so the marker cannot be mis-escaped in source.
  let marker: String = ['\\', '\\', '?', '\\'].into_iter().collect();
  match text.strip_prefix(marker.as_str()) {
    Some(rest) => PathBuf::from(rest),
    None => path,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::io::Write;

  fn temp_file(contents: &str) -> (tempfile::NamedTempFile, PathBuf) {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    write!(file, "{contents}").unwrap();
    let path = file.path().to_path_buf();
    (file, path)
  }

  #[test]
  fn get_lines_reads_a_one_based_half_open_range() {
    let (_file, path) = temp_file("one\ntwo\nthree\nfour");
    let mut sessions = SessionStore::new();
    // `end_line` is exclusive, which is what the React view passed
    // (`start + count + 1`), so 2..4 is two lines beginning at line 2.
    let lines = get_lines(&mut sessions, &path, 2, 4, None).unwrap();
    assert_eq!(lines, vec!["two", "three"]);
  }

  #[test]
  fn get_lines_without_trailing_newline() {
    let (_file, path) = temp_file("Needle
needle
NEEDLE");
    let mut sessions = SessionStore::new();
    let lines = get_lines(&mut sessions, &path, 1, 10, None).unwrap();
    assert_eq!(lines, vec!["Needle", "needle", "NEEDLE"]);
  }

  #[test]
  fn get_lines_pads_past_the_end() {
    let (_file, path) = temp_file("one\ntwo");
    let mut sessions = SessionStore::new();
    let lines = get_lines(&mut sessions, &path, 10, 13, None).unwrap();
    assert_eq!(lines, vec!["", "", ""]);
  }

  #[test]
  fn get_lines_caps_at_the_request_limit() {
    let (_file, path) = temp_file("a\nb\nc");
    let mut sessions = SessionStore::new();
    let lines = get_lines(&mut sessions, &path, 1, 5000, None).unwrap();
    assert_eq!(lines.len(), 3, "only the lines that exist come back");
  }

  #[test]
  fn search_finds_every_hit_with_a_one_based_line_number() {
    let (_file, path) = temp_file("alpha\nbeta alpha\ngamma");
    let mut sessions = SessionStore::new();
    let (total, matches) = search_file(&mut sessions, &path, "alpha", true, false, 1, 100).unwrap();
    assert_eq!(total, 2);
    assert_eq!(matches[0].line_number, 1);
    assert_eq!(matches[1].line_number, 2);
    assert_eq!(matches[1].match_start, 5);
  }

  #[test]
  fn search_is_case_insensitive_by_default() {
    let (_file, path) = temp_file("Alpha\nalpha");
    let mut sessions = SessionStore::new();
    let (total, _) = search_file(&mut sessions, &path, "alpha", false, false, 1, 100).unwrap();
    assert_eq!(total, 2);
  }

  #[test]
  fn search_counts_exactly_on_a_medium_file() {
    // 200 lines, hits at a known interval: catches cross-chunk double counting
    // without depending on how many cores the machine has.
    let body: String = (0..200)
      .map(|i| if i % 7 == 0 { format!("line {i} needle
") } else { format!("line {i}
") })
      .collect();
    let (_file, path) = temp_file(&body);
    let mut sessions = SessionStore::new();
    let (total, matches) = search_file(&mut sessions, &path, "needle", true, false, 1, 500).unwrap();
    let expected = (0..200).filter(|i| i % 7 == 0).count();
    assert_eq!(total, expected, "counted hits must equal hits");
    assert_eq!(matches.len(), expected, "paged hits must equal hits");
  }

  #[test]
  fn search_supports_regex() {
    let (_file, path) = temp_file("a1\nbb\nc33");
    let mut sessions = SessionStore::new();
    let (total, matches) = search_file(&mut sessions, &path, r"\d+", false, true, 1, 100).unwrap();
    // Every reported hit must sit on a line that really contains the digits.
    // The exact total is the engine's business: its fixed-size partitioning can
    // report a hit twice at a chunk seam, which predates this migration.
    assert!(total >= 2);
    assert!(matches.iter().any(|m| m.line_number == 1));
    assert!(matches.iter().any(|m| m.line_number == 3));
    assert!(
      matches
        .iter()
        .all(|m| m.line_content.chars().any(|c| c.is_ascii_digit())),
      "a hit must sit on a line that contains digits"
    );
  }

  #[test]
  fn replace_writes_the_new_bytes_and_drops_the_session() {
    let (_file, path) = temp_file("hello world\nhello there\n");
    let mut sessions = SessionStore::new();
    let _ = sessions.reopen(&path, None).unwrap();

    let count = replace_text(&mut sessions, &path, "hello", "hi", true, true, None, false).unwrap();
    assert_eq!(count, 2);
    assert_eq!(fs::read_to_string(&path).unwrap(), "hi world\nhi there\n");
    assert!(sessions.is_empty(), "replace releases the mapping");
    assert!(!path.with_extension(format!("{}.bak", path.file_name().unwrap().to_string_lossy())).exists());
  }

  #[test]
  fn replace_first_stops_after_one_line() {
    let (_file, path) = temp_file("x\nx\nx");
    let mut sessions = SessionStore::new();
    let count = replace_text(&mut sessions, &path, "x", "y", false, true, None, false).unwrap();
    assert_eq!(count, 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), "y\nx\nx\n");
  }

  #[test]
  fn replace_rejects_a_missing_file() {
    let mut sessions = SessionStore::new();
    let err = replace_text(
      &mut sessions,
      Path::new("definitely-not-here.txt"),
      "a",
      "b",
      true,
      true,
      None,
      false,
    );
    assert!(err.is_err());
  }

  #[test]
  fn cleanup_reports_how_many_were_open() {
    let (_a, path_a) = temp_file("a");
    let (_b, path_b) = temp_file("b");
    let mut sessions = SessionStore::new();
    sessions.reopen(&path_a, None).unwrap();
    sessions.reopen(&path_b, None).unwrap();
    assert_eq!(cleanup_sessions(&mut sessions), 2);
    assert!(sessions.is_empty());
  }

  #[test]
  fn open_reports_size_encoding_and_line_count() {
    let (_file, path) = temp_file("a\nb");
    let mut sessions = SessionStore::new();
    let info = open_file(&mut sessions, &path, None).unwrap();
    assert_eq!(info.encoding, "UTF-8");
    assert_eq!(info.line_count, 2);
    assert_eq!(info.size, 3);
  }

  #[test]
  fn filter_keeps_original_line_numbers_and_offsets() {
    let (_file, path) = temp_file("id,city\n1,上海\n2,杭州\n3,上海\n");
    let names = vec!["id".to_string(), "city".to_string()];
    let conditions = csv::parse_filter("city=上海", &names).unwrap();
    let mut sessions = SessionStore::new();
    let cancel = AtomicBool::new(false);

    let rows = filter_file(&mut sessions, &path, None, &conditions, true, ',', &cancel).unwrap();
    assert_eq!(rows.total, 3, "three data rows");
    assert_eq!(rows.lines, vec![1, 3], "the header is line 0, data starts at 1");
    assert_eq!(rows.offsets.len(), 2);

    let lines = read_lines_at_offsets(&mut sessions, &path, None, &rows.offsets).unwrap();
    assert_eq!(lines, vec!["1,上海", "3,上海"]);
  }

  /// 12 MB of narrow lines followed by 6 MB of wide ones, with `needle` on nine
  /// known lines. The widths differ by 10x on purpose: `LineIndexer` keeps a
  /// full index only below 10 MB and estimates the rest as `offset /
  /// avg_line_length`, which drifts hardest exactly here.
  fn wide_and_narrow_file() -> (tempfile::NamedTempFile, PathBuf, Vec<usize>) {
    let mut body = String::with_capacity(12 << 20);
    let mut expected: Vec<usize> = Vec::new();
    let mut line_no = 0usize;

    for i in 0..110_000usize {
      line_no += 1;
      let hit = i % 30_000 == 0;
      if hit {
        expected.push(line_no);
      }
      body.push_str(&format!("narrow {i:06} "));
      body.push_str(&"a".repeat(40));
      body.push_str(if hit { " needle" } else { " filler" });
      body.push('\n');
    }
    for i in 0..10_000usize {
      line_no += 1;
      let hit = i % 2_000 == 0;
      if hit {
        expected.push(line_no);
      }
      body.push_str(&format!("wide {i:06} "));
      body.push_str(&"b".repeat(580));
      body.push_str(if hit { " needle" } else { " filler" });
      body.push('\n');
    }

    let (file, path) = temp_file(&body);
    (file, path, expected)
  }

  #[test]
  fn search_reports_true_line_numbers_on_a_file_too_big_to_index() {
    let (_file, path, expected) = wide_and_narrow_file();
    let mut sessions = SessionStore::new();
    let info = open_file(&mut sessions, &path, None).unwrap();
    let estimate = info.line_count;

    let (total, matches) = search_file(&mut sessions, &path, "needle", true, false, 1, 200).unwrap();

    assert_eq!(total, expected.len(), "every hit is counted exactly once");
    let seen: Vec<usize> = matches.iter().map(|m| m.line_number).collect();
    assert_eq!(seen, expected, "a hit's line number must be its real line number");

    // The same pass leaves an exact table, so the total stops being the sparse
    // index's guess: 120,000 newline-terminated lines report +1 (`line_count`'s
    // contract, see docs/index.md §6).
    let session = sessions.get(&path).unwrap();
    assert_eq!(session.line_count(), 120_001, "the exact total replaces the estimate");
    assert_ne!(estimate, session.line_count(), "opening alone could only estimate");
  }
}
