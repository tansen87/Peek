//! File sessions and the logic that used to live in `text_view_utils.rs`.
//!
//! The behaviour is carried over unchanged: a session is a memory map plus a
//! line indexer, keyed by path. What changed is only the plumbing — `PathBuf`
//! instead of `String`, `anyhow::Result` instead of `Result<_, String>`, and no
//! `tauri::State` or `serde` in the way.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use encoding_rs::Encoding;
use encoding_rs_io::DecodeReaderBytesBuilder;

use large_text_core::block_index::BlockIndex;
use large_text_core::encoding_utils::is_utf16_newline;
use large_text_core::file_reader::FileReader;
use large_text_core::line_indexer::LineIndexer;

/// Upper bound on how many lines one `get_lines` call will return.
pub const MAX_LINES_PER_REQUEST: usize = 1000;

#[derive(Clone, Debug)]
pub struct FileInfo {
  pub path: PathBuf,
  pub size: u64,
  pub encoding: String,
  pub line_count: usize,
}

impl FileInfo {
  pub fn file_name(&self) -> String {
    self
      .path
      .file_name()
      .map(|n| n.to_string_lossy().to_string())
      .unwrap_or_else(|| self.path.to_string_lossy().to_string())
  }
}

#[derive(Clone, Debug)]
pub struct SearchMatch {
  pub line_number: usize,
  pub line_content: String,
  pub match_start: usize,
  pub match_length: usize,
  pub byte_offset: usize,
}

impl SearchMatch {
  /// Byte range of the match inside `line_content`, clamped to the line.
  pub fn content_range(&self) -> std::ops::Range<usize> {
    let start = self.match_start.min(self.line_content.len());
    let end = (self.match_start + self.match_length).min(self.line_content.len());
    start..end
  }
}

#[derive(Clone)]
pub struct FileSession {
  pub reader: Arc<FileReader>,
  pub indexer: Arc<Mutex<LineIndexer>>,
  /// Exact offset → line table, once something has built it (a search collects
  /// it for free; `create_session` leaves it empty so opening stays cheap).
  block_index: Arc<Mutex<Option<Arc<BlockIndex>>>>,
}

impl FileSession {
  /// Prefer the exact table: `LineIndexer` only keeps every line start below
  /// 10 MB, above that it estimates from an average line length, which is wrong
  /// by tens of thousands of lines as soon as line widths vary.
  pub fn line_count(&self) -> usize {
    if let Ok(guard) = self.block_index.lock() {
      if let Some(index) = guard.as_ref() {
        return index.total_lines();
      }
    }
    self.indexer.lock().map(|i| i.total_lines()).unwrap_or(0)
  }

  pub fn set_block_index(&self, index: Arc<BlockIndex>) {
    if let Ok(mut guard) = self.block_index.lock() {
      *guard = Some(index);
    }
  }

  pub fn block_index(&self) -> Option<Arc<BlockIndex>> {
    self.block_index.lock().ok().and_then(|guard| guard.clone())
  }
}

/// `PathBuf` keyed session table. The original kept `HashMap<String, _>` behind
/// a `Mutex` inside `tauri::State`; the table itself was always the model.
#[derive(Default)]
pub struct SessionStore {
  sessions: HashMap<PathBuf, FileSession>,
}

impl SessionStore {
  pub fn new() -> Self {
    Self::default()
  }

  pub fn insert(&mut self, path: PathBuf, session: FileSession) {
    self.sessions.insert(path, session);
  }

  pub fn remove(&mut self, path: &Path) -> Option<FileSession> {
    self.sessions.remove(path)
  }

  pub fn clear(&mut self) -> usize {
    let count = self.sessions.len();
    self.sessions.clear();
    count
  }

  pub fn get(&self, path: &Path) -> Option<FileSession> {
    self.sessions.get(path).cloned()
  }

  pub fn len(&self) -> usize {
    self.sessions.len()
  }

  pub fn is_empty(&self) -> bool {
    self.sessions.is_empty()
  }

  pub fn get_or_create(
    &mut self,
    path: &Path,
    encoding: Option<&str>,
  ) -> anyhow::Result<FileSession> {
    if let Some(session) = self.get(path) {
      return Ok(session);
    }
    let session = create_session(path, encoding)?;
    self.insert(path.to_path_buf(), session.clone());
    Ok(session)
  }

  /// Drop the cached mapping and build a fresh one. `open_file` and
  /// `replace_text` both relied on this "force rebuild" behaviour.
  pub fn reopen(&mut self, path: &Path, encoding: Option<&str>) -> anyhow::Result<FileSession> {
    self.remove(path);
    let session = create_session(path, encoding)?;
    self.insert(path.to_path_buf(), session.clone());
    Ok(session)
  }
}

pub fn get_encoding(label: Option<&str>) -> &'static Encoding {
  match label {
    Some(label) => Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::UTF_8),
    None => encoding_rs::UTF_8,
  }
}

pub fn create_session(path: &Path, encoding: Option<&str>) -> anyhow::Result<FileSession> {
  let reader = FileReader::new(path.to_path_buf(), get_encoding(encoding))
    .map_err(|e| anyhow::anyhow!("打开文件失败：{e}"))?;

  let mut indexer = LineIndexer::new();
  indexer.index_file(&reader);

  Ok(FileSession {
    reader: Arc::new(reader),
    indexer: Arc::new(Mutex::new(indexer)),
    block_index: Arc::new(Mutex::new(None)),
  })
}

/// Walk backwards/forwards from `offset` to the real line boundaries.
/// UTF-16 handling is unchanged from the Tauri build, including the odd-offset
/// corrections and the `\r\n` case.
pub fn scan_line_from_offset(reader: &Arc<FileReader>, offset: usize) -> (usize, usize) {
  let encoding = reader.encoding();
  let is_utf16 = encoding.name() == "UTF-16LE" || encoding.name() == "UTF-16BE";
  let is_utf16le = encoding.name() == "UTF-16LE";

  let mut start = offset;
  if is_utf16 && start % 2 != 0 {
    start = start.saturating_sub(1);
  }

  if is_utf16 {
    let mut found_newline = false;
    let mut pos = start;
    while pos >= 2 && !found_newline {
      pos -= 2;
      let chunk = reader.get_bytes(pos, pos + 2);
      if chunk.len() >= 2 && is_utf16_newline(chunk[0], chunk[1], is_utf16le) {
        start = pos + 2;
        found_newline = true;
        break;
      }
    }
    if !found_newline {
      start = 0;
    }
  } else {
    while start > 0 {
      let new_start = start.saturating_sub(1);
      if new_start == start {
        break;
      }
      let c = reader.get_chunk(new_start, start);
      if c.is_empty() {
        break;
      }
      if c.contains('\n') {
        break;
      }
      start = new_start;
    }

    // `\r\n`: keep the `\r` with the previous line.
    if start > 0 {
      let new_start = start.saturating_sub(1);
      if new_start < start && reader.get_chunk(new_start, start).contains('\r') {
        start = new_start;
      }
    }
  }

  let mut end = offset;
  if is_utf16 && end % 2 != 0 {
    end += 1;
  }

  if is_utf16 {
    let mut pos = end;
    let scan_end = std::cmp::min(offset + 10_000, reader.len());
    while pos + 2 <= scan_end {
      let chunk = reader.get_bytes(pos, pos + 2);
      if chunk.len() >= 2 && is_utf16_newline(chunk[0], chunk[1], is_utf16le) {
        end = pos + 2;
        break;
      }
      pos += 2;
    }
    if end == offset {
      end = scan_end;
    }
  } else {
    while end < offset + 10_000 {
      let new_end = end + 1;
      if new_end >= reader.len() {
        break;
      }
      let c = reader.get_chunk(end, new_end);
      if c.is_empty() {
        break;
      }
      if c.contains('\n') {
        end = new_end;
        break;
      }
      end = new_end;
    }
  }

  (start, end)
}

/// Count newlines between a sparse index sample and `offset`, so a search hit's
/// line number is exact even on files that were only sparsely indexed.
pub fn count_lines_accurate(
  indexer: &Arc<Mutex<LineIndexer>>,
  reader: &Arc<FileReader>,
  offset: usize,
) -> usize {
  let estimated = match indexer.lock() {
    Ok(indexer) => indexer.find_line_at_offset(offset),
    Err(_) => 0,
  };

  let est_start = indexer
    .lock()
    .ok()
    .and_then(|indexer| indexer.get_line_with_reader(estimated, reader))
    .map(|(start, _)| start)
    .unwrap_or(offset);

  let encoding = reader.encoding();
  let is_utf16 = encoding.name() == "UTF-16LE" || encoding.name() == "UTF-16BE";

  if est_start <= offset {
    let chunk = reader.get_chunk(est_start, offset);
    estimated + chunk.matches('\n').count()
  } else {
    let mut line_num = estimated;
    let mut pos = est_start;
    if is_utf16 && pos % 2 != 0 {
      pos = pos.saturating_sub(1);
    }

    while pos > offset && line_num > 0 {
      let step = if is_utf16 { 2 } else { 1 };
      let new_pos = pos.saturating_sub(step);
      if new_pos == pos {
        break;
      }
      if reader.get_chunk(new_pos, pos).contains('\n') {
        line_num -= 1;
      }
      pos = new_pos;
    }
    line_num
  }
}

/// Replace through a temp file: read line by line with the chosen encoding,
/// write the result, then let the caller do the atomic swap.
#[allow(clippy::too_many_arguments)]
pub fn perform_streaming_replace(
  input_path: &Path,
  output_path: &Path,
  search: &str,
  replace: &str,
  replace_all: bool,
  case_sensitive: bool,
  encoding: &'static Encoding,
  use_regex: bool,
) -> std::io::Result<u32> {
  if search.is_empty() {
    fs::copy(input_path, output_path)?;
    return Ok(0);
  }

  // Built once for the whole pass. Matching is line by line — the same unit the
  // search engine reports hits in — so a pattern never spans a newline, and a
  // GB-sized file costs no more than one compiled regex.
  let pattern = if use_regex {
    Some(
      regex::RegexBuilder::new(search)
        .case_insensitive(!case_sensitive)
        .build()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e.to_string()))?,
    )
  } else {
    None
  };

  let input_file = File::open(input_path)?;
  let decoder = DecodeReaderBytesBuilder::new()
    .encoding(Some(encoding))
    .build(input_file);

  let reader = BufReader::new(decoder);
  let output_file = File::create(output_path)?;
  let mut writer = BufWriter::new(output_file);

  let mut count = 0u32;
  let mut replaced_first = false;

  for line_result in reader.lines() {
    let line = line_result?;
    let done = !replace_all && replaced_first;
    let (processed, did_replace) = match &pattern {
      Some(re) if !done => regex_replace_in_line(re, &line, replace, replace_all, &mut replaced_first),
      Some(_) => (line, false),
      None if done => (line, false),
      None => replace_in_line(
        &line,
        search,
        replace,
        replace_all,
        case_sensitive,
        &mut replaced_first,
      ),
    };
    if did_replace {
      count += 1;
    }
    writeln!(writer, "{processed}")?;
  }

  writer.flush()?;
  Ok(count)
}

pub fn replace_in_line(
  line: &str,
  search: &str,
  replace: &str,
  replace_all: bool,
  case_sensitive: bool,
  replaced_first: &mut bool,
) -> (String, bool) {
  if replace_all {
    if case_sensitive {
      let count = line.matches(search).count();
      (line.replace(search, replace), count > 0)
    } else {
      let mut new_line = String::with_capacity(line.len());
      let mut last_end = 0;
      let mut found = false;
      let line_lower = line.to_lowercase();
      let search_lower = search.to_lowercase();

      for (start, _) in line_lower.match_indices(&search_lower) {
        new_line.push_str(&line[last_end..start]);
        new_line.push_str(replace);
        last_end = start + search.len();
        found = true;
      }
      new_line.push_str(&line[last_end..]);
      (new_line, found)
    }
  } else {
    if *replaced_first {
      return (line.to_string(), false);
    }

    let pos = if case_sensitive {
      line.find(search)
    } else {
      line.to_lowercase().find(&search.to_lowercase())
    };

    match pos {
      Some(start) => {
        *replaced_first = true;
        let end = (start + search.len()).min(line.len());
        let new_line = [&line[..start], replace, &line[end..]].concat();
        (new_line, true)
      }
      None => (line.to_string(), false),
    }
  }
}

/// Regex replacement for one line.
///
/// In the replacement string `$1` / `${name}` expand to capture groups, which is
/// what the `regex` crate does for `&str` replacements; literal mode leaves `$`
/// alone.
fn regex_replace_in_line(
  pattern: &regex::Regex,
  line: &str,
  replace: &str,
  replace_all: bool,
  replaced_first: &mut bool,
) -> (String, bool) {
  if pattern.find(line).is_none() {
    return (line.to_string(), false);
  }
  if replace_all {
    return (pattern.replace_all(line, replace).into_owned(), true);
  }
  *replaced_first = true;
  (pattern.replace(line, replace).into_owned(), true)
}

/// Human readable size, same thresholds as the React status bar.
pub fn format_size(bytes: u64) -> String {
  const KB: f64 = 1024.0;
  const MB: f64 = KB * 1024.0;
  const GB: f64 = MB * 1024.0;
  let b = bytes as f64;
  if b > GB {
    format!("{:.2} GB", b / GB)
  } else if b > MB {
    format!("{:.2} MB", b / MB)
  } else if b > KB {
    format!("{:.2} KB", b / KB)
  } else {
    format!("{bytes} B")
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
  fn session_reports_line_count_and_encoding() {
    let (_file, path) = temp_file("Line 1\nLine 2\nLine 3");
    let mut store = SessionStore::new();
    let session = store.reopen(&path, None).unwrap();
    assert_eq!(session.line_count(), 3);
    assert_eq!(session.reader.encoding().name(), "UTF-8");
    assert_eq!(store.len(), 1);
  }

  #[test]
  fn reopen_replaces_the_cached_session() {
    let (_file, path) = temp_file("a\nb");
    let mut store = SessionStore::new();
    let first = store.reopen(&path, None).unwrap();
    let second = store.reopen(&path, Some("UTF-16LE")).unwrap();
    assert_eq!(store.len(), 1);
    assert_eq!(second.reader.encoding().name(), "UTF-16LE");
    assert!(!std::sync::Arc::ptr_eq(&first.reader, &second.reader));
  }

  #[test]
  fn scan_line_finds_boundaries_around_offset() {
    let path_text = "alpha\nbeta\ngamma";
    let (_file, path) = temp_file(path_text);
    let session = create_session(&path, None).unwrap();
    let offset = path_text.find("beta").unwrap();
    let (start, end) = scan_line_from_offset(&session.reader, offset);
    assert_eq!(&path_text[start..end], "beta\n");
  }

  #[test]
  fn count_lines_accurate_matches_index() {
    let text = "one\ntwo\nthree\nfour";
    let (_file, path) = temp_file(text);
    let session = create_session(&path, None).unwrap();
    let offset = text.find("three").unwrap();
    let (start, _) = scan_line_from_offset(&session.reader, offset);
    assert_eq!(
      count_lines_accurate(&session.indexer, &session.reader, start),
      2
    );
  }

  #[test]
  fn replace_first_only_touches_one_line() {
    let mut first = false;
    let (line, hit) = replace_in_line("a a a", "a", "b", false, true, &mut first);
    assert!(hit);
    assert_eq!(line, "b a a");
    let (line, hit) = replace_in_line("a a a", "a", "b", false, true, &mut first);
    assert!(!hit);
    assert_eq!(line, "a a a");
  }

  #[test]
  fn replace_all_is_case_insensitive_when_asked() {
    let mut first = false;
    let (line, hit) = replace_in_line("Foo foo FOO", "foo", "bar", true, false, &mut first);
    assert!(hit);
    assert_eq!(line, "bar bar bar");
  }

  #[test]
  fn streaming_replace_supports_regex_groups() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.txt");
    let output = dir.path().join("out.txt");
    std::fs::write(&input, "user=ana\nnote\nuser=bob\n").unwrap();

    let count = perform_streaming_replace(
      &input,
      &output,
      r"user=(\w+)",
      "name:$1",
      true,
      true,
      encoding_rs::UTF_8,
      true,
    )
    .unwrap();

    assert_eq!(count, 2, "one count per line that changed");
    assert_eq!(
      std::fs::read_to_string(&output).unwrap(),
      "name:ana\nnote\nname:bob\n"
    );
  }

  #[test]
  fn streaming_replace_rejects_a_bad_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("in.txt");
    let output = dir.path().join("out.txt");
    std::fs::write(&input, "anything\n").unwrap();

    let error = perform_streaming_replace(
      &input,
      &output,
      "a(b",
      "x",
      true,
      true,
      encoding_rs::UTF_8,
      true,
    )
    .expect_err("an unbalanced group is not a pattern");

    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
  }

  #[test]
  fn format_size_uses_two_decimals() {
    assert_eq!(format_size(512), "512 B");
    assert_eq!(format_size(2048), "2.00 KB");
    assert_eq!(format_size(5 * 1024 * 1024), "5.00 MB");
  }
}
