//! Hand resident pages back to the OS after a whole-file pass.
//!
//! A search counts hits by scanning the entire file through the tab's mapping,
//! so every page of a GB file is resident once the scan ends. Windows has no
//! reason to trim a working set while memory is plentiful, and the mapping lives
//! as long as the tab does, so the pages stay in the process until it exits —
//! the reader sees "搜完一次，内存就再也降不下来".
//!
//! Dropping them costs one call and buys the pages back from standby on the next
//! scroll (a soft fault each, no disk read), which is why it is safe to do right
//! after the scan rather than on a timer.

/// Drop resident pages that are not being touched right now.
///
/// Only the working set shrinks: private commit is untouched, and the next read
/// faults the same file pages back in. No-op off Windows, where this app has
/// never been exercised anyway.
#[cfg(windows)]
pub fn trim_working_set() {
  use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
  use windows::Win32::System::Threading::GetCurrentProcess;

  // SAFETY: `GetCurrentProcess` returns a pseudo-handle that is always valid for
  // this process, and losing pages here cannot fail in a way the reader would
  // need to know about — the search result is already computed.
  unsafe {
    let _ = EmptyWorkingSet(GetCurrentProcess());
  }
}

#[cfg(not(windows))]
pub fn trim_working_set() {}
