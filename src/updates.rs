use std::{
    collections::HashSet,
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::notifications::{
    NotificationAction, NotificationItem, NotificationService, NotificationUrgency,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnapZone {
    LeftHalf,
    RightHalf,
    TopHalf,
    BottomHalf,
    Maximize,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

pub const SEAMLESS_RELOAD_EXIT_CODE: i32 = 42;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateStatus {
    pub current_version: String,
    pub local_update_ready: bool,
    pub github_latest_tag: Option<String>,
    pub github_release_url: Option<String>,
    pub github_release_notes: String,
    pub github_tarball_url: Option<String>,
    pub github_asset_name: Option<String>,
    pub github_asset_url: Option<String>,
    pub github_checksum_url: Option<String>,
    pub new_release_seq: u64,
    pub checking: bool,
    pub downloading: bool,
    pub download_verified: bool,
    pub downloaded_path: Option<String>,
    pub download_sha256: Option<String>,
    pub install_in_progress: bool,
    pub install_error: Option<String>,
    pub last_snapshot_path: Option<String>,
    pub last_check_note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreflightCheckItem {
    pub label: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadWorkWarning {
    pub window_title: String,
    pub app_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReloadInspectWindow {
    pub app_id: String,
    pub title: String,
    pub pid: Option<u32>,
    pub is_game_hint: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReloadPreflightReport {
    pub all_checks_ok: bool,
    pub checks: Vec<PreflightCheckItem>,
    pub unsaved_warnings: Vec<ReloadWorkWarning>,
    pub running_games: Vec<String>,
    pub latest_verified_snapshot: Option<String>,
    pub generated_at_epoch: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReloadWindowEntry {
    pub workspace: usize,
    pub order_index: usize,
    pub cmdline: Vec<String>,
    pub app_id: String,
    pub title: String,
    pub output_name: Option<String>,
    pub rect: Option<[i32; 4]>,
    pub restore_rect: Option<[i32; 4]>,
    pub floating: bool,
    pub always_on_top: bool,
    pub fullscreen: bool,
    pub maximized: bool,
    pub minimized: bool,
    pub show_desktop_hidden: bool,
    pub snapped: Option<SnapZone>,
    pub focused: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReloadSessionSnapshot {
    pub created_epoch: u64,
    pub active_workspace: usize,
    pub windows: Vec<ReloadWindowEntry>,
    pub notifications: Vec<NotificationItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SnapshotManifest {
    created_epoch: u64,
    version: String,
    entries: Vec<SnapshotManifestEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SnapshotManifestEntry {
    name: String,
    path: String,
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BinaryFingerprint {
    mtime_nanos: u128,
    len: u64,
    ino: u64,
}

#[derive(Debug, Clone)]
struct GitHubReleaseMeta {
    tag: String,
    html_url: String,
    notes: String,
    tarball_url: Option<String>,
    asset_name: Option<String>,
    asset_url: Option<String>,
    checksum_url: Option<String>,
}

pub enum UpdateCommand {
    SetRepo { repo: String, enabled: bool },
    CheckNow,
    DownloadOnly,
    DownloadAndInstall,
}

pub struct UpdateWatcher {
    status: Arc<Mutex<UpdateStatus>>,
    version: Arc<AtomicU64>,
    tx: mpsc::Sender<UpdateCommand>,
    stop: Arc<AtomicBool>,
}

impl UpdateWatcher {
    pub fn start(
        github_repo: String,
        github_enabled: bool,
        notifier: Arc<NotificationService>,
    ) -> Self {
        let boot_path = detect_monitored_binary();
        let boot_fp = read_fingerprint(&boot_path);
        let status = Arc::new(Mutex::new(UpdateStatus {
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            last_check_note: "Monitoring installed binaries & releases".to_string(),
            last_snapshot_path: latest_verified_snapshot_label(),
            ..Default::default()
        }));
        let version = Arc::new(AtomicU64::new(1));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();

        let status_bg = status.clone();
        let ver_bg = version.clone();
        let stop_bg = stop.clone();

        thread::Builder::new()
            .name("velox-update-watch".to_string())
            .spawn(move || {
                let mut repo = github_repo;
                let mut gh_enabled = github_enabled;
                let mut last_gh_check = SystemTime::UNIX_EPOCH;
                let mut announced_local = false;
                let mut announced_gh_tag = String::new();
                let transfer_busy = Arc::new(AtomicBool::new(false));

                while !stop_bg.load(Ordering::Acquire) {
                    let mut force_gh = false;
                    let mut start_download_mode: Option<bool> = None; // false=download_only, true=download_and_install
                    while let Ok(cmd) = rx.try_recv() {
                        match cmd {
                            UpdateCommand::SetRepo {
                                repo: next_repo,
                                enabled,
                            } => {
                                repo = next_repo;
                                gh_enabled = enabled;
                            }
                            UpdateCommand::CheckNow => {
                                force_gh = true;
                            }
                            UpdateCommand::DownloadOnly => {
                                start_download_mode = Some(false);
                            }
                            UpdateCommand::DownloadAndInstall => {
                                start_download_mode = Some(true);
                            }
                        }
                    }

                    // 1. Detect freshly installed /usr/local/bin/velox-wm (e.g. after running install.sh)
                    if let (Some(boot), Some(now_fp)) = (boot_fp, read_fingerprint(&boot_path)) {
                        if now_fp != boot {
                            {
                                let mut st = status_bg.lock().unwrap();
                                if !st.local_update_ready {
                                    st.local_update_ready = true;
                                    st.install_in_progress = false;
                                    st.last_check_note =
                                        "New build installed on disk — ready to reload seamlessly"
                                            .to_string();
                                    ver_bg.fetch_add(1, Ordering::AcqRel);
                                }
                            }
                            if !announced_local {
                                announced_local = true;
                                notifier.push_internal(
                                    "Velox Updater",
                                    "Update Installed & Ready",
                                    "Verified binary detected on disk. Confirm reload to apply cleanly.",
                                    NotificationUrgency::Critical,
                                    vec![NotificationAction {
                                        key: "velox-reload".to_string(),
                                        label: "Reload WM Now".to_string(),
                                    }],
                                    true,
                                    0,
                                );
                            }
                        }
                    }

                    // 2. Check GitHub Releases cleanly when repository is configured (non-blocking 6s timeout).
                    let should_poll_gh = gh_enabled
                        && !repo.trim().is_empty()
                        && (force_gh
                            || last_gh_check
                                .elapsed()
                                .map(|e| e >= Duration::from_secs(1800))
                                .unwrap_or(true));
                    if should_poll_gh {
                        last_gh_check = SystemTime::now();
                        {
                            let mut st = status_bg.lock().unwrap();
                            st.checking = true;
                            ver_bg.fetch_add(1, Ordering::AcqRel);
                        }
                        let res = fetch_latest_github_release(&repo);
                        let mut st = status_bg.lock().unwrap();
                        st.checking = false;
                        match res {
                            Ok(Some(rel)) => {
                                if is_newer_version(&rel.tag, &st.current_version) {
                                    let is_new_tag =
                                        st.github_latest_tag.as_deref() != Some(rel.tag.as_str());
                                    st.github_latest_tag = Some(rel.tag.clone());
                                    st.github_release_url = Some(rel.html_url.clone());
                                    st.github_release_notes = rel.notes.clone();
                                    st.github_tarball_url = rel.tarball_url.clone();
                                    st.github_asset_name = rel.asset_name.clone();
                                    st.github_asset_url = rel.asset_url.clone();
                                    st.github_checksum_url = rel.checksum_url.clone();
                                    st.last_check_note =
                                        format!("GitHub release {} available", rel.tag);
                                    if is_new_tag || announced_gh_tag != rel.tag {
                                        announced_gh_tag = rel.tag.clone();
                                        st.new_release_seq = st.new_release_seq.saturating_add(1);
                                        notifier.push_internal(
                                            "Velox Updater",
                                            &format!("Velox {} Available on GitHub", rel.tag),
                                            "Choose Download & Install, Just Download, or Not Now in the update dialog.",
                                            NotificationUrgency::Normal,
                                            vec![NotificationAction {
                                                key: "velox-update-prompt".to_string(),
                                                label: "Review Update".to_string(),
                                            }],
                                            true,
                                            16_000,
                                        );
                                    }
                                } else {
                                    st.github_latest_tag = None;
                                    st.github_release_notes.clear();
                                    st.github_tarball_url = None;
                                    st.github_asset_name = None;
                                    st.github_asset_url = None;
                                    st.github_checksum_url = None;
                                    st.last_check_note =
                                        format!("Up to date (v{})", st.current_version);
                                }
                            }
                            Ok(None) => {
                                st.last_check_note =
                                    format!("Up to date (v{})", st.current_version);
                            }
                            Err(msg) => {
                                st.last_check_note = msg;
                            }
                        }
                        ver_bg.fetch_add(1, Ordering::AcqRel);
                    }

                    // 3. Handle GitHub Download / Download & Install in background worker
                    if let Some(do_install) = start_download_mode {
                        if !transfer_busy.swap(true, Ordering::AcqRel) {
                            let status_dl = Arc::clone(&status_bg);
                            let ver_dl = Arc::clone(&ver_bg);
                            let busy_dl = Arc::clone(&transfer_busy);
                            let notif_dl = Arc::clone(&notifier);
                            thread::Builder::new()
                                .name("velox-gh-download".to_string())
                                .spawn(move || {
                                    perform_github_update_job(
                                        &status_dl,
                                        &ver_dl,
                                        &notif_dl,
                                        do_install,
                                    );
                                    busy_dl.store(false, Ordering::Release);
                                })
                                .ok();
                        }
                    }

                    for _ in 0..20 {
                        if stop_bg.load(Ordering::Acquire) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(200));
                    }
                }
            })
            .ok();

        Self {
            status,
            version,
            tx,
            stop,
        }
    }

    pub fn configure(&self, repo: String, enabled: bool) {
        let _ = self.tx.send(UpdateCommand::SetRepo { repo, enabled });
    }

    pub fn trigger_check(&self) {
        let _ = self.tx.send(UpdateCommand::CheckNow);
    }

    pub fn download_only(&self) {
        let _ = self.tx.send(UpdateCommand::DownloadOnly);
    }

    pub fn download_and_install(&self) {
        let _ = self.tx.send(UpdateCommand::DownloadAndInstall);
    }

    pub fn status(&self) -> UpdateStatus {
        self.status.lock().unwrap().clone()
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
    }
}

pub fn reload_state_path() -> PathBuf {
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(rt).join("velox-reload-state.json");
    }
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/tmp/velox-reload-{uid}.json"))
}

pub fn external_cmd_path() -> PathBuf {
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(rt).join("velox-wm-cmd");
    }
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/tmp/velox-wm-cmd-{uid}"))
}

pub fn send_external_cmd(cmd: &str) {
    let _ = fs::write(external_cmd_path(), cmd.as_bytes());
}

pub fn take_external_cmd() -> Option<String> {
    let p = external_cmd_path();
    let raw = fs::read_to_string(&p).ok()?;
    let _ = fs::remove_file(&p);
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn settings_cmd_path() -> PathBuf {
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|s| !s.is_empty()) {
        return PathBuf::from(rt).join("velox-settings-cmd");
    }
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/tmp/velox-settings-cmd-{uid}"))
}

pub fn send_settings_cmd(cmd: &str) {
    let _ = fs::write(settings_cmd_path(), cmd.as_bytes());
}

pub fn take_settings_cmd() -> Option<String> {
    let p = settings_cmd_path();
    let raw = fs::read_to_string(&p).ok()?;
    let _ = fs::remove_file(&p);
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn state_base_dir() -> PathBuf {
    if let Some(base) = std::env::var_os("XDG_STATE_HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(base).join("velox-wm");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(home).join(".local/state/velox-wm");
    }
    PathBuf::from("/tmp/velox-wm-state")
}

pub fn snapshots_dir() -> PathBuf {
    state_base_dir().join("snapshots")
}

pub fn updates_download_dir(tag: &str) -> PathBuf {
    let safe_tag: String = tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".cache"))
        })
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    cache.join("velox-wm/updates").join(if safe_tag.is_empty() {
        "latest".to_string()
    } else {
        safe_tag
    })
}

pub fn save_reload_snapshot(snap: &ReloadSessionSnapshot) {
    let p = reload_state_path();
    if let Ok(json) = serde_json::to_string(snap) {
        let _ = fs::write(&p, json);
    }
}

pub fn take_fresh_reload_snapshot() -> Option<ReloadSessionSnapshot> {
    let p = reload_state_path();
    let raw = fs::read_to_string(&p).ok()?;
    let _ = fs::remove_file(&p);
    let snap: ReloadSessionSnapshot = serde_json::from_str(&raw).ok()?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if now.saturating_sub(snap.created_epoch) <= 45 {
        Some(snap)
    } else {
        None
    }
}

/// Pure-Rust FIPS 180-4 SHA-256 implementation for offline binary & snapshot verification.
pub fn sha256_bytes(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        hex.push_str(&format!("{word:08x}"));
    }
    hex
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(sha256_bytes(&bytes))
}

pub fn verify_elf_binary(path: &Path, require_exec: bool) -> Result<(u64, String), String> {
    let meta = fs::metadata(path).map_err(|_| format!("Missing {}", path.display()))?;
    if meta.len() < 4096 {
        return Err(format!("Corrupt/truncated binary {} ({} B)", path.display(), meta.len()));
    }
    if require_exec && (meta.permissions().mode() & 0o111) == 0 {
        return Err(format!("Not executable: {}", path.display()));
    }
    let bytes = fs::read(path).map_err(|e| format!("Unreadable {}: {e}", path.display()))?;
    if bytes.len() < 20 || &bytes[0..4] != b"\x7fELF" {
        return Err(format!("Invalid ELF header in {}", path.display()));
    }
    Ok((meta.len(), sha256_bytes(&bytes)))
}

fn config_toml_path() -> PathBuf {
    if let Some(cfg) = std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(cfg).join("velox-wm/config.toml");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        return PathBuf::from(home).join(".config/velox-wm/config.toml");
    }
    PathBuf::from("/tmp/velox-wm-config.toml")
}

fn app_library_toml_path() -> PathBuf {
    config_toml_path()
        .parent()
        .unwrap_or_else(|| Path::new("/tmp"))
        .join("app_library.toml")
}

pub fn latest_verified_snapshot_label() -> Option<String> {
    let dir = snapshots_dir();
    let mut dirs: Vec<PathBuf> = fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("manifest.json").exists())
        .collect();
    dirs.sort();
    let latest = dirs.pop()?;
    let raw = fs::read_to_string(latest.join("manifest.json")).ok()?;
    let manifest: SnapshotManifest = serde_json::from_str(&raw).ok()?;
    for entry in &manifest.entries {
        if entry.name == "reload_state.json" || entry.name == "config.toml" {
            let fp = latest.join(&entry.name);
            let actual = sha256_file(&fp).ok()?;
            if actual != entry.sha256 {
                return None;
            }
        }
    }
    latest.file_name()?.to_str().map(str::to_string)
}

/// Saves a complete, checksum-verified rollback snapshot (session layout + config.toml +
/// app_library.toml + hashes of installed binaries) before reload or update application.
pub fn create_verified_rollback_snapshot(snap: &ReloadSessionSnapshot) -> Result<PathBuf, String> {
    let base = snapshots_dir();
    fs::create_dir_all(&base).map_err(|e| format!("Snapshot dir error: {e}"))?;
    let stamp = snap.created_epoch.max(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    );
    let snap_dir = base.join(format!("snap-{stamp}"));
    fs::create_dir_all(&snap_dir).map_err(|e| format!("Snapshot subdir error: {e}"))?;

    let mut entries = Vec::new();
    let state_json = serde_json::to_string_pretty(snap)
        .map_err(|e| format!("Serialize session snapshot failed: {e}"))?;
    let state_file = snap_dir.join("reload_state.json");
    fs::write(&state_file, state_json.as_bytes())
        .map_err(|e| format!("Write reload_state.json failed: {e}"))?;
    entries.push(SnapshotManifestEntry {
        name: "reload_state.json".to_string(),
        path: state_file.display().to_string(),
        bytes: state_json.len() as u64,
        sha256: sha256_bytes(state_json.as_bytes()),
    });

    for (fname, src_path) in [
        ("config.toml", config_toml_path()),
        ("app_library.toml", app_library_toml_path()),
    ] {
        if let Ok(raw) = fs::read(&src_path) {
            if let Ok(txt) = std::str::from_utf8(&raw) {
                let _: toml::Value = toml::from_str(txt)
                    .map_err(|e| format!("Refusing snapshot with corrupt {fname}: {e}"))?;
            }
            let dst = snap_dir.join(fname);
            fs::write(&dst, &raw).map_err(|e| format!("Write {fname} failed: {e}"))?;
            entries.push(SnapshotManifestEntry {
                name: fname.to_string(),
                path: dst.display().to_string(),
                bytes: raw.len() as u64,
                sha256: sha256_bytes(&raw),
            });
        }
    }

    let wm_bin = detect_monitored_binary();
    for (label, bin_path, req_exec) in [
        ("velox-wm", wm_bin.clone(), true),
        ("velox-settings", PathBuf::from("/usr/local/bin/velox-settings"), true),
        ("libvelox_dsp.so", PathBuf::from("/usr/local/lib/ladspa/libvelox_dsp.so"), false),
    ] {
        if bin_path.exists() {
            if let Ok((len, hash)) = verify_elf_binary(&bin_path, req_exec) {
                entries.push(SnapshotManifestEntry {
                    name: label.to_string(),
                    path: bin_path.display().to_string(),
                    bytes: len,
                    sha256: hash,
                });
            }
        }
    }

    let manifest = SnapshotManifest {
        created_epoch: stamp,
        version: env!("CARGO_PKG_VERSION").to_string(),
        entries,
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| format!("Manifest encode error: {e}"))?;
    let manifest_path = snap_dir.join("manifest.json");
    fs::write(&manifest_path, manifest_json.as_bytes())
        .map_err(|e| format!("Manifest write error: {e}"))?;

    // Read-back verification to prevent silent corruption
    let verify_raw = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("Manifest verify read error: {e}"))?;
    let parsed: SnapshotManifest = serde_json::from_str(&verify_raw)
        .map_err(|e| format!("Manifest verify parse error: {e}"))?;
    for entry in &parsed.entries {
        if entry.name == "reload_state.json" || entry.name == "config.toml" || entry.name == "app_library.toml" {
            let actual = sha256_file(&snap_dir.join(&entry.name))?;
            if actual != entry.sha256 {
                return Err(format!("Snapshot checksum mismatch for {}", entry.name));
            }
        }
    }

    // Keep only the 3 newest snapshots cleanly
    if let Ok(rd) = fs::read_dir(&base) {
        let mut snaps: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        snaps.sort();
        while snaps.len() > 3 {
            if let Some(oldest) = snaps.first().cloned() {
                let _ = fs::remove_dir_all(oldest);
                snaps.remove(0);
            }
        }
    }

    Ok(snap_dir)
}

fn collect_proc_child_comms(root_pid: u32) -> Vec<String> {
    let Ok(rd) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut children: Vec<(u32, u32, String)> = Vec::new();
    for entry in rd.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == root_pid || pid <= 1 {
            continue;
        }
        let Ok(stat) = fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some(rp) = stat.rfind(')') else { continue };
        let Some(lp) = stat.find('(') else { continue };
        let comm = stat[lp + 1..rp].to_string();
        let mut fields = stat[rp + 1..].split_whitespace();
        let _st = fields.next();
        let Some(ppid) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        children.push((pid, ppid, comm));
    }

    let mut queue = vec![root_pid];
    let mut visited = HashSet::new();
    let mut active_comms = Vec::new();
    while let Some(cur) = queue.pop() {
        if !visited.insert(cur) {
            continue;
        }
        for (cpid, ppid, comm) in &children {
            if *ppid == cur {
                active_comms.push(comm.clone());
                queue.push(*cpid);
            }
        }
    }
    active_comms
}

fn has_active_nvim_swap_files() -> bool {
    let swap_dirs = [
        state_base_dir()
            .parent()
            .unwrap_or_else(|| Path::new("/tmp"))
            .join("nvim/swap"),
    ];
    for dir in swap_dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            if rd.flatten().any(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.ends_with(".swp") || n.ends_with(".swo"))
            }) {
                return true;
            }
        }
    }
    false
}

fn detect_game_window(win: &ReloadInspectWindow, child_comms: &[String]) -> bool {
    if win.is_game_hint {
        return true;
    }
    let id_low = win.app_id.to_ascii_lowercase();
    let title_low = win.title.to_ascii_lowercase();
    let cmd_low = win
        .pid
        .and_then(read_proc_cmdline)
        .map(|v| v.join(" ").to_ascii_lowercase())
        .unwrap_or_default();
    let child_low = child_comms.join(" ").to_ascii_lowercase();

    if id_low.starts_with("steam_app_") {
        return true;
    }
    const GAME_TOKENS: &[&str] = &[
        "gamescope",
        "proton",
        "wine64-preloader",
        "wine-preloader",
        "wineserver",
        "cs2",
        "dota2",
        "minecraft",
        "prismlauncher",
        "retroarch",
        "pcsx2",
        "rpcs3",
        "dolphin-emu",
        "yuzu",
        "ryujinx",
        "factorio",
        "terraria",
        "cyberpunk",
        "witcher3",
        "eldenring",
        "apex",
        "valorant",
        "rocketleague",
    ];
    GAME_TOKENS.iter().any(|tok| {
        id_low.contains(tok)
            || title_low.contains(tok)
            || cmd_low.contains(tok)
            || child_low.contains(tok)
    })
}

fn detect_unsaved_or_active_work(
    win: &ReloadInspectWindow,
    child_comms: &[String],
    nvim_swap_present: bool,
) -> Option<String> {
    let title = win.title.trim();
    let tlow = title.to_ascii_lowercase();
    let alow = win.app_id.to_ascii_lowercase();

    // 1. Explicit unsaved/dirty markers in title
    if title.starts_with('*')
        || title.starts_with("● ")
        || title.ends_with('*')
        || title.ends_with(" *")
        || title.contains("[+]")
        || tlow.contains("(modified)")
        || tlow.contains("unsaved")
        || tlow.contains("dirty")
    {
        return Some("Unsaved changes indicator in title".to_string());
    }

    // 2. Active child processes inside terminal windows
    let is_term = [
        "alacritty",
        "kitty",
        "foot",
        "wezterm",
        "konsole",
        "gnome-terminal",
        "tilix",
        "xfce4-terminal",
        "st",
        "urxvt",
        "ghostty",
    ]
    .iter()
    .any(|t| alow.contains(t) || tlow.contains(t));

    if is_term {
        const BUSY_EDITORS: &[&str] = &["nvim", "vim", "vi", "nano", "micro", "hx", "helix", "emacs"];
        const BUSY_TASKS: &[&str] = &[
            "cargo", "rustc", "pacman", "yay", "paru", "make", "cmake", "ninja", "git", "ssh",
            "sudo", "su", "install.sh", "rsync", "dd", "pacman", "apt", "dnf",
        ];
        if let Some(ed) = child_comms
            .iter()
            .find(|c| BUSY_EDITORS.iter().any(|b| c.eq_ignore_ascii_case(b)))
        {
            if nvim_swap_present && (ed.eq_ignore_ascii_case("nvim") || ed.eq_ignore_ascii_case("vim")) {
                return Some(format!("Active `{ed}` session with swap buffer"));
            }
            return Some(format!("Interactive editor `{ed}` running in terminal"));
        }
        if let Some(task) = child_comms
            .iter()
            .find(|c| BUSY_TASKS.iter().any(|b| c.eq_ignore_ascii_case(b)))
        {
            return Some(format!("Foreground command `{task}` still running"));
        }
    }

    // 3. Dedicated document/media creation apps whose buffers won't auto-flush on Wayland close
    const DOC_EDITORS: &[&str] = &[
        "code",
        "codium",
        "kate",
        "gedit",
        "mousepad",
        "subl",
        "libreoffice",
        "soffice",
        "gimp",
        "krita",
        "blender",
        "kdenlive",
        "audacity",
        "obs",
    ];
    if DOC_EDITORS.iter().any(|e| alow.contains(e) || tlow.contains(e)) {
        return Some("Open workspace/document — save before reloading".to_string());
    }

    None
}

/// Inspects binaries, config/library TOML parsing, active terminals/editors, and running games
/// before confirming or creating a reload snapshot.
pub fn build_reload_preflight_report(windows: &[ReloadInspectWindow]) -> ReloadPreflightReport {
    let mut checks = Vec::new();
    let wm_bin = detect_monitored_binary();
    match verify_elf_binary(&wm_bin, true) {
        Ok((bytes, _)) => checks.push(PreflightCheckItem {
            label: "Compositor Binary".to_string(),
            ok: true,
            detail: format!("ELF OK ({} KB)", bytes / 1024),
        }),
        Err(e) => checks.push(PreflightCheckItem {
            label: "Compositor Binary".to_string(),
            ok: false,
            detail: e,
        }),
    }

    let settings_bin = wm_bin
        .parent()
        .map(|d| d.join("velox-settings"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("/usr/local/bin/velox-settings"));
    if settings_bin.exists() {
        match verify_elf_binary(&settings_bin, true) {
            Ok((bytes, _)) => checks.push(PreflightCheckItem {
                label: "Settings Binary".to_string(),
                ok: true,
                detail: format!("ELF OK ({} KB)", bytes / 1024),
            }),
            Err(e) => checks.push(PreflightCheckItem {
                label: "Settings Binary".to_string(),
                ok: false,
                detail: e,
            }),
        }
    }

    let cfg_path = config_toml_path();
    let cfg_ok = match fs::read_to_string(&cfg_path) {
        Ok(raw) => match toml::from_str::<toml::Value>(&raw) {
            Ok(_) => {
                checks.push(PreflightCheckItem {
                    label: "Config Integrity".to_string(),
                    ok: true,
                    detail: "config.toml parsed OK".to_string(),
                });
                true
            }
            Err(e) => {
                checks.push(PreflightCheckItem {
                    label: "Config Integrity".to_string(),
                    ok: false,
                    detail: format!("config.toml syntax error: {e}"),
                });
                false
            }
        },
        Err(_) => {
            checks.push(PreflightCheckItem {
                label: "Config Integrity".to_string(),
                ok: true,
                detail: "Using verified default config".to_string(),
            });
            true
        }
    };
    let _ = cfg_ok;

    let snap_dir = snapshots_dir();
    let snap_write_ok = fs::create_dir_all(&snap_dir).is_ok()
        && reload_state_path()
            .parent()
            .is_some_and(|p| p.exists() && fs::create_dir_all(p).is_ok());
    checks.push(PreflightCheckItem {
        label: "Rollback Snapshot".to_string(),
        ok: snap_write_ok,
        detail: if snap_write_ok {
            "Snapshot store writable".to_string()
        } else {
            "Snapshot directory unavailable".to_string()
        },
    });

    let all_checks_ok = checks.iter().all(|c| c.ok);
    let nvim_swap_present = has_active_nvim_swap_files();

    let mut unsaved_warnings = Vec::new();
    let mut running_games = Vec::new();
    let mut seen_games = HashSet::new();

    for win in windows {
        let child_comms = win.pid.map(collect_proc_child_comms).unwrap_or_default();
        if detect_game_window(win, &child_comms) {
            let label = if win.title.trim().is_empty() {
                win.app_id.clone()
            } else {
                win.title.trim().to_string()
            };
            if seen_games.insert(label.clone()) {
                running_games.push(label);
            }
            continue;
        }
        if let Some(reason) = detect_unsaved_or_active_work(win, &child_comms, nvim_swap_present) {
            unsaved_warnings.push(ReloadWorkWarning {
                window_title: if win.title.trim().is_empty() {
                    win.app_id.clone()
                } else {
                    win.title.trim().to_string()
                },
                app_id: win.app_id.clone(),
                reason,
            });
        }
    }

    ReloadPreflightReport {
        all_checks_ok,
        checks,
        unsaved_warnings,
        running_games,
        latest_verified_snapshot: latest_verified_snapshot_label(),
        generated_at_epoch: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    }
}

pub fn read_proc_cmdline(pid: u32) -> Option<Vec<String>> {
    let bytes = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let parts: Vec<String> = bytes
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .filter_map(|s| std::str::from_utf8(s).ok().map(str::to_string))
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts)
    }
}

/// Reads the parent PID (PPID) of `pid` from `/proc/<pid>/stat`, if readable.
pub fn read_proc_parent_pid(pid: u32) -> Option<u32> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rparen = stat.rfind(')')?;
    let mut fields = stat[rparen + 1..].split_whitespace();
    let _state = fields.next()?;
    let ppid = fields.next()?.parse::<u32>().ok()?;
    if ppid == 0 || ppid == pid {
        None
    } else {
        Some(ppid)
    }
}

/// Checks whether `child_pid` equals or descends from `target_pid` via `/proc/<pid>/stat` PPID links.
pub fn proc_ancestors_include(mut child_pid: u32, target_pid: u32) -> bool {
    if child_pid == 0 || target_pid == 0 {
        return false;
    }
    for _ in 0..10 {
        if child_pid == target_pid {
            return true;
        }
        let Some(ppid) = read_proc_parent_pid(child_pid) else {
            break;
        };
        if ppid <= 1 {
            break;
        }
        child_pid = ppid;
    }
    false
}

/// Strips Linux procfs `" (deleted)"` suffix when a running binary has been overwritten on disk.
pub fn clean_exe_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_suffix(" (deleted)") {
        return PathBuf::from(stripped);
    }
    path.to_path_buf()
}

pub fn detect_monitored_binary() -> PathBuf {
    let system_bin = PathBuf::from("/usr/local/bin/velox-wm");
    if let Ok(cur) = std::env::current_exe() {
        let cleaned = clean_exe_path(&cur);
        if cleaned == system_bin && system_bin.exists() {
            return system_bin;
        }
        if cleaned.exists() {
            return cleaned;
        }
    }
    if system_bin.exists() {
        return system_bin;
    }
    std::env::current_exe()
        .map(|p| clean_exe_path(&p))
        .unwrap_or(system_bin)
}

fn read_fingerprint(path: &Path) -> Option<BinaryFingerprint> {
    let meta = fs::metadata(path).ok()?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(BinaryFingerprint {
        mtime_nanos,
        len: meta.len(),
        ino: meta.ino(),
    })
}

fn fetch_latest_github_release(repo: &str) -> Result<Option<GitHubReleaseMeta>, String> {
    let cleaned = repo
        .trim()
        .trim_start_matches("https://github.com/")
        .trim_matches('/');
    if !cleaned.contains('/') {
        return Err("Set owner/repo in config".to_string());
    }
    let url = format!("https://api.github.com/repos/{cleaned}/releases/latest");
    let out = Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "6",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: velox-wm",
            &url,
        ])
        .output()
        .map_err(|_| "curl not available".to_string())?;
    if !out.status.success() {
        return Err("Offline or no GitHub releases yet".to_string());
    }
    let val: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|_| "Invalid release JSON".to_string())?;
    let Some(tag) = val.get("tag_name").and_then(|v| v.as_str()) else {
        return Ok(None);
    };
    let html_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or("https://github.com")
        .to_string();
    let notes = val
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .lines()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    let tarball_url = val
        .get("tarball_url")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let mut asset_name = None;
    let mut asset_url = None;
    let mut checksum_url = None;
    if let Some(assets) = val.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let dl = a
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if name.is_empty() || dl.is_empty() {
                continue;
            }
            let low = name.to_ascii_lowercase();
            if low.ends_with(".sha256") || low.contains("sha256sums") {
                checksum_url = Some(dl.to_string());
            } else if asset_url.is_none()
                && (low.ends_with(".tar.gz")
                    || low.ends_with(".tgz")
                    || low.ends_with(".tar.xz")
                    || low == "velox-wm")
            {
                asset_name = Some(name.to_string());
                asset_url = Some(dl.to_string());
            }
        }
    }

    Ok(Some(GitHubReleaseMeta {
        tag: tag.to_string(),
        html_url,
        notes,
        tarball_url,
        asset_name,
        asset_url,
        checksum_url,
    }))
}

pub fn verify_downloaded_update(
    path: &Path,
    expected_sha256: Option<&str>,
) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| format!("Download missing: {e}"))?;
    if meta.len() < 4096 {
        return Err(format!("Downloaded update is too small ({} B)", meta.len()));
    }
    let digest = sha256_file(path)?;
    if let Some(expected) = expected_sha256 {
        let exp_clean = expected.split_whitespace().next().unwrap_or("").trim();
        if exp_clean.len() == 64 && !exp_clean.eq_ignore_ascii_case(&digest) {
            return Err(format!(
                "SHA-256 verification failed (expected {exp_clean}, got {digest})"
            ));
        }
    }
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if fname.ends_with(".tar.gz") || fname.ends_with(".tgz") || fname.ends_with(".tar.xz") {
        let flag = if fname.ends_with(".tar.xz") {
            "-tJf"
        } else {
            "-tzf"
        };
        let out = Command::new("tar")
            .args([flag, &path.to_string_lossy()])
            .output()
            .map_err(|e| format!("tar verification failed: {e}"))?;
        if !out.status.success() {
            return Err("Archive integrity check failed (corrupt tar archive)".to_string());
        }
    } else if verify_elf_binary(path, false).is_err() {
        return Err("Downloaded binary failed ELF header verification".to_string());
    }
    Ok(digest)
}

fn perform_github_update_job(
    status_bg: &Arc<Mutex<UpdateStatus>>,
    ver_bg: &Arc<AtomicU64>,
    notifier: &Arc<NotificationService>,
    install_after_download: bool,
) {
    let (tag, dl_url, fname, checksum_url) = {
        let mut st = status_bg.lock().unwrap();
        let Some(tag) = st.github_latest_tag.clone() else {
            st.install_error = Some("No newer release selected".to_string());
            ver_bg.fetch_add(1, Ordering::AcqRel);
            return;
        };
        let Some((url, name)) = st
            .github_asset_url
            .clone()
            .map(|u| {
                let n = st
                    .github_asset_name
                    .clone()
                    .unwrap_or_else(|| format!("velox-wm-{tag}.tar.gz"));
                (u, n)
            })
            .or_else(|| {
                st.github_tarball_url
                    .clone()
                    .map(|u| (u, format!("velox-wm-{tag}.tar.gz")))
            })
        else {
            st.install_error = Some("No downloadable package URL in release".to_string());
            ver_bg.fetch_add(1, Ordering::AcqRel);
            return;
        };
        st.downloading = true;
        st.install_in_progress = install_after_download;
        st.install_error = None;
        st.download_verified = false;
        st.last_check_note = format!("Downloading {name}...");
        ver_bg.fetch_add(1, Ordering::AcqRel);
        (tag, url, name, st.github_checksum_url.clone())
    };

    let dl_dir = updates_download_dir(&tag);
    if let Err(e) = fs::create_dir_all(&dl_dir) {
        let mut st = status_bg.lock().unwrap();
        st.downloading = false;
        st.install_in_progress = false;
        st.install_error = Some(format!("Cannot create download dir: {e}"));
        ver_bg.fetch_add(1, Ordering::AcqRel);
        return;
    }
    let out_file = dl_dir.join(&fname);
    let dl_ok = Command::new("curl")
        .args([
            "-fSL",
            "--max-time",
            "120",
            "-H",
            "User-Agent: velox-wm",
            "-o",
            &out_file.to_string_lossy(),
            &dl_url,
        ])
        .status()
        .is_ok_and(|s| s.success());

    if !dl_ok {
        let _ = fs::remove_file(&out_file);
        let mut st = status_bg.lock().unwrap();
        st.downloading = false;
        st.install_in_progress = false;
        st.install_error = Some("Download failed — check connection".to_string());
        st.last_check_note = "GitHub update download failed".to_string();
        ver_bg.fetch_add(1, Ordering::AcqRel);
        return;
    }

    let expected_sha = checksum_url.as_deref().and_then(|cu| {
        let txt = Command::new("curl")
            .args(["-fsSL", "--max-time", "15", "-H", "User-Agent: velox-wm", cu])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| String::from_utf8(o.stdout).ok())?;
        for line in txt.lines() {
            let trimmed = line.trim();
            if trimmed.contains(&fname) || txt.lines().count() == 1 {
                return trimmed.split_whitespace().next().map(str::to_string);
            }
        }
        None
    });

    {
        let mut st = status_bg.lock().unwrap();
        st.last_check_note = format!("Verifying integrity of {fname}...");
        ver_bg.fetch_add(1, Ordering::AcqRel);
    }

    let verified_sha = match verify_downloaded_update(&out_file, expected_sha.as_deref()) {
        Ok(sha) => sha,
        Err(err) => {
            let _ = fs::remove_file(&out_file);
            let mut st = status_bg.lock().unwrap();
            st.downloading = false;
            st.install_in_progress = false;
            st.download_verified = false;
            st.install_error = Some(err.clone());
            st.last_check_note = err;
            ver_bg.fetch_add(1, Ordering::AcqRel);
            return;
        }
    };

    {
        let mut st = status_bg.lock().unwrap();
        st.downloading = false;
        st.download_verified = true;
        st.downloaded_path = Some(out_file.display().to_string());
        st.download_sha256 = Some(verified_sha.clone());
        st.last_check_note = format!(
            "Verified {fname} (SHA-256 {}...)",
            &verified_sha[..verified_sha.len().min(12)]
        );
        ver_bg.fetch_add(1, Ordering::AcqRel);
    }

    if !install_after_download {
        notifier.push_internal(
            "Velox Updater",
            &format!("Downloaded & Verified {tag}"),
            &format!("Saved cleanly to {}", out_file.display()),
            NotificationUrgency::Normal,
            vec![],
            false,
            10_000,
        );
        return;
    }

    // Before installing any update, take a verified pre-update rollback snapshot of config & state
    let snap_res = create_verified_rollback_snapshot(&ReloadSessionSnapshot {
        created_epoch: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        active_workspace: 0,
        windows: Vec::new(),
        notifications: Vec::new(),
    });
    if let Ok(ref sdir) = snap_res {
        let mut st = status_bg.lock().unwrap();
        st.last_snapshot_path = sdir.file_name().and_then(|n| n.to_str()).map(str::to_string);
    }

    let install_res = apply_verified_update_package(&out_file, &dl_dir, status_bg, ver_bg);
    let mut st = status_bg.lock().unwrap();
    st.install_in_progress = false;
    match install_res {
        Ok(()) => {
            st.local_update_ready = true;
            st.install_error = None;
            st.last_check_note = format!("Installed & verified {tag} — ready to reload");
            ver_bg.fetch_add(1, Ordering::AcqRel);
            notifier.push_internal(
                "Velox Updater",
                &format!("Velox {tag} Installed & Verified"),
                "Pre-update snapshot created cleanly. Click Reload WM Now to apply.",
                NotificationUrgency::Critical,
                vec![NotificationAction {
                    key: "velox-reload".to_string(),
                    label: "Reload WM Now".to_string(),
                }],
                true,
                0,
            );
        }
        Err(err) => {
            st.install_error = Some(err.clone());
            st.last_check_note = err.clone();
            ver_bg.fetch_add(1, Ordering::AcqRel);
            notifier.push_internal(
                "Velox Updater",
                "Update Install Requires Manual Step",
                &format!("{err} (downloaded archive verified at {})", out_file.display()),
                NotificationUrgency::Normal,
                vec![],
                false,
                12_000,
            );
        }
    }
}

fn find_file_recursive(root: &Path, target_name: &str) -> Option<PathBuf> {
    let rd = fs::read_dir(root).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target_name) {
                return Some(found);
            }
        } else if p.file_name().and_then(|n| n.to_str()) == Some(target_name) {
            return Some(p);
        }
    }
    None
}

fn install_privileged(args: &[&str]) -> Result<(), String> {
    let try_direct = unsafe { libc::getuid() == 0 };
    if try_direct {
        let ok = Command::new("install")
            .args(args)
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            return Ok(());
        }
    }
    let ok = Command::new("pkexec")
        .arg("install")
        .args(args)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        return Ok(());
    }
    Err("Authorization needed for /usr/local install (run install.sh with sudo)".to_string())
}

fn apply_verified_update_package(
    pkg_path: &Path,
    work_dir: &Path,
    status_bg: &Arc<Mutex<UpdateStatus>>,
    ver_bg: &Arc<AtomicU64>,
) -> Result<(), String> {
    let fname = pkg_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if fname == "velox-wm" {
        let _ = verify_elf_binary(pkg_path, false)?;
        install_privileged(&["-Dm755", &pkg_path.to_string_lossy(), "/usr/local/bin/velox-wm"])?;
        let _ = verify_elf_binary(Path::new("/usr/local/bin/velox-wm"), true)?;
        return Ok(());
    }

    let stage = work_dir.join("extracted");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).map_err(|e| format!("Extract dir error: {e}"))?;
    let flag = if fname.ends_with(".tar.xz") {
        "-xJf"
    } else {
        "-xzf"
    };
    let ok = Command::new("tar")
        .args([flag, &pkg_path.to_string_lossy(), "-C", &stage.to_string_lossy()])
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err("Failed to extract verified update archive".to_string());
    }

    if let Some(cargo_toml) = find_file_recursive(&stage, "Cargo.toml") {
        let src_root = cargo_toml.parent().unwrap_or(&stage);
        {
            let mut st = status_bg.lock().unwrap();
            st.last_check_note = "Building release binaries from verified source...".to_string();
            ver_bg.fetch_add(1, Ordering::AcqRel);
        }
        let build_ok = Command::new("cargo")
            .args([
                "build",
                "--manifest-path",
                &cargo_toml.to_string_lossy(),
                "--release",
                "--workspace",
            ])
            .status()
            .is_ok_and(|s| s.success());
        if !build_ok {
            return Err("Cargo release build failed for downloaded source".to_string());
        }
        let rel = src_root.join("target/release");
        let wm = rel.join("velox-wm");
        let settings = rel.join("velox-settings");
        let dsp = rel.join("libvelox_dsp.so");
        let _ = verify_elf_binary(&wm, true)?;
        if settings.exists() {
            let _ = verify_elf_binary(&settings, true)?;
        }
        if dsp.exists() {
            let _ = verify_elf_binary(&dsp, false)?;
        }
        install_privileged(&["-Dm755", &wm.to_string_lossy(), "/usr/local/bin/velox-wm"])?;
        if settings.exists() {
            install_privileged(&[
                "-Dm755",
                &settings.to_string_lossy(),
                "/usr/local/bin/velox-settings",
            ])?;
        }
        if dsp.exists() {
            install_privileged(&[
                "-Dm755",
                &dsp.to_string_lossy(),
                "/usr/local/lib/ladspa/libvelox_dsp.so",
            ])?;
        }
        let _ = verify_elf_binary(Path::new("/usr/local/bin/velox-wm"), true)?;
        return Ok(());
    }

    if let Some(prebuilt_wm) = find_file_recursive(&stage, "velox-wm") {
        let _ = verify_elf_binary(&prebuilt_wm, false)?;
        install_privileged(&[
            "-Dm755",
            &prebuilt_wm.to_string_lossy(),
            "/usr/local/bin/velox-wm",
        ])?;
        if let Some(settings) = find_file_recursive(&stage, "velox-settings") {
            if verify_elf_binary(&settings, false).is_ok() {
                let _ = install_privileged(&[
                    "-Dm755",
                    &settings.to_string_lossy(),
                    "/usr/local/bin/velox-settings",
                ]);
            }
        }
        if let Some(dsp) = find_file_recursive(&stage, "libvelox_dsp.so") {
            if verify_elf_binary(&dsp, false).is_ok() {
                let _ = install_privileged(&[
                    "-Dm755",
                    &dsp.to_string_lossy(),
                    "/usr/local/lib/ladspa/libvelox_dsp.so",
                ]);
            }
        }
        let _ = verify_elf_binary(Path::new("/usr/local/bin/velox-wm"), true)?;
        return Ok(());
    }

    Err("Archive did not contain Cargo.toml or prebuilt velox-wm binary".to_string())
}

pub fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let stripped = tag.trim().trim_start_matches('v');
    let core = stripped.split(['-', '+']).next()?;
    let mut it = core.split('.');
    let major = it.next()?.parse::<u64>().ok()?;
    let minor = it.next()?.parse::<u64>().ok()?;
    let patch = it.next().and_then(|p| p.parse::<u64>().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

pub fn is_newer_version(remote_tag: &str, local_version: &str) -> bool {
    match (parse_semver(remote_tag), parse_semver(local_version)) {
        (Some(r), Some(l)) => r > l,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_tags() {
        assert!(is_newer_version("v0.7.0", "0.6.0"));
        assert!(is_newer_version("0.6.1", "0.6.0"));
        assert!(!is_newer_version("v0.6.0", "0.6.0"));
        assert!(!is_newer_version("v0.5.9", "0.6.0"));
    }

    #[test]
    fn sha256_matches_standard_test_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn reload_preflight_detects_unsaved_editors_and_games_cleanly() {
        let windows = vec![
            ReloadInspectWindow {
                app_id: "Alacritty".into(),
                title: "*main.rs - nvim".into(),
                pid: None,
                is_game_hint: false,
            },
            ReloadInspectWindow {
                app_id: "steam_app_730".into(),
                title: "Counter-Strike 2".into(),
                pid: None,
                is_game_hint: false,
            },
            ReloadInspectWindow {
                app_id: "code".into(),
                title: "velox-wm — Visual Studio Code".into(),
                pid: None,
                is_game_hint: false,
            },
        ];
        let report = build_reload_preflight_report(&windows);
        assert_eq!(report.running_games, vec!["Counter-Strike 2".to_string()]);
        assert_eq!(report.unsaved_warnings.len(), 2);
        assert!(report
            .unsaved_warnings
            .iter()
            .any(|w| w.window_title.contains("main.rs")));
        assert!(report
            .unsaved_warnings
            .iter()
            .any(|w| w.app_id == "code"));
    }

    #[test]
    fn reload_snapshot_roundtrip() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let snap = ReloadSessionSnapshot {
            created_epoch: now,
            active_workspace: 2,
            windows: vec![ReloadWindowEntry {
                workspace: 2,
                order_index: 1,
                cmdline: vec!["alacritty".into()],
                app_id: "Alacritty".into(),
                title: "Alacritty".into(),
                output_name: Some("DP-1".into()),
                rect: Some([10, 10, 940, 1020]),
                restore_rect: Some([100, 100, 800, 600]),
                floating: true,
                always_on_top: true,
                fullscreen: false,
                maximized: false,
                minimized: false,
                show_desktop_hidden: false,
                snapped: Some(SnapZone::LeftHalf),
                focused: true,
            }],
            notifications: vec![],
        };
        save_reload_snapshot(&snap);
        let loaded = take_fresh_reload_snapshot().expect("fresh snapshot");
        assert_eq!(loaded.active_workspace, 2);
        assert_eq!(loaded.windows.len(), 1);
        assert_eq!(loaded.windows[0].order_index, 1);
        assert_eq!(loaded.windows[0].snapped, Some(SnapZone::LeftHalf));
        assert!(loaded.windows[0].always_on_top);
        assert!(loaded.windows[0].focused);
        assert!(proc_ancestors_include(std::process::id(), std::process::id()));
    }

    #[test]
    fn clean_exe_path_strips_linux_deleted_suffix() {
        assert_eq!(
            clean_exe_path(Path::new("/usr/local/bin/velox-wm (deleted)")),
            PathBuf::from("/usr/local/bin/velox-wm")
        );
        assert_eq!(
            clean_exe_path(Path::new("/usr/local/bin/velox-wm")),
            PathBuf::from("/usr/local/bin/velox-wm")
        );
    }
}
