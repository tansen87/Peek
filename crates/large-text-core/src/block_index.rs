//! Exact byte-offset → line-number mapping, in fixed-size blocks.
//!
//! `LineIndexer` keeps every line start below 10 MB and, above it, estimates
//! `offset / avg_line_length`. That estimate drifts as soon as line widths vary
//! (a log that is 80 bytes wide until a stack trace dumps 4 KB lines), and every
//! consumer inherits the drift — a search hit reports a line number tens of
//! thousands off its real one.
//!
//! This index pays one sequential pass and, in exchange, an offset can be
//! resolved exactly: count the newlines in `[0, block_start)` from a table, then
//! scan at most one block (32 KB) for the remainder. The table is
//! `ceil(file_len / 32 KB)` entries of 8 bytes: 1 MB for a 4 GB file.

use crate::encoding_utils::is_utf16_newline;
use crate::file_reader::FileReader;
use encoding_rs::{UTF_16BE, UTF_16LE};

/// Offset resolution granularity. Smaller blocks make a lookup cheaper
/// (worst case `BLOCK_SIZE` bytes scanned) and the table bigger (8 bytes per
/// block); 32 KB keeps a 4 GB file's table at 1 MB and a lookup under ~30 µs.
pub const BLOCK_SIZE: usize = 32 * 1024;

#[derive(Debug, Clone)]
pub struct BlockIndex {
  block_size: usize,
  file_len: usize,
  is_utf16: bool,
  is_utf16le: bool,
  /// `starts[k]` is the number of newlines before `k * block_size`, i.e. the
  /// 0-based index of the line that byte starts on.
  starts: Vec<u64>,
  newlines: u64,
}

impl BlockIndex {
  pub fn block_size(&self) -> usize {
    self.block_size
  }

  pub fn newlines(&self) -> u64 {
    self.newlines
  }

  /// Lines in the file, counting the position after a trailing newline — the
  /// same contract as `LineIndexer::total_lines` (20 newline-terminated lines
  /// report 21) and `text_ops::get_lines`, which never materialises that row.
  pub fn total_lines(&self) -> usize {
    (self.newlines + 1) as usize
  }

  pub fn blocks(&self) -> usize {
    self.starts.len()
  }

  /// Build from per-block newline counts.
  ///
  /// Returns `None` when the counts do not cover every block: a partial table
  /// is worse than no table, because it looks exact.
  pub fn from_block_counts(file_len: usize, encoding: &'static encoding_rs::Encoding, counts: &[u32]) -> Option<Self> {
    let expected = file_len.div_ceil(BLOCK_SIZE);
    if counts.len() != expected {
      return None;
    }

    let mut starts = Vec::with_capacity(expected);
    let mut running = 0u64;
    for &count in counts {
      starts.push(running);
      running += count as u64;
    }

    let is_utf16 = encoding == UTF_16LE || encoding == UTF_16BE;
    Some(Self {
      block_size: BLOCK_SIZE,
      file_len,
      is_utf16,
      is_utf16le: encoding == UTF_16LE,
      starts,
      newlines: running,
    })
  }

  /// One pass over the whole file. Used when no search has run yet, so a jump
  /// to a line or the line count shown in the grid is exact from the start.
  pub fn build(reader: &FileReader) -> Self {
    let file_len = reader.len();
    let encoding = reader.encoding();
    let is_utf16 = encoding.name() == UTF_16LE.name() || encoding.name() == UTF_16BE.name();
    let is_utf16le = encoding.name() == UTF_16LE.name();

    let blocks = file_len.div_ceil(BLOCK_SIZE);
    let mut starts = Vec::with_capacity(blocks);
    let mut running = 0u64;

    for block in 0..blocks {
      starts.push(running);
      let start = block * BLOCK_SIZE;
      let end = ((block + 1) * BLOCK_SIZE).min(file_len);
      running += count_newlines(reader.get_bytes(start, end), is_utf16, is_utf16le);
    }

    Self {
      block_size: BLOCK_SIZE,
      file_len,
      is_utf16,
      is_utf16le,
      starts,
      newlines: running,
    }
  }

  /// 0-based index of the line that contains `offset` — the same number
  /// `LineIndexer::find_line_at_offset` means, but exact.
  pub fn line_at(&self, reader: &FileReader, offset: usize) -> usize {
    if self.starts.is_empty() {
      return 0;
    }

    let offset = offset.min(self.file_len);
    let block = (offset / self.block_size).min(self.starts.len() - 1);
    let block_start = block * self.block_size;
    let base = self.starts[block] as usize;

    let within = count_newlines(
      reader.get_bytes(block_start, offset),
      self.is_utf16,
      self.is_utf16le,
    );
    base + within as usize
  }

  /// Same as [`line_at`](Self::line_at), for callers walking offsets in
  /// ascending order: everything between the previous offset and this one is
  /// scanned once instead of once per block.
  pub fn line_from(&self, reader: &FileReader, previous: (usize, usize), offset: usize) -> usize {
    let (previous_offset, previous_line) = previous;
    if offset < previous_offset {
      return self.line_at(reader, offset);
    }
    let span = offset - previous_offset;
    if span > self.block_size {
      return self.line_at(reader, offset);
    }
    previous_line
      + count_newlines(
        reader.get_bytes(previous_offset, offset),
        self.is_utf16,
        self.is_utf16le,
      ) as usize
  }
}

/// Newlines in `bytes`, honouring UTF-16's two-byte encoding.
///
/// `\r\n` counts once, on the `\n`: the callers only ever count `\n`, and line
/// starts are computed the same way everywhere else in the crate.
pub fn count_newlines(bytes: &[u8], is_utf16: bool, is_utf16le: bool) -> u64 {
  if !is_utf16 {
    return bytes.iter().filter(|&&b| b == b'\n').count() as u64;
  }

  let pairs = bytes.len() / 2;
  let mut count = 0u64;
  for i in 0..pairs {
    let at = i * 2;
    if is_utf16_newline(bytes[at], bytes[at + 1], is_utf16le) {
      count += 1;
    }
  }
  count
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::file_reader::detect_encoding;
  use std::io::Write;

  fn reader_of(bytes: &[u8]) -> (tempfile::NamedTempFile, FileReader) {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(bytes).unwrap();
    file.flush().unwrap();
    let reader = FileReader::new(file.path().to_path_buf(), detect_encoding(bytes)).unwrap();
    (file, reader)
  }

  /// Every line start of a file, as the index is supposed to report them.
  fn brute_force_line_starts(bytes: &[u8]) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (ix, &byte) in bytes.iter().enumerate() {
      if byte == b'\n' {
        starts.push(ix + 1);
      }
    }
    starts
  }

  #[test]
  fn line_at_agrees_with_a_full_scan_across_block_boundaries() {
    // Lines deliberately straddle the 32 KB seam so an off-by-one in the block
    // arithmetic shows up: 7000 lines of 37 bytes is ~250 KB, i.e. 8 blocks.
    let mut body = String::new();
    for i in 0..7000 {
      body.push_str(&format!("line {i:05} {}\n", "x".repeat(25)));
    }
    let bytes = body.as_bytes();
    let (_file, reader) = reader_of(bytes);
    let index = BlockIndex::build(&reader);
    let starts = brute_force_line_starts(bytes);

    assert_eq!(index.total_lines(), starts.len());
    for (line, &start) in starts.iter().enumerate() {
      assert_eq!(index.line_at(&reader, start), line, "line {line} start {start}");
    }
  }

  #[test]
  fn line_at_is_exact_past_the_first_block() {
    let mut body = String::new();
    for i in 0..5000 {
      body.push_str(&format!("{i}\n"));
    }
    let bytes = body.as_bytes();
    let (_file, reader) = reader_of(bytes);
    let index = BlockIndex::build(&reader);

    let offset = reader.len() - 3;
    let expected = bytes[..offset].iter().filter(|&&b| b == b'\n').count();
    assert_eq!(index.line_at(&reader, offset), expected);
  }

  #[test]
  fn line_from_walks_forward_without_losing_a_line() {
    let mut body = String::new();
    for i in 0..4000 {
      body.push_str(&format!("{i} padded padding\n"));
    }
    let bytes = body.as_bytes();
    let (_file, reader) = reader_of(bytes);
    let index = BlockIndex::build(&reader);

    let mut previous = (0usize, 0usize);
    let mut offset = 0usize;
    while offset < reader.len() {
      let line = index.line_from(&reader, previous, offset);
      assert_eq!(line, index.line_at(&reader, offset), "offset {offset}");
      previous = (offset, line);
      offset += 997;
    }
  }

  #[test]
  fn utf16_line_numbers_count_two_byte_newlines() {
    let mut text = String::new();
    for i in 0..3000 {
      text.push_str(&format!("row {i}\n"));
    }
    let mut bytes = Vec::new();
    for unit in text.encode_utf16() {
      bytes.extend_from_slice(&unit.to_le_bytes());
    }

    let (_file, reader) = reader_of(&bytes);
    let index = BlockIndex::build(&reader);
    assert_eq!(index.total_lines(), 3001);

    // The 2000th line starts after 2000 encoded newlines.
    let offset = 2000 * 8; // every "row N\n" is 8 bytes at most
    let line = index.line_at(&reader, offset);
    let expected = count_newlines(&bytes[..offset], true, true) as usize;
    assert_eq!(line, expected);
  }

  #[test]
  fn partial_counts_are_rejected() {
    // Two counts for a file that needs three blocks: refuse, rather than build a
    // table that quietly claims the last block is the end of the file.
    assert!(BlockIndex::from_block_counts(BLOCK_SIZE * 3, encoding_rs::UTF_8, &[1, 2]).is_none());
  }
}
