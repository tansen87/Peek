//! The CSV column model: delimiter detection, RFC 4180 splitting, sampled
//! column widths and numeric-column detection.
//!
//! Pure functions with no UI or engine dependency, so the parsing rules can be
//! tested without a window. Rendering asks this module for cells on demand for
//! the rows already loaded; nothing here builds a table for the whole file.

use std::borrow::Cow;

/// The most columns a row will be cut into. A malformed line with thousands of
/// delimiters should not turn into thousands of elements per row.
pub const MAX_COLUMNS: usize = 128;

const MIN_COLUMN_WIDTH: f32 = 72.0;
const MAX_COLUMN_WIDTH: f32 = 320.0;
/// Width of one 12px character in the mono face, close enough for sampling.
const CHAR_WIDTH: f32 = 7.2;
/// Horizontal cell padding (both sides) reserved by the layout.
const CELL_PADDING: f32 = 20.0;

/// One field of a line, already unquoted, plus its byte offset in the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell<'a> {
  pub text: Cow<'a, str>,
  /// Byte offset of the raw field inside the line (quotes included).
  pub start: usize,
}

/// The shape of a file sampled from its first lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Columns {
  pub delimiter: char,
  pub has_header: bool,
  pub names: Vec<String>,
  pub widths: Vec<f32>,
  pub numeric: Vec<bool>,
}

impl Columns {
  pub fn len(&self) -> usize {
    self.names.len()
  }

  pub fn is_empty(&self) -> bool {
    self.names.is_empty()
  }
}

/// Detected aggregate for one column, shown in the bottom panel.
#[derive(Clone, Debug, PartialEq)]
pub enum ColumnStats {
  Text {
    non_empty: usize,
    total: usize,
    distinct: usize,
    /// True when the distinct count stopped at the cap.
    distinct_truncated: bool,
    /// The five most frequent values, descending.
    top: Vec<(String, usize)>,
  },
  Number {
    non_empty: usize,
    total: usize,
    min: f64,
    median: f64,
    /// True when the median came from the histogram rather than exact values.
    median_approx: bool,
    mean: f64,
    max: f64,
    /// Twenty-four buckets between `min` and `max`.
    buckets: [u64; 24],
  },
}

/// Candidates in tie-break order.
const DELIMITERS: [char; 4] = [',', '\t', ';', '|'];

/// Pick the delimiter whose field count is the most consistent across the
/// sample. Lines with a single field are ignored: a comma inside prose is not
/// evidence of a table.
pub fn detect_delimiter(lines: &[String]) -> char {
  let sample: Vec<&str> = lines
    .iter()
    .map(String::as_str)
    .filter(|line| !line.trim().is_empty())
    .take(200)
    .collect();
  if sample.is_empty() {
    return ',';
  }

  let mut best = (',', 0usize, 0usize); // (delimiter, matched lines, field count)
  for delimiter in DELIMITERS {
    let mut counts: Vec<usize> = sample
      .iter()
      .map(|line| split_raw(line, delimiter).len())
      .filter(|count| *count > 1)
      .collect();
    if counts.is_empty() {
      continue;
    }
    counts.sort_unstable();
    // The mode is the most common field count.
    let mut mode = counts[0];
    let mut mode_hits = 0usize;
    let mut run_value = counts[0];
    let mut run_len = 0usize;
    for count in &counts {
      if *count == run_value {
        run_len += 1;
      } else {
        if run_len > mode_hits {
          mode_hits = run_len;
          mode = run_value;
        }
        run_value = *count;
        run_len = 1;
      }
    }
    if run_len > mode_hits {
      mode_hits = run_len;
      mode = run_value;
    }
    if mode_hits > best.1 || (mode_hits == best.1 && mode > best.2) {
      best = (delimiter, mode_hits, mode);
    }
  }
  best.0
}

/// Split one line into cells. The delimiter is ignored inside double quotes and
/// `""` inside a quoted field is a literal quote.
pub fn split_line(line: &str, delimiter: char) -> Vec<Cell<'_>> {
  let line = line.strip_suffix('\r').unwrap_or(line);
  let mut raw_fields: Vec<(usize, usize)> = Vec::new();
  let bytes = line.as_bytes();
  let delim = delimiter as u8;
  let mut start = 0usize;
  let mut in_quotes = false;
  let mut i = 0usize;

  while i < bytes.len() {
    match bytes[i] {
      b'"' => {
        in_quotes = !in_quotes;
        i += 1;
      }
      b if b == delim && !in_quotes => {
        raw_fields.push((start, i));
        start = i + 1;
        i += 1;
      }
      _ => i += 1,
    }
    if raw_fields.len() >= MAX_COLUMNS {
      break;
    }
  }
  if raw_fields.len() < MAX_COLUMNS {
    raw_fields.push((start, line.len()));
  }

  raw_fields
    .into_iter()
    .map(|(from, to)| Cell {
      text: unquote(&line[from..to]),
      start: from,
    })
    .collect()
}

/// Field count without unquoting anything; used by delimiter detection.
fn split_raw(line: &str, delimiter: char) -> Vec<&str> {
  let mut fields = Vec::new();
  let mut start = 0usize;
  let mut in_quotes = false;
  for (ix, byte) in line.as_bytes().iter().enumerate() {
    match *byte {
      b'"' => in_quotes = !in_quotes,
      b if b == delimiter as u8 && !in_quotes => {
        fields.push(&line[start..ix]);
        start = ix + 1;
      }
      _ => {}
    }
  }
  fields.push(&line[start..]);
  fields
}

fn unquote(raw: &str) -> Cow<'_, str> {
  if !raw.starts_with('"') {
    return Cow::Borrowed(raw);
  }
  let mut out = String::with_capacity(raw.len());
  let mut chars = raw[1..].chars().peekable();
  while let Some(c) = chars.next() {
    if c == '"' {
      if chars.peek() == Some(&'"') {
        chars.next();
        out.push('"');
      } else {
        break;
      }
    } else {
      out.push(c);
    }
  }
  Cow::Owned(out)
}

/// Terminals are narrow, CJK and fullwidth forms are two cells wide. Good
/// enough to size a column; the renderer still ellipsises the real text.
pub fn visual_width(text: &str) -> usize {
  text
    .chars()
    .map(|c| {
      let code = c as u32;
      if c == '\t' {
        4
      } else if matches!(code, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6
        | 0x1F300..=0x1FAFF)
      {
        2
      } else {
        1
      }
    })
    .sum()
}

/// `12`, `-3.5`, `1e6`; anything with currency, thousands separators or a unit
/// is text. Non-finite values are rejected.
pub fn parse_number(text: &str) -> Option<f64> {
  let trimmed = text.trim();
  if trimmed.is_empty() {
    return None;
  }
  let value: f64 = trimmed.parse().ok()?;
  value.is_finite().then_some(value)
}

/// Sample the first lines into names, widths and per-column types.
pub fn analyze(lines: &[String]) -> Option<Columns> {
  analyze_with(lines, None)
}

/// Like [`analyze`], but a manually chosen delimiter wins over detection.
pub fn analyze_with(lines: &[String], forced_delimiter: Option<char>) -> Option<Columns> {
  if lines.is_empty() {
    return None;
  }
  let delimiter = forced_delimiter.unwrap_or_else(|| detect_delimiter(lines));
  let sample: Vec<&str> = lines
    .iter()
    .map(String::as_str)
    .filter(|line| !line.trim().is_empty())
    .take(500)
    .collect();
  if sample.is_empty() {
    return None;
  }

  let rows: Vec<Vec<Cell>> = sample
    .iter()
    .map(|line| split_line(line, delimiter))
    .collect();
  let column_count = rows.iter().map(Vec::len).max().unwrap_or(0).min(MAX_COLUMNS);
  if column_count < 2 {
    return None;
  }

  let first = &rows[0];
  let first_values: Vec<&str> = first.iter().map(|cell| cell.text.as_ref()).collect();
  let has_header = !first_values.iter().all(|value| parse_number(value).is_some())
    && first_values.iter().any(|value| !value.trim().is_empty());
  let data_start = if has_header { 1 } else { 0 };

  let mut names = Vec::with_capacity(column_count);
  for col in 0..column_count {
    let from_header = if has_header {
      first.get(col).map(|cell| cell.text.trim().to_string())
    } else {
      None
    };
    names.push(from_header.filter(|name| !name.is_empty()).unwrap_or_else(|| column_name(col)));
  }

  let mut widths = Vec::with_capacity(column_count);
  let mut numeric = Vec::with_capacity(column_count);
  for col in 0..column_count {
    let mut width_samples: Vec<usize> = Vec::new();
    let mut non_empty = 0usize;
    let mut numbers = 0usize;
    for row in rows.iter().skip(data_start) {
      let Some(cell) = row.get(col) else { continue };
      let text = cell.text.as_ref();
      if text.trim().is_empty() {
        continue;
      }
      non_empty += 1;
      width_samples.push(visual_width(text));
      if parse_number(text).is_some() {
        numbers += 1;
      }
    }
    width_samples.sort_unstable();
    let sample_width = if width_samples.is_empty() {
      visual_width(&names[col])
    } else {
      // The 95th percentile keeps one runaway value from stretching a column.
      let index = width_samples.len().saturating_sub(1) * 95 / 100;
      width_samples[index].max(visual_width(&names[col]))
    };
    let pixels = (sample_width as f32 * CHAR_WIDTH + CELL_PADDING)
      .clamp(MIN_COLUMN_WIDTH, MAX_COLUMN_WIDTH);
    widths.push((pixels / 4.0).round() * 4.0);
    // A column is numeric when nearly every non-empty sample parses; a stray
    // "n/a" should not turn an amount column into text.
    numeric.push(non_empty >= 3 && numbers * 10 >= non_empty * 9);
  }

  Some(Columns {
    delimiter,
    has_header,
    names,
    widths,
    numeric,
  })
}

/// Spreadsheet-style fallback for files without a header row.
pub fn column_name(index: usize) -> String {
  let mut name = String::new();
  let mut n = index;
  loop {
    name.insert(0, (b'A' + (n % 26) as u8) as char);
    if n < 26 {
      break;
    }
    n = n / 26 - 1;
  }
  name
}

/// One condition of the column filter, resolved to a column index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilterCond {
  pub col: usize,
  pub op: FilterOp,
  pub value: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterOp {
  Contains,
  NotContains,
  Equals,
  NotEquals,
}

/// Parse `列名:值`, `列名=值`, `-列名:值` (space separated, all must match).
///
/// Names are matched case-insensitively against the header; values keep their
/// case, because the file does. An unknown name is an error, not a silent
/// no-op: a filter that matches nothing for the wrong reason is worse than none.
pub fn parse_filter(query: &str, names: &[String]) -> Result<Vec<FilterCond>, String> {
  let mut conditions = Vec::new();
  for token in query.split_whitespace() {
    if token.is_empty() {
      continue;
    }
    let (negated, body) = match token.strip_prefix('-') {
      Some(rest) => (true, rest),
      None => (false, token),
    };
    let (name, op_char, value) = if let Some((name, value)) = body.split_once(':') {
      (name, ':', value)
    } else if let Some((name, value)) = body.split_once('=') {
      (name, '=', value)
    } else {
      return Err(format!("无法解析条件「{token}」，写成 列名:值"));
    };
    let col = names
      .iter()
      .position(|candidate| candidate.eq_ignore_ascii_case(name))
      .ok_or_else(|| format!("找不到列「{name}」"))?;
    let op = match (op_char, negated) {
      (':', false) => FilterOp::Contains,
      (':', true) => FilterOp::NotContains,
      ('=', false) => FilterOp::Equals,
      _ => FilterOp::NotEquals,
    };
    conditions.push(FilterCond {
      col,
      op,
      value: value.trim().to_string(),
    });
  }
  Ok(conditions)
}

/// Whether one already-split row satisfies every condition.
pub fn row_matches(cells: &[Cell<'_>], conditions: &[FilterCond]) -> bool {
  conditions.iter().all(|condition| {
    let value = cells
      .get(condition.col)
      .map(|cell| cell.text.trim())
      .unwrap_or("");
    match condition.op {
      FilterOp::Contains => value.contains(&condition.value),
      FilterOp::NotContains => !value.contains(&condition.value),
      FilterOp::Equals => value == condition.value,
      FilterOp::NotEquals => value != condition.value,
    }
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn lines(rows: &[&str]) -> Vec<String> {
    rows.iter().map(|row| row.to_string()).collect()
  }

  #[test]
  fn detects_the_delimiter_with_the_most_consistent_field_count() {
    let rows = lines(&["a,b,c", "1,2,3", "4,5,6"]);
    assert_eq!(detect_delimiter(&rows), ',');

    let rows = lines(&["a\tb\tc", "1\t2\t3"]);
    assert_eq!(detect_delimiter(&rows), '\t');

    // Prose commas should not beat a real semicolon table.
    let rows = lines(&["name;note", "ana;one, two", "bob;three, four"]);
    assert_eq!(detect_delimiter(&rows), ';');
  }

  #[test]
  fn quoted_delimiters_stay_inside_one_cell() {
    let cells = split_line(r#"8823,"Wang, Min",1280.00"#, ',');
    assert_eq!(cells.len(), 3);
    assert_eq!(cells[1].text, "Wang, Min");
    assert_eq!(cells[2].text, "1280.00");
  }

  #[test]
  fn escaped_quotes_are_unquoted() {
    let cells = split_line(r#"1,"say ""hi""",3"#, ',');
    assert_eq!(cells[1].text, r#"say "hi""#);
  }

  #[test]
  fn empty_and_trailing_fields_are_kept() {
    let cells = split_line("a,,c,", ',');
    let texts: Vec<&str> = cells.iter().map(|cell| cell.text.as_ref()).collect();
    assert_eq!(texts, vec!["a", "", "c", ""]);
  }

  #[test]
  fn header_names_and_numeric_columns_come_from_the_sample() {
    let rows = lines(&[
      "order_id,amount,city",
      "8823194,1280.00,上海",
      "8823195,328.50,杭州",
      "8823196,96.00,上海",
      "8823197,780.25,北京",
    ]);
    let columns = analyze(&rows).expect("a four-row table");
    assert_eq!(columns.delimiter, ',');
    assert!(columns.has_header);
    assert_eq!(columns.names, vec!["order_id", "amount", "city"]);
    assert!(columns.numeric[0], "ids parse as numbers");
    assert!(columns.numeric[1]);
    assert!(!columns.numeric[2], "city names are text");
    assert!(columns.widths.iter().all(|width| *width >= MIN_COLUMN_WIDTH));
    assert!(columns.widths.iter().all(|width| *width <= MAX_COLUMN_WIDTH));
  }

  #[test]
  fn a_headerless_file_uses_spreadsheet_letters() {
    let rows = lines(&["1,2,3", "4,5,6", "7,8,9"]);
    let columns = analyze(&rows).expect("numbers still form columns");
    assert!(!columns.has_header);
    assert_eq!(columns.names, vec!["A", "B", "C"]);
    assert_eq!(column_name(0), "A");
    assert_eq!(column_name(25), "Z");
    assert_eq!(column_name(26), "AA");
  }

  #[test]
  fn a_single_column_file_is_not_a_table() {
    let rows = lines(&["alpha", "beta", "gamma"]);
    assert!(analyze(&rows).is_none());
  }

  #[test]
  fn numbers_reject_grouping_and_currency() {
    assert_eq!(parse_number(" 1280.00 "), Some(1280.0));
    assert_eq!(parse_number("-3.5"), Some(-3.5));
    assert_eq!(parse_number("1,280.00"), None);
    assert_eq!(parse_number("$12"), None);
    assert_eq!(parse_number(""), None);
    assert_eq!(parse_number("NaN"), None);
  }

  #[test]
  fn wide_characters_count_double() {
    assert_eq!(visual_width("abc"), 3);
    assert_eq!(visual_width("上海"), 4);
  }

  #[test]
  fn filter_parses_contains_equals_and_exclusions() {
    let names = vec!["status".to_string(), "city".to_string()];
    let conditions = parse_filter("status=paid -city:北京", &names).unwrap();
    assert_eq!(conditions.len(), 2);
    assert_eq!(conditions[0].col, 0);
    assert_eq!(conditions[0].op, FilterOp::Equals);
    assert_eq!(conditions[1].op, FilterOp::NotContains);
  }

  #[test]
  fn filter_rejects_an_unknown_column() {
    let names = vec!["status".to_string()];
    let error = parse_filter("amount:10", &names).expect_err("amount is not a column");
    assert!(error.contains("amount"));
  }

  #[test]
  fn filter_matches_every_condition() {
    let names = vec!["id".to_string(), "status".to_string(), "city".to_string()];
    let conditions = parse_filter("status=paid city:海", &names).unwrap();
    let paid = split_line("1,paid,上海", ',');
    let open = split_line("2,open,上海", ',');
    let paid_hangzhou = split_line("3,paid,杭州", ',');
    assert!(row_matches(&paid, &conditions));
    assert!(!row_matches(&open, &conditions));
    assert!(!row_matches(&paid_hangzhou, &conditions));
  }
}
