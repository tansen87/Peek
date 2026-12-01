//! Workspace state that survives a restart: which files were open, where each
//! was, the marks, the encoding and the recent list.
//!
//! Deliberately a tiny line-based format rather than `serde`: the file holds a
//! handful of paths, and the project keeps its dependency list small. Unknown
//! keys and malformed lines are ignored, so an older or hand-edited file cannot
//! stop the app from starting.

use std::path::{Path, PathBuf};

const VERSION: &str = "peek-session 1";
const MAX_RECENT: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabSnapshot {
  pub path: PathBuf,
  pub encoding: String,
  /// 1-based line the view was standing on.
  pub line: usize,
  pub marks: Vec<usize>,
  /// True when the tab was showing the table.
  pub table: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspaceSnapshot {
  pub tabs: Vec<TabSnapshot>,
  pub active: usize,
  pub recent: Vec<PathBuf>,
}

impl WorkspaceSnapshot {
  pub fn encode(&self) -> String {
    let mut out = String::new();
    out.push_str(VERSION);
    out.push('\n');
    out.push_str(&format!("active={}\n", self.active));
    for path in &self.recent {
      if let Some(text) = path.to_str() {
        if !text.contains(['\t', '\n']) {
          out.push_str(&format!("recent={text}\n"));
        }
      }
    }
    for tab in &self.tabs {
      let Some(path) = tab.path.to_str() else { continue };
      if path.contains(['\t', '\n']) {
        continue;
      }
      let marks = tab
        .marks
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(",");
      out.push_str(&format!(
        "tab={path}\t{}\t{}\t{marks}\t{}\n",
        tab.encoding,
        tab.line,
        if tab.table { "table" } else { "text" }
      ));
    }
    out
  }

  pub fn decode(text: &str) -> Self {
    let mut snapshot = WorkspaceSnapshot::default();
    for line in text.lines() {
      if line == VERSION {
        continue;
      }
      if let Some(value) = line.strip_prefix("active=") {
        snapshot.active = value.trim().parse().unwrap_or(0);
      } else if let Some(value) = line.strip_prefix("recent=") {
        if let Some(path) = non_empty_path(value) {
          snapshot.recent.push(path);
        }
      } else if let Some(value) = line.strip_prefix("tab=") {
        let fields: Vec<&str> = value.split('\t').collect();
        if fields.len() < 5 {
          continue;
        }
        let Some(path) = non_empty_path(fields[0]) else {
          continue;
        };
        let line_number = fields[2].trim().parse().unwrap_or(1).max(1);
        let marks = fields[3]
          .split(',')
          .filter_map(|mark| mark.trim().parse::<usize>().ok())
          .filter(|mark| *mark > 0)
          .collect();
        snapshot.tabs.push(TabSnapshot {
          path,
          encoding: fields[1].to_string(),
          line: line_number,
          marks,
          table: fields[4].trim() == "table",
        });
      }
    }
    snapshot.recent.dedup();
    snapshot.recent.truncate(MAX_RECENT);
    if snapshot.active >= snapshot.tabs.len() {
      snapshot.active = snapshot.tabs.len().saturating_sub(1);
    }
    snapshot
  }

  /// Add a path to the front of the recent list, moving it up if it was there.
  pub fn remember(&mut self, path: &Path) {
    self.recent.retain(|candidate| candidate != path);
    self.recent.insert(0, path.to_path_buf());
    self.recent.truncate(MAX_RECENT);
  }
}

fn non_empty_path(text: &str) -> Option<PathBuf> {
  let text = text.trim();
  if text.is_empty() {
    None
  } else {
    Some(PathBuf::from(text))
  }
}

/// `%APPDATA%\peek\session` on Windows; an XDG-ish fallback elsewhere.
pub fn storage_path() -> Option<PathBuf> {
  let base = std::env::var_os("APPDATA")
    .map(PathBuf::from)
    .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
    .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
  Some(base.join("peek").join("session"))
}

/// Read the last workspace. Any failure is "no session", never an error dialog.
pub fn load() -> Option<WorkspaceSnapshot> {
  let path = storage_path()?;
  let text = std::fs::read_to_string(path).ok()?;
  let snapshot = WorkspaceSnapshot::decode(&text);
  (!snapshot.tabs.is_empty() || !snapshot.recent.is_empty()).then_some(snapshot)
}

/// Write the workspace. Best effort: a failing disk must not block quitting.
pub fn save(snapshot: &WorkspaceSnapshot) {
  let Some(path) = storage_path() else { return };
  if let Some(dir) = path.parent() {
    let _ = std::fs::create_dir_all(dir);
  }
  let _ = std::fs::write(path, snapshot.encode());
}

#[cfg(test)]
mod tests {
  use super::*;

  fn snapshot() -> WorkspaceSnapshot {
    WorkspaceSnapshot {
      tabs: vec![TabSnapshot {
        path: PathBuf::from(r"D:\logs\orders.csv"),
        encoding: "GBK".to_string(),
        line: 1204551,
        marks: vec![3, 1204551],
        table: true,
      }],
      active: 0,
      recent: vec![PathBuf::from(r"D:\logs\orders.csv"), PathBuf::from(r"D:\logs\app.log")],
    }
  }

  #[test]
  fn snapshot_round_trips_through_text() {
    let original = snapshot();
    let decoded = WorkspaceSnapshot::decode(&original.encode());
    assert_eq!(decoded, original);
  }

  #[test]
  fn malformed_lines_are_ignored() {
    let text = "peek-session 1\nactive=wrong\ntab=only-one-field\nrecent=\n";
    let decoded = WorkspaceSnapshot::decode(text);
    assert!(decoded.tabs.is_empty());
    assert!(decoded.recent.is_empty());
    assert_eq!(decoded.active, 0);
  }

  #[test]
  fn active_is_clamped_to_the_tab_list() {
    let text = "peek-session 1\nactive=9\ntab=a\tUTF-8\t1\t\ttext\n";
    let decoded = WorkspaceSnapshot::decode(text);
    assert_eq!(decoded.tabs.len(), 1);
    assert_eq!(decoded.active, 0);
  }

  #[test]
  fn remember_moves_to_the_front_and_caps() {
    let mut state = WorkspaceSnapshot::default();
    for i in 0..10 {
      state.remember(Path::new(&format!("file{i}.csv")));
    }
    assert_eq!(state.recent.len(), MAX_RECENT);
    assert_eq!(state.recent[0], PathBuf::from("file9.csv"));
    state.remember(Path::new("file5.csv"));
    assert_eq!(state.recent[0], PathBuf::from("file5.csv"));
    assert_eq!(state.recent.len(), MAX_RECENT);
  }
}
