//! Check, download and verify application updates.
//!
//! GitHub Releases carries a Tauri-style `latest.json` manifest next to the
//! signed NSIS installer. The manifest names one URL + one minisign signature
//! per platform; this module fetches it, compares the version with the running
//! build, streams the installer to disk and verifies it before the UI is
//! allowed to start it.
//!
//! Nothing here touches GPUI: `check` and `download` block on the network, so
//! the UI calls them from `background_executor` (AGENTS §4.3). The transport is
//! a trait so tests never need a network.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{anyhow, Context as _, Result};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;

/// minisign public key of the release key.
///
/// Generated with the minisign CLI (0.12) on 2026-12-05. The matching secret
/// key lives in `%USERPROFILE%\.peek\release\peek-minisign.key` and must be
/// copied into the repository secret `PEEK_MINISIGN_KEY`; it is never committed.
/// The constant is compiled in on purpose: a settings field or environment
/// variable would let a modified config accept an arbitrary installer.
pub const UPDATE_PUBKEY: &str = "RWSVY+Uqe5JpMpcFrr/G+U2EdH8Skiu4Z7PUU2Icj3r01+A+AizHL6Yd";

/// Manifest endpoints, tried in order until one answers.
///
/// GitHub's `releases/latest/download/...` follows the newest published
/// release, so the URL itself never has to be bumped.
pub const UPDATE_ENDPOINTS: [&str; 1] =
  ["https://github.com/tansen87/Peek/releases/latest/download/latest.json"];

/// End-to-end timeout for fetching the manifest. Small on purpose: a slow check
/// must not leave the update panel spinning.
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(8);

/// Connection timeout for the installer download; the transfer itself has no
/// end-to-end limit because a slow link is not a hung request.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// How long the download may wait for response headers before giving up.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);

/// The version compiled into this build; shown in the panel and compared with
/// the manifest.
pub fn running_version() -> &'static str {
  env!("CARGO_PKG_VERSION")
}

/// The `platforms` key for the running build.
///
/// Only Windows is packaged for now (AGENTS §1), so anything else is
/// `unsupported`: the release has no artifact and the panel says so instead of
/// pretending the app is up to date.
pub fn current_target() -> &'static str {
  if cfg!(target_os = "windows") && cfg!(target_arch = "x86_64") {
    "windows-x86_64"
  } else {
    "unsupported"
  }
}

/// One platform's download entry in `latest.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct PlatformEntry {
  pub url: String,
  /// minisign signature over the installer bytes. Empty is rejected.
  #[serde(default)]
  pub signature: String,
}

/// The parsed `latest.json`.
///
/// `version` stays optional so a missing field becomes a readable "manifest has
/// no version" instead of an opaque serde error.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
  pub version: Option<String>,
  #[serde(default)]
  pub notes: String,
  #[serde(default)]
  pub pub_date: Option<String>,
  #[serde(default)]
  pub platforms: BTreeMap<String, PlatformEntry>,
}

/// The validated result the UI consumes. Versions and paths are stored, never
/// finished sentences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
  pub version: Version,
  pub notes: String,
  pub pub_date: Option<String>,
  pub url: String,
  pub signature: String,
}

/// The outcome of comparing a manifest with the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateStatus {
  UpToDate,
  Available(UpdateInfo),
  /// The release has no entry for this platform. Deliberately **not**
  /// `UpToDate`: one means the release forgot the platform, the other means the
  /// user really is current.
  NoPackageForPlatform,
}

/// Whether `candidate` is a newer release than `current`.
///
/// semver ordering, not string comparison: `0.10.0` is newer than `0.9.9`, and
/// a pre-release is older than its release.
pub fn is_newer(current: &Version, candidate: &Version) -> bool {
  candidate > current
}

impl Manifest {
  pub fn parse(bytes: &[u8]) -> Result<Self> {
    serde_json::from_slice(bytes).context("update manifest is not valid JSON")
  }

  /// Validate the entry for `target` and turn it into the UI-facing DTO.
  pub fn for_target(&self, target: &str) -> Result<UpdateInfo> {
    let raw = self
      .version
      .as_deref()
      .ok_or_else(|| anyhow!("update manifest has no version"))?;
    let version = Version::parse(raw.trim())
      .map_err(|_| anyhow!("update manifest version is not semver: {raw}"))?;

    let entry = self
      .platforms
      .get(target)
      .ok_or_else(|| anyhow!("update manifest has no entry for target {target}"))?;

    if !entry.url.to_ascii_lowercase().starts_with("https://") {
      return Err(anyhow!("update URL must use https: {}", entry.url));
    }
    if entry.signature.trim().is_empty() {
      return Err(anyhow!("update signature is empty"));
    }

    Ok(UpdateInfo {
      version,
      notes: self.notes.clone(),
      pub_date: self.pub_date.clone(),
      url: entry.url.clone(),
      signature: entry.signature.clone(),
    })
  }

  /// Compare the manifest for `target` with the running `current` version.
  pub fn evaluate(&self, target: &str, current: &str) -> Result<UpdateStatus> {
    let current = Version::parse(current.trim())
      .map_err(|_| anyhow!("the running version is not semver: {current}"))?;
    if self.platforms.get(target).is_none() {
      return Ok(UpdateStatus::NoPackageForPlatform);
    }
    let info = self.for_target(target)?;
    if is_newer(&current, &info.version) {
      Ok(UpdateStatus::Available(info))
    } else {
      Ok(UpdateStatus::UpToDate)
    }
  }
}

/// A streaming response plus its declared length, when the server sent one.
pub struct DownloadStream {
  pub reader: Box<dyn Read>,
  /// `Content-Length`; `None` when the server uses chunked encoding.
  pub total: Option<u64>,
}

/// The HTTP surface [`UpdateService`] needs, so tests run without a network.
pub trait UpdateTransport {
  /// GET a small resource (the manifest) fully into memory.
  fn fetch(&self, url: &str) -> Result<Vec<u8>>;

  /// GET a large resource as a stream, so the installer is never held in memory.
  fn stream(&self, url: &str) -> Result<DownloadStream>;
}

/// Production transport: ureq 3 with rustls / webpki-roots.
struct UreqTransport {
  manifest: ureq::Agent,
  installer: ureq::Agent,
}

impl UreqTransport {
  fn new() -> Self {
    // The OS trust store, not the bundled WebPKI roots: users behind a
    // corporate TLS-inspecting proxy would otherwise see every check fail with
    // `UnknownIssuer`, even though the browser trusts the same certificate.
    let tls = ureq::tls::TlsConfig::builder()
      .root_certs(ureq::tls::RootCerts::PlatformVerifier)
      .build();
    let manifest = ureq::Agent::config_builder()
      .timeout_global(Some(MANIFEST_TIMEOUT))
      .tls_config(tls.clone())
      .build()
      .into();
    let installer = ureq::Agent::config_builder()
      .timeout_connect(Some(CONNECT_TIMEOUT))
      .timeout_per_call(Some(RESPONSE_TIMEOUT))
      .tls_config(tls)
      .build()
      .into();
    Self {
      manifest,
      installer,
    }
  }
}

impl UpdateTransport for UreqTransport {
  fn fetch(&self, url: &str) -> Result<Vec<u8>> {
    let mut response = self.manifest.get(url).call().map_err(|err| match err {
      // A repository that has no release yet: the panel says so in words
      // instead of leaking "http status: 404".
      ureq::Error::StatusCode(404) => anyhow!("还没有发布可用的更新"),
      other => anyhow!("无法获取更新清单：{other}"),
    })?;
    response
      .body_mut()
      .read_to_vec()
      .map_err(|err| anyhow!("无法读取更新清单：{err}"))
  }

  fn stream(&self, url: &str) -> Result<DownloadStream> {
    let response = self.installer.get(url).call().map_err(|err| match err {
      ureq::Error::StatusCode(404) => anyhow!("安装包不存在或已被撤下"),
      other => anyhow!("无法下载安装包：{other}"),
    })?;
    let total = response
      .headers()
      .get("content-length")
      .and_then(|value| value.to_str().ok())
      .and_then(|value| value.parse::<u64>().ok());
    let (_, body) = response.into_parts();
    Ok(DownloadStream {
      reader: Box::new(body.into_reader()),
      total,
    })
  }
}

/// A downloaded and verified installer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Downloaded {
  pub path: PathBuf,
  pub bytes: u64,
}

/// Bytes written so far and the total from `Content-Length` (absent when
/// unknown). Reported once per 64 KiB chunk; the UI samples the latest value on
/// a 100 ms heartbeat instead of repainting per chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
  pub got: u64,
  pub total: Option<u64>,
}

/// How a download ended. Cancellation is a normal outcome, not an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadOutcome {
  Completed(Downloaded),
  Cancelled,
}

/// Check, download and verify updates.
///
/// `check` and `download` are blocking; the UI calls them from
/// `background_executor`, never on the GPUI thread (AGENTS §4.3).
pub struct UpdateService {
  transport: Box<dyn UpdateTransport>,
  endpoints: Vec<String>,
  target: String,
  current: String,
  pubkey: String,
}

impl UpdateService {
  pub fn new() -> Self {
    Self {
      transport: Box::new(UreqTransport::new()),
      endpoints: UPDATE_ENDPOINTS
        .iter()
        .map(|url| (*url).to_string())
        .collect(),
      target: current_target().to_string(),
      current: running_version().to_string(),
      pubkey: UPDATE_PUBKEY.to_string(),
    }
  }

  /// Fetch the manifest and compare it with the running version.
  pub fn check(&self) -> Result<UpdateStatus> {
    let manifest = self.fetch_manifest()?;
    manifest.evaluate(&self.target, &self.current)
  }

  /// Try each endpoint in order; the first usable answer wins.
  fn fetch_manifest(&self) -> Result<Manifest> {
    let mut last_error: Option<anyhow::Error> = None;

    for endpoint in &self.endpoints {
      if !endpoint.to_ascii_lowercase().starts_with("https://") {
        last_error = Some(anyhow!("update manifest URL must use https: {endpoint}"));
        continue;
      }

      match self.transport.fetch(endpoint) {
        Ok(bytes) => match Manifest::parse(&bytes) {
          Ok(manifest) => return Ok(manifest),
          Err(err) => last_error = Some(err),
        },
        Err(err) => last_error = Some(err),
      }
    }

    Err(last_error.unwrap_or_else(|| anyhow!("no update endpoint is configured")))
  }

  /// Download the installer into the staging directory and verify its signature.
  pub fn download(&self, info: &UpdateInfo) -> Result<Downloaded> {
    let dir = staging_dir()?;
    self.download_into(info, &dir)
  }

  /// [`Self::download`] with an explicit directory, for tests and callers that
  /// do not want to write into `%LOCALAPPDATA%`.
  pub fn download_into(&self, info: &UpdateInfo, dir: &Path) -> Result<Downloaded> {
    let cancel = AtomicBool::new(false);
    match self.download_with_progress(info, dir, &cancel, &mut |_| {})? {
      DownloadOutcome::Completed(downloaded) => Ok(downloaded),
      // Unreachable: the flag above is local and never set.
      DownloadOutcome::Cancelled => Err(anyhow!("download cancelled")),
    }
  }

  /// Stream the installer to disk, reporting progress and honouring `cancel`.
  ///
  /// Cancellation is checked at chunk boundaries; a cancelled or rejected
  /// download never leaves a partial file behind.
  pub fn download_with_progress(
    &self,
    info: &UpdateInfo,
    dir: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
  ) -> Result<DownloadOutcome> {
    fs::create_dir_all(dir)
      .with_context(|| format!("cannot create the update cache {}", dir.display()))?;

    let name = installer_name(&info.url, &info.version);
    let path = dir.join(&name);
    let partial = dir.join(format!("{name}.part"));

    let DownloadStream { mut reader, total } = self.transport.stream(&info.url)?;
    let mut file = File::create(&partial)
      .with_context(|| format!("cannot write {}", partial.display()))?;

    let mut buffer = [0u8; 64 * 1024];
    let mut got: u64 = 0;
    loop {
      if cancel.load(Ordering::Relaxed) {
        drop(file);
        let _ = fs::remove_file(&partial);
        return Ok(DownloadOutcome::Cancelled);
      }

      let read = match reader.read(&mut buffer) {
        Ok(0) => break,
        Ok(read) => read,
        Err(err) => {
          drop(file);
          let _ = fs::remove_file(&partial);
          return Err(anyhow!("下载失败：{err}"));
        }
      };

      if let Err(err) = file.write_all(&buffer[..read]) {
        drop(file);
        let _ = fs::remove_file(&partial);
        return Err(err).with_context(|| format!("cannot write {}", partial.display()));
      }

      got += read as u64;
      on_progress(DownloadProgress { got, total });
    }
    // Close the writer before reading the file back for verification.
    drop(file);

    if let Err(err) = verify_file_with(&self.pubkey, &partial, &info.signature) {
      // A package that fails verification must not stay on disk.
      let _ = fs::remove_file(&partial);
      return Err(err);
    }

    fs::rename(&partial, &path).map_err(|err| {
      let _ = fs::remove_file(&partial);
      anyhow!("cannot finish the download at {}: {err}", path.display())
    })?;

    Ok(DownloadOutcome::Completed(Downloaded { path, bytes: got }))
  }
}

impl Default for UpdateService {
  fn default() -> Self {
    Self::new()
  }
}

/// Where installers are staged: `%LOCALAPPDATA%\Peek\updates`.
///
/// Deliberately **not** `%TEMP%`: a system clean-up tool could delete the file
/// between the download and the user clicking "install". The next launch clears
/// this directory.
pub fn staging_dir() -> Result<PathBuf> {
  let base = std::env::var_os("LOCALAPPDATA")
    .map(PathBuf::from)
    .or_else(|| std::env::var_os("TEMP").map(PathBuf::from))
    .ok_or_else(|| anyhow!("cannot locate a cache directory for updates"))?;
  Ok(base.join("Peek").join("updates"))
}

/// Remove installers staged by an earlier run. Called once at startup.
///
/// Installers must not linger: the next release supersedes them. Failures are
/// logged, never fatal.
pub fn clean_staging_dir() {
  let Ok(dir) = staging_dir() else {
    return;
  };
  match fs::remove_dir_all(&dir) {
    Ok(()) => {}
    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
    Err(err) => log::warn!("无法清理更新缓存目录: {err}"),
  }
}

/// Hand a verified installer to the OS.
///
/// Windows starts the NSIS wizard as-is (no `/S`): a silent install would hide
/// the progress and the install location from the user, and the in-app button
/// already was the confirmation.
pub fn hand_off_installer(path: &Path) -> Result<()> {
  #[cfg(target_os = "windows")]
  {
    Command::new(path)
      .spawn()
      .map_err(|err| anyhow!("无法启动安装程序：{err}"))?;
    Ok(())
  }
  #[cfg(not(target_os = "windows"))]
  {
    Err(anyhow!("只有 Windows 支持自动更新"))
  }
}

/// Verify `path` against the compile-time release key.
fn verify_file_with(public_key: &str, path: &Path, signature: &str) -> Result<()> {
  let key = PublicKey::from_base64(public_key)
    .map_err(|err| anyhow!("更新公钥无效：{err}"))?;
  let signature = Signature::decode(signature)
    .map_err(|err| anyhow!("更新签名格式不正确：{err}"))?;

  let mut verifier = key
    .verify_stream(&signature)
    .map_err(|err| anyhow!("安装包签名校验失败：{err}"))?;

  let mut file = File::open(path)
    .with_context(|| format!("cannot read the downloaded installer {}", path.display()))?;
  let mut buffer = [0u8; 64 * 1024];
  loop {
    let read = file
      .read(&mut buffer)
      .with_context(|| format!("cannot read {}", path.display()))?;
    if read == 0 {
      break;
    }
    verifier.update(&buffer[..read]);
  }

  verifier
    .finalize()
    .map_err(|err| anyhow!("安装包签名校验失败：{err}"))
}

/// File name for the installer, taken from the URL's last segment.
///
/// A name with path separators or a drive prefix would escape the staging
/// directory, so anything suspicious falls back to a neutral name.
fn installer_name(url: &str, version: &Version) -> String {
  let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
  let path = rest.split(['?', '#']).next().unwrap_or(rest);
  let last = match path.split_once('/') {
    Some((_, tail)) => tail.rsplit('/').next().unwrap_or(""),
    None => "",
  };

  if last.is_empty() || last == "." || last == ".." || last.contains('\\') || last.contains(':') {
    return format!("peek-{version}-installer.exe");
  }

  last.to_string()
}

#[cfg(test)]
mod tests {
  use std::io::Cursor;

  use super::*;

  const MANIFEST: &str = r#"{
    "version": "0.2.0",
    "notes": "标题栏更新入口.",
    "pub_date": "2026-12-05T09:20:00Z",
    "platforms": {
      "windows-x86_64": {
        "url": "https://github.com/tansen87/Peek/releases/download/v0.2.0/Peek_0.2.0_x64-setup.exe",
        "signature": "sig"
      }
    }
  }"#;

  /// A throwaway key pair used only by these tests. The secret never leaves the
  /// developer machine; only the public half and one signature are embedded.
  const TEST_PUBKEY: &str = "RWQhV4LjKMP2LAmBDlGeoW1NJeAkf0oCzt3LO+Rl5HHvwhbxYuQrUIM/";
  const TEST_FIXTURE: &[u8] = b"peek update fixture";
  /// The complete `.minisig` file, comments included: that is what CI puts in
  /// `latest.json` and what `Signature::decode` expects.
  const TEST_SIGNATURE: &str = concat!(
    "untrusted comment: signature from minisign secret key\n",
    "RUQhV4LjKMP2LNE+zm69vI+zdieEXc1I33OGAFf+ok5HcSK54aGrK08c0LrILvOAZO04hTY7ZU1qJLsgjfrFrOvcqQPq9RT7CA4=\n",
    "trusted comment: timestamp:1796444918\tfile:fixture.bin\thashed\n",
    "LB5utZBqWj/+W8+33Yj3D571r7iJjgFrJE5iiDn7MAKSnpNV0vEh9uaGebMkvXgLPuA1cq92/JQCehPggG95Ag==\n",
  );

  #[test]
  fn manifest_evaluates_a_newer_release() {
    let manifest = Manifest::parse(MANIFEST.as_bytes()).expect("valid manifest");
    let status = manifest
      .evaluate("windows-x86_64", "0.1.0")
      .expect("evaluation");
    let UpdateStatus::Available(info) = status else {
      panic!("expected an available update, got {status:?}");
    };
    assert_eq!(info.version, Version::new(0, 2, 0));
    assert_eq!(info.notes, "标题栏更新入口.");
    assert!(info.url.starts_with("https://"));
  }

  #[test]
  fn manifest_reports_up_to_date_and_missing_platform() {
    let manifest = Manifest::parse(MANIFEST.as_bytes()).expect("valid manifest");
    assert_eq!(
      manifest.evaluate("windows-x86_64", "0.2.0").unwrap(),
      UpdateStatus::UpToDate
    );
    assert_eq!(
      manifest.evaluate("linux-x86_64", "0.1.0").unwrap(),
      UpdateStatus::NoPackageForPlatform
    );
  }

  #[test]
  fn manifest_rejects_insecure_and_unsigned_entries() {
    let http = MANIFEST.replace("https://", "http://");
    let manifest = Manifest::parse(http.as_bytes()).unwrap();
    assert!(manifest.for_target("windows-x86_64").is_err());

    let unsigned = MANIFEST.replace("\"sig\"", "\"\"");
    let manifest = Manifest::parse(unsigned.as_bytes()).unwrap();
    assert!(manifest.for_target("windows-x86_64").is_err());
  }

  #[test]
  fn manifest_rejects_a_non_semver_version() {
    let manifest = Manifest::parse(MANIFEST.replace("0.2.0", "0.2").as_bytes()).unwrap();
    assert!(manifest.for_target("windows-x86_64").is_err());
  }

  #[test]
  fn semver_ordering_beats_string_ordering() {
    assert!(is_newer(
      &Version::new(0, 9, 9),
      &Version::new(0, 10, 0)
    ));
    assert!(!is_newer(
      &Version::new(0, 2, 0),
      &Version::parse("0.2.0-beta.1").unwrap()
    ));
  }

  #[test]
  fn installer_name_strips_the_url_and_rejects_escapes() {
    let version = Version::new(0, 2, 0);
    assert_eq!(
      installer_name(
        "https://github.com/tansen87/Peek/releases/download/v0.2.0/Peek_0.2.0_x64-setup.exe",
        &version
      ),
      "Peek_0.2.0_x64-setup.exe"
    );
    assert_eq!(
      installer_name("https://example.com/../evil.exe", &version),
      "evil.exe"
    );
    assert_eq!(
      installer_name("https://example.com", &version),
      "peek-0.2.0-installer.exe"
    );
  }

  #[test]
  fn signature_verification_accepts_the_fixture_and_rejects_changes() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good.bin");
    std::fs::write(&good, TEST_FIXTURE).unwrap();
    verify_file_with(TEST_PUBKEY, &good, TEST_SIGNATURE).expect("fixture verifies");

    let bad = dir.path().join("bad.bin");
    std::fs::write(&bad, b"tampered").unwrap();
    assert!(verify_file_with(TEST_PUBKEY, &bad, TEST_SIGNATURE).is_err());
  }

  /// A transport that hands out fixed bytes, so the download path (including
  /// cancellation and verification) runs without a network.
  struct FixedTransport {
    manifest: Vec<u8>,
    installer: Vec<u8>,
  }

  impl UpdateTransport for FixedTransport {
    fn fetch(&self, _url: &str) -> Result<Vec<u8>> {
      Ok(self.manifest.clone())
    }

    fn stream(&self, _url: &str) -> Result<DownloadStream> {
      Ok(DownloadStream {
        reader: Box::new(Cursor::new(self.installer.clone())),
        total: Some(self.installer.len() as u64),
      })
    }
  }

  fn service_with(transport: FixedTransport) -> UpdateService {
    UpdateService {
      transport: Box::new(transport),
      endpoints: vec!["https://example.com/latest.json".to_string()],
      target: "windows-x86_64".to_string(),
      current: "0.1.0".to_string(),
      pubkey: TEST_PUBKEY.to_string(),
    }
  }

  #[test]
  fn check_and_download_run_end_to_end_against_a_fake_transport() {
    let transport = FixedTransport {
      manifest: MANIFEST.as_bytes().to_vec(),
      installer: TEST_FIXTURE.to_vec(),
    };
    let service = service_with(transport);
    let UpdateStatus::Available(info) = service.check().expect("a newer release") else {
      panic!("expected an update");
    };
    // The manifest's signature is a placeholder, so verification must reject it
    // before anything is left behind.
    let dir = tempfile::tempdir().unwrap();
    let err = service.download_into(&info, dir.path()).unwrap_err();
    assert!(format!("{err:#}").contains("签名"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
  }

  #[test]
  fn a_verified_download_lands_in_the_staging_directory() {
    let manifest = serde_json::json!({
      "version": "0.2.0",
      "notes": "",
      "platforms": {
        "windows-x86_64": {
          "url": "https://example.com/Peek_0.2.0_x64-setup.exe",
          "signature": TEST_SIGNATURE,
        }
      }
    })
    .to_string();
    let service = service_with(FixedTransport {
      manifest: manifest.into_bytes(),
      installer: TEST_FIXTURE.to_vec(),
    });
    let UpdateStatus::Available(info) = service.check().unwrap() else {
      panic!("expected an update");
    };
    let dir = tempfile::tempdir().unwrap();
    let outcome = service
      .download_with_progress(&info, dir.path(), &AtomicBool::new(false), &mut |_| {})
      .unwrap();
    let DownloadOutcome::Completed(downloaded) = outcome else {
      panic!("expected a completed download");
    };
    assert_eq!(downloaded.bytes, TEST_FIXTURE.len() as u64);
    assert_eq!(std::fs::read(&downloaded.path).unwrap(), TEST_FIXTURE);
    assert!(downloaded.path.ends_with("Peek_0.2.0_x64-setup.exe"));
  }

  #[test]
  fn a_cancelled_download_removes_the_partial_file() {
    let transport = FixedTransport {
      manifest: MANIFEST.as_bytes().to_vec(),
      installer: TEST_FIXTURE.to_vec(),
    };
    let service = service_with(transport);
    let UpdateStatus::Available(info) = service.check().unwrap() else {
      panic!("expected an update");
    };
    let dir = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(true);
    let outcome = service
      .download_with_progress(&info, dir.path(), &cancel, &mut |_| {})
      .unwrap();
    assert_eq!(outcome, DownloadOutcome::Cancelled);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
  }
}
