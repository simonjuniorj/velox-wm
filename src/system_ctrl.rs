use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::fs::OpenOptionsExt,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::Value;
use velox_dsp::{
    DspLiveTelemetry, DspParams, ShmMapping, auto_detect_device_profile, profile_by_id,
};

use crate::config::{
    canonical_audio_device_key, Config, SavedAcousticTuning, SavedDeviceAudioState,
};
use crate::mem_cache::{
    perform_cache_cleanup, prewarm_binaries, read_memory_telemetry, LaunchCache, MemoryTelemetry,
};
use crate::updates::{ensure_private_parent_dir, private_runtime_dir, zeroize_bytes, zeroize_string};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SinkHardwareMeta {
    pub bus: String,
    pub form_factor: String,
    pub vendor: String,
    pub product: String,
    pub active_port: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub index: u32,
    pub name: String,
    pub description: String,
    pub volume_pct: u8,
    pub muted: bool,
    pub is_default: bool,
    pub disabled: bool,
    pub is_virtual_role: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioStream {
    pub index: u32,
    pub app_name: String,
    pub app_binary: String,
    pub media_name: String,
    pub device_index: u32,
    pub volume_pct: u8,
    pub muted: bool,
    pub is_comms: bool,
    pub auto_is_comms: bool,
    pub corked: bool,
    pub dont_move: bool,
    pub is_monitor: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
    pub in_use: bool,
    pub saved: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluetoothCodecOption {
    pub profile_id: String,
    pub label: String,
    pub quality_tier: String,
    pub is_hfp: bool,
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluetoothBatteryPart {
    pub label: String,
    pub pct: u8,
    pub charging: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluetoothAudioDevice {
    pub mac: String,
    pub name: String,
    pub card_name: Option<String>,
    pub sink_name: Option<String>,
    pub source_name: Option<String>,
    pub has_audio: bool,
    pub has_mic: bool,
    pub active_profile: String,
    pub active_mode: String,
    pub active_codec_label: String,
    pub available_codecs: Vec<BluetoothCodecOption>,
}

impl BluetoothAudioDevice {
    /// Returns true while this Bluetooth card is in bi-directional HFP/HSP headset voice mode.
    pub fn is_headset_hfp_active(&self) -> bool {
        let lp = self.active_profile.to_ascii_lowercase();
        lp.contains("headset") || lp.contains("hfp") || lp.contains("hsp")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub mac: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub has_audio: bool,
    pub has_mic: bool,
    pub rssi: Option<i16>,
    pub battery_pct: Option<u8>,
    pub battery_parts: Vec<BluetoothBatteryPart>,
    pub battery_status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BtPairingPromptKind {
    ConfirmPasskey(String),
    EnterPin,
    EnterPasskey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtPairingPrompt {
    pub id: u64,
    pub mac: String,
    pub device_name: String,
    pub kind: BtPairingPromptKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MouseBatteryInfo {
    pub model: String,
    pub pct: u8,
    pub charging: bool,
    pub status_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BgProcess {
    pub pid: u32,
    pub pids: Vec<u32>,
    pub name: String,
    pub rss_mb: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaPlayerInfo {
    pub bus_name: String,
    pub identity: String,
    pub playback_status: String,
    pub title: String,
    pub artist: String,
}

impl MediaPlayerInfo {
    pub fn is_playing(&self) -> bool {
        self.playback_status.eq_ignore_ascii_case("playing")
    }

    pub fn display_track(&self) -> String {
        let t = self.title.trim();
        let a = self.artist.trim();
        if !t.is_empty() && !a.is_empty() {
            format!("{t} — {a}")
        } else if !t.is_empty() {
            t.to_string()
        } else if !self.identity.is_empty() {
            format!("{} ({})", self.identity, self.playback_status)
        } else {
            "Media Player".to_string()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SystemSnapshot {
    pub version: u64,
    pub sinks: Vec<AudioDevice>,
    pub sources: Vec<AudioDevice>,
    pub sink_inputs: Vec<AudioStream>,
    pub source_outputs: Vec<AudioStream>,
    pub default_sink: String,
    pub default_source: String,
    pub comms_sink: Option<String>,
    pub media_sink: Option<String>,
    pub comms_source: Option<String>,
    pub media_source: Option<String>,
    pub virtual_role_devices: bool,
    pub app_role_overrides: BTreeMap<String, String>,
    pub auto_route_roles: bool,
    pub prevent_clipping: bool,
    pub dsp_active: bool,
    pub dsp_using_ladspa: bool,
    pub dsp_target_sink: Option<String>,
    pub dsp_quantum: u32,
    pub dsp_sample_rate: u32,
    pub dsp_apply_to_comms: bool,
    pub dsp_params: DspParams,
    pub dsp_telemetry: DspLiveTelemetry,
    pub active_device_profile: String,
    pub device_profiles: BTreeMap<String, String>,
    pub custom_profile_overrides: BTreeMap<String, SavedAcousticTuning>,
    pub resolved_device_profile: String,
    pub sink_meta: BTreeMap<String, SinkHardwareMeta>,
    pub is_laptop_chassis: bool,
    pub show_system_processes: bool,
    pub brightness_pct: u8,
    pub dynamic_effective_brightness_pct: u8,
    pub brightness_supported: bool,
    pub network_label: String,
    pub wifi_enabled: bool,
    pub wifi_networks: Vec<WifiNetwork>,
    pub wifi_scanning: bool,
    pub wifi_status_msg: String,
    pub bluetooth_on: bool,
    pub bluetooth_connected_device: String,
    pub bt_devices: Vec<BluetoothDevice>,
    pub bt_scanning: bool,
    pub bt_status_msg: String,
    pub bt_audio_devices: Vec<BluetoothAudioDevice>,
    pub bt_connect_event_seq: u64,
    pub last_bt_connected: Option<BluetoothAudioDevice>,
    pub bt_pairing_prompt: Option<BtPairingPrompt>,
    pub bt_preferred_modes: BTreeMap<String, String>,
    pub device_states: BTreeMap<String, SavedDeviceAudioState>,
    pub recent_output_devices: Vec<String>,
    pub device_restore_event_seq: u64,
    pub restored_device_sink: Option<String>,
    pub restored_device_state: Option<SavedDeviceAudioState>,
    pub device_switch_banner: String,
    pub media_players: Vec<MediaPlayerInfo>,
    pub active_media_player: usize,
    pub power_profile: String,
    pub bg_apps: Vec<BgProcess>,
    pub memory: MemoryTelemetry,
    pub mouse_batteries: Vec<MouseBatteryInfo>,
}

impl Default for SystemSnapshot {
    fn default() -> Self {
        Self {
            version: 0,
            sinks: Vec::new(),
            sources: Vec::new(),
            sink_inputs: Vec::new(),
            source_outputs: Vec::new(),
            default_sink: String::new(),
            default_source: String::new(),
            comms_sink: None,
            media_sink: None,
            comms_source: None,
            media_source: None,
            virtual_role_devices: true,
            app_role_overrides: BTreeMap::new(),
            auto_route_roles: true,
            prevent_clipping: true,
            dsp_active: false,
            dsp_using_ladspa: false,
            dsp_target_sink: None,
            dsp_quantum: 1024,
            dsp_sample_rate: 48000,
            dsp_apply_to_comms: false,
            dsp_params: DspParams::default(),
            dsp_telemetry: DspLiveTelemetry::default(),
            active_device_profile: "auto_safe".to_string(),
            device_profiles: BTreeMap::new(),
            custom_profile_overrides: BTreeMap::new(),
            resolved_device_profile: "auto_safe".to_string(),
            sink_meta: BTreeMap::new(),
            is_laptop_chassis: detect_laptop_chassis(),
            show_system_processes: false,
            brightness_pct: 80,
            dynamic_effective_brightness_pct: 80,
            brightness_supported: false,
            network_label: "Online".to_string(),
            wifi_enabled: true,
            wifi_networks: Vec::new(),
            wifi_scanning: false,
            wifi_status_msg: String::new(),
            bluetooth_on: false,
            bluetooth_connected_device: String::new(),
            bt_devices: Vec::new(),
            bt_scanning: false,
            bt_status_msg: String::new(),
            bt_audio_devices: Vec::new(),
            bt_connect_event_seq: 0,
            last_bt_connected: None,
            bt_pairing_prompt: None,
            bt_preferred_modes: BTreeMap::new(),
            device_states: BTreeMap::new(),
            recent_output_devices: Vec::new(),
            device_restore_event_seq: 0,
            restored_device_sink: None,
            restored_device_state: None,
            device_switch_banner: String::new(),
            media_players: Vec::new(),
            active_media_player: 0,
            power_profile: "balanced".to_string(),
            bg_apps: Vec::new(),
            memory: MemoryTelemetry::default(),
            mouse_batteries: Vec::new(),
        }
    }
}

impl SystemSnapshot {
    pub fn visible_sinks(&self) -> impl Iterator<Item = &AudioDevice> {
        self.sinks
            .iter()
            .filter(|s| !s.disabled && !s.is_virtual_role)
    }

    pub fn visible_sources(&self) -> impl Iterator<Item = &AudioDevice> {
        self.sources
            .iter()
            .filter(|s| !s.disabled && !s.is_virtual_role)
    }

    pub fn current_media_player(&self) -> Option<&MediaPlayerInfo> {
        if self.media_players.is_empty() {
            return None;
        }
        let idx = self.active_media_player.min(self.media_players.len() - 1);
        self.media_players.get(idx)
    }

    pub fn effective_device_profile(&self) -> &'static velox_dsp::AcousticDeviceProfile {
        profile_by_id(&self.resolved_device_profile)
    }

    pub fn playing_media_player(&self) -> Option<&MediaPlayerInfo> {
        self.current_media_player()
            .filter(|p| p.is_playing())
            .or_else(|| self.media_players.iter().find(|p| p.is_playing()))
    }

    pub fn max_volume_pct(&self) -> u8 {
        if self.prevent_clipping { 100 } else { 150 }
    }

    /// Resolves the physical hardware output DAC behind the DSP graph or default sink.
    pub fn hardware_output_sink(&self) -> Option<&AudioDevice> {
        if let Some(ref target) = self.dsp_target_sink {
            if let Some(dev) = self.visible_sinks().find(|s| s.name == *target) {
                return Some(dev);
            }
        }
        self.visible_sinks()
            .find(|s| s.is_default)
            .or_else(|| {
                self.media_sink
                    .as_ref()
                    .and_then(|m| self.visible_sinks().find(|s| s.name == *m))
            })
            .or_else(|| self.visible_sinks().next())
    }

    pub fn effective_hardware_output_sink_name(&self) -> String {
        self.hardware_output_sink()
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "@DEFAULT_SINK@".to_string())
    }

    pub fn resolve_sink_target_name(&self, name: &str) -> String {
        if name == "@DEFAULT_SINK@" && (self.dsp_active || self.default_sink == VELOX_DSP_SINK) {
            self.effective_hardware_output_sink_name()
        } else {
            name.to_string()
        }
    }

    pub fn default_output_vol(&self) -> (u8, bool) {
        self.hardware_output_sink()
            .or_else(|| self.sinks.first())
            .map(|s| (s.volume_pct, s.muted))
            .unwrap_or((100, false))
    }

    pub fn default_input_vol(&self) -> (u8, bool) {
        self.visible_sources()
            .find(|s| s.is_default)
            .or_else(|| self.visible_sources().next())
            .or_else(|| self.sources.first())
            .map(|s| (s.volume_pct, s.muted))
            .unwrap_or((100, false))
    }
}

#[derive(Debug, Clone)]
pub enum SysCommand {
    RefreshNow,
    AudioTopologyChanged,
    SetSinkVolume { name: String, pct: u8 },
    ToggleSinkMute { name: String },
    SetSinkMute { name: String, muted: bool },
    SetDefaultSink { name: String },
    SetSourceVolume { name: String, pct: u8 },
    ToggleSourceMute { name: String },
    SetSourceMute { name: String, muted: bool },
    SetDefaultSource { name: String },
    SetAudioDeviceDisabled { is_input: bool, name: String, disabled: bool },
    SetDisabledAudioLists { sinks: Vec<String>, sources: Vec<String> },
    SetStreamVolume { is_input: bool, index: u32, pct: u8 },
    ToggleStreamMute { is_input: bool, index: u32 },
    MoveStream { is_input: bool, index: u32, target: String },
    RouteRole { is_comms: bool, target_sink: Option<String> },
    RouteInputRole { is_comms: bool, target_source: Option<String> },
    SetAutoRouteRoles { enabled: bool },
    SetVirtualRoleDevices { enabled: bool },
    SetAudioRoleOverrides { overrides: BTreeMap<String, String> },
    SetPreventClipping { enabled: bool },
    SetDspConfig {
        params: DspParams,
        quantum: u32,
        sample_rate: u32,
        apply_to_comms: bool,
    },
    SyncDeviceProfiles {
        active_profile: String,
        device_profiles: BTreeMap<String, String>,
        custom_profile_overrides: BTreeMap<String, SavedAcousticTuning>,
        device_states: BTreeMap<String, SavedDeviceAudioState>,
        recent_output_devices: Vec<String>,
    },
    MaximizeHardwareDac { sink: Option<String>, sample_rate: u32 },
    ApplyBluetoothAudioMode { mac: String, name: String, mode: String },
    SetBluetoothCodec {
        mac: String,
        name: String,
        profile_id: String,
        codec_label: String,
    },
    RespondBluetoothPairing { prompt_id: u64, accepted: bool, input: Option<String> },
    SetShowSystemProcesses { enabled: bool },
    SetBrightness { pct: u8 },
    SyncSavedBrightness { pct: u8 },
    SetDynamicBacklight { pct: Option<u8> },
    SetPowerProfile { profile: String },
    ToggleWifi,
    ScanWifi,
    ConnectWifi { ssid: String, password: Option<String> },
    DisconnectWifi { ssid: Option<String> },
    ForgetWifi { ssid: String },
    ToggleBluetooth,
    SetBluetoothPower { enabled: bool, startup_enforce: bool },
    ScanBluetooth,
    ConnectBluetooth { mac: String },
    DisconnectBluetooth { mac: String },
    ForgetBluetooth { mac: String },
    MediaPlayPause,
    MediaNext,
    MediaPrev,
    MediaCyclePlayer,
    KillProcess { pids: Vec<u32>, force: bool },
    CleanRamCache { deep_kernel: bool },
    ConfigureMemoryPolicy {
        auto_clean: bool,
        threshold_pct: u8,
        prewarm: bool,
        prewarm_bins: Vec<String>,
    },
}

struct PairingReply {
    prompt_id: u64,
    accepted: bool,
    input: String,
}

struct PairingResponder {
    next_id: AtomicU64,
    reply: Mutex<Option<PairingReply>>,
    cv: Condvar,
}

impl PairingResponder {
    fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            reply: Mutex::new(None),
            cv: Condvar::new(),
        }
    }

    fn alloc_prompt_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn clear_stale(&self) {
        if let Ok(mut g) = self.reply.lock() {
            *g = None;
        }
    }

    fn submit(&self, prompt_id: u64, accepted: bool, input: Option<String>) {
        if let Ok(mut g) = self.reply.lock() {
            *g = Some(PairingReply {
                prompt_id,
                accepted,
                input: input.unwrap_or_default(),
            });
            self.cv.notify_all();
        }
    }

    fn wait_for_prompt(&self, prompt_id: u64, timeout: Duration) -> Option<PairingReply> {
        let mut g = self.reply.lock().ok()?;
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(ref rep) = *g {
                if rep.prompt_id == prompt_id {
                    return g.take();
                }
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                return None;
            }
            let (next_g, wait_res) = self.cv.wait_timeout(g, rem).ok()?;
            g = next_g;
            if wait_res.timed_out() {
                if let Some(ref rep) = *g {
                    if rep.prompt_id == prompt_id {
                        return g.take();
                    }
                }
                return None;
            }
        }
    }
}

/// Asynchronous background service managing PipeWire (`pactl`), `ddcutil`/backlight,
/// NetworkManager (`nmcli`), BlueZ (`bluetoothctl`), `powerprofilesctl`, and `/proc` background apps.
pub struct SystemController {
    snapshot: Arc<Mutex<SystemSnapshot>>,
    version_atomic: Arc<AtomicU64>,
    tx: mpsc::Sender<SysCommand>,
    pairing: Arc<PairingResponder>,
}

impl SystemController {
    pub fn start(
        comms_sink: Option<String>,
        media_sink: Option<String>,
        auto_route_roles: bool,
    ) -> Self {
        Self::start_full(
            comms_sink,
            media_sink,
            None,
            None,
            auto_route_roles,
            true,
            BTreeMap::new(),
        )
    }

    pub fn start_with_config(cfg: &Config) -> Self {
        let ctrl = Self::start_full_mode(
            cfg.comms_output_device.clone(),
            cfg.media_output_device.clone(),
            cfg.comms_input_device.clone(),
            cfg.media_input_device.clone(),
            cfg.auto_route_audio_roles,
            cfg.enable_virtual_role_devices,
            cfg.audio_app_role_overrides.clone(),
            true,
            cfg.saved_brightness_pct,
            cfg.saved_bluetooth_enabled,
        );
        ctrl.sync_audio_dsp_from_config(cfg);
        ctrl
    }

    /// Starts an observer-only controller (used by `velox-settings`) that queries devices
    /// and shares live DSP SHM telemetry without spawning competing filter-chain or loopback daemons.
    pub fn start_observer_with_config(cfg: &Config) -> Self {
        let ctrl = Self::start_full_mode(
            cfg.comms_output_device.clone(),
            cfg.media_output_device.clone(),
            cfg.comms_input_device.clone(),
            cfg.media_input_device.clone(),
            cfg.auto_route_audio_roles,
            cfg.enable_virtual_role_devices,
            cfg.audio_app_role_overrides.clone(),
            false,
            cfg.saved_brightness_pct,
            cfg.saved_bluetooth_enabled,
        );
        ctrl.sync_audio_dsp_from_config(cfg);
        ctrl
    }

    pub fn sync_audio_dsp_from_config(&self, cfg: &Config) {
        self.send(SysCommand::SetPreventClipping {
            enabled: cfg.audio_prevent_clipping,
        });
        self.send(SysCommand::SyncDeviceProfiles {
            active_profile: cfg.audio_active_device_profile.clone(),
            device_profiles: cfg.audio_device_profiles.clone(),
            custom_profile_overrides: cfg.audio_custom_profile_overrides.clone(),
            device_states: cfg.audio_device_states.clone(),
            recent_output_devices: cfg.audio_recent_output_devices.clone(),
        });
        self.send(SysCommand::SetDspConfig {
            params: cfg.to_dsp_params(),
            quantum: cfg.effective_dsp_quantum(),
            sample_rate: cfg.effective_dsp_sample_rate(),
            apply_to_comms: cfg.audio_dsp_apply_to_comms,
        });
    }

    pub fn start_full(
        comms_sink: Option<String>,
        media_sink: Option<String>,
        comms_source: Option<String>,
        media_source: Option<String>,
        auto_route_roles: bool,
        virtual_role_devices: bool,
        app_role_overrides: BTreeMap<String, String>,
    ) -> Self {
        Self::start_full_mode(
            comms_sink,
            media_sink,
            comms_source,
            media_source,
            auto_route_roles,
            virtual_role_devices,
            app_role_overrides,
            true,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_full_mode(
        comms_sink: Option<String>,
        media_sink: Option<String>,
        comms_source: Option<String>,
        media_source: Option<String>,
        auto_route_roles: bool,
        virtual_role_devices: bool,
        app_role_overrides: BTreeMap<String, String>,
        manage_audio_daemons: bool,
        saved_brightness_pct: Option<u8>,
        saved_bluetooth_enabled: Option<bool>,
    ) -> Self {
        let initial_bri = saved_brightness_pct.map(|v| v.clamp(5, 100)).unwrap_or(80);
        let mut init = SystemSnapshot::default();
        init.comms_sink = comms_sink;
        init.media_sink = media_sink;
        init.comms_source = comms_source;
        init.media_source = media_source;
        init.auto_route_roles = auto_route_roles;
        init.virtual_role_devices = virtual_role_devices;
        init.app_role_overrides = app_role_overrides;
        init.brightness_pct = initial_bri;
        init.dynamic_effective_brightness_pct = initial_bri;
        if let Some(bt_on) = saved_bluetooth_enabled {
            init.bluetooth_on = bt_on;
        }

        let snapshot = Arc::new(Mutex::new(init));
        let version_atomic = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel::<SysCommand>();
        let pairing = Arc::new(PairingResponder::new());
        let snap_bg = Arc::clone(&snapshot);
        let ver_bg = Arc::clone(&version_atomic);
        let pair_bg = Arc::clone(&pairing);
        let tx_bg = tx.clone();

        thread::Builder::new()
            .name("velox-sysctrl".to_string())
            .spawn(move || {
                worker_loop(
                    snap_bg,
                    ver_bg,
                    rx,
                    manage_audio_daemons,
                    pair_bg,
                    tx_bg,
                    saved_brightness_pct,
                    saved_bluetooth_enabled,
                )
            })
            .ok();

        Self {
            snapshot,
            version_atomic,
            tx,
            pairing,
        }
    }

    /// Restores persisted audio levels/mutes, DSP profile, monitor brightness, and power profile from config.
    pub fn restore_saved_hardware(&self, cfg: &Config) {
        self.sync_audio_dsp_from_config(cfg);
        let max_vol = cfg.max_hardware_volume_pct();
        if let Some(pct) = cfg.saved_volume_pct {
            self.send(SysCommand::SetSinkVolume {
                name: "@DEFAULT_SINK@".to_string(),
                pct: pct.min(max_vol),
            });
        }
        if let Some(muted) = cfg.saved_muted {
            self.send(SysCommand::SetSinkMute {
                name: "@DEFAULT_SINK@".to_string(),
                muted,
            });
        }
        if let Some(mic_pct) = cfg.saved_mic_volume_pct {
            self.send(SysCommand::SetSourceVolume {
                name: "@DEFAULT_SOURCE@".to_string(),
                pct: mic_pct.min(max_vol),
            });
        }
        if let Some(mic_muted) = cfg.saved_mic_muted {
            self.send(SysCommand::SetSourceMute {
                name: "@DEFAULT_SOURCE@".to_string(),
                muted: mic_muted,
            });
        }
        if let Some(bri) = cfg.saved_brightness_pct {
            self.send(SysCommand::SetBrightness {
                pct: bri.clamp(5, 100),
            });
        }
        if let Some(bt_on) = cfg.saved_bluetooth_enabled {
            self.send(SysCommand::SetBluetoothPower {
                enabled: bt_on,
                startup_enforce: true,
            });
        }
        if let Some(ref prof) = cfg.saved_power_profile {
            self.send(SysCommand::SetPowerProfile {
                profile: prof.clone(),
            });
        }
        self.send(SysCommand::SetDisabledAudioLists {
            sinks: cfg.disabled_audio_sinks.clone(),
            sources: cfg.disabled_audio_sources.clone(),
        });
        for name in &cfg.disabled_audio_sinks {
            self.send(SysCommand::SetAudioDeviceDisabled {
                is_input: false,
                name: name.clone(),
                disabled: true,
            });
        }
        for name in &cfg.disabled_audio_sources {
            self.send(SysCommand::SetAudioDeviceDisabled {
                is_input: true,
                name: name.clone(),
                disabled: true,
            });
        }
        self.send(SysCommand::ConfigureMemoryPolicy {
            auto_clean: cfg.auto_clean_ram_cache,
            threshold_pct: cfg.ram_cache_threshold_pct,
            prewarm: cfg.app_prewarm_cache,
            prewarm_bins: vec![
                cfg.terminal_cmd.clone(),
                cfg.browser_cmd.clone(),
                cfg.files_cmd.clone(),
                cfg.settings_cmd.clone(),
            ],
        });
    }

    pub fn snapshot(&self) -> SystemSnapshot {
        self.snapshot.lock().unwrap().clone()
    }

    /// Lock-free fast-path check so compositor frames never block or stall on mutex contention.
    pub fn snapshot_if_changed(&self, cur_version: u64) -> Option<SystemSnapshot> {
        if self.version_atomic.load(Ordering::Acquire) == cur_version {
            return None;
        }
        let guard = self.snapshot.try_lock().ok()?;
        if guard.version == cur_version {
            None
        } else {
            Some(guard.clone())
        }
    }

    pub fn send(&self, cmd: SysCommand) {
        {
            let mut snap = self.snapshot.lock().unwrap();
            let max_pct = snap.max_volume_pct();
            match &cmd {
                SysCommand::SetSinkVolume { name, pct } => {
                    let target = snap.resolve_sink_target_name(name);
                    let clamped = (*pct).min(max_pct);
                    for s in &mut snap.sinks {
                        if s.name == target || (target == "@DEFAULT_SINK@" && s.is_default) {
                            s.volume_pct = clamped;
                        }
                    }
                    snap.version += 1;
                }
                SysCommand::ToggleSinkMute { name } => {
                    let target = snap.resolve_sink_target_name(name);
                    for s in &mut snap.sinks {
                        if s.name == target || (target == "@DEFAULT_SINK@" && s.is_default) {
                            s.muted = !s.muted;
                        }
                    }
                    snap.version += 1;
                }
                SysCommand::SetSinkMute { name, muted } => {
                    let target = snap.resolve_sink_target_name(name);
                    for s in &mut snap.sinks {
                        if s.name == target || (target == "@DEFAULT_SINK@" && s.is_default) {
                            s.muted = *muted;
                        }
                    }
                    snap.version += 1;
                }
                SysCommand::SetDefaultSink { name } => {
                    if snap.dsp_params.enabled && snap.dsp_active && !is_velox_virtual_device(name) {
                        snap.dsp_target_sink = Some(name.clone());
                    } else {
                        for s in &mut snap.sinks {
                            s.is_default = &s.name == name;
                        }
                        snap.default_sink = name.clone();
                    }
                    snap.version += 1;
                }
                SysCommand::SetSourceVolume { name, pct } => {
                    let clamped = (*pct).min(max_pct);
                    for s in &mut snap.sources {
                        if &s.name == name || (name == "@DEFAULT_SOURCE@" && s.is_default) {
                            s.volume_pct = clamped;
                        }
                    }
                    snap.version += 1;
                }
                SysCommand::ToggleSourceMute { name } => {
                    for s in &mut snap.sources {
                        if &s.name == name || (name == "@DEFAULT_SOURCE@" && s.is_default) {
                            s.muted = !s.muted;
                        }
                    }
                    snap.version += 1;
                }
                SysCommand::SetSourceMute { name, muted } => {
                    for s in &mut snap.sources {
                        if &s.name == name || (name == "@DEFAULT_SOURCE@" && s.is_default) {
                            s.muted = *muted;
                        }
                    }
                    snap.version += 1;
                }
                SysCommand::SetDefaultSource { name } => {
                    for s in &mut snap.sources {
                        s.is_default = &s.name == name;
                    }
                    snap.default_source = name.clone();
                    snap.version += 1;
                }
                SysCommand::SetAudioDeviceDisabled {
                    is_input,
                    name,
                    disabled,
                } => {
                    let list = if *is_input {
                        &mut snap.sources
                    } else {
                        &mut snap.sinks
                    };
                    for d in list.iter_mut() {
                        if &d.name == name {
                            d.disabled = *disabled;
                            if *disabled {
                                d.muted = true;
                                d.is_default = false;
                            } else {
                                d.muted = false;
                            }
                        }
                    }
                    if *disabled {
                        if !is_input && snap.default_sink == *name {
                            if let Some(next_name) = snap.sinks.iter().find(|s| !s.disabled).map(|s| s.name.clone()) {
                                snap.default_sink = next_name.clone();
                                for s in &mut snap.sinks {
                                    s.is_default = s.name == next_name;
                                }
                            }
                        } else if *is_input && snap.default_source == *name {
                            if let Some(next_name) = snap.sources.iter().find(|s| !s.disabled).map(|s| s.name.clone()) {
                                snap.default_source = next_name.clone();
                                for s in &mut snap.sources {
                                    s.is_default = s.name == next_name;
                                }
                            }
                        }
                    }
                    snap.version += 1;
                }
                SysCommand::SetDisabledAudioLists { sinks, sources } => {
                    for d in &mut snap.sinks {
                        d.disabled = sinks.contains(&d.name);
                    }
                    for d in &mut snap.sources {
                        d.disabled = sources.contains(&d.name);
                    }
                    snap.version += 1;
                }
                SysCommand::SetStreamVolume {
                    is_input,
                    index,
                    pct,
                } => {
                    let list = if *is_input {
                        &mut snap.source_outputs
                    } else {
                        &mut snap.sink_inputs
                    };
                    if let Some(st) = list.iter_mut().find(|s| s.index == *index) {
                        st.volume_pct = (*pct).min(max_pct);
                    }
                    snap.version += 1;
                }
                SysCommand::ToggleStreamMute { is_input, index } => {
                    let list = if *is_input {
                        &mut snap.source_outputs
                    } else {
                        &mut snap.sink_inputs
                    };
                    if let Some(st) = list.iter_mut().find(|s| s.index == *index) {
                        st.muted = !st.muted;
                    }
                    snap.version += 1;
                }
                SysCommand::SetBrightness { pct } | SysCommand::SyncSavedBrightness { pct } => {
                    let clamped = (*pct).clamp(5, 100);
                    snap.brightness_pct = clamped;
                    snap.dynamic_effective_brightness_pct = clamped;
                    snap.version += 1;
                }
                SysCommand::SetDynamicBacklight { pct } => {
                    snap.dynamic_effective_brightness_pct = pct
                        .map(|v| v.clamp(5, 100))
                        .unwrap_or(snap.brightness_pct);
                    snap.version += 1;
                }
                SysCommand::RouteRole {
                    is_comms,
                    target_sink,
                } => {
                    if *is_comms {
                        snap.comms_sink = target_sink.clone();
                    } else {
                        snap.media_sink = target_sink.clone();
                    }
                    snap.version += 1;
                }
                SysCommand::RouteInputRole {
                    is_comms,
                    target_source,
                } => {
                    if *is_comms {
                        snap.comms_source = target_source.clone();
                    } else {
                        snap.media_source = target_source.clone();
                    }
                    snap.version += 1;
                }
                SysCommand::SetAutoRouteRoles { enabled } => {
                    snap.auto_route_roles = *enabled;
                    snap.version += 1;
                }
                SysCommand::SetVirtualRoleDevices { enabled } => {
                    snap.virtual_role_devices = *enabled;
                    snap.version += 1;
                }
                SysCommand::SetAudioRoleOverrides { overrides } => {
                    snap.app_role_overrides = overrides.clone();
                    let SystemSnapshot {
                        ref mut sink_inputs,
                        ref mut source_outputs,
                        ref app_role_overrides,
                        ..
                    } = *snap;
                    for st in sink_inputs.iter_mut().chain(source_outputs.iter_mut()) {
                        st.is_comms = resolve_stream_role_with_overrides(
                            &st.app_name,
                            &st.app_binary,
                            st.auto_is_comms,
                            app_role_overrides,
                        );
                    }
                    snap.version += 1;
                }
                SysCommand::SetPreventClipping { enabled } => {
                    snap.prevent_clipping = *enabled;
                    if *enabled {
                        for s in &mut snap.sinks {
                            s.volume_pct = s.volume_pct.min(100);
                        }
                        for s in &mut snap.sources {
                            s.volume_pct = s.volume_pct.min(100);
                        }
                        for st in &mut snap.sink_inputs {
                            st.volume_pct = st.volume_pct.min(100);
                        }
                        for st in &mut snap.source_outputs {
                            st.volume_pct = st.volume_pct.min(100);
                        }
                    }
                    snap.version += 1;
                }
                SysCommand::SetDspConfig {
                    params,
                    quantum,
                    sample_rate,
                    apply_to_comms,
                } => {
                    let clean = params.sanitized();
                    if let Some(shm) = ShmMapping::open_or_create_default() {
                        shm.as_ref().write_params(&clean);
                    }
                    snap.dsp_params = clean;
                    snap.dsp_quantum = (*quantum).clamp(128, 2048);
                    snap.dsp_sample_rate = (*sample_rate).clamp(44100, 192000);
                    snap.dsp_apply_to_comms = *apply_to_comms;
                    snap.version += 1;
                }
                SysCommand::SyncDeviceProfiles {
                    active_profile,
                    device_profiles,
                    custom_profile_overrides,
                    device_states,
                    recent_output_devices,
                } => {
                    snap.active_device_profile = active_profile.clone();
                    snap.device_profiles = device_profiles.clone();
                    snap.custom_profile_overrides = custom_profile_overrides.clone();
                    snap.device_states = device_states.clone();
                    snap.recent_output_devices = recent_output_devices.clone();
                    for (k, st) in device_states {
                        if let Some(ref m) = st.bt_preferred_mode {
                            snap.bt_preferred_modes.insert(k.clone(), m.clone());
                        }
                    }
                    snap.resolved_device_profile = resolve_active_profile_id_for_snapshot(&snap);
                    snap.version += 1;
                }
                SysCommand::ApplyBluetoothAudioMode { mac, name, mode } => {
                    if mode != "keep" {
                        let mac_us = mac.replace(':', "_").to_ascii_lowercase();
                        snap.bt_preferred_modes
                            .insert(canonical_audio_device_key(mac), mode.clone());
                        snap.bt_preferred_modes
                            .insert(format!("bluez_output.{mac_us}"), mode.clone());
                        let lbl = match mode.as_str() {
                            "mic_audio" => "Mic + Audio",
                            "audio_only" => "HD Stereo",
                            "mic_only" => "Mic Only",
                            _ => "Auto",
                        };
                        snap.bt_status_msg = format!("Switching {name} to {lbl}...");
                    }
                    snap.version += 1;
                }
                SysCommand::RespondBluetoothPairing {
                    prompt_id,
                    accepted,
                    input,
                } => {
                    self.pairing.submit(*prompt_id, *accepted, input.clone());
                    if snap
                        .bt_pairing_prompt
                        .as_ref()
                        .is_some_and(|p| p.id == *prompt_id)
                    {
                        snap.bt_pairing_prompt = None;
                    }
                    snap.bt_status_msg = if *accepted {
                        "Completing Bluetooth pairing...".to_string()
                    } else {
                        "Bluetooth pairing cancelled".to_string()
                    };
                    snap.version += 1;
                    self.version_atomic.store(snap.version, Ordering::Release);
                    return;
                }
                SysCommand::SetShowSystemProcesses { enabled } => {
                    snap.show_system_processes = *enabled;
                    snap.version += 1;
                }
                SysCommand::KillProcess { pids, .. } => {
                    let tree = collect_process_tree(pids, true);
                    snap.bg_apps
                        .retain(|p| !p.pids.iter().any(|id| pids.contains(id) || tree.contains(id)));
                    snap.version += 1;
                }
                SysCommand::MediaCyclePlayer => {
                    if !snap.media_players.is_empty() {
                        snap.active_media_player =
                            (snap.active_media_player + 1) % snap.media_players.len();
                        snap.version += 1;
                    }
                }
                SysCommand::ToggleBluetooth => {
                    let next_on = !snap.bluetooth_on;
                    apply_bt_optimistic_snapshot(&mut snap, next_on);
                }
                SysCommand::SetBluetoothPower { enabled, .. } => {
                    apply_bt_optimistic_snapshot(&mut snap, *enabled);
                }
                SysCommand::ScanBluetooth => {
                    snap.bt_scanning = true;
                    snap.bt_status_msg = "Scanning nearby Bluetooth devices...".to_string();
                    snap.version += 1;
                }
                SysCommand::ConnectBluetooth { .. } => {
                    snap.bt_status_msg = "Connecting Bluetooth device...".to_string();
                    snap.version += 1;
                }
                SysCommand::DisconnectBluetooth { .. } => {
                    snap.bt_status_msg = "Disconnecting Bluetooth device...".to_string();
                    snap.version += 1;
                }
                SysCommand::ForgetBluetooth { mac } => {
                    snap.bt_devices.retain(|d| !d.mac.eq_ignore_ascii_case(mac));
                    snap.bt_status_msg = "Removing paired Bluetooth device...".to_string();
                    snap.version += 1;
                }
                SysCommand::SetBluetoothCodec {
                    mac,
                    name,
                    profile_id,
                    codec_label,
                } => {
                    let is_hfp = is_hfp_profile(profile_id);
                    let next_mode = if is_hfp { "mic_audio" } else { "audio_only" };
                    let mac_us = mac.replace(':', "_").to_ascii_lowercase();
                    snap.bt_preferred_modes
                        .insert(canonical_audio_device_key(mac), next_mode.to_string());
                    snap.bt_preferred_modes
                        .insert(format!("bluez_output.{mac_us}"), next_mode.to_string());
                    for dev in &mut snap.bt_audio_devices {
                        if dev.mac.eq_ignore_ascii_case(mac) {
                            dev.active_profile = profile_id.clone();
                            dev.active_codec_label = codec_label.clone();
                            dev.active_mode = next_mode.to_string();
                            for c in &mut dev.available_codecs {
                                c.active = c.profile_id == *profile_id;
                            }
                        }
                    }
                    snap.bt_status_msg = format!("Switching {name} codec to {codec_label}...");
                    snap.version += 1;
                }
                SysCommand::MediaPlayPause => {
                    let idx = snap.active_media_player;
                    if let Some(p) = snap.media_players.get_mut(idx) {
                        p.playback_status = if p.is_playing() {
                            "Paused".to_string()
                        } else {
                            "Playing".to_string()
                        };
                        snap.version += 1;
                    }
                }
                _ => {}
            }
            self.version_atomic.store(snap.version, Ordering::Release);
        }
        let _ = self.tx.send(cmd);
    }
}

fn record_hw_history(history: &mut Vec<String>, hw_sink: &str) {
    let trimmed = hw_sink.trim();
    if trimmed.is_empty() || is_velox_virtual_device(trimmed) {
        return;
    }
    let canon = canonical_audio_device_key(trimmed);
    history.retain(|s| s != trimmed && canonical_audio_device_key(s) != canon);
    history.insert(0, trimmed.to_string());
    history.truncate(12);
}

fn lookup_saved_device_state<'a>(
    hw_sink: &str,
    device_states: &'a BTreeMap<String, SavedDeviceAudioState>,
) -> Option<&'a SavedDeviceAudioState> {
    let trimmed = hw_sink.trim();
    if trimmed.is_empty() {
        return None;
    }
    device_states
        .get(trimmed)
        .or_else(|| device_states.get(&canonical_audio_device_key(trimmed)))
}

fn lookup_bt_preferred_mode(
    mac: &str,
    sink_name: Option<&str>,
    bt_preferred_modes: &BTreeMap<String, String>,
    device_states: &BTreeMap<String, SavedDeviceAudioState>,
) -> Option<String> {
    let mac_us = mac.replace(':', "_").to_ascii_lowercase();
    let bt_key = format!("bluez_output.{mac_us}");
    let mac_canon = canonical_audio_device_key(mac);
    bt_preferred_modes
        .get(&bt_key)
        .or_else(|| bt_preferred_modes.get(&mac_canon))
        .or_else(|| {
            sink_name.and_then(|sn| {
                bt_preferred_modes
                    .get(sn)
                    .or_else(|| bt_preferred_modes.get(&canonical_audio_device_key(sn)))
            })
        })
        .or_else(|| {
            bt_preferred_modes
                .iter()
                .find(|(k, _)| {
                    let kl = k.to_ascii_lowercase();
                    kl == mac_canon || kl.contains(&mac_us)
                })
                .map(|(_, v)| v)
        })
        .cloned()
        .or_else(|| {
            sink_name
                .and_then(|sn| lookup_saved_device_state(sn, device_states))
                .or_else(|| lookup_saved_device_state(&bt_key, device_states))
                .and_then(|st| st.bt_preferred_mode.clone())
        })
}

fn sink_matches_bt_mac(sink_name: &str, mac: &str) -> bool {
    let up_sink = sink_name.to_ascii_uppercase();
    let mac_us = mac.replace(':', "_").to_ascii_uppercase();
    let mac_col = mac.to_ascii_uppercase();
    up_sink.contains(&mac_us) || up_sink.contains(&mac_col)
}

fn has_live_comms_mic_capture(
    source_outputs: &[AudioStream],
    _sources: &[AudioDevice],
) -> bool {
    source_outputs.iter().any(|st| {
        if st.corked || st.is_monitor || st.dont_move {
            return false;
        }
        let mlow = st.media_name.to_ascii_lowercase();
        let alow = st.app_name.to_ascii_lowercase();
        let blow = st.app_binary.to_ascii_lowercase();
        if mlow.contains("peak detect")
            || alow == "pavucontrol"
            || alow == "pulseaudio volume control"
            || blow == "cava"
            || alow.contains("xdg-desktop-portal")
            || blow.contains("xdg-desktop-portal")
        {
            return false;
        }
        st.is_comms
    })
}

fn pick_non_bt_default_source(
    preferred: Option<&str>,
    fallback_media: Option<&str>,
    sources: &[AudioDevice],
) -> Option<String> {
    let valid = |name: &str| {
        sources.iter().find(|s| {
            s.name == name
                && !s.disabled
                && !s.is_virtual_role
                && !s.name.starts_with("bluez_input.")
        })
    };
    if let Some(d) = preferred.and_then(valid) {
        return Some(d.name.clone());
    }
    if let Some(d) = fallback_media.and_then(valid) {
        return Some(d.name.clone());
    }
    sources
        .iter()
        .find(|s| !s.disabled && !s.is_virtual_role && !s.name.starts_with("bluez_input."))
        .map(|s| s.name.clone())
}

fn spawn_pipewire_event_watcher(tx_self: mpsc::Sender<SysCommand>) {
    thread::Builder::new()
        .name("velox-pw-events".to_string())
        .spawn(move || loop {
            let Ok(mut child) = Command::new("pactl")
                .args(["subscribe"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                thread::sleep(Duration::from_secs(3));
                continue;
            };
            if let Some(stdout) = child.stdout.take() {
                let reader = BufReader::new(stdout);
                let mut last_sent = Instant::now() - Duration::from_secs(1);
                for line in reader.lines().map_while(Result::ok) {
                    let low = line.to_ascii_lowercase();
                    let interesting = (low.contains(" on sink")
                        || low.contains(" on source")
                        || low.contains(" on card"))
                        && (low.contains("'remove'")
                            || low.contains("'new'")
                            || low.contains("'change'"));
                    if interesting && last_sent.elapsed() >= Duration::from_millis(120) {
                        last_sent = Instant::now();
                        if tx_self.send(SysCommand::AudioTopologyChanged).is_err() {
                            let _ = child.kill();
                            let _ = child.wait();
                            return;
                        }
                    }
                }
            }
            let _ = child.wait();
            thread::sleep(Duration::from_millis(1500));
        })
        .ok();
}

fn pick_fallback_sink_from_history(
    disconnected_sink: &str,
    history: &[String],
    sinks: &[AudioDevice],
) -> Option<String> {
    let bad_canon = canonical_audio_device_key(disconnected_sink);
    let is_valid = |s: &AudioDevice| !s.disabled && !s.is_virtual_role && s.name != VELOX_DSP_SINK;
    for prev in history {
        let prev_canon = canonical_audio_device_key(prev);
        if prev == disconnected_sink || prev_canon == bad_canon {
            continue;
        }
        if let Some(found) = sinks
            .iter()
            .find(|s| is_valid(s) && (s.name == *prev || canonical_audio_device_key(&s.name) == prev_canon))
        {
            return Some(found.name.clone());
        }
    }
    if let Some(non_hdmi) = sinks.iter().find(|s| {
        is_valid(s)
            && s.name != disconnected_sink
            && canonical_audio_device_key(&s.name) != bad_canon
            && !s.name.to_ascii_lowercase().contains("hdmi")
    }) {
        return Some(non_hdmi.name.clone());
    }
    sinks
        .iter()
        .find(|s| {
            is_valid(s)
                && s.name != disconnected_sink
                && canonical_audio_device_key(&s.name) != bad_canon
        })
        .map(|s| s.name.clone())
}

fn apply_bt_optimistic_snapshot(snap: &mut SystemSnapshot, next_on: bool) {
    snap.bluetooth_on = next_on;
    snap.bt_status_msg = if next_on {
        "Turning Bluetooth ON (unblocking rfkill)...".to_string()
    } else {
        "Turning Bluetooth OFF...".to_string()
    };
    if !next_on {
        snap.bluetooth_connected_device.clear();
        snap.bt_devices.clear();
        snap.bt_audio_devices.clear();
    }
    snap.version += 1;
}

/// Reconciles periodic hardware brightness polling (`polled = (pct, supported)`) with
/// the compositor's current cached brightness and any user/config-restored target.
/// Returns `(next_pct, supported, should_reapply_target)`.
pub fn reconcile_polled_brightness(
    current_pct: u8,
    explicit_target: Option<u8>,
    is_sysfs: bool,
    restore_active: bool,
    polled: (u8, bool),
    since_last_apply: Duration,
) -> (u8, bool, bool) {
    let fallback = explicit_target.unwrap_or(current_pct).clamp(5, 100);
    if !polled.1 {
        // Preserve the user's or saved brightness when DDC/CI or sysfs cannot be read.
        return (fallback, false, false);
    }
    if since_last_apply < Duration::from_secs(6) {
        return (fallback, true, false);
    }
    if let Some(target) = explicit_target.map(|v| v.clamp(5, 100)) {
        if restore_active && polled.0 != target {
            // Display finished waking from sleep/boot with stale brightness (e.g. 80%); re-apply target.
            return (target, true, true);
        }
        if !is_sysfs {
            // External desktop monitors/TVs over DDC/CI frequently ignore or reset VCP 10 (e.g. back to 80%);
            // never let passive polling clobber the user's explicit brightness setting.
            return (target, true, false);
        }
    }
    (polled.0.clamp(5, 100), true, false)
}

fn poll_and_enforce_bt_status(
    desired_power: Option<bool>,
    enforce_until: Option<Instant>,
    now: Instant,
) -> (bool, String) {
    let status = query_bluetooth_status();
    if let (Some(desired), Some(deadline)) = (desired_power, enforce_until) {
        if now <= deadline && status.0 != desired {
            return set_bluetooth_power(desired);
        }
    }
    status
}

fn apply_bluetooth_power_command(
    snapshot: &Arc<Mutex<SystemSnapshot>>,
    version_atomic: &Arc<AtomicU64>,
    explicit_target: Option<bool>,
    bt_audio_devices: &[BluetoothAudioDevice],
) -> ((bool, String), Vec<BluetoothDevice>) {
    let target_on = explicit_target.unwrap_or_else(|| !query_bluetooth_status().0);
    let (now_on, msg) = set_bluetooth_power(target_on);
    let (connected_name, bt_devs) = if now_on {
        let status = query_bluetooth_status();
        let devs = query_bt_devices(bt_audio_devices);
        let conn = if status.1.is_empty() {
            devs.iter()
                .find(|d| d.connected)
                .map(|d| d.name.clone())
                .unwrap_or_default()
        } else {
            status.1
        };
        (conn, devs)
    } else {
        (String::new(), Vec::new())
    };
    let mut g = snapshot.lock().unwrap();
    g.bluetooth_on = now_on;
    g.bluetooth_connected_device = connected_name.clone();
    g.bt_devices = bt_devs.clone();
    g.bt_scanning = false;
    g.bt_status_msg = msg;
    g.version = version_atomic.fetch_add(1, Ordering::Relaxed) + 1;
    ((now_on, connected_name), bt_devs)
}

#[allow(clippy::too_many_arguments)]
fn worker_loop(
    snapshot: Arc<Mutex<SystemSnapshot>>,
    version_atomic: Arc<AtomicU64>,
    rx: mpsc::Receiver<SysCommand>,
    manage_audio_daemons: bool,
    pairing: Arc<PairingResponder>,
    tx_self: mpsc::Sender<SysCommand>,
    saved_brightness_pct: Option<u8>,
    saved_bluetooth_enabled: Option<bool>,
) {
    let mut last_audio_poll = Instant::now() - Duration::from_secs(60);
    let mut last_brightness_poll = Instant::now() - Duration::from_secs(60);
    let mut last_sys_poll = Instant::now() - Duration::from_secs(60);
    let mut last_proc_poll = Instant::now() - Duration::from_secs(60);
    let mut last_mem_poll = Instant::now() - Duration::from_secs(60);
    let mut last_auto_clean = Instant::now() - Duration::from_secs(60);
    let mut last_prewarm = Instant::now() - Duration::from_secs(60);
    let mut cached_audio = SystemSnapshot::default();
    let initial_bri = saved_brightness_pct.map(|v| v.clamp(5, 100));
    let mut cached_brightness: (u8, bool) = (initial_bri.unwrap_or(80), false);
    let mut explicit_brightness_target: Option<u8> = initial_bri;
    let brightness_restore_until: Option<Instant> = if manage_audio_daemons {
        initial_bri.map(|_| Instant::now() + Duration::from_secs(30))
    } else {
        None
    };
    let mut brightness_restore_reapplies: u8 = 0;
    let mut dynamic_backlight_target: Option<u8> = None;
    let mut last_applied_hw_backlight: u8 = cached_brightness.0;
    let mut last_hw_backlight_apply = Instant::now() - Duration::from_secs(60);
    let mut cached_net = ("Online".to_string(), true);
    let mut cached_bt = (saved_bluetooth_enabled.unwrap_or(false), String::new());
    let mut desired_bt_power: Option<bool> = saved_bluetooth_enabled;
    let mut bt_startup_enforce_until: Option<Instant> =
        if manage_audio_daemons && saved_bluetooth_enabled.is_some() {
            Some(Instant::now() + Duration::from_secs(30))
        } else {
            None
        };
    let mut cached_bt_devices: Vec<BluetoothDevice> = Vec::new();
    let mut cached_bt_audio: Vec<BluetoothAudioDevice> = Vec::new();
    let mut last_bt_dev_poll = Instant::now() - Duration::from_secs(60);
    let mut cached_media: Vec<MediaPlayerInfo> = Vec::new();
    let mut cached_power = "balanced".to_string();
    let mut cached_mouse_batteries: Vec<MouseBatteryInfo> = Vec::new();
    let mut cached_procs: Vec<BgProcess> = Vec::new();
    let mut cached_mem = read_memory_telemetry();
    let mut auto_clean_mem = true;
    let mut ram_threshold_pct = 78u8;
    let mut prewarm_enabled = true;
    let mut prewarm_defaults: Vec<String> = Vec::new();
    let mut disabled_sinks: Vec<String> = Vec::new();
    let mut disabled_sources: Vec<String> = Vec::new();
    let mut cleanups_done = 0u32;
    let mut last_reclaimed_mb = 0u32;
    let mut prewarmed_count = 0u16;
    let mut seen_stream_ids: Vec<u32> = Vec::new();
    let mut seen_source_ids: Vec<u32> = Vec::new();
    let mut dsp_mgr = VeloxAudioDspManager::default();
    let mut preferred_hw_sink: Option<String> = None;
    let mut dsp_was_live = false;
    let mut dsp_last_active_frames = 0u64;
    let mut dsp_last_active_at = Instant::now();
    let mut last_auto_applied_hw_sig: Option<(String, String)> = None;
    let mut last_pw_clock_sig: Option<(String, u32, u32)> = None;
    let is_laptop_chassis = detect_laptop_chassis();
    let mut prev_bt_macs: Vec<String> = Vec::new();
    let mut bt_baseline_init = false;
    let mut bt_connect_event_seq = 0u64;
    let mut last_bt_connected: Option<BluetoothAudioDevice> = None;
    let mut hw_fallback_history: Vec<String> = Vec::new();
    let mut last_known_hw_sink: Option<String> = None;
    let mut active_bt_mic_source: Option<String> = None;
    let mut bt_auto_hfp_mac: Option<String> = None;
    let mut bt_comms_first_seen_at: Option<Instant> = None;
    let mut bt_comms_last_active_at: Option<Instant> = None;
    let mut bt_hfp_cooldown_until: Option<Instant> = None;
    let mut bt_profile_switch_guard_until: Option<(String, Instant)> = None;
    let mut bt_pre_hfp_default_source: Option<String> = None;
    let mut device_restore_event_seq = 0u64;
    let mut restored_device_sink: Option<String> = None;
    let mut restored_device_state: Option<SavedDeviceAudioState> = None;
    let mut device_switch_banner = String::new();
    let bt_pair_running = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut pending_sigkill: Vec<(u32, Instant)> = Vec::new();
    let mut recently_killed: Vec<(u32, Instant)> = Vec::new();
    let mut queued_first: Option<SysCommand> = None;

    if manage_audio_daemons {
        spawn_pipewire_event_watcher(tx_self.clone());
    }

    loop {
        let mut pending_cmds = Vec::new();
        if let Some(first) = queued_first.take() {
            pending_cmds.push(first);
        }
        while let Ok(cmd) = rx.try_recv() {
            pending_cmds.push(cmd);
        }

        let mut latest_brightness: Option<u8> = None;
        let mut latest_sync_brightness: Option<u8> = None;
        let mut latest_dyn_backlight: Option<Option<u8>> = None;
        let mut latest_bt_power: Option<(bool, bool)> = None;
        let mut bt_toggle_count: u8 = 0;
        let mut did_audio_cmd = false;
        let mut did_sys_cmd = false;
        let mut did_proc_cmd = false;
        let mut did_mem_cmd = false;

        for cmd in pending_cmds {
            match cmd {
                SysCommand::RefreshNow => {
                    did_audio_cmd = true;
                    did_sys_cmd = true;
                    did_proc_cmd = true;
                    did_mem_cmd = true;
                }
                SysCommand::AudioTopologyChanged => {
                    did_audio_cmd = true;
                    did_sys_cmd = true;
                }
                SysCommand::SetBrightness { pct } => {
                    latest_brightness = Some(pct.clamp(5, 100));
                }
                SysCommand::SyncSavedBrightness { pct } => {
                    latest_sync_brightness = Some(pct.clamp(5, 100));
                }
                SysCommand::SetDynamicBacklight { pct } => {
                    latest_dyn_backlight = Some(pct.map(|v| v.clamp(5, 100)));
                }
                SysCommand::SetBluetoothPower {
                    enabled,
                    startup_enforce,
                } => {
                    latest_bt_power = Some((enabled, startup_enforce));
                }
                SysCommand::ToggleBluetooth => {
                    if let Some((cur, _)) = latest_bt_power {
                        latest_bt_power = Some((!cur, false));
                    } else {
                        bt_toggle_count = bt_toggle_count.wrapping_add(1);
                    }
                }
                SysCommand::SetShowSystemProcesses { .. } => {
                    did_proc_cmd = true;
                }
                SysCommand::KillProcess { pids, force } => {
                    kill_pids(&pids, force, &mut pending_sigkill, &mut recently_killed);
                    did_proc_cmd = true;
                }
                SysCommand::CleanRamCache { deep_kernel } => {
                    let (reclaimed, _dropped) = perform_cache_cleanup(deep_kernel);
                    cleanups_done = cleanups_done.saturating_add(1);
                    last_reclaimed_mb = reclaimed;
                    last_auto_clean = Instant::now();
                    did_mem_cmd = true;
                }
                SysCommand::ConfigureMemoryPolicy {
                    auto_clean,
                    threshold_pct,
                    prewarm,
                    prewarm_bins,
                } => {
                    auto_clean_mem = auto_clean;
                    ram_threshold_pct = threshold_pct.clamp(50, 95);
                    prewarm_enabled = prewarm;
                    prewarm_defaults = prewarm_bins;
                    did_mem_cmd = true;
                }
                SysCommand::SetDisabledAudioLists { sinks, sources } => {
                    disabled_sinks = sinks;
                    disabled_sources = sources;
                    did_audio_cmd = true;
                }
                SysCommand::SetAudioDeviceDisabled {
                    is_input,
                    name,
                    disabled,
                } => {
                    let target_list = if is_input {
                        &mut disabled_sources
                    } else {
                        &mut disabled_sinks
                    };
                    if disabled {
                        if !target_list.contains(&name) {
                            target_list.push(name.clone());
                        }
                    } else {
                        target_list.retain(|n| n != &name);
                    }
                    did_audio_cmd = true;
                    run_sys_command(
                        &snapshot,
                        SysCommand::SetAudioDeviceDisabled {
                            is_input,
                            name,
                            disabled,
                        },
                    );
                }
                SysCommand::SetPreventClipping { enabled } => {
                    if enabled {
                        enforce_unity_volume_cap(&cached_audio);
                    }
                    did_audio_cmd = true;
                }
                SysCommand::SetDspConfig { ref params, .. } => {
                    dsp_mgr.write_params_if_dirty(params, true);
                    did_audio_cmd = true;
                }
                SysCommand::SyncDeviceProfiles { .. } => {
                    did_audio_cmd = true;
                }
                SysCommand::MaximizeHardwareDac { sink, sample_rate } => {
                    if let Some(ref s) = sink {
                        preferred_hw_sink = Some(s.clone());
                    }
                    maximize_hardware_dac(sink.as_deref(), sample_rate);
                    last_pw_clock_sig = None;
                    did_audio_cmd = true;
                }
                SysCommand::ApplyBluetoothAudioMode { mac, name, mode } => {
                    let eff_mode = if mode == "auto" {
                        if has_live_comms_mic_capture(
                            &cached_audio.source_outputs,
                            &cached_audio.sources,
                        ) {
                            "mic_audio"
                        } else {
                            "audio_only"
                        }
                    } else {
                        mode.as_str()
                    };
                    if eff_mode == "audio_only" && bt_auto_hfp_mac.as_deref() == Some(mac.as_str()) {
                        bt_auto_hfp_mac = None;
                    }
                    if matches!(eff_mode, "mic_audio" | "mic_only")
                        && bt_pre_hfp_default_source.is_none()
                    {
                        bt_pre_hfp_default_source = pick_non_bt_default_source(
                            snapshot.lock().unwrap().comms_source.as_deref(),
                            snapshot.lock().unwrap().media_source.as_deref(),
                            &cached_audio.sources,
                        );
                    }
                    bt_profile_switch_guard_until =
                        Some((mac.clone(), Instant::now() + Duration::from_millis(2600)));
                    let (bt_sink, bt_src) = apply_bluetooth_audio_mode(&mac, &name, eff_mode);
                    if let Some(ref s) = bt_sink {
                        preferred_hw_sink = Some(s.clone());
                        last_auto_applied_hw_sig = None;
                        last_pw_clock_sig = None;
                    }
                    if matches!(eff_mode, "mic_audio" | "mic_only") {
                        if mode == "auto" {
                            bt_auto_hfp_mac = Some(mac.clone());
                            bt_comms_last_active_at = Some(Instant::now());
                        }
                        if let Some(src) = bt_src {
                            active_bt_mic_source = Some(src);
                        }
                    } else if eff_mode == "audio_only" {
                        let was_bt_mic = active_bt_mic_source
                            .as_ref()
                            .is_some_and(|s| sink_matches_bt_mac(s, &mac));
                        if was_bt_mic {
                            active_bt_mic_source = None;
                        }
                        bt_comms_first_seen_at = None;
                        bt_comms_last_active_at = None;
                        if let Some(prev_src) = bt_pre_hfp_default_source.take() {
                            let _ = run_ok("pactl", &["set-default-source", &prev_src]);
                        }
                    }
                    snapshot.lock().unwrap().bt_status_msg.clear();
                    did_audio_cmd = true;
                    did_sys_cmd = true;
                }
                SysCommand::SetBluetoothCodec {
                    mac,
                    name,
                    profile_id,
                    codec_label,
                } => {
                    let is_hfp = is_hfp_profile(&profile_id);
                    if !is_hfp && bt_auto_hfp_mac.as_deref() == Some(mac.as_str()) {
                        bt_auto_hfp_mac = None;
                    }
                    if is_hfp && bt_pre_hfp_default_source.is_none() {
                        bt_pre_hfp_default_source = pick_non_bt_default_source(
                            snapshot.lock().unwrap().comms_source.as_deref(),
                            snapshot.lock().unwrap().media_source.as_deref(),
                            &cached_audio.sources,
                        );
                    }
                    bt_profile_switch_guard_until =
                        Some((mac.clone(), Instant::now() + Duration::from_millis(3200)));
                    let (ok, status_msg, bt_sink, bt_src) =
                        apply_bluetooth_codec_profile(&mac, &name, &profile_id, &codec_label);
                    if ok {
                        if let Some(ref s) = bt_sink {
                            preferred_hw_sink = Some(s.clone());
                            last_auto_applied_hw_sig = None;
                            last_pw_clock_sig = None;
                        }
                        if is_hfp {
                            if let Some(src) = bt_src {
                                active_bt_mic_source = Some(src);
                            }
                        } else {
                            let was_bt_mic = active_bt_mic_source
                                .as_ref()
                                .is_some_and(|s| sink_matches_bt_mac(s, &mac));
                            if was_bt_mic {
                                active_bt_mic_source = None;
                            }
                            bt_comms_first_seen_at = None;
                            bt_comms_last_active_at = None;
                            if let Some(prev_src) = bt_pre_hfp_default_source.take() {
                                let _ = run_ok("pactl", &["set-default-source", &prev_src]);
                            }
                        }
                    }
                    {
                        let mut g = snapshot.lock().unwrap();
                        g.bt_status_msg = status_msg;
                        g.version = version_atomic.fetch_add(1, Ordering::Relaxed) + 1;
                    }
                    did_audio_cmd = true;
                    did_sys_cmd = true;
                }
                SysCommand::ConnectBluetooth { mac } => {
                    if !bt_pair_running.load(Ordering::Acquire) {
                        bt_pair_running.store(true, Ordering::Release);
                        let snap_bg = Arc::clone(&snapshot);
                        let ver_bg = Arc::clone(&version_atomic);
                        let pair_bg = Arc::clone(&pairing);
                        let flag_bg = Arc::clone(&bt_pair_running);
                        let tx_bg = tx_self.clone();
                        let mac_owned = mac.clone();
                        thread::Builder::new()
                            .name("velox-bt-pair".to_string())
                            .spawn(move || {
                                connect_bluetooth_async(
                                    &mac_owned,
                                    &snap_bg,
                                    &ver_bg,
                                    &pair_bg,
                                    &tx_bg,
                                );
                                flag_bg.store(false, Ordering::Release);
                            })
                            .ok();
                    }
                }
                SysCommand::DisconnectBluetooth { ref mac } => {
                    let mac_us = mac.replace(':', "_").to_ascii_uppercase();
                    if active_bt_mic_source
                        .as_ref()
                        .is_some_and(|s| s.to_ascii_uppercase().contains(&mac_us))
                    {
                        active_bt_mic_source = None;
                    }
                    did_sys_cmd = true;
                    did_audio_cmd = true;
                    run_sys_command(&snapshot, SysCommand::DisconnectBluetooth { mac: mac.clone() });
                }
                SysCommand::RespondBluetoothPairing { .. } => {}
                other => {
                    if let SysCommand::SetDefaultSink { ref name } = other {
                        if !is_velox_virtual_device(name) {
                            preferred_hw_sink = Some(name.clone());
                        }
                    }
                    if matches!(
                        other,
                        SysCommand::SetPowerProfile { .. }
                            | SysCommand::ToggleWifi
                            | SysCommand::ScanWifi
                            | SysCommand::ConnectWifi { .. }
                            | SysCommand::DisconnectWifi { .. }
                            | SysCommand::ForgetWifi { .. }
                            | SysCommand::ScanBluetooth
                            | SysCommand::ConnectBluetooth { .. }
                            | SysCommand::DisconnectBluetooth { .. }
                            | SysCommand::ForgetBluetooth { .. }
                            | SysCommand::MediaPlayPause
                            | SysCommand::MediaNext
                            | SysCommand::MediaPrev
                            | SysCommand::MediaCyclePlayer
                    ) {
                        did_sys_cmd = true;
                    } else {
                        did_audio_cmd = true;
                    }
                    if matches!(other, SysCommand::ScanWifi) {
                        let mut g = snapshot.lock().unwrap();
                        g.wifi_scanning = true;
                        g.wifi_status_msg = "Scanning nearby Wi-Fi networks...".to_string();
                        g.version = version_atomic.fetch_add(1, Ordering::Relaxed) + 1;
                    } else if matches!(other, SysCommand::ScanBluetooth) {
                        let mut g = snapshot.lock().unwrap();
                        g.bt_scanning = true;
                        g.bt_status_msg = "Scanning nearby Bluetooth devices...".to_string();
                        g.version = version_atomic.fetch_add(1, Ordering::Relaxed) + 1;
                    }
                    run_sys_command(&snapshot, other);
                }
            }
        }

        let bt_cmd_target = latest_bt_power.map(|(en, enf)| (Some(en), enf)).or_else(|| {
            if bt_toggle_count % 2 == 1 {
                Some((None, false))
            } else {
                None
            }
        });
        let mut bt_queried_this_tick = false;
        if let Some((explicit_en, startup_enforce)) = bt_cmd_target {
            did_sys_cmd = true;
            let (next_bt, next_devs) = apply_bluetooth_power_command(
                &snapshot,
                &version_atomic,
                explicit_en,
                cached_bt_audio.as_slice(),
            );
            cached_bt = next_bt;
            cached_bt_devices = next_devs;
            desired_bt_power = Some(explicit_en.unwrap_or(cached_bt.0));
            bt_startup_enforce_until = if startup_enforce {
                Some(Instant::now() + Duration::from_secs(30))
            } else {
                None
            };
            bt_queried_this_tick = true;
        }
        if let Some(pct) = latest_sync_brightness {
            cached_brightness.0 = pct;
            explicit_brightness_target = Some(pct);
            if dynamic_backlight_target.is_none() {
                last_applied_hw_backlight = pct;
            }
        }
        if let Some(pct) = latest_brightness {
            apply_brightness(pct);
            cached_brightness.0 = pct;
            explicit_brightness_target = Some(pct);
            dynamic_backlight_target = None;
            last_applied_hw_backlight = pct;
            last_hw_backlight_apply = Instant::now();
            if brightness_restore_until.is_some_and(|dl| Instant::now() <= dl) {
                brightness_restore_reapplies = 0;
            }
        }
        if let Some(dyn_opt) = latest_dyn_backlight {
            dynamic_backlight_target = dyn_opt;
            if cached_brightness.1 {
                let want = dyn_opt.unwrap_or(cached_brightness.0).clamp(5, 100);
                let delta = want.abs_diff(last_applied_hw_backlight);
                let is_sysfs = backlight_dir().is_some();
                let (min_delta, min_interval) = if is_sysfs {
                    (2u8, Duration::from_millis(180))
                } else if dyn_opt.is_none() {
                    // Restoring baseline brightness on wake/disable gets higher priority.
                    (3u8, Duration::from_millis(600))
                } else {
                    (6u8, Duration::from_millis(2800))
                };
                if delta >= min_delta && last_hw_backlight_apply.elapsed() >= min_interval {
                    apply_brightness(want);
                    last_applied_hw_backlight = want;
                    last_hw_backlight_apply = Instant::now();
                }
            }
        }

        let now = Instant::now();
        // Auto-escalate stubborn processes and any newly spawned children to SIGKILL on 1 click.
        if !pending_sigkill.is_empty() {
            let mut still_pending = Vec::new();
            let mut due_roots = Vec::new();
            for (pid, deadline) in pending_sigkill.drain(..) {
                if now >= deadline {
                    due_roots.push(pid);
                } else {
                    still_pending.push((pid, deadline));
                }
            }
            if !due_roots.is_empty() {
                let mut tree = collect_process_tree(&due_roots, true);
                tree.extend(due_roots);
                tree.sort_unstable();
                tree.dedup();
                for pid in tree {
                    if !is_protected_system_process(pid) && is_live_non_zombie(pid) {
                        unsafe {
                            libc::kill(pid as libc::pid_t, libc::SIGKILL);
                        }
                        if !recently_killed.iter().any(|(p, _)| *p == pid) {
                            recently_killed.push((pid, now + Duration::from_millis(3000)));
                        }
                        did_proc_cmd = true;
                    }
                }
            }
            pending_sigkill = still_pending;
        }
        recently_killed.retain(|(_, exp)| *exp > now);

        let (
            comms_sink,
            media_sink,
            comms_source,
            media_source,
            auto_route_roles,
            virtual_role_devices,
            app_role_overrides,
            prevent_clipping,
            mut dsp_params,
            dsp_quantum,
            mut dsp_sample_rate,
            mut dsp_apply_to_comms,
            mut active_device_profile,
            device_profiles,
            custom_profile_overrides,
            device_states,
            recent_output_devices,
            bt_preferred_modes,
            show_sys_procs,
        ) = {
            let g = snapshot.lock().unwrap();
            (
                g.comms_sink.clone(),
                g.media_sink.clone(),
                g.comms_source.clone(),
                g.media_source.clone(),
                g.auto_route_roles,
                g.virtual_role_devices,
                g.app_role_overrides.clone(),
                g.prevent_clipping,
                g.dsp_params,
                g.dsp_quantum,
                g.dsp_sample_rate,
                g.dsp_apply_to_comms,
                g.active_device_profile.clone(),
                g.device_profiles.clone(),
                g.custom_profile_overrides.clone(),
                g.device_states.clone(),
                g.recent_output_devices.clone(),
                g.bt_preferred_modes.clone(),
                g.show_system_processes,
            )
        };
        if hw_fallback_history.is_empty() && !recent_output_devices.is_empty() {
            for r in recent_output_devices.iter().rev() {
                record_hw_history(&mut hw_fallback_history, r);
            }
        }
        let mut effective_dsp_params = dsp_params;

        let mut target_hw_for_dsp: Option<String> = None;
        if did_audio_cmd || last_audio_poll.elapsed() >= Duration::from_secs(3) {
            cached_audio = query_audio_state(
                comms_sink.clone(),
                media_sink.clone(),
                comms_source.clone(),
                media_source.clone(),
                auto_route_roles,
                virtual_role_devices,
                &app_role_overrides,
            );
            for s in &mut cached_audio.sinks {
                s.disabled = disabled_sinks.contains(&s.name);
            }
            for s in &mut cached_audio.sources {
                s.disabled = disabled_sources.contains(&s.name);
            }

            // Refresh BT controller + card state right BEFORE disconnect/HFP/A2DP checks so we never
            // evaluate HFP/A2DP or BT disconnect transitions on stale bt_audio state.
            let bt_enforce_due = manage_audio_daemons
                && desired_bt_power.is_some()
                && bt_startup_enforce_until.is_some_and(|dl| Instant::now() <= dl)
                && last_sys_poll.elapsed() >= Duration::from_secs(2);
            if !bt_queried_this_tick
                && (did_sys_cmd
                    || did_audio_cmd
                    || bt_enforce_due
                    || last_sys_poll.elapsed() >= Duration::from_secs(4))
            {
                cached_bt = poll_and_enforce_bt_status(
                    desired_bt_power,
                    bt_startup_enforce_until,
                    Instant::now(),
                );
                cached_bt_audio = if cached_bt.0 {
                    query_bt_audio_devices(&cached_audio.sinks, &cached_audio.sources)
                } else {
                    Vec::new()
                };
                bt_queried_this_tick = true;
            } else if bt_queried_this_tick {
                cached_bt_audio = if cached_bt.0 {
                    query_bt_audio_devices(&cached_audio.sinks, &cached_audio.sources)
                } else {
                    Vec::new()
                };
            }

            // Detect BT disconnect/connect events immediately
            let cur_macs: Vec<String> = cached_bt_audio.iter().map(|d| d.mac.clone()).collect();
            let mut disconnected_macs: Vec<String> = Vec::new();
            if !bt_baseline_init {
                prev_bt_macs = cur_macs.clone();
                bt_baseline_init = true;
            } else {
                for m in &prev_bt_macs {
                    if !cur_macs.contains(m) {
                        disconnected_macs.push(m.clone());
                    }
                }
                prev_bt_macs.retain(|m| cur_macs.contains(m));
                for dm in &disconnected_macs {
                    if bt_auto_hfp_mac.as_deref() == Some(dm.as_str()) {
                        bt_auto_hfp_mac = None;
                    }
                    if active_bt_mic_source
                        .as_ref()
                        .is_some_and(|s| sink_matches_bt_mac(s, dm))
                    {
                        active_bt_mic_source = None;
                        if let Some(prev_src) = bt_pre_hfp_default_source.take().or_else(|| {
                            pick_non_bt_default_source(
                                comms_source.as_deref(),
                                media_source.as_deref(),
                                &cached_audio.sources,
                            )
                        }) {
                            let _ = run_ok("pactl", &["set-default-source", &prev_src]);
                            cached_audio.default_source = prev_src;
                        }
                    }
                }
            }

            // Seamless Bluetooth HFP <-> A2DP switching during active calls:
            // Require sustained (~400ms) live non-corked/non-monitor comms capture before switching
            // to HFP, hold HFP for ~2.8s after capture stops, and enforce a 6s cooldown after
            // returning to A2DP so brief browser probes or node transitions never cause feedback loops.
            if manage_audio_daemons {
                let comms_capture_live =
                    has_live_comms_mic_capture(&cached_audio.source_outputs, &cached_audio.sources);
                if comms_capture_live {
                    if bt_comms_first_seen_at.is_none() {
                        bt_comms_first_seen_at = Some(now);
                    }
                    bt_comms_last_active_at = Some(now);
                } else {
                    bt_comms_first_seen_at = None;
                }
                let external_comms_mic_pinned = comms_source.as_ref().is_some_and(|cs| {
                    !cs.starts_with("bluez_input.")
                        && cs != VELOX_VIRTUAL_COMMS_SOURCE
                        && cached_audio
                            .sources
                            .iter()
                            .any(|s| s.name == *cs && !s.disabled)
                });
                let candidate_bt = cached_bt_audio
                    .iter()
                    .find(|b| {
                        b.has_audio
                            && b.has_mic
                            && (preferred_hw_sink
                                .as_deref()
                                .is_some_and(|hw| sink_matches_bt_mac(hw, &b.mac))
                                || last_known_hw_sink
                                    .as_deref()
                                    .is_some_and(|hw| sink_matches_bt_mac(hw, &b.mac))
                                || b.sink_name
                                    .as_deref()
                                    .is_some_and(|sn| cached_audio.default_sink == sn))
                    })
                    .cloned();

                if let Some(bt) = candidate_bt {
                    let saved_mode = lookup_bt_preferred_mode(
                        &bt.mac,
                        bt.sink_name.as_deref(),
                        &bt_preferred_modes,
                        &device_states,
                    );
                    let seamless_allowed = match saved_mode.as_deref() {
                        Some("audio_only") | Some("mic_only") => false,
                        Some("mic_audio") => bt_auto_hfp_mac.as_deref() == Some(bt.mac.as_str()),
                        Some("auto") | None | Some("") => true,
                        _ => true,
                    };
                    if seamless_allowed && !external_comms_mic_pinned {
                        let cooldown_elapsed = bt_hfp_cooldown_until.is_none_or(|dl| now >= dl);
                        let sustained_live = bt_comms_first_seen_at
                            .is_some_and(|t| now.saturating_duration_since(t) >= Duration::from_millis(400));
                        if comms_capture_live {
                            if !bt.is_headset_hfp_active() && cooldown_elapsed && sustained_live {
                                if bt_pre_hfp_default_source.is_none() {
                                    bt_pre_hfp_default_source = pick_non_bt_default_source(
                                        comms_source.as_deref(),
                                        media_source.as_deref(),
                                        &cached_audio.sources,
                                    );
                                }
                                bt_profile_switch_guard_until = Some((
                                    bt.mac.clone(),
                                    Instant::now() + Duration::from_millis(2600),
                                ));
                                let (bt_sink, bt_src) =
                                    apply_bluetooth_audio_mode(&bt.mac, &bt.name, "mic_audio");
                                bt_auto_hfp_mac = Some(bt.mac.clone());
                                if let Some(s) = bt_sink {
                                    preferred_hw_sink = Some(s);
                                    last_pw_clock_sig = None;
                                }
                                if let Some(src) = bt_src {
                                    active_bt_mic_source = Some(src);
                                }
                                device_switch_banner = format!(
                                    "Voice/mic detected · {} switched to Mic+Audio (HFP)",
                                    bt.name
                                );
                                cached_audio = query_audio_state(
                                    comms_sink.clone(),
                                    media_sink.clone(),
                                    comms_source.clone(),
                                    media_source.clone(),
                                    auto_route_roles,
                                    virtual_role_devices,
                                    &app_role_overrides,
                                );
                                cached_bt_audio = query_bt_audio_devices(
                                    &cached_audio.sinks,
                                    &cached_audio.sources,
                                );
                            } else if bt.is_headset_hfp_active() && bt_auto_hfp_mac.is_none() {
                                bt_auto_hfp_mac = Some(bt.mac.clone());
                            }
                        } else if bt.is_headset_hfp_active()
                            && bt_comms_last_active_at
                                .is_some_and(|t| t.elapsed() >= Duration::from_millis(2800))
                        {
                            bt_profile_switch_guard_until = Some((
                                bt.mac.clone(),
                                Instant::now() + Duration::from_millis(2600),
                            ));
                            let (bt_sink, _) =
                                apply_bluetooth_audio_mode(&bt.mac, &bt.name, "audio_only");
                            bt_auto_hfp_mac = None;
                            active_bt_mic_source = None;
                            bt_hfp_cooldown_until = Some(Instant::now() + Duration::from_secs(6));
                            if let Some(s) = bt_sink {
                                preferred_hw_sink = Some(s);
                            }
                            last_auto_applied_hw_sig = None;
                            last_pw_clock_sig = None;
                            device_switch_banner = format!(
                                "Voice call ended · {} restored to HD Stereo + saved profile",
                                bt.name
                            );
                            cached_audio = query_audio_state(
                                comms_sink.clone(),
                                media_sink.clone(),
                                comms_source.clone(),
                                media_source.clone(),
                                auto_route_roles,
                                virtual_role_devices,
                                &app_role_overrides,
                            );
                            if let Some(prev_src) = bt_pre_hfp_default_source.take().or_else(|| {
                                pick_non_bt_default_source(
                                    comms_source.as_deref(),
                                    media_source.as_deref(),
                                    &cached_audio.sources,
                                )
                            }) {
                                let _ = run_ok("pactl", &["set-default-source", &prev_src]);
                                cached_audio.default_source = prev_src;
                            }
                            cached_bt_audio = query_bt_audio_devices(
                                &cached_audio.sinks,
                                &cached_audio.sources,
                            );
                            seen_stream_ids.clear();
                            seen_source_ids.clear();
                        }
                    }
                } else if !comms_capture_live {
                    bt_comms_first_seen_at = None;
                }
            }

            for s in &mut cached_audio.sinks {
                s.disabled = disabled_sinks.contains(&s.name);
            }
            for s in &mut cached_audio.sources {
                s.disabled = disabled_sources.contains(&s.name);
            }

            if bt_profile_switch_guard_until
                .as_ref()
                .is_some_and(|(_, dl)| now >= *dl)
            {
                bt_profile_switch_guard_until = None;
            }

            // Detect disconnected/removed active hardware output sink (e.g. BT buds unplugged/turned off)
            // using canonical hardware matching so A2DP<->HFP rename keeps the same buds selected while true
            // disconnects trigger instant fallback to the previous active output device.
            let sink_still_present = |sink_name: &str| {
                let canon = canonical_audio_device_key(sink_name);
                let bt_gone = disconnected_macs
                    .iter()
                    .any(|dm| sink_matches_bt_mac(sink_name, dm));
                if bt_gone {
                    return false;
                }
                if let Some((ref guard_mac, guard_until)) = bt_profile_switch_guard_until {
                    if now < guard_until
                        && sink_matches_bt_mac(sink_name, guard_mac)
                        && cached_bt_audio.iter().any(|b| b.mac == *guard_mac)
                    {
                        return true;
                    }
                }
                cached_audio.sinks.iter().any(|s| {
                    !s.disabled
                        && !s.is_virtual_role
                        && s.name != VELOX_DSP_SINK
                        && (s.name == sink_name || canonical_audio_device_key(&s.name) == canon)
                })
            };
            let prev_missing = preferred_hw_sink
                .as_deref()
                .is_some_and(|prev| !sink_still_present(prev))
                || last_known_hw_sink
                    .as_deref()
                    .is_some_and(|prev| !sink_still_present(prev));

            if prev_missing {
                let failed = preferred_hw_sink
                    .clone()
                    .or_else(|| last_known_hw_sink.clone())
                    .unwrap_or_default();
                if let Some(fb) =
                    pick_fallback_sink_from_history(&failed, &hw_fallback_history, &cached_audio.sinks)
                {
                    let fb_desc = cached_audio
                        .sinks
                        .iter()
                        .find(|s| s.name == fb)
                        .map(|s| s.description.clone())
                        .unwrap_or_else(|| fb.clone());
                    preferred_hw_sink = Some(fb.clone());
                    last_auto_applied_hw_sig = None;
                    last_pw_clock_sig = None;
                    let _ = run_ok("pactl", &["set-sink-mute", &fb, "0"]);
                    if !dsp_params.enabled {
                        let _ = run_ok("pactl", &["set-default-sink", &fb]);
                    }
                    if failed.starts_with("bluez_") {
                        active_bt_mic_source = None;
                        device_switch_banner = format!(
                            "Bluetooth disconnected · Switched back to {fb_desc} & loaded its audio profile"
                        );
                    } else {
                        device_switch_banner =
                            format!("Audio device disconnected · Switched back to {fb_desc}");
                    }
                } else {
                    preferred_hw_sink = None;
                    last_auto_applied_hw_sig = None;
                }
            }

            target_hw_for_dsp = resolve_dsp_target_sink(
                preferred_hw_sink.as_deref(),
                media_sink.as_deref(),
                dsp_mgr.target_sink(),
                &cached_audio.sinks,
            );
            if let Some(ref hw_name) = target_hw_for_dsp {
                record_hw_history(&mut hw_fallback_history, hw_name);
                last_known_hw_sink = Some(hw_name.clone());
            }
            let resolved_id = resolve_profile_id_for_hardware(
                target_hw_for_dsp.as_deref(),
                &active_device_profile,
                &device_profiles,
                &cached_audio.sinks,
                &cached_audio.sink_meta,
                is_laptop_chassis,
            );
            if manage_audio_daemons {
                if let Some(ref hw_name) = target_hw_for_dsp {
                    let is_new_hw = last_auto_applied_hw_sig.as_ref().is_none_or(|(prev_hw, _)| {
                        prev_hw != hw_name
                            && canonical_audio_device_key(prev_hw)
                                != canonical_audio_device_key(hw_name)
                    });
                    if is_new_hw {
                        let max_hw = if prevent_clipping { 100 } else { 150 };
                        if let Some(saved_dev) = lookup_saved_device_state(hw_name, &device_states) {
                            let prof = profile_by_id(&saved_dev.device_profile);
                            effective_dsp_params = saved_dev.to_dsp_params(prof.max_safe_power_pct);
                            dsp_params = effective_dsp_params;
                            active_device_profile = prof.id.to_string();
                            dsp_apply_to_comms = saved_dev.dsp_apply_to_comms;
                            if let Some(sr) = saved_dev.sample_rate {
                                dsp_sample_rate = sr.clamp(44100, 192000);
                            }
                            if let Some(vol) = saved_dev.volume_pct {
                                let v_str = format!("{}%", vol.min(max_hw));
                                let _ = run_ok("pactl", &["set-sink-volume", hw_name, &v_str]);
                            }
                            if let Some(muted) = saved_dev.muted {
                                let _ = run_ok(
                                    "pactl",
                                    &["set-sink-mute", hw_name, if muted { "1" } else { "0" }],
                                );
                            }
                            device_restore_event_seq = device_restore_event_seq.saturating_add(1);
                            restored_device_sink = Some(hw_name.clone());
                            restored_device_state = Some(saved_dev.clone());
                            let mut g = snapshot.lock().unwrap();
                            g.dsp_params = effective_dsp_params;
                            g.active_device_profile = active_device_profile.clone();
                            g.dsp_apply_to_comms = dsp_apply_to_comms;
                            g.dsp_sample_rate = dsp_sample_rate;
                        } else {
                            let canonical = canonical_audio_device_key(hw_name);
                            let bound_prof_id = device_profiles
                                .get(hw_name)
                                .or_else(|| device_profiles.get(&canonical))
                                .cloned();
                            let target_prof_id = bound_prof_id.unwrap_or_else(|| resolved_id.clone());
                            let prof = profile_by_id(&target_prof_id);
                            effective_dsp_params.apply_device_profile(prof);
                            if let Some(custom) = custom_profile_overrides.get(prof.id) {
                                custom.apply_to_params(
                                    &mut effective_dsp_params,
                                    prof.max_safe_power_pct,
                                );
                            }
                            dsp_params = effective_dsp_params;
                            active_device_profile = prof.id.to_string();
                            let cur_hw_vol = cached_audio
                                .sinks
                                .iter()
                                .find(|s| s.name == *hw_name)
                                .map(|s| (s.volume_pct, s.muted));
                            let mut built_state = SavedDeviceAudioState {
                                device_profile: prof.id.to_string(),
                                dsp_enabled: effective_dsp_params.enabled,
                                dsp_apply_to_comms,
                                tuning: SavedAcousticTuning::from_params(&effective_dsp_params),
                                ..Default::default()
                            };
                            built_state.volume_pct = cur_hw_vol.map(|(v, _)| v);
                            built_state.muted = cur_hw_vol.map(|(_, m)| m);
                            built_state.sample_rate = Some(dsp_sample_rate);
                            device_restore_event_seq = device_restore_event_seq.saturating_add(1);
                            restored_device_sink = Some(hw_name.clone());
                            restored_device_state = Some(built_state);
                            let mut g = snapshot.lock().unwrap();
                            g.dsp_params = effective_dsp_params;
                            g.active_device_profile = active_device_profile.clone();
                        }
                    }
                    last_auto_applied_hw_sig = Some((hw_name.clone(), active_device_profile.clone()));
                }
            }
            dsp_mgr.write_params_if_dirty(&effective_dsp_params, false);
            if manage_audio_daemons {
                if prevent_clipping {
                    enforce_unity_volume_cap(&cached_audio);
                }

                // Clean up any legacy PulseAudio module-null-sink / module-loopback / module-remap-source duplicates
                let has_dup_velox = [
                    VELOX_VIRTUAL_COMMS_SINK,
                    VELOX_VIRTUAL_PLAYBACK_SINK,
                    VELOX_DSP_SINK,
                ]
                .iter()
                .any(|n| cached_audio.sinks.iter().filter(|s| s.name == *n).count() > 1)
                    || [VELOX_VIRTUAL_COMMS_SOURCE, VELOX_VIRTUAL_PLAYBACK_SOURCE]
                        .iter()
                        .any(|n| cached_audio.sources.iter().filter(|s| s.name == *n).count() > 1);
                if !dsp_mgr.cleaned_legacy_pulse_once || has_dup_velox {
                    dsp_mgr.cleaned_legacy_pulse_once = true;
                    if unload_stale_velox_modules() {
                        thread::sleep(Duration::from_millis(80));
                        cached_audio = query_audio_state(
                            comms_sink.clone(),
                            media_sink.clone(),
                            comms_source.clone(),
                            media_source.clone(),
                            auto_route_roles,
                            virtual_role_devices,
                            &app_role_overrides,
                        );
                        for s in &mut cached_audio.sinks {
                            s.disabled = disabled_sinks.contains(&s.name);
                        }
                        for s in &mut cached_audio.sources {
                            s.disabled = disabled_sources.contains(&s.name);
                        }
                    }
                }

                // In Bluetooth HFP/HSP call mode (16kHz/8kHz mono SCO), bypass the 48kHz stereo LADSPA
                // filter chain on bluez_output so Discord/telephony mic SCO packets never stall after 2 seconds.
                let bt_hfp_active = cached_bt_audio.iter().any(|b| {
                    b.is_headset_hfp_active()
                        && b.sink_name.as_deref() == target_hw_for_dsp.as_deref()
                });
                let dsp_enabled_for_graph = dsp_params.enabled && !bt_hfp_active;

                let role_spec = VirtualRoleGraphSpec::from_devices(
                    virtual_role_devices,
                    comms_sink.as_deref(),
                    media_sink.as_deref(),
                    comms_source.as_deref(),
                    media_source.as_deref(),
                    &cached_audio.sinks,
                    &cached_audio.sources,
                );

                let graph_changed = dsp_mgr.sync(
                    dsp_enabled_for_graph,
                    target_hw_for_dsp.as_deref(),
                    dsp_quantum,
                    dsp_sample_rate,
                    &role_spec,
                    dsp_apply_to_comms,
                    &cached_audio.sinks,
                );

                if graph_changed {
                    for _ in 0..4 {
                        thread::sleep(Duration::from_millis(90));
                        cached_audio = query_audio_state(
                            comms_sink.clone(),
                            media_sink.clone(),
                            comms_source.clone(),
                            media_source.clone(),
                            auto_route_roles,
                            virtual_role_devices,
                            &app_role_overrides,
                        );
                        let dsp_ready = !dsp_enabled_for_graph
                            || target_hw_for_dsp.is_none()
                            || cached_audio.sinks.iter().any(|s| s.name == VELOX_DSP_SINK);
                        let play_ready = role_spec.playback_out.is_none()
                            || cached_audio.sinks.iter().any(|s| s.name == VELOX_VIRTUAL_PLAYBACK_SINK);
                        if dsp_ready && play_ready {
                            break;
                        }
                    }
                    for s in &mut cached_audio.sinks {
                        s.disabled = disabled_sinks.contains(&s.name);
                    }
                    for s in &mut cached_audio.sources {
                        s.disabled = disabled_sources.contains(&s.name);
                    }
                    seen_stream_ids.clear();
                    seen_source_ids.clear();
                }

                let dsp_live = dsp_enabled_for_graph
                    && cached_audio
                        .sinks
                        .iter()
                        .any(|s| s.name == VELOX_DSP_SINK && !s.disabled);

                if dsp_live {
                    if let Some(ref hw_name) = target_hw_for_dsp {
                        let sig = (hw_name.clone(), dsp_sample_rate, dsp_quantum);
                        if last_pw_clock_sig.as_ref() != Some(&sig) {
                            sync_pipewire_clock_for_dac(hw_name, dsp_sample_rate, dsp_quantum);
                            last_pw_clock_sig = Some(sig);
                        }
                    }
                    for virtual_name in [
                        VELOX_DSP_SINK,
                        VELOX_VIRTUAL_PLAYBACK_SINK,
                        VELOX_VIRTUAL_COMMS_SINK,
                    ] {
                        if let Some(vsink) = cached_audio.sinks.iter().find(|s| s.name == virtual_name) {
                            if vsink.volume_pct != 100 {
                                let _ = run_ok("pactl", &["set-sink-volume", virtual_name, "100%"]);
                            }
                            if vsink.muted {
                                let _ = run_ok("pactl", &["set-sink-mute", virtual_name, "0"]);
                            }
                        }
                    }
                    if cached_audio.default_sink != VELOX_DSP_SINK {
                        let _ = run_ok("pactl", &["set-default-sink", VELOX_DSP_SINK]);
                        cached_audio.default_sink = VELOX_DSP_SINK.to_string();
                    }
                    if !dsp_was_live {
                        seen_stream_ids.clear();
                    }
                } else if bt_hfp_active {
                    if let Some(ref bt_hw) = target_hw_for_dsp {
                        if cached_audio.default_sink != *bt_hw {
                            let _ = run_ok("pactl", &["set-default-sink", bt_hw]);
                            cached_audio.default_sink = bt_hw.clone();
                        }
                    }
                }
                dsp_was_live = dsp_live;

                if auto_route_roles || dsp_live {
                    let virt_comms_out_ok = virtual_role_devices
                        && cached_audio
                            .sinks
                            .iter()
                            .any(|s| s.name == VELOX_VIRTUAL_COMMS_SINK && !s.disabled);
                    let virt_play_out_ok = virtual_role_devices
                        && cached_audio
                            .sinks
                            .iter()
                            .any(|s| s.name == VELOX_VIRTUAL_PLAYBACK_SINK && !s.disabled);

                    let playback_follows_virtual = media_sink.as_deref().is_some_and(|ms| {
                        preferred_hw_sink.as_deref().is_none_or(|hw| {
                            hw == ms
                                || canonical_audio_device_key(hw) == canonical_audio_device_key(ms)
                        })
                    });

                    for st in &cached_audio.sink_inputs {
                        if st.dont_move {
                            continue;
                        }
                        if !seen_stream_ids.contains(&st.index) || did_audio_cmd || dsp_live {
                            let target = if st.is_comms && auto_route_roles {
                                if virt_comms_out_ok {
                                    Some(VELOX_VIRTUAL_COMMS_SINK)
                                } else if let Some(cs) = comms_sink.as_deref() {
                                    if dsp_live && dsp_apply_to_comms && target_hw_for_dsp.as_deref() == Some(cs) {
                                        Some(VELOX_DSP_SINK)
                                    } else {
                                        Some(cs)
                                    }
                                } else if dsp_live && dsp_apply_to_comms {
                                    Some(VELOX_DSP_SINK)
                                } else {
                                    None
                                }
                            } else if auto_route_roles && virt_play_out_ok && playback_follows_virtual {
                                Some(VELOX_VIRTUAL_PLAYBACK_SINK)
                            } else if dsp_live
                                && (!st.is_comms || dsp_apply_to_comms)
                                && (media_sink.is_none()
                                    || media_sink.as_deref() == target_hw_for_dsp.as_deref()
                                    || !playback_follows_virtual)
                            {
                                Some(VELOX_DSP_SINK)
                            } else if auto_route_roles && playback_follows_virtual {
                                media_sink.as_deref()
                            } else if bt_hfp_active {
                                target_hw_for_dsp.as_deref()
                            } else {
                                None
                            };
                            if let Some(sink_name) = target {
                                let target_idx = cached_audio
                                    .sinks
                                    .iter()
                                    .find(|s| s.name == sink_name && !s.disabled)
                                    .map(|s| s.index);
                                if target_idx.is_some() && target_idx != Some(st.device_index) {
                                    if !seen_stream_ids.contains(&st.index)
                                        || did_audio_cmd
                                        || (dsp_live
                                            && target_hw_for_dsp.as_deref().is_some_and(|hw| {
                                                cached_audio
                                                    .sinks
                                                    .iter()
                                                    .any(|s| s.name == hw && s.index == st.device_index)
                                            }))
                                    {
                                        let idx_str = st.index.to_string();
                                        let _ = run_ok("pactl", &["move-sink-input", &idx_str, sink_name]);
                                    }
                                }
                            }
                        }
                    }

                    let bt_comms_src = active_bt_mic_source.clone().or_else(|| {
                        cached_bt_audio
                            .iter()
                            .find(|b| b.is_headset_hfp_active())
                            .and_then(|b| b.source_name.clone())
                    });
                    // Ensure active Bluetooth mic stays unsuspended and unmuted while voice apps record
                    if let Some(ref bsrc) = bt_comms_src {
                        if let Some(src_dev) = cached_audio.sources.iter().find(|s| s.name == *bsrc && !s.disabled) {
                            if src_dev.muted {
                                let _ = run_ok("pactl", &["suspend-source", bsrc, "0"]);
                                let _ = run_ok("pactl", &["set-source-mute", bsrc, "0"]);
                            }
                            if src_dev.volume_pct < 35 {
                                let _ = run_ok("pactl", &["set-source-volume", bsrc, "100%"]);
                            }
                        }
                    }

                    if auto_route_roles || bt_comms_src.is_some() {
                        let virt_comms_in_ok = virtual_role_devices
                            && !comms_source
                                .as_deref()
                                .is_some_and(|s| s.starts_with("bluez_input."))
                            && cached_audio
                                .sources
                                .iter()
                                .any(|s| s.name == VELOX_VIRTUAL_COMMS_SOURCE && !s.disabled);
                        let virt_play_in_ok = virtual_role_devices
                            && !media_source
                                .as_deref()
                                .is_some_and(|s| s.starts_with("bluez_input."))
                            && cached_audio
                                .sources
                                .iter()
                                .any(|s| s.name == VELOX_VIRTUAL_PLAYBACK_SOURCE && !s.disabled);

                        for st in &cached_audio.source_outputs {
                            // Never hijack monitor captures (desktop audio / OBS / screenshare / meters)
                            // or corked/paused streams onto a microphone source.
                            if st.corked || st.is_monitor || st.dont_move {
                                continue;
                            }
                            if !seen_source_ids.contains(&st.index) || did_audio_cmd {
                                let target = if st.is_comms {
                                    if let Some(ref bsrc) = bt_comms_src {
                                        Some(bsrc.as_str())
                                    } else if auto_route_roles && virt_comms_in_ok {
                                        Some(VELOX_VIRTUAL_COMMS_SOURCE)
                                    } else if auto_route_roles {
                                        comms_source.as_deref()
                                    } else {
                                        None
                                    }
                                } else if auto_route_roles && virt_play_in_ok {
                                    Some(VELOX_VIRTUAL_PLAYBACK_SOURCE)
                                } else if auto_route_roles {
                                    media_source.as_deref()
                                } else {
                                    None
                                };
                                if let Some(src_name) = target {
                                    let target_idx = cached_audio
                                        .sources
                                        .iter()
                                        .find(|s| s.name == src_name && !s.disabled)
                                        .map(|s| s.index);
                                    if target_idx.is_some() && target_idx != Some(st.device_index) {
                                        let idx_str = st.index.to_string();
                                        let _ = run_ok("pactl", &["move-source-output", &idx_str, src_name]);
                                    }
                                }
                            }
                        }
                    }
                }
            }
            seen_stream_ids = cached_audio.sink_inputs.iter().map(|s| s.index).collect();
            seen_source_ids = cached_audio.source_outputs.iter().map(|s| s.index).collect();
            last_audio_poll = now;
        }

        let restore_bri_active = manage_audio_daemons
            && brightness_restore_until.is_some_and(|dl| now <= dl)
            && explicit_brightness_target.is_some()
            && brightness_restore_reapplies < 3;
        let is_sysfs_bl = backlight_dir().is_some();
        let brightness_poll_interval = if restore_bri_active {
            Duration::from_secs(4)
        } else if cached_brightness.1 || is_sysfs_bl {
            Duration::from_secs(20)
        } else {
            // Avoid hammering unsupported HDMI DDC/CI I2C every 20s on external TVs.
            Duration::from_secs(300)
        };
        if last_brightness_poll.elapsed() >= brightness_poll_interval {
            if dynamic_backlight_target.is_none() {
                let polled = query_brightness();
                let (next_pct, supported, reapply) = reconcile_polled_brightness(
                    cached_brightness.0,
                    explicit_brightness_target,
                    is_sysfs_bl,
                    restore_bri_active,
                    polled,
                    last_hw_backlight_apply.elapsed(),
                );
                if reapply {
                    apply_brightness(next_pct);
                    last_hw_backlight_apply = Instant::now();
                    brightness_restore_reapplies = brightness_restore_reapplies.saturating_add(1);
                }
                cached_brightness = (next_pct, supported);
                last_applied_hw_backlight = next_pct;
            }
            last_brightness_poll = now;
        }
        let bt_enforce_active = manage_audio_daemons
            && desired_bt_power.is_some()
            && bt_startup_enforce_until.is_some_and(|dl| now <= dl);
        let sys_poll_interval = if bt_enforce_active {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(5)
        };
        if did_sys_cmd || did_audio_cmd || last_sys_poll.elapsed() >= sys_poll_interval {
            cached_net = query_network();
            if did_sys_cmd || snapshot.lock().unwrap().wifi_networks.is_empty() {
                let scanned = query_wifi_networks(cached_net.1, false);
                let mut g = snapshot.lock().unwrap();
                g.wifi_networks = scanned;
                g.wifi_scanning = false;
            }
            if !bt_queried_this_tick {
                cached_bt =
                    poll_and_enforce_bt_status(desired_bt_power, bt_startup_enforce_until, now);
                cached_bt_audio = if cached_bt.0 {
                    query_bt_audio_devices(&cached_audio.sinks, &cached_audio.sources)
                } else {
                    Vec::new()
                };
            }
            if !cached_bt.0 {
                cached_bt_devices.clear();
            } else if did_sys_cmd
                || cached_bt_devices.is_empty()
                || last_bt_dev_poll.elapsed() >= Duration::from_secs(12)
            {
                cached_bt_devices = query_bt_devices(&cached_bt_audio);
                last_bt_dev_poll = now;
            }
            let cur_macs: Vec<String> = cached_bt_audio.iter().map(|d| d.mac.clone()).collect();
            if !bt_baseline_init {
                prev_bt_macs = cur_macs;
                bt_baseline_init = true;
            } else {
                prev_bt_macs.retain(|m| cur_macs.contains(m));
                for dev in &cached_bt_audio {
                    if !prev_bt_macs.contains(&dev.mac) && (dev.has_audio || dev.has_mic) {
                        prev_bt_macs.push(dev.mac.clone());
                        bt_connect_event_seq = bt_connect_event_seq.saturating_add(1);
                        last_bt_connected = Some(dev.clone());

                        let saved_mode = lookup_bt_preferred_mode(
                            &dev.mac,
                            dev.sink_name.as_deref(),
                            &bt_preferred_modes,
                            &device_states,
                        );
                        let comms_live = has_live_comms_mic_capture(
                            &cached_audio.source_outputs,
                            &cached_audio.sources,
                        );
                        let auto_mode = match saved_mode.as_deref() {
                            Some("auto") | None | Some("") => {
                                if comms_live && dev.has_audio && dev.has_mic {
                                    bt_auto_hfp_mac = Some(dev.mac.clone());
                                    bt_comms_last_active_at = Some(now);
                                    "mic_audio".to_string()
                                } else if comms_live && dev.has_mic {
                                    bt_auto_hfp_mac = Some(dev.mac.clone());
                                    bt_comms_last_active_at = Some(now);
                                    "mic_only".to_string()
                                } else if dev.has_audio {
                                    "audio_only".to_string()
                                } else {
                                    String::new()
                                }
                            }
                            Some(explicit) => explicit.to_string(),
                        };
                        if !auto_mode.is_empty() && auto_mode != "keep" {
                            if matches!(auto_mode.as_str(), "mic_audio" | "mic_only")
                                && bt_pre_hfp_default_source.is_none()
                            {
                                bt_pre_hfp_default_source = pick_non_bt_default_source(
                                    comms_source.as_deref(),
                                    media_source.as_deref(),
                                    &cached_audio.sources,
                                );
                            }
                            bt_profile_switch_guard_until = Some((
                                dev.mac.clone(),
                                Instant::now() + Duration::from_millis(2600),
                            ));
                            let (bt_sink, bt_src) =
                                apply_bluetooth_audio_mode(&dev.mac, &dev.name, &auto_mode);
                            if let Some(s) = bt_sink {
                                preferred_hw_sink = Some(s);
                            }
                            if let Some(src) = bt_src {
                                active_bt_mic_source = Some(src);
                            }
                            did_audio_cmd = true;
                        } else if let Some(ref bt_sink) = dev.sink_name {
                            preferred_hw_sink = Some(bt_sink.clone());
                            did_audio_cmd = true;
                        }
                    }
                }
            }
            cached_media = query_mpris_players();
            cached_power = query_power_profile();
            cached_mouse_batteries = query_mouse_batteries(&cached_bt_devices);
            last_sys_poll = now;
        }
        if did_proc_cmd || last_proc_poll.elapsed() >= Duration::from_secs(3) {
            cached_procs = scan_user_background_apps(show_sys_procs);
            cached_procs.retain(|p| {
                !p.pids
                    .iter()
                    .any(|pid| recently_killed.iter().any(|(kp, _)| kp == pid))
            });
            last_proc_poll = now;
        }

        if did_mem_cmd || last_mem_poll.elapsed() >= Duration::from_secs(5) {
            cached_mem = read_memory_telemetry();
            if auto_clean_mem
                && cached_mem.is_under_memory_pressure(ram_threshold_pct)
                && last_auto_clean.elapsed() >= Duration::from_secs(20)
            {
                let (reclaimed, _dropped) = perform_cache_cleanup(false);
                cleanups_done = cleanups_done.saturating_add(1);
                last_reclaimed_mb = reclaimed;
                last_auto_clean = now;
                cached_mem = read_memory_telemetry();
            } else if prewarm_enabled && last_prewarm.elapsed() >= Duration::from_secs(25) {
                let stats = LaunchCache::load_stats();
                let bins = stats.top_frequent_bins(&prewarm_defaults, 5);
                if !bins.is_empty() {
                    prewarmed_count = prewarm_binaries(&bins, ram_threshold_pct);
                }
                last_prewarm = now;
            }
            cached_mem.cleanups_done = cleanups_done;
            cached_mem.last_reclaimed_mb = last_reclaimed_mb;
            cached_mem.prewarmed_count = prewarmed_count;
            last_mem_poll = now;
        }

        let dsp_live_now = dsp_params.enabled
            && cached_audio
                .sinks
                .iter()
                .any(|s| s.name == VELOX_DSP_SINK && !s.disabled);
        let dsp_telemetry = if dsp_live_now {
            let raw = dsp_mgr.read_telemetry();
            if raw.active_frames != dsp_last_active_frames {
                dsp_last_active_frames = raw.active_frames;
                dsp_last_active_at = now;
                raw
            } else if dsp_last_active_at.elapsed() >= Duration::from_millis(120) {
                let mut silent = DspLiveTelemetry::silent(raw.sample_rate_hz);
                silent.seq = raw.seq;
                silent.active_frames = raw.active_frames;
                silent.clipped_peaks_saved = raw.clipped_peaks_saved;
                silent
            } else {
                raw
            }
        } else {
            DspLiveTelemetry::default()
        };

        let resolved_hw_sink = target_hw_for_dsp
            .or_else(|| dsp_mgr.target_sink().map(str::to_string))
            .or_else(|| cached_audio.hardware_output_sink().map(|s| s.name.clone()));
        let resolved_device_profile = resolve_profile_id_for_hardware(
            resolved_hw_sink.as_deref(),
            &active_device_profile,
            &device_profiles,
            &cached_audio.sinks,
            &cached_audio.sink_meta,
            is_laptop_chassis,
        );

        let mut next = cached_audio.clone();
        next.comms_sink = comms_sink;
        next.media_sink = media_sink;
        next.comms_source = comms_source;
        next.media_source = media_source;
        next.virtual_role_devices = virtual_role_devices;
        next.app_role_overrides = app_role_overrides;
        next.auto_route_roles = auto_route_roles;
        next.prevent_clipping = prevent_clipping;
        next.dsp_active = dsp_live_now;
        next.dsp_using_ladspa = if manage_audio_daemons {
            dsp_mgr.using_ladspa()
        } else {
            find_ladspa_plugin_dir().is_some()
        };
        next.dsp_target_sink = resolved_hw_sink;
        next.dsp_quantum = dsp_quantum;
        next.dsp_sample_rate = dsp_sample_rate;
        next.dsp_apply_to_comms = dsp_apply_to_comms;
        next.dsp_params = effective_dsp_params;
        next.dsp_telemetry = dsp_telemetry;
        next.active_device_profile = active_device_profile;
        next.device_profiles = device_profiles;
        next.custom_profile_overrides = custom_profile_overrides;
        next.resolved_device_profile = resolved_device_profile;
        next.is_laptop_chassis = is_laptop_chassis;
        next.show_system_processes = show_sys_procs;
        next.brightness_pct = cached_brightness.0;
        next.dynamic_effective_brightness_pct = dynamic_backlight_target.unwrap_or(cached_brightness.0);
        next.brightness_supported = cached_brightness.1;
        next.network_label = cached_net.0.clone();
        next.wifi_enabled = cached_net.1;
        {
            let g = snapshot.lock().unwrap();
            next.wifi_networks = g.wifi_networks.clone();
            next.wifi_scanning = g.wifi_scanning;
            next.wifi_status_msg = g.wifi_status_msg.clone();
            next.bt_scanning = g.bt_scanning;
            next.bt_status_msg = g.bt_status_msg.clone();
        }
        next.bluetooth_on = cached_bt.0;
        next.bluetooth_connected_device = cached_bt.1.clone();
        next.bt_devices = cached_bt_devices.clone();
        next.bt_audio_devices = cached_bt_audio.clone();
        next.bt_connect_event_seq = bt_connect_event_seq;
        next.last_bt_connected = last_bt_connected.clone();
        next.device_restore_event_seq = device_restore_event_seq;
        next.restored_device_sink = restored_device_sink.clone();
        next.restored_device_state = restored_device_state.clone();
        next.device_switch_banner = device_switch_banner.clone();
        {
            let g = snapshot.lock().unwrap();
            next.bt_pairing_prompt = g.bt_pairing_prompt.clone();
            next.bt_preferred_modes = g.bt_preferred_modes.clone();
            next.device_states = g.device_states.clone();
            next.recent_output_devices = g.recent_output_devices.clone();
        }
        next.media_players = cached_media.clone();
        {
            let cur_idx = snapshot.lock().unwrap().active_media_player;
            next.active_media_player = if next.media_players.is_empty() {
                0
            } else {
                cur_idx.min(next.media_players.len() - 1)
            };
        }
        next.power_profile = cached_power.clone();
        next.bg_apps = cached_procs.clone();
        next.memory = cached_mem.clone();
        next.mouse_batteries = cached_mouse_batteries.clone();

        {
            let mut cur = snapshot.lock().unwrap();
            next.version = cur.version;
            if snapshots_materially_differ(&cur, &next) {
                next.version = cur.version + 1;
                version_atomic.store(next.version, Ordering::Release);
                *cur = next;
            }
        }

        let bt_hfp_waiting = cached_bt_audio.iter().any(|b| b.is_headset_hfp_active());
        let wait = if !pending_sigkill.is_empty() {
            Duration::from_millis(60)
        } else if did_audio_cmd || did_proc_cmd || latest_brightness.is_some() {
            Duration::from_millis(180)
        } else if bt_comms_first_seen_at.is_some() {
            Duration::from_millis(220)
        } else if bt_hfp_waiting || bt_auto_hfp_mac.is_some() {
            Duration::from_millis(550)
        } else if dsp_live_now
            && (dsp_telemetry.out_peak_l_db > -64.0 || dsp_telemetry.out_peak_r_db > -64.0)
        {
            Duration::from_millis(220)
        } else {
            Duration::from_millis(2500)
        };
        if let Ok(first) = rx.recv_timeout(wait) {
            queued_first = Some(first);
        }
    }
}

fn run_sys_command(snapshot: &Arc<Mutex<SystemSnapshot>>, cmd: SysCommand) {
    let (max_pct, dsp_controlling_default, resolved_sink_opt) = {
        let g = snapshot.lock().unwrap();
        let target = match &cmd {
            SysCommand::SetSinkVolume { name, .. }
            | SysCommand::ToggleSinkMute { name }
            | SysCommand::SetSinkMute { name, .. } => Some(g.resolve_sink_target_name(name)),
            _ => None,
        };
        (
            g.max_volume_pct(),
            g.dsp_params.enabled && g.dsp_active,
            target,
        )
    };
    match cmd {
        SysCommand::SetSinkVolume { name, pct } => {
            let target = resolved_sink_opt.unwrap_or(name);
            let v = format!("{}%", pct.min(max_pct));
            let _ = run_ok("pactl", &["set-sink-volume", &target, &v]);
        }
        SysCommand::ToggleSinkMute { name } => {
            let target = resolved_sink_opt.unwrap_or(name);
            let _ = run_ok("pactl", &["set-sink-mute", &target, "toggle"]);
        }
        SysCommand::SetSinkMute { name, muted } => {
            let target = resolved_sink_opt.unwrap_or(name);
            let val = if muted { "1" } else { "0" };
            let _ = run_ok("pactl", &["set-sink-mute", &target, val]);
        }
        SysCommand::SetDefaultSink { name } => {
            if !dsp_controlling_default || is_velox_virtual_device(&name) {
                let _ = run_ok("pactl", &["set-default-sink", &name]);
            }
        }
        SysCommand::SetSourceVolume { name, pct } => {
            let v = format!("{}%", pct.min(max_pct));
            let _ = run_ok("pactl", &["set-source-volume", &name, &v]);
        }
        SysCommand::ToggleSourceMute { name } => {
            let _ = run_ok("pactl", &["set-source-mute", &name, "toggle"]);
        }
        SysCommand::SetSourceMute { name, muted } => {
            let val = if muted { "1" } else { "0" };
            let _ = run_ok("pactl", &["set-source-mute", &name, val]);
        }
        SysCommand::SetDefaultSource { name } => {
            let _ = run_ok("pactl", &["set-default-source", &name]);
        }
        SysCommand::SetAudioDeviceDisabled {
            is_input,
            name,
            disabled,
        } => {
            let mute_cmd = if is_input {
                "set-source-mute"
            } else {
                "set-sink-mute"
            };
            let susp_cmd = if is_input {
                "suspend-source"
            } else {
                "suspend-sink"
            };
            if disabled {
                // Switch default & move active streams to a healthy sibling before muting/suspending.
                let fallback = {
                    let g = snapshot.lock().unwrap();
                    let list = if is_input { &g.sources } else { &g.sinks };
                    list.iter()
                        .find(|d| d.name != name && !d.disabled)
                        .map(|d| d.name.clone())
                };
                if let Some(fb) = fallback {
                    let default_cmd = if is_input {
                        "set-default-source"
                    } else {
                        "set-default-sink"
                    };
                    let cur_is_default = {
                        let g = snapshot.lock().unwrap();
                        if is_input {
                            g.default_source == name
                        } else {
                            g.default_sink == name
                        }
                    };
                    if cur_is_default {
                        let _ = run_ok("pactl", &[default_cmd, &fb]);
                    }
                    if !is_input {
                        let (target_idx, streams) = {
                            let g = snapshot.lock().unwrap();
                            (
                                g.sinks.iter().find(|s| s.name == name).map(|s| s.index),
                                g.sink_inputs.clone(),
                            )
                        };
                        if let Some(dev_idx) = target_idx {
                            for st in streams {
                                if st.device_index == dev_idx {
                                    let idx_str = st.index.to_string();
                                    let _ = run_ok("pactl", &["move-sink-input", &idx_str, &fb]);
                                }
                            }
                        }
                    }
                }
                let _ = run_ok("pactl", &[mute_cmd, &name, "1"]);
                let _ = run_ok("pactl", &[susp_cmd, &name, "1"]);
            } else {
                let _ = run_ok("pactl", &[susp_cmd, &name, "0"]);
                let _ = run_ok("pactl", &[mute_cmd, &name, "0"]);
            }
        }
        SysCommand::SetStreamVolume {
            is_input,
            index,
            pct,
        } => {
            let sub = if is_input {
                "set-source-output-volume"
            } else {
                "set-sink-input-volume"
            };
            let idx = index.to_string();
            let v = format!("{}%", pct.min(max_pct));
            let _ = run_ok("pactl", &[sub, &idx, &v]);
        }
        SysCommand::ToggleStreamMute { is_input, index } => {
            let sub = if is_input {
                "set-source-output-mute"
            } else {
                "set-sink-input-mute"
            };
            let idx = index.to_string();
            let _ = run_ok("pactl", &[sub, &idx, "toggle"]);
        }
        SysCommand::MoveStream {
            is_input,
            index,
            target,
        } => {
            let sub = if is_input {
                "move-source-output"
            } else {
                "move-sink-input"
            };
            let idx = index.to_string();
            let _ = run_ok("pactl", &[sub, &idx, &target]);
        }
        SysCommand::RouteRole {
            is_comms,
            target_sink: Some(target_sink),
        } => {
            let streams = snapshot.lock().unwrap().sink_inputs.clone();
            for st in streams {
                if st.is_comms == is_comms {
                    let idx = st.index.to_string();
                    let _ = run_ok("pactl", &["move-sink-input", &idx, &target_sink]);
                }
            }
        }
        SysCommand::RouteRole {
            target_sink: None, ..
        }
        | SysCommand::RouteInputRole { .. }
        | SysCommand::SetVirtualRoleDevices { .. }
        | SysCommand::SetAudioRoleOverrides { .. }
        | SysCommand::SetPreventClipping { .. }
        | SysCommand::SetDspConfig { .. } => {}
        SysCommand::ApplyBluetoothAudioMode { mac, name, mode } => {
            let m = if mode == "auto" { "audio_only" } else { mode.as_str() };
            let _ = apply_bluetooth_audio_mode(&mac, &name, m);
        }
        SysCommand::SetPowerProfile { profile } => {
            let _ = run_ok("powerprofilesctl", &["set", &profile]);
        }
        SysCommand::ToggleWifi => {
            let state = run_stdout("nmcli", &["radio", "wifi"]).unwrap_or_default();
            let enabling = state.trim() != "enabled";
            let next = if enabling { "on" } else { "off" };
            let _ = run_ok("nmcli", &["radio", "wifi", next]);
            if enabling {
                let list = query_wifi_networks(true, true);
                let mut g = snapshot.lock().unwrap();
                g.wifi_networks = list;
                g.wifi_scanning = false;
                g.wifi_status_msg.clear();
            } else {
                let mut g = snapshot.lock().unwrap();
                g.wifi_networks.clear();
                g.wifi_scanning = false;
                g.wifi_status_msg.clear();
            }
        }
        SysCommand::ScanWifi => {
            let enabled = run_stdout("nmcli", &["radio", "wifi"])
                .map(|s| s.trim() == "enabled")
                .unwrap_or(true);
            let list = query_wifi_networks(enabled, true);
            let mut g = snapshot.lock().unwrap();
            g.wifi_networks = list;
            g.wifi_scanning = false;
            g.wifi_status_msg.clear();
        }
        SysCommand::ConnectWifi { ssid, mut password } => {
            let err_msg = connect_wifi_network(&ssid, password.as_deref());
            if let Some(ref mut pw) = password {
                zeroize_string(pw);
            }
            let list = query_wifi_networks(true, false);
            let mut g = snapshot.lock().unwrap();
            g.wifi_networks = list;
            g.wifi_scanning = false;
            g.wifi_status_msg = err_msg.unwrap_or_default();
        }
        SysCommand::DisconnectWifi { ssid } => {
            disconnect_wifi_network(ssid.as_deref());
            let list = query_wifi_networks(true, false);
            let mut g = snapshot.lock().unwrap();
            g.wifi_networks = list;
            g.wifi_status_msg.clear();
        }
        SysCommand::ForgetWifi { ssid } => {
            if validate_wifi_ssid(&ssid).is_ok() {
                let _ = run_ok("nmcli", &["connection", "delete", "id", &ssid]);
            }
            let list = query_wifi_networks(true, false);
            let mut g = snapshot.lock().unwrap();
            g.wifi_networks = list;
            g.wifi_status_msg.clear();
        }
        SysCommand::ScanBluetooth => {
            if !query_bluetooth_status().0 {
                let (on, msg) = set_bluetooth_power(true);
                if !on {
                    let mut g = snapshot.lock().unwrap();
                    g.bluetooth_on = false;
                    g.bt_scanning = false;
                    g.bt_status_msg = if msg.is_empty() {
                        "Unable to power on Bluetooth adapter".to_string()
                    } else {
                        msg
                    };
                    g.version += 1;
                    return;
                }
            }
            let _ = run_ok("bluetoothctl", &["--timeout", "5", "scan", "on"]);
            let devs = {
                let audio = snapshot.lock().unwrap().bt_audio_devices.clone();
                query_bt_devices_for_scan(&audio, true)
            };
            let mut g = snapshot.lock().unwrap();
            g.bluetooth_on = true;
            g.bt_devices = devs;
            g.bt_scanning = false;
            g.bt_status_msg = if g.bt_devices.is_empty() {
                "No Bluetooth devices found nearby".to_string()
            } else {
                String::new()
            };
            g.version += 1;
        }
        SysCommand::ConnectBluetooth { .. }
        | SysCommand::RespondBluetoothPairing { .. } => {}
        SysCommand::DisconnectBluetooth { mac } => {
            let msg = disconnect_bluetooth_device(&mac);
            let audio_snapshot = snapshot.lock().unwrap().bt_audio_devices.clone();
            let (now_on, connected_name) = query_bluetooth_status();
            let devs = query_bt_devices(&audio_snapshot);
            let mut g = snapshot.lock().unwrap();
            g.bluetooth_on = now_on;
            g.bluetooth_connected_device = connected_name;
            g.bt_devices = devs;
            g.bt_scanning = false;
            g.bt_status_msg = msg;
            g.version += 1;
        }
        SysCommand::ForgetBluetooth { mac } => {
            let msg = forget_bluetooth_device(&mac);
            let audio_snapshot = snapshot.lock().unwrap().bt_audio_devices.clone();
            let (now_on, connected_name) = query_bluetooth_status();
            let devs = query_bt_devices(&audio_snapshot);
            let mut g = snapshot.lock().unwrap();
            g.bluetooth_on = now_on;
            g.bluetooth_connected_device = connected_name;
            g.bt_devices = devs;
            g.bt_scanning = false;
            g.bt_status_msg = msg;
            g.version += 1;
        }
        SysCommand::MediaPlayPause => {
            let bus = snapshot
                .lock()
                .unwrap()
                .current_media_player()
                .map(|p| p.bus_name.clone());
            send_mpris_method(bus.as_deref(), "PlayPause");
        }
        SysCommand::MediaNext => {
            let bus = snapshot
                .lock()
                .unwrap()
                .current_media_player()
                .map(|p| p.bus_name.clone());
            send_mpris_method(bus.as_deref(), "Next");
        }
        SysCommand::MediaPrev => {
            let bus = snapshot
                .lock()
                .unwrap()
                .current_media_player()
                .map(|p| p.bus_name.clone());
            send_mpris_method(bus.as_deref(), "Previous");
        }
        SysCommand::MediaCyclePlayer => {}
        SysCommand::RefreshNow
        | SysCommand::SetBrightness { .. }
        | SysCommand::SyncSavedBrightness { .. }
        | SysCommand::SetDynamicBacklight { .. }
        | SysCommand::SetAutoRouteRoles { .. }
        | SysCommand::SetShowSystemProcesses { .. }
        | SysCommand::KillProcess { .. }
        | SysCommand::CleanRamCache { .. }
        | SysCommand::ConfigureMemoryPolicy { .. }
        | SysCommand::SetDisabledAudioLists { .. }
        | SysCommand::SyncDeviceProfiles { .. }
        | SysCommand::MaximizeHardwareDac { .. }
        | SysCommand::ToggleBluetooth
        | SysCommand::SetBluetoothPower { .. }
        | SysCommand::SetBluetoothCodec { .. }
        | SysCommand::AudioTopologyChanged => {}
    }
}

#[derive(Debug, Clone, Copy)]
struct ProcStatMeta {
    pid: u32,
    state: char,
    ppid: u32,
    pgrp: u32,
    uid: u32,
}

fn parse_proc_stat(pid: u32) -> Option<(ProcStatMeta, String)> {
    let raw = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let open = raw.find('(')?;
    let close = raw.rfind(')')?;
    let name = raw[open + 1..close].to_string();
    let rest = raw.get(close + 2..)?;
    let mut parts = rest.split_whitespace();
    let state = parts.next()?.chars().next().unwrap_or('S');
    let ppid = parts.next()?.parse::<u32>().ok()?;
    let pgrp = parts.next()?.parse::<u32>().ok()?;
    let _sid = parts.next()?.parse::<u32>().ok()?;

    let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let uid = status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(u32::MAX);

    Some((
        ProcStatMeta {
            pid,
            state,
            ppid,
            pgrp,
            uid,
        },
        name,
    ))
}

fn is_live_non_zombie(pid: u32) -> bool {
    parse_proc_stat(pid)
        .map(|(m, _)| m.state != 'Z' && m.state != 'X')
        .unwrap_or(false)
}

/// Collects all live descendant child PIDs (and same-UID isolated process groups) for `roots`.
pub fn collect_process_tree(roots: &[u32], include_safe_pgrp: bool) -> Vec<u32> {
    let my_pid = std::process::id();
    let my_uid = unsafe { libc::getuid() };
    let my_pgrp = unsafe { libc::getpgrp() } as u32;
    let my_sid = unsafe { libc::getsid(0) } as u32;

    let Ok(entries) = fs::read_dir("/proc") else {
        return roots.to_vec();
    };
    let mut children_map: std::collections::HashMap<u32, Vec<u32>> =
        std::collections::HashMap::new();
    let mut pgrp_map: std::collections::HashMap<u32, Vec<(u32, String)>> =
        std::collections::HashMap::new();
    let mut root_pgrps = Vec::new();

    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid <= 1 || pid == my_pid {
            continue;
        }
        let Some((meta, name)) = parse_proc_stat(pid) else {
            continue;
        };
        if meta.uid != my_uid || meta.state == 'Z' || meta.state == 'X' {
            continue;
        }
        children_map.entry(meta.ppid).or_default().push(meta.pid);
        pgrp_map.entry(meta.pgrp).or_default().push((meta.pid, name));
        if roots.contains(&meta.pid)
            && meta.pgrp > 1
            && meta.pgrp != my_pgrp
            && meta.pgrp != my_sid
            && !root_pgrps.contains(&meta.pgrp)
        {
            root_pgrps.push(meta.pgrp);
        }
    }

    let mut targets: Vec<u32> = roots
        .iter()
        .copied()
        .filter(|&p| p > 1 && p != my_pid)
        .collect();
    let mut queue = targets.clone();
    while let Some(cur) = queue.pop() {
        if let Some(kids) = children_map.get(&cur) {
            for &kid in kids {
                if !targets.contains(&kid) {
                    targets.push(kid);
                    queue.push(kid);
                }
            }
        }
    }

    if include_safe_pgrp {
        for pgrp in root_pgrps {
            if let Some(members) = pgrp_map.get(&pgrp) {
                let protected = members.iter().any(|(_, n)| {
                    n.starts_with("velox-")
                        || n == "Xwayland"
                        || n.starts_with("dbus")
                        || n.starts_with("pipewire")
                        || n.starts_with("systemd")
                });
                if !protected {
                    for (mpid, _) in members {
                        if !targets.contains(mpid) && *mpid > 1 && *mpid != my_pid {
                            targets.push(*mpid);
                        }
                    }
                }
            }
        }
    }

    targets
}

fn is_protected_system_process(pid: u32) -> bool {
    let my_pid = std::process::id();
    if pid <= 1 || pid == my_pid {
        return true;
    }
    let comm_low = fs::read_to_string(format!("/proc/{pid}/comm"))
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let cmd_low = fs::read(format!("/proc/{pid}/cmdline"))
        .ok()
        .map(|b| {
            let replaced: Vec<u8> = b.iter().map(|&c| if c == 0 { b' ' } else { c }).collect();
            String::from_utf8_lossy(&replaced)
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    const PROTECTED: &[&str] = &[
        "velox-wm",
        "velox-session",
        "velox-settings",
        "lightdm",
        "xwayland",
        "systemd",
        "seatd",
        "elogind",
        "dbus-daemon",
        "dbus-broker",
        "pipewire",
        "wireplumber",
    ];
    PROTECTED
        .iter()
        .any(|p| comm_low == *p || comm_low.starts_with(p) || cmd_low.contains(&format!("/{p}")))
}

fn kill_pids(
    pids: &[u32],
    force: bool,
    pending_sigkill: &mut Vec<(u32, Instant)>,
    recently_killed: &mut Vec<(u32, Instant)>,
) {
    let tree = collect_process_tree(pids, true);
    let now = Instant::now();
    let deadline = now + Duration::from_millis(140);
    let suppress_until = now + Duration::from_millis(3500);
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };

    for pid in tree {
        if is_protected_system_process(pid) {
            continue;
        }
        unsafe {
            libc::kill(pid as libc::pid_t, sig);
        }
        if !force && !pending_sigkill.iter().any(|(p, _)| *p == pid) {
            pending_sigkill.push((pid, deadline));
        }
        if let Some(entry) = recently_killed.iter_mut().find(|(p, _)| *p == pid) {
            entry.1 = suppress_until;
        } else {
            recently_killed.push((pid, suppress_until));
        }
    }
}

fn dsp_telemetry_differs(a: &DspLiveTelemetry, b: &DspLiveTelemetry) -> bool {
    a.clipped_peaks_saved != b.clipped_peaks_saved
        || a.sample_rate_hz != b.sample_rate_hz
        || (a.out_peak_l_db - b.out_peak_l_db).abs() >= 0.8
        || (a.out_peak_r_db - b.out_peak_r_db).abs() >= 0.8
        || (a.limiter_gr_db - b.limiter_gr_db).abs() >= 0.35
        || (a.dyn_bass_active_db - b.dyn_bass_active_db).abs() >= 0.4
        || (a.dyn_vol_gain_db - b.dyn_vol_gain_db).abs() >= 0.4
        || (a.de_ess_gr_db - b.de_ess_gr_db).abs() >= 0.4
        || (a.active_power_pct - b.active_power_pct).abs() >= 4.0
        || (a.membrane_load_pct - b.membrane_load_pct).abs() >= 5.0
        || a.band_gr_db
            .iter()
            .zip(b.band_gr_db.iter())
            .any(|(x, y)| (x - y).abs() >= 0.4)
        || a.band_level_db
            .iter()
            .zip(b.band_level_db.iter())
            .any(|(x, y)| (x - y).abs() >= 1.5)
}

fn snapshots_materially_differ(a: &SystemSnapshot, b: &SystemSnapshot) -> bool {
    if a.sinks != b.sinks
        || a.sources != b.sources
        || a.sink_inputs != b.sink_inputs
        || a.source_outputs != b.source_outputs
        || a.default_sink != b.default_sink
        || a.default_source != b.default_source
        || a.comms_sink != b.comms_sink
        || a.media_sink != b.media_sink
        || a.comms_source != b.comms_source
        || a.media_source != b.media_source
        || a.virtual_role_devices != b.virtual_role_devices
        || a.app_role_overrides != b.app_role_overrides
        || a.auto_route_roles != b.auto_route_roles
        || a.prevent_clipping != b.prevent_clipping
        || a.dsp_active != b.dsp_active
        || a.dsp_using_ladspa != b.dsp_using_ladspa
        || a.dsp_target_sink != b.dsp_target_sink
        || a.dsp_quantum != b.dsp_quantum
        || a.dsp_sample_rate != b.dsp_sample_rate
        || a.dsp_apply_to_comms != b.dsp_apply_to_comms
        || a.dsp_params != b.dsp_params
        || a.active_device_profile != b.active_device_profile
        || a.resolved_device_profile != b.resolved_device_profile
        || a.device_profiles != b.device_profiles
        || a.custom_profile_overrides != b.custom_profile_overrides
        || dsp_telemetry_differs(&a.dsp_telemetry, &b.dsp_telemetry)
        || a.show_system_processes != b.show_system_processes
        || a.brightness_pct != b.brightness_pct
        || a.brightness_supported != b.brightness_supported
        || a.network_label != b.network_label
        || a.wifi_enabled != b.wifi_enabled
        || a.wifi_networks != b.wifi_networks
        || a.wifi_scanning != b.wifi_scanning
        || a.wifi_status_msg != b.wifi_status_msg
        || a.bluetooth_on != b.bluetooth_on
        || a.bluetooth_connected_device != b.bluetooth_connected_device
        || a.bt_devices != b.bt_devices
        || a.bt_scanning != b.bt_scanning
        || a.bt_status_msg != b.bt_status_msg
        || a.bt_audio_devices != b.bt_audio_devices
        || a.bt_connect_event_seq != b.bt_connect_event_seq
        || a.last_bt_connected != b.last_bt_connected
        || a.bt_pairing_prompt != b.bt_pairing_prompt
        || a.bt_preferred_modes != b.bt_preferred_modes
        || a.device_states != b.device_states
        || a.device_restore_event_seq != b.device_restore_event_seq
        || a.device_switch_banner != b.device_switch_banner
        || a.media_players != b.media_players
        || a.active_media_player != b.active_media_player
        || a.power_profile != b.power_profile
        || a.mouse_batteries != b.mouse_batteries
        || a.bg_apps.len() != b.bg_apps.len()
        || a.memory.used_pct.abs_diff(b.memory.used_pct) >= 3
        || a.memory.swap_used_mb.abs_diff(b.memory.swap_used_mb) >= 16
        || a.memory.psi_some_avg10_x100.abs_diff(b.memory.psi_some_avg10_x100) >= 250
        || a.memory.cleanups_done != b.memory.cleanups_done
        || a.memory.prewarmed_count != b.memory.prewarmed_count
        || a.memory.wm_rss_mb.abs_diff(b.memory.wm_rss_mb) >= 16
    {
        return true;
    }
    for (pa, pb) in a.bg_apps.iter().zip(b.bg_apps.iter()) {
        if pa.pid != pb.pid || pa.name != pb.name || pa.rss_mb.abs_diff(pb.rss_mb) >= 16 {
            return true;
        }
    }
    false
}

/// Scans `/proc` for user-owned desktop applications, filtering out system/session infrastructure
/// unless `include_system` is enabled, and grouping multi-process helpers into one closable entry.
pub fn scan_user_background_apps(include_system: bool) -> Vec<BgProcess> {
    let my_pid = std::process::id();
    let my_uid = unsafe { libc::getuid() };
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };

    const IGNORED_COMMS: &[&str] = &[
        "velox-",
        "systemd",
        "(sd-",
        "dbus-",
        "pipewire",
        "wireplumber",
        "pulseaudio",
        "xdg-",
        "at-spi",
        "gvfs",
        "fusermount",
        "ssh-agent",
        "gpg-agent",
        "gnome-keyring",
        "gnome-session",
        "gnome-shell",
        "gsd-",
        "kwallet",
        "kded",
        "kactivity",
        "kdeinit",
        "plasma-",
        "polkit",
        "dconf",
        "gconf",
        "goa-",
        "evolution-",
        "xsettingsd",
        "xfconfd",
        "xfsettingsd",
        "wl-paste",
        "wl-copy",
        "cliphist",
        "udisksd",
        "upowerd",
        "obexd",
        "mpris-proxy",
        "rtkit",
        "tracker-",
        "localsearch",
        "geoclue",
        "orca",
        "uresourced",
        "gamemoded",
        "ibus",
        "fcitx",
        "bash",
        "zsh",
        "fish",
        "sh",
        "Xwayland",
        "lightdm",
        "sddm",
        "gdm",
    ];

    let mut grouped: std::collections::BTreeMap<String, BgProcess> = std::collections::BTreeMap::new();
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(pid_str) = fname.to_str() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if pid == my_pid || pid <= 1 {
            continue;
        }
        let proc_dir = entry.path();
        let Ok(status) = fs::read_to_string(proc_dir.join("status")) else {
            continue;
        };

        let mut uid_ok = false;
        let mut is_zombie = false;
        let mut name = String::new();
        let mut rss_kb = 0u32;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("Name:") {
                name = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("State:") {
                let st = rest.trim_start();
                is_zombie = st.starts_with('Z') || st.starts_with('X');
            } else if let Some(rest) = line.strip_prefix("Uid:") {
                if let Some(first) = rest.split_whitespace().next() {
                    uid_ok = first.parse::<u32>().ok() == Some(my_uid);
                }
            } else if let Some(rest) = line.strip_prefix("VmRSS:") {
                if let Some(kb) = rest.split_whitespace().next() {
                    rss_kb = kb.parse::<u32>().unwrap_or(0);
                }
            }
        }
        if !uid_ok || is_zombie || name.is_empty() || rss_kb < 4096 {
            continue;
        }

        // Always hide Velox internals and Xwayland server from user kill list.
        if name.starts_with("velox-") || name == "Xwayland" {
            continue;
        }

        if !include_system {
            if IGNORED_COMMS.iter().any(|ignored| name.starts_with(ignored)) {
                continue;
            }
            if let Ok(cgroup) = fs::read_to_string(proc_dir.join("cgroup")) {
                // Skip systemd background/session units unless launched inside app.slice / interactive scope.
                let is_service = cgroup.contains(".service") && !cgroup.contains("app.slice");
                if is_service {
                    continue;
                }
            }
        }

        if let Ok(cmdline) = fs::read_to_string(proc_dir.join("cmdline")) {
            if cmdline.contains("--type=renderer")
                || cmdline.contains("--type=gpu-process")
                || cmdline.contains("--type=utility")
                || cmdline.contains("--type=zygote")
                || cmdline.contains("chrome_crashpad")
            {
                continue;
            }
            if !include_system && cmdline.contains("--daemon") {
                continue;
            }
        }

        let key = name.to_ascii_lowercase();
        let rss_mb = (rss_kb / 1024).max(1);
        grouped
            .entry(key)
            .and_modify(|e| {
                e.rss_mb = e.rss_mb.saturating_add(rss_mb);
                e.pids.push(pid);
            })
            .or_insert_with(|| BgProcess {
                pid,
                pids: vec![pid],
                name,
                rss_mb,
            });
    }

    let mut procs: Vec<BgProcess> = grouped.into_values().collect();
    procs.sort_by(|a, b| b.rss_mb.cmp(&a.rss_mb));
    procs.truncate(14);
    procs
}

fn collect_monitor_source_indices(sources_json: &str) -> std::collections::HashSet<u32> {
    let mut out = std::collections::HashSet::new();
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(sources_json) else {
        return out;
    };
    for item in items {
        let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let desc = item
            .get("description")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let dev_class = item
            .get("properties")
            .and_then(|p| p.get("device.class"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if name.ends_with(".monitor") || desc.starts_with("monitor of ") || dev_class == "monitor" {
            if let Some(idx) = item.get("index").and_then(|v| v.as_u64()) {
                out.insert(idx as u32);
            }
        }
    }
    out
}

fn query_audio_state(
    comms_sink: Option<String>,
    media_sink: Option<String>,
    comms_source: Option<String>,
    media_source: Option<String>,
    auto_route_roles: bool,
    virtual_role_devices: bool,
    overrides: &BTreeMap<String, String>,
) -> SystemSnapshot {
    let default_sink = run_stdout("pactl", &["get-default-sink"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let default_source = run_stdout("pactl", &["get-default-source"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let sinks_json = run_stdout("pactl", &["-f", "json", "list", "sinks"]).unwrap_or_default();
    let sources_json = run_stdout("pactl", &["-f", "json", "list", "sources"]).unwrap_or_default();
    let inputs_json =
        run_stdout("pactl", &["-f", "json", "list", "sink-inputs"]).unwrap_or_default();
    let outputs_json =
        run_stdout("pactl", &["-f", "json", "list", "source-outputs"]).unwrap_or_default();

    let sinks = parse_pactl_devices(&sinks_json, &default_sink, false);
    let sink_meta = parse_pactl_sink_meta(&sinks_json);
    let sources = parse_pactl_devices(&sources_json, &default_source, true);
    let monitor_indices = collect_monitor_source_indices(&sources_json);
    let sink_inputs = parse_pactl_streams_with_overrides(&inputs_json, "sink", overrides);
    let source_outputs = parse_pactl_streams_with_monitors_and_overrides(
        &outputs_json,
        "source",
        &monitor_indices,
        overrides,
    );

    SystemSnapshot {
        version: 0,
        sinks,
        sources,
        sink_inputs,
        source_outputs,
        default_sink,
        default_source,
        comms_sink,
        media_sink,
        comms_source,
        media_source,
        virtual_role_devices,
        app_role_overrides: overrides.clone(),
        auto_route_roles,
        sink_meta,
        ..SystemSnapshot::default()
    }
}

pub fn detect_laptop_chassis() -> bool {
    let Ok(raw) = fs::read_to_string("/sys/class/dmi/id/chassis_type") else {
        return false;
    };
    let Ok(code) = raw.trim().parse::<u32>() else {
        return false;
    };
    matches!(code, 8 | 9 | 10 | 11 | 14 | 30 | 31 | 32)
}

pub fn parse_pactl_sink_meta(json_str: &str) -> BTreeMap<String, SinkHardwareMeta> {
    let mut out = BTreeMap::new();
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json_str) else {
        return out;
    };
    for item in items {
        let Some(name) = item.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let props = item.get("properties");
        let prop = |k: &str| {
            props
                .and_then(|p| p.get(k))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        };
        let active_port = item
            .get("active_port")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        out.insert(
            name.to_string(),
            SinkHardwareMeta {
                bus: prop("device.bus"),
                form_factor: prop("device.form_factor"),
                vendor: prop("device.vendor.name"),
                product: prop("device.product.name"),
                active_port,
            },
        );
    }
    out
}

pub fn resolve_profile_id_for_hardware(
    hw_sink: Option<&str>,
    active_profile: &str,
    device_profiles: &BTreeMap<String, String>,
    sinks: &[AudioDevice],
    sink_meta: &BTreeMap<String, SinkHardwareMeta>,
    is_laptop_chassis: bool,
) -> String {
    if let Some(hw) = hw_sink.filter(|s| !s.is_empty()) {
        let canonical = canonical_audio_device_key(hw);
        if let Some(bound) = device_profiles
            .get(hw)
            .or_else(|| device_profiles.get(&canonical))
        {
            return profile_by_id(bound).id.to_string();
        }
        if active_profile == "auto_safe" || active_profile.trim().is_empty() {
            let desc = sinks
                .iter()
                .find(|s| s.name == hw)
                .map(|s| s.description.as_str())
                .unwrap_or("");
            let meta = sink_meta.get(hw);
            let prof = auto_detect_device_profile(
                hw,
                desc,
                meta.map(|m| m.active_port.as_str()).unwrap_or(""),
                meta.map(|m| m.bus.as_str()).unwrap_or(""),
                meta.map(|m| m.form_factor.as_str()).unwrap_or(""),
                meta.map(|m| m.vendor.as_str()).unwrap_or(""),
                meta.map(|m| m.product.as_str()).unwrap_or(""),
                is_laptop_chassis,
            );
            return prof.id.to_string();
        }
    }
    profile_by_id(active_profile).id.to_string()
}

fn resolve_active_profile_id_for_snapshot(snap: &SystemSnapshot) -> String {
    let hw = snap.dsp_target_sink.as_deref().or_else(|| {
        snap.hardware_output_sink().map(|s| s.name.as_str())
    });
    resolve_profile_id_for_hardware(
        hw,
        &snap.active_device_profile,
        &snap.device_profiles,
        &snap.sinks,
        &snap.sink_meta,
        snap.is_laptop_chassis,
    )
}

pub const VELOX_VIRTUAL_COMMS_SINK: &str = "velox_comms_out";
pub const VELOX_VIRTUAL_PLAYBACK_SINK: &str = "velox_playback_out";
pub const VELOX_VIRTUAL_COMMS_SOURCE: &str = "velox_comms_in";
pub const VELOX_VIRTUAL_PLAYBACK_SOURCE: &str = "velox_playback_in";
pub const VELOX_DSP_SINK: &str = "velox_audiophile_dsp";

pub fn is_velox_virtual_device(name: &str) -> bool {
    matches!(
        name,
        VELOX_VIRTUAL_COMMS_SINK
            | VELOX_VIRTUAL_PLAYBACK_SINK
            | VELOX_VIRTUAL_COMMS_SOURCE
            | VELOX_VIRTUAL_PLAYBACK_SOURCE
            | VELOX_DSP_SINK
    )
}

fn is_internal_or_dev_audio_node(
    item: &Value,
    name: &str,
    desc: &str,
    is_default: bool,
    filter_monitors: bool,
) -> (bool, bool) {
    if is_velox_virtual_device(name) {
        return (false, true);
    }
    let name_low = name.to_ascii_lowercase();
    let desc_low = desc.to_ascii_lowercase();
    let props = item.get("properties");
    let dev_class = props
        .and_then(|p| p.get("device.class"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let factory = props
        .and_then(|p| p.get("factory.name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let driver = item
        .get("driver")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if filter_monitors
        && (name.ends_with(".monitor")
            || desc_low.starts_with("monitor of ")
            || dev_class == "monitor")
    {
        return (true, false);
    }

    let is_dummy_or_dev = name_low == "auto_null"
        || desc_low.contains("dummy output")
        || desc_low.contains("dummy audio")
        || name_low.contains("freewheel")
        || desc_low.contains("freewheel")
        || name_low.contains("midi-bridge")
        || desc_low.contains("midi-bridge")
        || driver.contains("dummy")
        || factory.contains("dummy")
        || factory.contains("null-audio-sink");
    if is_dummy_or_dev {
        return (true, false);
    }

    // Filter unplugged HDMI/DisplayPort/jack nodes when every reported port is "not available".
    if !is_default {
        if let Some(Value::Array(ports)) = item.get("ports") {
            if !ports.is_empty()
                && ports.iter().all(|p| {
                    p.get("availability")
                        .and_then(|v| v.as_str())
                        .is_some_and(|a| a.eq_ignore_ascii_case("not available"))
                })
            {
                return (true, false);
            }
        }
    }

    (false, false)
}

pub fn parse_pactl_devices(
    json_str: &str,
    default_name: &str,
    filter_monitors: bool,
) -> Vec<AudioDevice> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json_str) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut dummy_fallback: Vec<AudioDevice> = Vec::new();
    for item in items {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if name.is_empty() {
            continue;
        }
        let index = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let desc = item
            .get("description")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&name)
            .to_string();
        let muted = item.get("mute").and_then(|v| v.as_bool()).unwrap_or(false);
        let volume_pct = extract_volume_pct(&item);
        let is_default = !default_name.is_empty() && name == default_name;
        let (skip_dev, is_virtual_role) =
            is_internal_or_dev_audio_node(&item, &name, &desc, is_default, filter_monitors);
        let dev = AudioDevice {
            index,
            name,
            description: desc,
            volume_pct,
            muted,
            is_default,
            disabled: false,
            is_virtual_role,
        };
        if skip_dev {
            if dev.name == "auto_null" {
                dummy_fallback.push(dev);
            }
            continue;
        }
        out.push(dev);
    }
    if out.iter().all(|d| d.is_virtual_role) && !dummy_fallback.is_empty() {
        out.extend(dummy_fallback);
    }
    out
}

pub fn parse_pactl_streams(json_str: &str, device_key: &str) -> Vec<AudioStream> {
    parse_pactl_streams_with_overrides(json_str, device_key, &BTreeMap::new())
}

pub fn resolve_stream_role_with_overrides(
    app_name: &str,
    app_binary: &str,
    auto_is_comms: bool,
    overrides: &BTreeMap<String, String>,
) -> bool {
    let candidates = [
        Config::normalize_audio_app_key(app_name),
        Config::normalize_audio_app_key(app_binary),
        app_name.trim().to_ascii_lowercase(),
        app_binary.trim().to_ascii_lowercase(),
    ];
    for key in candidates {
        if key.is_empty() {
            continue;
        }
        if let Some(role) = overrides.get(&key) {
            if role.eq_ignore_ascii_case("comms") || role.eq_ignore_ascii_case("comm") {
                return true;
            }
            if role.eq_ignore_ascii_case("playback") || role.eq_ignore_ascii_case("media") {
                return false;
            }
        }
    }
    auto_is_comms
}

pub fn classify_auto_comms_stream(
    app_name: &str,
    app_binary: &str,
    media_name: &str,
    media_role: &str,
) -> bool {
    let role = media_role.to_ascii_lowercase();
    let lower_app = app_name.to_ascii_lowercase();
    let lower_bin = app_binary.to_ascii_lowercase();
    let lower_media = media_name.to_ascii_lowercase();

    if role.contains("comm")
        || role.contains("phone")
        || role.contains("voice")
        || role.contains("call")
    {
        return true;
    }
    const COMMS_TOKENS: &[&str] = &[
        "discord",
        "vesktop",
        "webcord",
        "armcord",
        "ripcord",
        "teamspeak",
        "ts3client",
        "ts5",
        "mumble",
        "msteams",
        "teams-for-linux",
        "microsoft teams",
        "zoom",
        "slack",
        "skype",
        "telegram",
        "signal",
        "whatsapp",
        "element",
        "jitsi",
        "google meet",
        "meet.google",
        "webex",
        "ventrilo",
        "guilded",
        "revolt",
        "webrtc",
    ];
    if COMMS_TOKENS
        .iter()
        .any(|tok| lower_app.contains(tok) || lower_bin.contains(tok) || lower_media.contains(tok))
    {
        return true;
    }
    // Stand-alone Teams binary / app name often appears as just "teams"
    if lower_app == "teams"
        || lower_bin == "teams"
        || lower_app.contains(" teams")
        || lower_media.contains("huddle")
        || lower_media.contains("voice")
        || lower_media.contains("call")
        || lower_media.contains("conference")
    {
        return true;
    }
    false
}

fn prop_flag_true(props: Option<&Value>, key: &str) -> bool {
    match props.and_then(|p| p.get(key)) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true") || s == "1",
        _ => false,
    }
}

pub fn parse_pactl_streams_with_overrides(
    json_str: &str,
    device_key: &str,
    overrides: &BTreeMap<String, String>,
) -> Vec<AudioStream> {
    parse_pactl_streams_with_monitors_and_overrides(
        json_str,
        device_key,
        &std::collections::HashSet::new(),
        overrides,
    )
}

pub fn parse_pactl_streams_with_monitors_and_overrides(
    json_str: &str,
    device_key: &str,
    monitor_indices: &std::collections::HashSet<u32>,
    overrides: &BTreeMap<String, String>,
) -> Vec<AudioStream> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json_str) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let index = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let device_index = item.get(device_key).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let muted = item.get("mute").and_then(|v| v.as_bool()).unwrap_or(false);
        let corked = item.get("corked").and_then(|v| v.as_bool()).unwrap_or(false);
        let volume_pct = extract_volume_pct(&item);

        let props = item.get("properties");
        let app_name = props
            .and_then(|p| p.get("application.name").or_else(|| p.get("node.name")))
            .and_then(|v| v.as_str())
            .unwrap_or("App")
            .to_string();
        let app_binary = props
            .and_then(|p| p.get("application.process.binary"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let media_name = props
            .and_then(|p| p.get("media.name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let role = props
            .and_then(|p| p.get("media.role"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let node_name = props
            .and_then(|p| p.get("node.name"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let link_group = props
            .and_then(|p| p.get("node.link-group"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let node_group = props
            .and_then(|p| p.get("node.group"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let dev_class = props
            .and_then(|p| p.get("device.class"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let driver = item.get("driver").and_then(|v| v.as_str()).unwrap_or("");
        let is_pipewire_router_role = app_binary.eq_ignore_ascii_case("pipewire")
            && (media_name.starts_with("Comms:")
                || media_name.starts_with("Playback:")
                || media_name.starts_with("Comms Mic:")
                || media_name.starts_with("Playback Mic:")
                || media_name.starts_with("Velox "));
        let is_internal_dsp_or_loopback = node_name.starts_with("velox_")
            || node_name.starts_with("input.velox_")
            || node_name.starts_with("output.velox_")
            || node_name.starts_with("output.loopback-")
            || node_name.starts_with("input.loopback-")
            || link_group.starts_with("loopback-")
            || link_group.starts_with("filter-chain-")
            || link_group.contains("velox_")
            || node_group.contains("velox.")
            || app_name == "Velox Audiophile DSP"
            || app_name == "Velox Audio Router"
            || role.eq_ignore_ascii_case("DSP")
            || is_pipewire_router_role
            || driver.contains("loopback")
            || media_name.contains("loopback-")
            || media_name.contains("velox_comms_")
            || media_name.contains("velox_playback_")
            || media_name.contains(VELOX_DSP_SINK);
        if is_internal_dsp_or_loopback {
            continue;
        }

        let dont_move =
            prop_flag_true(props, "node.dont-move") || prop_flag_true(props, "node.passive");
        let is_monitor = (device_key == "source" && monitor_indices.contains(&device_index))
            || prop_flag_true(props, "stream.capture.sink")
            || dev_class.eq_ignore_ascii_case("monitor")
            || node_name.ends_with(".monitor")
            || media_name.to_ascii_lowercase().contains("monitor of ");

        let auto_is_comms = classify_auto_comms_stream(&app_name, &app_binary, &media_name, role);
        let is_comms =
            resolve_stream_role_with_overrides(&app_name, &app_binary, auto_is_comms, overrides);

        out.push(AudioStream {
            index,
            app_name,
            app_binary,
            media_name,
            device_index,
            volume_pct,
            muted,
            is_comms,
            auto_is_comms,
            corked,
            dont_move,
            is_monitor,
        });
    }
    out
}

fn extract_volume_pct(item: &Value) -> u8 {
    let Some(Value::Object(vol_map)) = item.get("volume") else {
        return 100;
    };
    let mut sum = 0u32;
    let mut count = 0u32;
    for ch in vol_map.values() {
        if let Some(pct_str) = ch.get("value_percent").and_then(|v| v.as_str()) {
            let trimmed = pct_str.trim().trim_end_matches('%');
            if let Ok(val) = trimmed.parse::<u32>() {
                sum += val;
                count += 1;
            }
        }
    }
    if count > 0 {
        (sum / count).min(150) as u8
    } else {
        100
    }
}

fn backlight_dir() -> Option<PathBuf> {
    fs::read_dir("/sys/class/backlight")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .next()
}

fn parse_ddcutil_vcp10_brief(out: &str) -> Option<u8> {
    for line in out.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 4 && parts[0] == "VCP" && parts[1] == "10" {
            let cur = parts[3].parse::<u64>().ok()?;
            let max = parts
                .get(4)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(100);
            // Many HDMI TVs (e.g., Samsung panels where backlight is TV-managed) report `VCP 10 C 0 100`.
            // Treat cur == 0 or max == 0 as unsupported so we neither display 5% nor probe/write I2C VCP 10.
            if cur == 0 || max == 0 {
                return None;
            }
            let pct = ((cur.min(max) * 100) / max).clamp(5, 100) as u8;
            return Some(pct);
        }
    }
    None
}

pub fn parse_ddcutil_detect_displays(raw: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Display ") {
            if let Some(num) = rest.split_whitespace().next() {
                if !num.is_empty()
                    && num.chars().all(|c| c.is_ascii_digit())
                    && !ids.iter().any(|existing| existing == num)
                {
                    ids.push(num.to_string());
                }
            }
        }
    }
    ids
}

fn cached_ddcutil_display_ids() -> Vec<String> {
    static DDC_DISPLAY_CACHE: std::sync::OnceLock<Mutex<Option<(Instant, Vec<String>)>>> =
        std::sync::OnceLock::new();
    let lock = DDC_DISPLAY_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = lock.lock() {
        if let Some((at, ref ids)) = *guard {
            if !ids.is_empty() && at.elapsed() < Duration::from_secs(60) {
                return ids.clone();
            }
        }
    }
    let ids = run_stdout("ddcutil", &["detect", "--brief"])
        .map(|out| parse_ddcutil_detect_displays(&out))
        .unwrap_or_default();
    if !ids.is_empty() {
        if let Ok(mut guard) = lock.lock() {
            *guard = Some((Instant::now(), ids.clone()));
        }
    }
    ids
}

fn query_brightness() -> (u8, bool) {
    if let Some(dir) = backlight_dir() {
        if let (Ok(cur), Ok(max)) = (
            fs::read_to_string(dir.join("brightness")),
            fs::read_to_string(dir.join("max_brightness")),
        ) {
            if let (Ok(c), Ok(m)) = (cur.trim().parse::<u64>(), max.trim().parse::<u64>()) {
                if m > 0 {
                    return (((c * 100) / m).clamp(5, 100) as u8, true);
                }
            }
        }
    }
    if crate::apps::executable_exists("ddcutil") {
        let ids = cached_ddcutil_display_ids();
        if !ids.is_empty() {
            for id in &ids {
                if let Some(out) = run_stdout("ddcutil", &["getvcp", "10", "--brief", "-d", id]) {
                    if let Some(pct) = parse_ddcutil_vcp10_brief(&out) {
                        return (pct, true);
                    }
                }
            }
        } else if let Some(out) = run_stdout("ddcutil", &["getvcp", "10", "--brief"]) {
            if let Some(pct) = parse_ddcutil_vcp10_brief(&out) {
                return (pct, true);
            }
        }
    }
    (80, false)
}

fn apply_brightness(pct: u8) {
    let pct = pct.clamp(5, 100);
    if let Some(dir) = backlight_dir() {
        if let Ok(max_str) = fs::read_to_string(dir.join("max_brightness")) {
            if let Ok(max_val) = max_str.trim().parse::<u64>() {
                let target = ((max_val * pct as u64) / 100).max(1);
                if fs::write(dir.join("brightness"), target.to_string()).is_ok() {
                    return;
                }
            }
        }
    }
    if crate::apps::executable_exists("ddcutil") {
        let val = pct.to_string();
        let ids = cached_ddcutil_display_ids();
        if !ids.is_empty() {
            for id in &ids {
                let _ = run_ok("ddcutil", &["setvcp", "10", &val, "--noverify", "-d", id]);
            }
        } else {
            let _ = run_ok("ddcutil", &["setvcp", "10", &val, "--noverify"]);
        }
    }
}

fn query_network() -> (String, bool) {
    let wifi_enabled = run_stdout("nmcli", &["radio", "wifi"])
        .map(|s| s.trim() == "enabled")
        .unwrap_or(true);
    let label = run_stdout(
        "nmcli",
        &["-t", "-f", "NAME,TYPE,STATE", "connection", "show", "--active"],
    )
    .and_then(|raw| {
        raw.lines().find(|l| !l.contains(":loopback:")).map(|line| {
            let parts: Vec<&str> = line.split(':').collect();
            parts.first().copied().unwrap_or("Online").to_string()
        })
    })
    .unwrap_or_else(|| {
        if wifi_enabled {
            "Offline".to_string()
        } else {
            "Net Off".to_string()
        }
    });
    (label, wifi_enabled)
}

fn split_nmcli_terse_fields(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if next == ':' || next == '\\' {
                    cur.push(next);
                    chars.next();
                    continue;
                }
            }
            cur.push(c);
        } else if c == ':' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

fn parse_nmcli_wifi_list(raw: &str, saved_raw: &str) -> Vec<WifiNetwork> {
    let mut saved_ssids = std::collections::HashSet::new();
    for line in saved_raw.lines() {
        let cols = split_nmcli_terse_fields(line.trim());
        if cols.len() >= 2 && cols[1].eq_ignore_ascii_case("802-11-wireless") {
            let name = cols[0].trim();
            if !name.is_empty() {
                saved_ssids.insert(name.to_string());
            }
        }
    }

    let mut by_ssid: BTreeMap<String, WifiNetwork> = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let cols = split_nmcli_terse_fields(trimmed);
        if cols.len() < 3 {
            continue;
        }
        let in_use = cols[0].trim() == "*";
        let ssid = cols[1].trim().to_string();
        if ssid.is_empty() || ssid == "--" {
            continue;
        }
        let signal = cols[2].trim().parse::<u8>().unwrap_or(0).min(100);
        let security = cols
            .get(3)
            .map(|s| {
                let t = s.trim();
                if t.is_empty() || t == "--" {
                    "Open".to_string()
                } else {
                    t.to_string()
                }
            })
            .unwrap_or_else(|| "Open".to_string());
        let saved = in_use || saved_ssids.contains(&ssid);

        by_ssid
            .entry(ssid.clone())
            .and_modify(|existing| {
                existing.in_use |= in_use;
                existing.saved |= saved;
                existing.signal = existing.signal.max(signal);
                if existing.security == "Open" && security != "Open" {
                    existing.security = security.clone();
                }
            })
            .or_insert(WifiNetwork {
                ssid,
                signal,
                security,
                in_use,
                saved,
            });
    }

    let mut list: Vec<WifiNetwork> = by_ssid.into_values().collect();
    list.sort_by(|a, b| {
        b.in_use
            .cmp(&a.in_use)
            .then_with(|| b.saved.cmp(&a.saved))
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.to_ascii_lowercase().cmp(&b.ssid.to_ascii_lowercase()))
    });
    list
}

fn query_wifi_networks(wifi_enabled: bool, rescan: bool) -> Vec<WifiNetwork> {
    if !wifi_enabled {
        return Vec::new();
    }
    let rescan_arg = if rescan { "yes" } else { "auto" };
    let list_raw = run_stdout(
        "nmcli",
        &[
            "-t",
            "-f",
            "IN-USE,SSID,SIGNAL,SECURITY",
            "dev",
            "wifi",
            "list",
            "--rescan",
            rescan_arg,
        ],
    )
    .or_else(|| {
        run_stdout(
            "nmcli",
            &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list"],
        )
    })
    .unwrap_or_default();
    let saved_raw = run_stdout("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"])
        .unwrap_or_default();
    parse_nmcli_wifi_list(&list_raw, &saved_raw)
}

fn validate_wifi_ssid(ssid: &str) -> Result<(), &'static str> {
    if ssid.is_empty()
        || ssid.len() > 32
        || ssid.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return Err("Invalid Wi-Fi network name");
    }
    Ok(())
}

fn validate_wifi_password(pw: &str) -> Result<(), &'static str> {
    if pw.as_bytes().contains(&0) || pw.contains('\n') || pw.contains('\r') {
        return Err("Invalid character in Wi-Fi password");
    }
    Ok(())
}

fn determine_wifi_key_mgmt(security: &str) -> &'static str {
    let low = security.to_ascii_uppercase();
    if low.contains("WEP") && !low.contains("WPA") && !low.contains("SAE") {
        "none"
    } else if low.contains("SAE") && !low.contains("WPA") {
        "sae"
    } else {
        "wpa-psk"
    }
}

fn format_nmcli_passwd_line(key_mgmt: &str, pw: &str) -> String {
    if key_mgmt == "none" {
        format!("802-11-wireless-security.wep-key0:{pw}\n")
    } else {
        format!("802-11-wireless-security.psk:{pw}\n")
    }
}

fn has_saved_wifi_connection(saved_raw: &str, ssid: &str) -> bool {
    for line in saved_raw.lines() {
        let cols = split_nmcli_terse_fields(line.trim());
        if cols.len() >= 2 && cols[1] == "802-11-wireless" && cols[0] == ssid {
            return true;
        }
    }
    false
}

static NM_PW_SEQ: AtomicU64 = AtomicU64::new(1);

struct EphemeralPasswdFile {
    path: PathBuf,
}

impl EphemeralPasswdFile {
    fn create_in(dir: &Path, key_mgmt: &str, pw: &str) -> Result<Self, String> {
        let euid = unsafe { libc::geteuid() };
        if !ensure_private_parent_dir(dir, euid) {
            return Err("Could not prepare private runtime dir for Wi-Fi auth".to_string());
        }
        let seq = NM_PW_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("velox-nm-pw-{}-{seq}", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&path)
            .map_err(|e| format!("Could not create secret passwd-file: {e}"))?;
        let mut line = format_nmcli_passwd_line(key_mgmt, pw);
        let write_res = file.write_all(line.as_bytes()).and_then(|_| file.sync_data());
        zeroize_string(&mut line);
        if let Err(e) = write_res {
            let _ = fs::remove_file(&path);
            return Err(format!("Failed writing Wi-Fi secret: {e}"));
        }
        Ok(Self { path })
    }
}

impl Drop for EphemeralPasswdFile {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path) {
            if !meta.file_type().is_symlink() && meta.is_file() {
                let len = (meta.len() as usize).clamp(64, 4096);
                if let Ok(mut f) = OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NOFOLLOW)
                    .open(&self.path)
                {
                    let mut zeros = vec![0u8; len];
                    let _ = f.write_all(&zeros);
                    let _ = f.sync_data();
                    zeroize_bytes(&mut zeros);
                }
            }
        }
        let _ = fs::remove_file(&self.path);
    }
}

fn connect_wifi_network(ssid: &str, password: Option<&str>) -> Option<String> {
    if let Err(msg) = validate_wifi_ssid(ssid) {
        return Some(msg.to_string());
    }
    let output = if let Some(pw) = password.filter(|s| !s.is_empty()) {
        if let Err(msg) = validate_wifi_password(pw) {
            return Some(msg.to_string());
        }
        let saved_raw = run_stdout("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"])
            .unwrap_or_default();
        let has_saved = has_saved_wifi_connection(&saved_raw, ssid);
        let mut key_mgmt = "wpa-psk";
        if !has_saved {
            let scan_raw = run_stdout("nmcli", &["-t", "-f", "SSID,SECURITY", "dev", "wifi", "list"])
                .unwrap_or_default();
            for line in scan_raw.lines() {
                let cols = split_nmcli_terse_fields(line.trim());
                if cols.len() >= 2 && cols[0] == ssid {
                    key_mgmt = determine_wifi_key_mgmt(&cols[1]);
                    break;
                }
            }
            let add_args: Vec<&str> = if key_mgmt == "none" {
                vec![
                    "connection",
                    "add",
                    "type",
                    "wifi",
                    "ifname",
                    "*",
                    "con-name",
                    ssid,
                    "ssid",
                    ssid,
                    "wifi-sec.key-mgmt",
                    "none",
                    "wifi-sec.wep-key-type",
                    "phrase",
                ]
            } else {
                vec![
                    "connection",
                    "add",
                    "type",
                    "wifi",
                    "ifname",
                    "*",
                    "con-name",
                    ssid,
                    "ssid",
                    ssid,
                    "wifi-sec.key-mgmt",
                    key_mgmt,
                ]
            };
            match Command::new("nmcli").args(add_args).output() {
                Ok(out) if out.status.success() => {}
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let short: String = err.chars().take(64).collect();
                    return Some(if short.is_empty() {
                        "Failed to create Wi-Fi profile".to_string()
                    } else {
                        short
                    });
                }
                Err(_) => return Some("nmcli unavailable".to_string()),
            }
        } else {
            if run_stdout(
                "nmcli",
                &[
                    "-g",
                    "802-11-wireless-security.key-mgmt",
                    "connection",
                    "show",
                    "id",
                    ssid,
                ],
            )
            .is_some_and(|km| km.trim().eq_ignore_ascii_case("none"))
            {
                key_mgmt = "none";
                let _ = Command::new("nmcli")
                    .args(["connection", "modify", "id", ssid, "wifi-sec.wep-key0", ""])
                    .output();
            } else {
                let _ = Command::new("nmcli")
                    .args(["connection", "modify", "id", ssid, "wifi-sec.psk", ""])
                    .output();
            }
        }

        let pw_file = match EphemeralPasswdFile::create_in(&private_runtime_dir(), key_mgmt, pw) {
            Ok(f) => f,
            Err(err) => {
                if !has_saved {
                    let _ = run_ok("nmcli", &["connection", "delete", "id", ssid]);
                }
                return Some(err);
            }
        };
        let res = Command::new("nmcli")
            .args([
                "connection",
                "up",
                "id",
                ssid,
                "passwd-file",
                &pw_file.path.to_string_lossy(),
            ])
            .output();
        drop(pw_file);
        if !has_saved && !res.as_ref().is_ok_and(|o| o.status.success()) {
            let _ = run_ok("nmcli", &["connection", "delete", "id", ssid]);
        }
        res
    } else {
        match Command::new("nmcli").args(["connection", "up", "id", ssid]).output() {
            Ok(out) if out.status.success() => Ok(out),
            _ if !ssid.starts_with('-') => Command::new("nmcli")
                .args(["dev", "wifi", "connect", ssid])
                .output(),
            _ => {
                let add_res = Command::new("nmcli")
                    .args([
                        "connection",
                        "add",
                        "type",
                        "wifi",
                        "ifname",
                        "*",
                        "con-name",
                        ssid,
                        "ssid",
                        ssid,
                    ])
                    .output();
                match add_res {
                    Ok(out) if out.status.success() => {
                        Command::new("nmcli").args(["connection", "up", "id", ssid]).output()
                    }
                    other => other,
                }
            }
        }
    };
    match output {
        Ok(out) if out.status.success() => None,
        Ok(out) => {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            let short: String = detail.chars().take(64).collect();
            Some(if short.is_empty() {
                "Failed to connect to network".to_string()
            } else {
                short
            })
        }
        Err(_) => Some("nmcli unavailable".to_string()),
    }
}

fn disconnect_wifi_network(ssid: Option<&str>) {
    if let Some(id) = ssid.filter(|s| validate_wifi_ssid(s).is_ok()) {
        if run_ok("nmcli", &["connection", "down", "id", id]) {
            return;
        }
    }
    if let Some(raw) = run_stdout("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE", "dev", "status"]) {
        for line in raw.lines() {
            let cols = split_nmcli_terse_fields(line.trim());
            if cols.len() >= 3 && cols[1] == "wifi" && cols[2] == "connected" {
                let _ = run_ok("nmcli", &["dev", "disconnect", &cols[0]]);
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VirtualRoleGraphSpec {
    pub comms_out: Option<(String, String)>,
    pub playback_out: Option<(String, String)>,
    pub comms_in: Option<(String, String)>,
    pub playback_in: Option<(String, String)>,
}

impl VirtualRoleGraphSpec {
    pub fn is_empty(&self) -> bool {
        self.comms_out.is_none()
            && self.playback_out.is_none()
            && self.comms_in.is_none()
            && self.playback_in.is_none()
    }

    pub fn from_devices(
        enabled: bool,
        comms_sink: Option<&str>,
        media_sink: Option<&str>,
        comms_source: Option<&str>,
        media_source: Option<&str>,
        sinks: &[AudioDevice],
        sources: &[AudioDevice],
    ) -> Self {
        if !enabled {
            return Self::default();
        }
        let comms_out = comms_sink
            .and_then(|name| {
                sinks
                    .iter()
                    .find(|d| d.name == name && !d.disabled && !d.is_virtual_role)
            })
            .map(|d| (d.name.clone(), format!("Comms: {}", d.description)));
        let playback_out = media_sink
            .and_then(|name| {
                sinks
                    .iter()
                    .find(|d| d.name == name && !d.disabled && !d.is_virtual_role)
            })
            .map(|d| (d.name.clone(), format!("Playback: {}", d.description)));
        let comms_in = comms_source
            .filter(|name| !name.starts_with("bluez_input."))
            .and_then(|name| {
                sources
                    .iter()
                    .find(|d| d.name == name && !d.disabled && !d.is_virtual_role)
            })
            .map(|d| (d.name.clone(), format!("Comms Mic: {}", d.description)));
        let playback_in = media_source
            .filter(|name| !name.starts_with("bluez_input."))
            .and_then(|name| {
                sources
                    .iter()
                    .find(|d| d.name == name && !d.disabled && !d.is_virtual_role)
            })
            .map(|d| (d.name.clone(), format!("Playback Mic: {}", d.description)));
        Self {
            comms_out,
            playback_out,
            comms_in,
            playback_in,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AudioGraphSig {
    dsp_enabled: bool,
    target_hw: Option<String>,
    quantum: u32,
    sample_rate: u32,
    spatial_channels: u8,
    roles: VirtualRoleGraphSpec,
    apply_to_comms: bool,
}

#[derive(Default)]
struct VeloxAudioDspManager {
    cleaned_stale_once: bool,
    cleaned_legacy_pulse_once: bool,
    child: Option<Child>,
    conf_path: Option<PathBuf>,
    pid_path: Option<PathBuf>,
    active_sig: Option<AudioGraphSig>,
    using_ladspa: bool,
    last_spawn_attempt: Option<Instant>,
    shm: Option<ShmMapping>,
    last_params: DspParams,
    last_written_params: Option<DspParams>,
}

impl Drop for VeloxAudioDspManager {
    fn drop(&mut self) {
        self.stop_child();
    }
}

impl VeloxAudioDspManager {
    fn target_sink(&self) -> Option<&str> {
        self.active_sig
            .as_ref()
            .and_then(|sig| sig.target_hw.as_deref())
    }

    fn using_ladspa(&self) -> bool {
        self.using_ladspa
    }

    fn ensure_shm(&mut self) -> Option<&ShmMapping> {
        if self.shm.is_none() {
            self.shm = ShmMapping::open_or_create_default();
        }
        self.shm.as_ref()
    }

    fn write_params_if_dirty(&mut self, params: &DspParams, force: bool) {
        let clean = params.sanitized();
        self.last_params = clean;
        if !force && self.last_written_params == Some(clean) {
            return;
        }
        if let Some(shm) = self.ensure_shm() {
            shm.as_ref().write_params(&clean);
            self.last_written_params = Some(clean);
        }
    }

    fn read_telemetry(&mut self) -> DspLiveTelemetry {
        self.ensure_shm()
            .map(|shm| shm.as_ref().read_telemetry())
            .unwrap_or_default()
    }

    fn runtime_dir() -> PathBuf {
        crate::updates::private_runtime_dir()
    }

    fn stop_child(&mut self) {
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        if let Some(ref p) = self.conf_path {
            let _ = fs::remove_file(p);
        }
        if let Some(ref p) = self.pid_path {
            let _ = fs::remove_file(p);
        }
        self.active_sig = None;
    }

    fn cleanup_stale_pid_file(&self) {
        let pid_file = Self::runtime_dir().join("velox-dsp.pid");
        let Some(raw) = crate::updates::read_private_file_to_string(&pid_file, false) else {
            return;
        };
        if let Ok(pid) = raw.trim().parse::<u32>() {
            let cmdline_path = format!("/proc/{pid}/cmdline");
            if let Ok(cmd) = fs::read(cmdline_path) {
                if cmd
                    .windows(b"velox-dsp-filter.conf".len())
                    .any(|w| w == b"velox-dsp-filter.conf")
                {
                    unsafe {
                        libc::kill(pid as libc::pid_t, libc::SIGTERM);
                    }
                    thread::sleep(Duration::from_millis(80));
                }
            }
        }
        let _ = fs::remove_file(&pid_file);
    }

    fn sync(
        &mut self,
        dsp_enabled: bool,
        target_sink: Option<&str>,
        quantum: u32,
        sample_rate: u32,
        roles: &VirtualRoleGraphSpec,
        apply_to_comms: bool,
        sinks: &[AudioDevice],
    ) -> bool {
        if !self.cleaned_stale_once {
            self.cleaned_stale_once = true;
            self.cleanup_stale_pid_file();
        }

        let mut exited_unexpectedly = false;
        if let Some(ref mut ch) = self.child {
            if let Ok(Some(_)) = ch.try_wait() {
                self.child = None;
                self.active_sig = None;
                exited_unexpectedly = true;
            }
        }

        let need_dsp = dsp_enabled && target_sink.is_some() && !sinks.is_empty();
        let need_roles = !roles.is_empty() && !sinks.is_empty();
        if !need_dsp && !need_roles {
            let prev_target = self.active_sig.as_ref().and_then(|s| s.target_hw.clone());
            let had_child = self.child.is_some();
            self.stop_child();
            if had_child {
                if let Some(ref hw) = prev_target {
                    if sinks.iter().any(|s| &s.name == hw && !s.disabled) {
                        let _ = run_ok("pactl", &["set-default-sink", hw]);
                    }
                }
                return true;
            }
            return exited_unexpectedly;
        }

        let sr = sample_rate.clamp(44100, 192000);
        let q = effective_dac_quantum(quantum, sr);
        let ladspa_dir = find_ladspa_plugin_dir();
        let spatial_channels = if ladspa_dir.is_some() {
            self.last_params.spatial_channels.channel_count()
        } else {
            2
        };
        let want_sig = AudioGraphSig {
            dsp_enabled: need_dsp,
            target_hw: target_sink.map(str::to_string),
            quantum: q,
            sample_rate: sr,
            spatial_channels,
            roles: roles.clone(),
            apply_to_comms,
        };

        if self.child.is_some() && self.active_sig.as_ref() == Some(&want_sig) {
            return false;
        }

        if let Some(last) = self.last_spawn_attempt {
            if self.active_sig.is_none() && last.elapsed() < Duration::from_secs(3) {
                return false;
            }
        }
        self.last_spawn_attempt = Some(Instant::now());

        self.stop_child();
        self.using_ladspa = need_dsp && ladspa_dir.is_some();

        let conf = build_audio_graph_conf(
            need_dsp,
            target_sink,
            q,
            sr,
            self.using_ladspa,
            &self.last_params,
            roles,
            apply_to_comms,
        );
        let rdir = Self::runtime_dir();
        let conf_path = rdir.join("velox-dsp-filter.conf");
        let pid_path = rdir.join("velox-dsp.pid");
        if crate::updates::write_private_file_atomic(&conf_path, conf.as_bytes()).is_err() {
            return false;
        }

        let mut cmd = Command::new("pipewire");
        cmd.arg("-c")
            .arg(&conf_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(ref dir) = ladspa_dir {
            let mut env_path = dir.to_string_lossy().to_string();
            if let Ok(existing) = std::env::var("LADSPA_PATH") {
                if !existing.trim().is_empty() {
                    env_path.push(':');
                    env_path.push_str(&existing);
                }
            }
            cmd.env("LADSPA_PATH", env_path);
        }

        match cmd.spawn() {
            Ok(ch) => {
                let _ = crate::updates::write_private_file_atomic(
                    &pid_path,
                    ch.id().to_string().as_bytes(),
                );
                self.child = Some(ch);
                self.conf_path = Some(conf_path);
                self.pid_path = Some(pid_path);
                self.active_sig = Some(want_sig);
                true
            }
            Err(_) => {
                let _ = fs::remove_file(&conf_path);
                false
            }
        }
    }
}

pub fn find_ladspa_plugin_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(raw_exe) = std::env::current_exe() {
        let exe = crate::updates::clean_exe_path(&raw_exe);
        if let Some(dir) = exe.parent() {
            candidates.push(dir.to_path_buf());
            candidates.push(dir.join("ladspa"));
            candidates.push(dir.join("deps"));
            if let Some(parent) = dir.parent() {
                candidates.push(parent.to_path_buf());
            }
        }
    }
    if let Ok(raw) = std::env::var("LADSPA_PATH") {
        for part in raw.split(':') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed));
            }
        }
    }
    candidates.push(PathBuf::from("/usr/local/lib/ladspa"));
    candidates.push(PathBuf::from("/usr/lib64/ladspa"));
    candidates.push(PathBuf::from("/usr/lib/ladspa"));

    candidates
        .into_iter()
        .find(|d| d.join("libvelox_dsp.so").is_file())
}

fn escape_pw_str(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn build_filter_chain_conf(
    target_sink: &str,
    quantum: u32,
    sample_rate: u32,
    use_ladspa: bool,
    params: &DspParams,
) -> String {
    build_audio_graph_conf(
        true,
        Some(target_sink),
        quantum,
        sample_rate,
        use_ladspa,
        params,
        &VirtualRoleGraphSpec::default(),
        false,
    )
}

/// Generates a unified native PipeWire client config hosting `velox_audiophile_dsp`
/// and virtual role sinks/microphones (`libpipewire-module-loopback`) with zero PulseAudio ringbuffer leaks.
#[allow(clippy::too_many_arguments)]
pub fn build_audio_graph_conf(
    dsp_enabled: bool,
    target_sink: Option<&str>,
    quantum: u32,
    sample_rate: u32,
    use_ladspa: bool,
    params: &DspParams,
    roles: &VirtualRoleGraphSpec,
    apply_to_comms: bool,
) -> String {
    let p = params.sanitized();
    let sr = sample_rate.clamp(44100, 192000);
    let q = effective_dac_quantum(quantum, sr);
    let effective_in_ch = if use_ladspa {
        p.spatial_channels.channel_count()
    } else {
        2
    };
    let effective_in_pos = if use_ladspa {
        p.spatial_channels.pipewire_positions()
    } else {
        "[ FL FR ]"
    };
    let mut modules_cfg = String::new();

    if dsp_enabled {
        if let Some(hw_sink) = target_sink {
            let target_esc = escape_pw_str(hw_sink);
            let filter_graph = if use_ladspa {
                let dyn_vol_ctrl = if p.dynamic_volume_enabled {
                    p.dynamic_volume_amount
                } else {
                    0.0
                };
                let bypass_ctrl = if p.enabled { 0.0 } else { 1.0 };
                let ladspa_label = p.spatial_channels.ladspa_label();
                let ladspa_inputs = match p.spatial_channels {
                    velox_dsp::SpatialChannelsMode::Surround51 => {
                        "[ \"velox_dsp:Input FL\" \"velox_dsp:Input FR\" \"velox_dsp:Input FC\" \"velox_dsp:Input LFE\" \"velox_dsp:Input RL\" \"velox_dsp:Input RR\" ]"
                    }
                    velox_dsp::SpatialChannelsMode::Surround71 => {
                        "[ \"velox_dsp:Input FL\" \"velox_dsp:Input FR\" \"velox_dsp:Input FC\" \"velox_dsp:Input LFE\" \"velox_dsp:Input RL\" \"velox_dsp:Input RR\" \"velox_dsp:Input SL\" \"velox_dsp:Input SR\" ]"
                    }
                    velox_dsp::SpatialChannelsMode::Stereo20 => {
                        "[ \"velox_dsp:Input L\" \"velox_dsp:Input R\" ]"
                    }
                };
                format!(
                    r#"            filter.graph = {{
                nodes = [
                    {{
                        type   = ladspa
                        name   = velox_dsp
                        plugin = libvelox_dsp
                        label  = {ladspa_label}
                        control = {{
                            "Preamp dB"       = {preamp:.2}
                            "Dynamic Bass dB" = {bass:.2}
                            "Clear Treble dB" = {treble:.2}
                            "Dynamic Volume"  = {dvol:.2}
                            "Stereo Width"    = {width:.2}
                            "Ceiling dBFS"    = {ceil:.2}
                            "Bypass"          = {bypass:.1}
                        }}
                    }}
                ]
                inputs  = {ladspa_inputs}
                outputs = [ "velox_dsp:Output L" "velox_dsp:Output R" ]
            }}"#,
                    preamp = p.preamp_db,
                    bass = if p.dynamic_bass_enabled { p.dynamic_bass_db } else { 0.0 },
                    treble = if p.clarity_enabled { p.clear_treble_db } else { 0.0 },
                    dvol = dyn_vol_ctrl,
                    width = p.stereo_width,
                    ceil = p.limiter_ceiling_db,
                    bypass = bypass_ctrl,
                )
            } else {
                let bass_g = if p.dynamic_bass_enabled { p.dynamic_bass_db } else { 0.0 };
                let mud_g = if p.clarity_enabled { p.warmth_mud_cut_db } else { 0.0 };
                let voc_g = if p.clarity_enabled { p.vocal_presence_db } else { 0.0 };
                let treb_g = if p.clarity_enabled { p.clear_treble_db } else { 0.0 };
                format!(
                    r#"            filter.graph = {{
                nodes = [
                    {{
                        type  = builtin
                        name  = velox_hpf
                        label = bq_highpass
                        control = {{ "Freq" = {hpf:.1} "Q" = 0.707 "Gain" = 0.0 }}
                    }}
                    {{
                        type  = builtin
                        name  = velox_bass
                        label = bq_lowshelf
                        control = {{ "Freq" = {bfreq:.1} "Q" = 0.72 "Gain" = {bass_g:.2} }}
                    }}
                    {{
                        type  = builtin
                        name  = velox_mud
                        label = bq_peaking
                        control = {{ "Freq" = 260.0 "Q" = 1.1 "Gain" = {mud_g:.2} }}
                    }}
                    {{
                        type  = builtin
                        name  = velox_presence
                        label = bq_peaking
                        control = {{ "Freq" = 2650.0 "Q" = 0.85 "Gain" = {voc_g:.2} }}
                    }}
                    {{
                        type  = builtin
                        name  = velox_treble
                        label = bq_highshelf
                        control = {{ "Freq" = {tfreq:.1} "Q" = 0.71 "Gain" = {treb_g:.2} }}
                    }}
                ]
                links = [
                    {{ output = "velox_hpf:Out" input = "velox_bass:In" }}
                    {{ output = "velox_bass:Out" input = "velox_mud:In" }}
                    {{ output = "velox_mud:Out" input = "velox_presence:In" }}
                    {{ output = "velox_presence:Out" input = "velox_treble:In" }}
                ]
            }}"#,
                    hpf = p.subsonic_hpf_hz.max(15.0),
                    bfreq = p.dynamic_bass_freq_hz,
                    bass_g = bass_g,
                    mud_g = mud_g,
                    voc_g = voc_g,
                    tfreq = p.treble_freq_hz,
                    treb_g = treb_g,
                )
            };

            let shared_fmt_line = if effective_in_ch == 2 {
                "            audio.channels = 2\n            audio.position = [ FL FR ]\n"
            } else {
                ""
            };
            let sink_desc = match effective_in_ch {
                6 => "Velox Spatial 5.1 Audio",
                8 => "Velox Spatial 7.1 Audio",
                _ => "Velox Audiophile DSP",
            };
            modules_cfg.push_str(&format!(
                r#"    {{ name = libpipewire-module-filter-chain
        args = {{
            node.description = "{sink_desc}"
            media.name       = "{sink_desc}"
{filter_graph}
{shared_fmt_line}            audio.rate     = {sr}
            capture.props = {{
                node.name        = "{dsp_sink}"
                node.description = "{sink_desc}"
                media.class      = Audio/Sink
                audio.channels   = {effective_in_ch}
                audio.position   = {effective_in_pos}
                node.latency     = "{q}/{sr}"
                device.icon-name = "audio-card"
            }}
            playback.props = {{
                node.name        = "velox_audiophile_dsp_out"
                node.description = "Velox Audiophile DSP Output"
                application.name = "Velox Audiophile DSP"
                media.role       = "DSP"
                target.object    = "{target_esc}"
                node.passive     = true
                node.dont-move   = true
                audio.channels   = 2
                audio.position   = [ FL FR ]
            }}
        }}
    }}
"#,
                dsp_sink = VELOX_DSP_SINK,
            ));
        }
    }

    let push_sink_role = |out: &mut String, node_name: &str, desc: &str, target_obj: &str, channels_n: u8, pos_str: &str| {
        let d_esc = escape_pw_str(desc);
        let t_esc = escape_pw_str(target_obj);
        out.push_str(&format!(
            r#"    {{ name = libpipewire-module-loopback
        flags = [ ifexists nofail ]
        args = {{
            node.description = "{d_esc}"
            media.name       = "{d_esc}"
            audio.channels   = {channels_n}
            audio.position   = {pos_str}
            capture.props = {{
                node.name        = "{node_name}"
                node.description = "{d_esc}"
                media.class      = Audio/Sink
                device.icon-name = "audio-card"
            }}
            playback.props = {{
                node.name        = "{node_name}_stream"
                node.description = "{d_esc} Output"
                application.name = "Velox Audio Router"
                media.role       = "DSP"
                node.group       = "velox.audio.router"
                target.object    = "{t_esc}"
                node.passive     = true
                node.dont-move   = true
            }}
        }}
    }}
"#
        ));
    };

    let push_src_role = |out: &mut String, node_name: &str, desc: &str, master_src: &str| {
        let d_esc = escape_pw_str(desc);
        let m_esc = escape_pw_str(master_src);
        let is_mono = master_src.starts_with("bluez_input.") || master_src.contains("mono");
        let (channels_n, pos_str) = if is_mono {
            (1, "[ MONO ]")
        } else {
            (2, "[ FL FR ]")
        };
        out.push_str(&format!(
            r#"    {{ name = libpipewire-module-loopback
        flags = [ ifexists nofail ]
        args = {{
            node.description = "{d_esc}"
            media.name       = "{d_esc}"
            capture.props = {{
                node.name        = "{node_name}_stream"
                node.description = "{d_esc} Capture"
                application.name = "Velox Audio Router"
                media.role       = "DSP"
                node.group       = "velox.audio.router"
                target.object    = "{m_esc}"
                node.passive     = true
                node.dont-move   = true
            }}
            playback.props = {{
                node.name        = "{node_name}"
                node.description = "{d_esc}"
                media.class      = Audio/Source
                audio.channels   = {channels_n}
                audio.position   = {pos_str}
                device.icon-name = "audio-input-microphone"
            }}
        }}
    }}
"#
        ));
    };

    let dsp_active_target = if dsp_enabled { target_sink } else { None };
    if let Some((ref hw, ref desc)) = roles.playback_out {
        let loop_target = if dsp_active_target == Some(hw.as_str()) {
            VELOX_DSP_SINK
        } else {
            hw.as_str()
        };
        let (pb_ch, pb_pos) = if loop_target == VELOX_DSP_SINK {
            (effective_in_ch, effective_in_pos)
        } else {
            (2, "[ FL FR ]")
        };
        push_sink_role(
            &mut modules_cfg,
            VELOX_VIRTUAL_PLAYBACK_SINK,
            desc,
            loop_target,
            pb_ch,
            pb_pos,
        );
    }
    if let Some((ref hw, ref desc)) = roles.comms_out {
        let loop_target = if apply_to_comms && dsp_active_target == Some(hw.as_str()) {
            VELOX_DSP_SINK
        } else {
            hw.as_str()
        };
        push_sink_role(
            &mut modules_cfg,
            VELOX_VIRTUAL_COMMS_SINK,
            desc,
            loop_target,
            2,
            "[ FL FR ]",
        );
    }
    if let Some((ref master, ref desc)) = roles.comms_in {
        push_src_role(&mut modules_cfg, VELOX_VIRTUAL_COMMS_SOURCE, desc, master);
    }
    if let Some((ref master, ref desc)) = roles.playback_in {
        push_src_role(&mut modules_cfg, VELOX_VIRTUAL_PLAYBACK_SOURCE, desc, master);
    }

    format!(
        r#"context.properties = {{
    log.level = 0
}}

context.spa-libs = {{
    audio.convert.* = audioconvert/libspa-audioconvert
    support.*       = support/libspa-support
}}

context.modules = [
    {{ name = libpipewire-module-rt
        flags = [ ifexists nofail ]
    }}
    {{ name = libpipewire-module-protocol-native }}
    {{ name = libpipewire-module-client-node }}
    {{ name = libpipewire-module-adapter }}
{modules_cfg}]
"#
    )
}

pub fn resolve_dsp_target_sink(
    preferred_hw: Option<&str>,
    media_sink: Option<&str>,
    current_dsp_target: Option<&str>,
    sinks: &[AudioDevice],
) -> Option<String> {
    let is_valid = |name: &str| {
        let canon = canonical_audio_device_key(name);
        sinks
            .iter()
            .find(|s| s.name == name && !s.disabled && !s.is_virtual_role && s.name != VELOX_DSP_SINK)
            .or_else(|| {
                sinks.iter().find(|s| {
                    !s.disabled
                        && !s.is_virtual_role
                        && s.name != VELOX_DSP_SINK
                        && !canon.is_empty()
                        && canonical_audio_device_key(&s.name) == canon
                })
            })
    };
    if let Some(p) = preferred_hw.and_then(is_valid) {
        return Some(p.name.clone());
    }
    if let Some(m) = media_sink.and_then(is_valid) {
        return Some(m.name.clone());
    }
    if let Some(c) = current_dsp_target.and_then(is_valid) {
        return Some(c.name.clone());
    }
    if let Some(def) = sinks
        .iter()
        .find(|s| s.is_default && !s.disabled && !s.is_virtual_role && s.name != VELOX_DSP_SINK)
    {
        return Some(def.name.clone());
    }
    // Avoid hijacking output onto dormant HDMI/DP monitor audio if local DAC/USB/BT is available
    if let Some(non_hdmi) = sinks.iter().find(|s| {
        !s.disabled
            && !s.is_virtual_role
            && s.name != VELOX_DSP_SINK
            && !s.name.to_ascii_lowercase().contains("hdmi")
    }) {
        return Some(non_hdmi.name.clone());
    }
    sinks
        .iter()
        .find(|s| !s.disabled && !s.is_virtual_role && s.name != VELOX_DSP_SINK)
        .map(|s| s.name.clone())
}

fn enforce_unity_volume_cap(snap: &SystemSnapshot) {
    for s in &snap.sinks {
        if s.volume_pct > 100 {
            let _ = run_ok("pactl", &["set-sink-volume", &s.name, "100%"]);
        }
    }
    for s in &snap.sources {
        if s.volume_pct > 100 {
            let _ = run_ok("pactl", &["set-source-volume", &s.name, "100%"]);
        }
    }
    for st in &snap.sink_inputs {
        if st.volume_pct > 100 {
            let idx = st.index.to_string();
            let _ = run_ok("pactl", &["set-sink-input-volume", &idx, "100%"]);
        }
    }
    for st in &snap.source_outputs {
        if st.volume_pct > 100 {
            let idx = st.index.to_string();
            let _ = run_ok("pactl", &["set-source-output-volume", &idx, "100%"]);
        }
    }
}

pub fn parse_stale_velox_module_ids(short_modules: &str) -> Vec<u32> {
    let mut ids = Vec::new();
    for line in short_modules.lines() {
        let mut cols = line.splitn(3, '\t');
        let Some(id_str) = cols.next().map(str::trim) else {
            continue;
        };
        let Some(mod_name) = cols.next().map(str::trim) else {
            continue;
        };
        let args = cols.next().unwrap_or("");
        if !matches!(
            mod_name,
            "module-null-sink" | "module-loopback" | "module-remap-source" | "module-remap-sink"
        ) {
            continue;
        }
        if args.contains(VELOX_VIRTUAL_COMMS_SINK)
            || args.contains(VELOX_VIRTUAL_PLAYBACK_SINK)
            || args.contains(VELOX_VIRTUAL_COMMS_SOURCE)
            || args.contains(VELOX_VIRTUAL_PLAYBACK_SOURCE)
            || args.contains(VELOX_DSP_SINK)
            || args.contains("velox_")
        {
            if let Ok(id) = id_str.parse::<u32>() {
                ids.push(id);
            }
        }
    }
    ids
}

fn unload_stale_velox_modules() -> bool {
    let Some(raw) = run_stdout("pactl", &["list", "short", "modules"]) else {
        return false;
    };
    let ids = parse_stale_velox_module_ids(&raw);
    if ids.is_empty() {
        return false;
    }
    for id in ids.into_iter().rev() {
        let s = id.to_string();
        let _ = run_ok("pactl", &["unload-module", &s]);
    }
    true
}

pub fn parse_bluetooth_connected_list(raw: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let mut parts = line.trim().splitn(3, ' ');
        let Some(tag) = parts.next() else {
            continue;
        };
        if tag != "Device" {
            continue;
        }
        let Some(mac) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let mac_t = mac.trim();
        let name_t = name.trim();
        if !mac_t.is_empty() && !name_t.is_empty() {
            out.push((mac_t.to_string(), name_t.to_string()));
        }
    }
    out
}

fn is_hfp_profile(profile_id: &str) -> bool {
    let lk = profile_id.to_ascii_lowercase();
    lk.contains("headset") || lk.contains("hfp") || lk.contains("hsp")
}

fn format_codec_short_name(raw_codec: &str) -> Option<String> {
    let low = raw_codec.trim().to_ascii_lowercase().replace('-', "_");
    match low.as_str() {
        "ldac" => Some("LDAC".to_string()),
        "aptx_hd" => Some("aptX HD".to_string()),
        "aptx_adaptive" => Some("aptX Adaptive".to_string()),
        "aptx_ll" | "aptx_ll_duplex" => Some("aptX LL".to_string()),
        "aptx" => Some("aptX".to_string()),
        "aac" => Some("AAC".to_string()),
        "sbc_xq" => Some("SBC-XQ".to_string()),
        "sbc" => Some("SBC".to_string()),
        "opus_05" | "opus_05_duplex" | "opus_05_51" | "opus_05_71" | "opus_05_pro" | "opus" => {
            Some("Opus".to_string())
        }
        "lc3" => Some("LC3".to_string()),
        "msbc" => Some("mSBC".to_string()),
        "cvsd" => Some("CVSD".to_string()),
        "" => None,
        other => Some(other.to_ascii_uppercase()),
    }
}

fn parse_codec_from_description(desc: &str) -> Option<String> {
    let low = desc.to_ascii_lowercase();
    let idx = low.find("codec ")?;
    let tail = &desc[idx + 6..];
    let tok: String = tail
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    format_codec_short_name(&tok)
}

fn codec_meta_for_profile(profile_id: &str, profile_desc: &str) -> Option<(String, String, bool, u8)> {
    let lk = profile_id.to_ascii_lowercase();
    if lk == "off" || lk.is_empty() {
        return None;
    }
    if !lk.contains("a2dp") && !is_hfp_profile(&lk) {
        return None;
    }
    let meta = if lk.contains("ldac") {
        ("LDAC".to_string(), "Hi-Res · up to 990 kbps".to_string(), false, 1)
    } else if lk.contains("aptx_hd") || lk.contains("aptx-hd") {
        ("aptX HD".to_string(), "HD 24-bit · 576 kbps".to_string(), false, 2)
    } else if lk.contains("aptx_adaptive") || lk.contains("aptx-adaptive") {
        ("aptX Adaptive".to_string(), "Adaptive · 279-420 kbps".to_string(), false, 3)
    } else if lk.contains("aptx_ll") || lk.contains("aptx-ll") {
        ("aptX LL".to_string(), "Low Latency · ~40 ms".to_string(), false, 4)
    } else if lk.contains("aptx") {
        ("aptX".to_string(), "Balanced · 352 kbps".to_string(), false, 5)
    } else if lk.contains("opus") {
        ("Opus".to_string(), "Low-Latency Opus".to_string(), false, 6)
    } else if lk.contains("lc3") {
        ("LC3".to_string(), "LE Audio · Low Power".to_string(), false, 7)
    } else if lk.contains("aac") {
        ("AAC".to_string(), "Balanced · 256 kbps".to_string(), false, 8)
    } else if lk.contains("sbc_xq") || lk.contains("sbc-xq") {
        ("SBC-XQ".to_string(), "High-Bitrate SBC · 452+ kbps".to_string(), false, 9)
    } else if lk.ends_with("-sbc") || lk == "a2dp-sink-sbc" || lk.contains("_sbc") {
        ("SBC".to_string(), "Standard · High Stability".to_string(), false, 10)
    } else if lk == "a2dp-sink" || lk == "a2dp" || lk == "a2dp-source" {
        let negotiated = parse_codec_from_description(profile_desc);
        let lbl = negotiated
            .as_deref()
            .map(|c| format!("Auto ({c})"))
            .unwrap_or_else(|| "Auto A2DP".to_string());
        (lbl, "Best Auto-Negotiated Stereo".to_string(), false, 0)
    } else if lk.contains("msbc") {
        ("mSBC".to_string(), "HD Voice + Mic · 16 kHz".to_string(), true, 20)
    } else if lk.contains("cvsd") {
        ("CVSD".to_string(), "Legacy Voice + Mic · 8 kHz".to_string(), true, 21)
    } else if is_hfp_profile(&lk) {
        let negotiated = parse_codec_from_description(profile_desc);
        let lbl = negotiated
            .as_deref()
            .map(|c| format!("HFP ({c})"))
            .unwrap_or_else(|| "HFP Mic+Audio".to_string());
        (lbl, "Bi-Directional Call + Mic".to_string(), true, 19)
    } else {
        (
            profile_id.to_string(),
            if profile_desc.is_empty() {
                "Bluetooth Audio Profile".to_string()
            } else {
                profile_desc.to_string()
            },
            false,
            15,
        )
    };
    Some(meta)
}

/// Explains the real audio/mic/latency/battery impact of switching to `target` before applying it.
pub fn describe_bt_codec_switch_impact(
    from_codec: &str,
    from_is_hfp: bool,
    target: &BluetoothCodecOption,
) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push("Audio pauses for ~0.5-1.5s while Bluetooth renegotiates PipeWire.".to_string());

    if from_is_hfp && !target.is_hfp {
        lines.push("Headset mic will turn OFF (A2DP is playback-only); calls use fallback mic.".to_string());
    } else if !from_is_hfp && target.is_hfp {
        lines.push("Headset microphone turns ON, but playback drops to mono voice quality.".to_string());
    } else if target.is_hfp {
        lines.push("Keeps headset microphone active and changes only the voice SCO codec.".to_string());
    } else {
        lines.push("Keeps high-fidelity stereo output active (headset mic remains off).".to_string());
    }

    let low_lbl = target.label.to_ascii_lowercase();
    let low_pid = target.profile_id.to_ascii_lowercase();
    let tradeoff = if low_lbl.contains("ldac") || low_pid.contains("ldac") {
        "LDAC (up to 990 kbps): sharpest detail, uses more battery & is distance-sensitive."
    } else if low_lbl.contains("aptx hd") || low_pid.contains("aptx_hd") {
        "aptX HD (576 kbps / 24-bit): high fidelity with slightly higher power draw."
    } else if low_lbl.contains("aptx") || low_pid.contains("aptx") {
        "aptX (~352 kbps): responsive lower-latency stereo with balanced battery use."
    } else if low_lbl.contains("opus") || low_pid.contains("opus") {
        "Opus: ultra-low latency high efficiency when supported by your headset."
    } else if low_lbl.contains("aac") || low_pid.contains("aac") {
        "AAC (~256 kbps): smooth balanced clarity, low battery drain & solid stability."
    } else if low_lbl.contains("sbc-xq") || low_pid.contains("sbc_xq") {
        "SBC-XQ (452+ kbps): near-HD bitrate upgrade over base SBC across most gear."
    } else if low_pid.ends_with("-sbc") || low_lbl == "sbc" {
        "SBC: universal codec with strongest RF range & stability in busy Wi-Fi areas."
    } else if low_lbl.contains("msbc") || low_pid.contains("msbc") {
        "mSBC (16 kHz): clearest wideband voice for Discord, Meet, and calls."
    } else if low_lbl.contains("cvsd") || low_pid.contains("cvsd") {
        "CVSD (8 kHz): legacy narrowband voice fallback if mSBC crackles or drops."
    } else {
        "Uses PipeWire's automatic best negotiated Bluetooth transport codec."
    };
    let _ = from_codec;
    lines.push(tradeoff.to_string());
    lines
}

pub fn parse_bt_audio_devices_from_data(
    btctl_raw: &str,
    cards_json: &str,
    sinks: &[AudioDevice],
    sources: &[AudioDevice],
) -> Vec<BluetoothAudioDevice> {
    let connected = parse_bluetooth_connected_list(btctl_raw);
    if connected.is_empty() {
        return Vec::new();
    }
    let cards: Vec<Value> = serde_json::from_str::<Vec<Value>>(cards_json).unwrap_or_default();
    let mut out = Vec::new();

    for (mac, name) in connected {
        let mac_us = mac.replace(':', "_").to_ascii_uppercase();
        let mac_colon = mac.to_ascii_uppercase();
        let card = cards.iter().find(|c| {
            let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
            cname.to_ascii_uppercase().contains(&mac_us)
                || cname.to_ascii_uppercase().contains(&mac_colon)
        });
        let card_name = card
            .and_then(|c| c.get("name").and_then(|v| v.as_str()))
            .map(str::to_string);
        let active_profile = card
            .and_then(|c| c.get("active_profile").and_then(|v| v.as_str()))
            .unwrap_or("")
            .to_string();
        let prop_codec = card
            .and_then(|c| c.get("properties"))
            .and_then(|p| {
                p.get("api.bluez5.codec")
                    .or_else(|| p.get("bluetooth.codec"))
                    .and_then(|v| v.as_str())
            })
            .and_then(format_codec_short_name);

        let mut card_has_a2dp = false;
        let mut card_has_hfp = false;
        let mut ranked_codecs: Vec<(u8, BluetoothCodecOption)> = Vec::new();
        let mut active_desc = String::new();
        if let Some(Value::Object(profiles)) = card.and_then(|c| c.get("profiles")) {
            for (k, pval) in profiles {
                let avail = pval
                    .get("available")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if !avail {
                    continue;
                }
                let pdesc = pval
                    .get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if k == &active_profile {
                    active_desc = pdesc.to_string();
                }
                let lk = k.to_ascii_lowercase();
                if lk.contains("a2dp") {
                    card_has_a2dp = true;
                }
                if is_hfp_profile(&lk) {
                    card_has_hfp = true;
                }
                if let Some((label, quality_tier, is_hfp, rank)) = codec_meta_for_profile(k, pdesc) {
                    ranked_codecs.push((
                        rank,
                        BluetoothCodecOption {
                            profile_id: k.clone(),
                            label,
                            quality_tier,
                            is_hfp,
                            active: k == &active_profile,
                        },
                    ));
                }
            }
        }
        ranked_codecs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.label.cmp(&b.1.label)));
        let available_codecs: Vec<BluetoothCodecOption> =
            ranked_codecs.into_iter().map(|(_, c)| c).collect();

        let active_codec_label = prop_codec
            .or_else(|| parse_codec_from_description(&active_desc))
            .or_else(|| {
                available_codecs
                    .iter()
                    .find(|c| c.active)
                    .map(|c| c.label.clone())
            })
            .or_else(|| {
                if active_profile.is_empty() {
                    None
                } else {
                    codec_meta_for_profile(&active_profile, &active_desc).map(|(l, _, _, _)| l)
                }
            })
            .unwrap_or_default();

        let sink = sinks.iter().find(|s| {
            let un = s.name.to_ascii_uppercase();
            un.contains(&mac_us) || un.contains(&mac_colon)
        });
        let source = sources.iter().find(|s| {
            let un = s.name.to_ascii_uppercase();
            un.contains(&mac_us) || un.contains(&mac_colon)
        });
        let sink_name = sink.map(|s| s.name.clone());
        let source_name = source.map(|s| s.name.clone());
        let has_audio = card_has_a2dp || card_has_hfp || sink_name.is_some();
        let has_mic = card_has_hfp || source_name.is_some();

        let sink_def = sink.is_some_and(|s| s.is_default);
        let src_def = source.is_some_and(|s| s.is_default);
        let active_mode = if sink_def && src_def {
            "mic_audio".to_string()
        } else if sink_def {
            "audio_only".to_string()
        } else if src_def {
            "mic_only".to_string()
        } else {
            String::new()
        };

        out.push(BluetoothAudioDevice {
            mac,
            name,
            card_name,
            sink_name,
            source_name,
            has_audio,
            has_mic,
            active_profile,
            active_mode,
            active_codec_label,
            available_codecs,
        });
    }
    out
}

fn query_bt_audio_devices(
    sinks: &[AudioDevice],
    sources: &[AudioDevice],
) -> Vec<BluetoothAudioDevice> {
    let bt_raw = run_stdout("bluetoothctl", &["devices", "Connected"]).unwrap_or_default();
    if bt_raw.trim().is_empty() {
        return Vec::new();
    }
    let cards_json = run_stdout("pactl", &["-f", "json", "list", "cards"]).unwrap_or_default();
    parse_bt_audio_devices_from_data(&bt_raw, &cards_json, sinks, sources)
}

fn apply_bluetooth_audio_mode(
    mac: &str,
    _name: &str,
    mode: &str,
) -> (Option<String>, Option<String>) {
    if mode == "keep" {
        return (None, None);
    }
    let cards_json = run_stdout("pactl", &["-f", "json", "list", "cards"]).unwrap_or_default();
    let mac_us = mac.replace(':', "_").to_ascii_uppercase();
    let mac_colon = mac.to_ascii_uppercase();
    let cards: Vec<Value> = serde_json::from_str::<Vec<Value>>(&cards_json).unwrap_or_default();
    if let Some(card) = cards.iter().find(|c| {
        let cname = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        cname.to_ascii_uppercase().contains(&mac_us)
            || cname.to_ascii_uppercase().contains(&mac_colon)
    }) {
        if let Some(cname) = card.get("name").and_then(|v| v.as_str()) {
            let cur_active = card
                .get("active_profile")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let already_hfp = cur_active.contains("headset")
                || cur_active.contains("hfp")
                || cur_active.contains("hsp");
            let already_a2dp = cur_active.contains("a2dp");
            let want_hfp = matches!(mode, "mic_audio" | "mic_only");
            let want_a2dp = mode == "audio_only";

            if !((want_hfp && already_hfp) || (want_a2dp && already_a2dp)) {
                let mut best_profile: Option<String> = None;
                if let Some(Value::Object(profiles)) = card.get("profiles") {
                    let avail_profs: Vec<String> = profiles
                        .iter()
                        .filter(|(_, pv)| {
                            pv.get("available").and_then(|v| v.as_bool()).unwrap_or(true)
                        })
                        .map(|(k, _)| k.clone())
                        .collect();
                    if want_hfp {
                        // Prefer standard `headset-head-unit` first so BlueZ/WirePlumber negotiates mSBC with
                        // clean CVSD fallback instead of pinning a brittle codec that drops SCO after 2s.
                        for pat in [
                            "headset-head-unit",
                            "headset-head-unit-msbc",
                            "headset-head-unit-cvsd",
                            "hfp",
                            "hsp",
                            "headset",
                        ] {
                            if let Some(found) = avail_profs.iter().find(|k| {
                                k.eq_ignore_ascii_case(pat) || k.to_ascii_lowercase().contains(pat)
                            }) {
                                best_profile = Some(found.clone());
                                break;
                            }
                        }
                    } else if want_a2dp {
                        for pat in [
                            "a2dp-sink",
                            "a2dp-sink-ldac",
                            "a2dp-sink-aptx_hd",
                            "a2dp-sink-aptx",
                            "a2dp-sink-aac",
                            "a2dp-sink-sbc",
                            "a2dp",
                        ] {
                            if let Some(found) = avail_profs.iter().find(|k| {
                                k.eq_ignore_ascii_case(pat) || k.to_ascii_lowercase().contains(pat)
                            }) {
                                best_profile = Some(found.clone());
                                break;
                            }
                        }
                    }
                }
                if let Some(prof) = best_profile {
                    let _ = run_ok("pactl", &["set-card-profile", cname, &prof]);
                }
            }
        }
    }

    let need_sink = matches!(mode, "mic_audio" | "audio_only");
    let need_src = matches!(mode, "mic_audio" | "mic_only");
    let (activated_sink, activated_source) = wait_and_activate_bt_nodes(mac, need_sink, need_src);
    (activated_sink, activated_source)
}

fn wait_and_activate_bt_nodes(
    mac: &str,
    need_sink: bool,
    need_src: bool,
) -> (Option<String>, Option<String>) {
    let mac_us = mac.replace(':', "_").to_ascii_uppercase();
    let mac_colon = mac.to_ascii_uppercase();
    let mut matched_sink: Option<AudioDevice> = None;
    let mut matched_source: Option<AudioDevice> = None;

    // Wait cleanly up to 1.6s for PipeWire bluez_input / bluez_output nodes to finish registering.
    for _ in 0..16 {
        let sinks_json = run_stdout("pactl", &["-f", "json", "list", "sinks"]).unwrap_or_default();
        let sources_json = run_stdout("pactl", &["-f", "json", "list", "sources"]).unwrap_or_default();
        let sinks = parse_pactl_devices(&sinks_json, "", false);
        let sources = parse_pactl_devices(&sources_json, "", true);

        matched_sink = sinks
            .into_iter()
            .find(|s| {
                let un = s.name.to_ascii_uppercase();
                un.contains(&mac_us) || un.contains(&mac_colon)
            });
        matched_source = sources
            .into_iter()
            .find(|s| {
                let un = s.name.to_ascii_uppercase();
                un.contains(&mac_us) || un.contains(&mac_colon)
            });
        let sink_ready = !need_sink || matched_sink.is_some();
        let src_ready = !need_src || matched_source.is_some();
        if sink_ready && src_ready {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    let mut activated_sink = None;
    let mut activated_source = None;
    if need_sink {
        if let Some(ref s) = matched_sink {
            let _ = run_ok("pactl", &["suspend-sink", &s.name, "0"]);
            let _ = run_ok("pactl", &["set-sink-mute", &s.name, "0"]);
            let _ = run_ok("pactl", &["set-default-sink", &s.name]);
            activated_sink = Some(s.name.clone());
        }
    }
    if need_src {
        if let Some(ref s) = matched_source {
            let _ = run_ok("pactl", &["suspend-source", &s.name, "0"]);
            let _ = run_ok("pactl", &["set-source-mute", &s.name, "0"]);
            if s.volume_pct < 60 {
                let _ = run_ok("pactl", &["set-source-volume", &s.name, "100%"]);
            }
            let _ = run_ok("pactl", &["set-default-source", &s.name]);

            // Immediately re-route any active non-corked/non-monitor voice capture streams onto the BT mic.
            if let Some(so_json) = run_stdout("pactl", &["-f", "json", "list", "source-outputs"]) {
                let sources_raw =
                    run_stdout("pactl", &["-f", "json", "list", "sources"]).unwrap_or_default();
                let monitor_ids = collect_monitor_source_indices(&sources_raw);
                for so in parse_pactl_streams_with_monitors_and_overrides(
                    &so_json,
                    "source",
                    &monitor_ids,
                    &BTreeMap::new(),
                ) {
                    if so.is_comms
                        && !so.corked
                        && !so.is_monitor
                        && !so.dont_move
                        && so.device_index != s.index
                    {
                        let idx_s = so.index.to_string();
                        let _ = run_ok("pactl", &["move-source-output", &idx_s, &s.name]);
                    }
                }
            }
            activated_source = Some(s.name.clone());
        }
    }
    (activated_sink, activated_source)
}

fn apply_bluetooth_codec_profile(
    mac: &str,
    name: &str,
    profile_id: &str,
    codec_label: &str,
) -> (bool, String, Option<String>, Option<String>) {
    let cards_json = run_stdout("pactl", &["-f", "json", "list", "cards"]).unwrap_or_default();
    let mac_us = mac.replace(':', "_").to_ascii_uppercase();
    let mac_colon = mac.to_ascii_uppercase();
    let cards: Vec<Value> = serde_json::from_str::<Vec<Value>>(&cards_json).unwrap_or_default();
    let Some(cname) = cards
        .iter()
        .find_map(|c| {
            let cname = c.get("name").and_then(|v| v.as_str())?;
            let up = cname.to_ascii_uppercase();
            (up.contains(&mac_us) || up.contains(&mac_colon)).then(|| cname.to_string())
        })
    else {
        return (
            false,
            format!("No PipeWire audio card found for {name}"),
            None,
            None,
        );
    };

    if !run_ok("pactl", &["set-card-profile", &cname, profile_id]) {
        return (
            false,
            format!("{name} rejected codec {codec_label}"),
            None,
            None,
        );
    }

    let need_src = is_hfp_profile(profile_id);
    let (sink, src) = wait_and_activate_bt_nodes(mac, true, need_src);
    (
        true,
        format!("{name} codec set to {codec_label}"),
        sink,
        src,
    )
}

pub fn parse_rfkill_bluetooth_state(raw: &str) -> (Vec<String>, bool, bool) {
    let mut ids = Vec::new();
    let mut soft_blocked = false;
    let mut hard_blocked = false;
    let mut in_bt = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            if let Some((idx_raw, rest)) = trimmed.split_once(':') {
                let low = rest.to_ascii_lowercase();
                in_bt = low.contains("bluetooth") || low.contains("hci");
                if in_bt {
                    let id = idx_raw.trim();
                    if !id.is_empty() && !ids.iter().any(|x| x == id) {
                        ids.push(id.to_string());
                    }
                }
            } else {
                in_bt = false;
            }
        } else if in_bt {
            let low = trimmed.to_ascii_lowercase();
            if low.starts_with("soft blocked:") && low.contains("yes") {
                soft_blocked = true;
            }
            if low.starts_with("hard blocked:") && low.contains("yes") {
                hard_blocked = true;
            }
        }
    }
    (ids, soft_blocked, hard_blocked)
}

fn unblock_bluetooth_rfkill() -> Result<(), String> {
    let rf_raw = run_stdout("rfkill", &["list"]).unwrap_or_default();
    let (ids, soft_blocked, hard_blocked) = parse_rfkill_bluetooth_state(&rf_raw);
    if hard_blocked {
        return Err("Bluetooth hardware switch is locked (rfkill hard-blocked)".to_string());
    }
    if soft_blocked || !ids.is_empty() {
        let _ = run_ok("rfkill", &["unblock", "bluetooth"]);
        for id in ids {
            let _ = run_ok("rfkill", &["unblock", &id]);
        }
    }
    Ok(())
}

fn bluez_set_powered_dbus(enable: bool) -> bool {
    let bval = if enable { "true" } else { "false" };
    run_ok(
        "busctl",
        &[
            "call",
            "org.bluez",
            "/org/bluez/hci0",
            "org.freedesktop.DBus.Properties",
            "Set",
            "ssv",
            "org.bluez.Adapter1",
            "Powered",
            "b",
            bval,
        ],
    ) || run_ok(
        "gdbus",
        &[
            "call",
            "--system",
            "--dest",
            "org.bluez",
            "--object-path",
            "/org/bluez/hci0",
            "--method",
            "org.freedesktop.DBus.Properties.Set",
            "org.bluez.Adapter1",
            "Powered",
            &format!("<boolean {bval}>"),
        ],
    )
}

fn set_bluetooth_power(enable: bool) -> (bool, String) {
    if !enable {
        let _ = run_ok("bluetoothctl", &["power", "off"]);
        if query_bluetooth_status().0 {
            let _ = bluez_set_powered_dbus(false);
            thread::sleep(Duration::from_millis(80));
        }
        // Soft-block via rfkill so BlueZ AutoEnable=true or late USB adapter init cannot turn it back on.
        let _ = run_ok("rfkill", &["block", "bluetooth"]);
        if query_bluetooth_status().0 {
            thread::sleep(Duration::from_millis(80));
        }
        let now_on = query_bluetooth_status().0;
        let msg = if now_on {
            "Could not power off Bluetooth adapter".to_string()
        } else {
            String::new()
        };
        return (now_on, msg);
    }

    if let Err(err_msg) = unblock_bluetooth_rfkill() {
        return (false, err_msg);
    }

    // BlueZ may need a brief settle window right after rfkill unblocks hci0.
    for attempt in 0..5 {
        let (ok, out) = run_output_text("bluetoothctl", &["power", "on"]);
        let _ = bluez_set_powered_dbus(true);
        if ok && query_bluetooth_status().0 {
            return (true, String::new());
        }
        if query_bluetooth_status().0 {
            return (true, String::new());
        }
        if attempt == 0 && !run_ok("pgrep", &["-x", "bluetoothd"]) {
            let _ = run_ok("systemctl", &["start", "bluetooth"]);
        }
        if attempt == 4 && !ok {
            let low = out.to_ascii_lowercase();
            let reason = if low.contains("no default controller") {
                "No Bluetooth controller found (check bluetooth service)".to_string()
            } else if low.contains("blocked") || low.contains("rfkill") {
                "Bluetooth still blocked by rfkill".to_string()
            } else if !run_ok("pgrep", &["-x", "bluetoothd"]) {
                "bluetoothd service is not running (run: sudo systemctl start bluetooth)".to_string()
            } else {
                "Failed to power ON Bluetooth adapter".to_string()
            };
            return (false, reason);
        }
        thread::sleep(Duration::from_millis(120));
    }

    let now_on = query_bluetooth_status().0;
    (
        now_on,
        if now_on {
            String::new()
        } else {
            "Failed to power ON Bluetooth adapter".to_string()
        },
    )
}

fn looks_like_raw_mac_alias(name: &str, mac: &str) -> bool {
    let mac_dashes = mac.replace(':', "-");
    name.eq_ignore_ascii_case(mac) || name.eq_ignore_ascii_case(&mac_dashes)
}

pub fn parse_bluetooth_devices_list(
    all_raw: &str,
    paired_raw: &str,
    connected_raw: &str,
    bt_audio: &[BluetoothAudioDevice],
) -> Vec<BluetoothDevice> {
    let paired_list = parse_bluetooth_connected_list(paired_raw);
    let connected_list = parse_bluetooth_connected_list(connected_raw);
    let all_list = parse_bluetooth_connected_list(all_raw);

    let mut by_mac: BTreeMap<String, BluetoothDevice> = BTreeMap::new();
    for (mac, name) in all_list
        .into_iter()
        .chain(paired_list.iter().cloned())
        .chain(connected_list.iter().cloned())
    {
        let key = mac.to_ascii_uppercase();
        let paired = paired_list.iter().any(|(m, _)| m.eq_ignore_ascii_case(&mac));
        let connected = connected_list.iter().any(|(m, _)| m.eq_ignore_ascii_case(&mac));
        if !paired && !connected && looks_like_raw_mac_alias(&name, &mac) {
            continue;
        }
        let audio = bt_audio
            .iter()
            .find(|a| a.mac.eq_ignore_ascii_case(&mac));
        let entry = by_mac.entry(key).or_insert_with(|| BluetoothDevice {
            mac: mac.clone(),
            name: name.clone(),
            paired,
            connected,
            has_audio: audio.is_some_and(|a| a.has_audio),
            has_mic: audio.is_some_and(|a| a.has_mic),
            rssi: None,
            battery_pct: None,
            battery_parts: Vec::new(),
            battery_status: String::new(),
        });
        entry.paired |= paired;
        entry.connected |= connected;
        if !looks_like_raw_mac_alias(&name, &mac) {
            entry.name = name;
        }
        if let Some(a) = audio {
            entry.has_audio |= a.has_audio;
            entry.has_mic |= a.has_mic;
        }
    }

    let mut out: Vec<BluetoothDevice> = by_mac.into_values().collect();
    sort_bt_devices_by_proximity(&mut out);
    out
}

pub fn sort_bt_devices_by_proximity(out: &mut [BluetoothDevice]) {
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| match (b.rssi, a.rssi) {
                (Some(br), Some(ar)) => br.cmp(&ar),
                (Some(_), None) => std::cmp::Ordering::Greater,
                (None, Some(_)) => std::cmp::Ordering::Less,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| b.paired.cmp(&a.paired))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
}

/// Parses RSSI from `bluetoothctl info <mac>` (`RSSI: 0xffffffca (-54)` or `RSSI: -54`).
pub fn parse_bluez_info_rssi(info_raw: &str) -> Option<i16> {
    for line in info_raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("RSSI:") {
            let val_s = rest.trim();
            if let (Some(l), Some(r)) = (val_s.rfind('('), val_s.rfind(')')) {
                if let Ok(v) = val_s[l + 1..r].trim().parse::<i16>() {
                    return Some(v);
                }
            }
            if let Some(tok) = val_s.split_whitespace().next() {
                if let Ok(v) = tok.parse::<i16>() {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// Parses battery percentage from `bluetoothctl info <mac>` (`Battery Percentage: 0x5a (90)`).
pub fn parse_bluez_info_battery(info_raw: &str) -> Option<u8> {
    for line in info_raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Battery Percentage:") {
            let val_s = rest.trim();
            if let (Some(l), Some(r)) = (val_s.rfind('('), val_s.rfind(')')) {
                if let Ok(v) = val_s[l + 1..r].trim().parse::<u16>() {
                    return Some(v.min(100) as u8);
                }
            }
            if let Some(tok) = val_s.split_whitespace().next() {
                if let Some(hex) = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")) {
                    if let Ok(v) = u16::from_str_radix(hex, 16) {
                        return Some(v.min(100) as u8);
                    }
                } else if let Ok(v) = tok.parse::<u16>() {
                    return Some(v.min(100) as u8);
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBtBatterySample {
    pub mac: Option<String>,
    pub model_hint: String,
    pub part_label: String,
    pub pct: u8,
    pub charging: bool,
    pub status_text: String,
}

fn normalize_mac_key(raw: &str) -> Option<String> {
    let hex: String = raw
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if hex.len() == 12 {
        Some(hex)
    } else {
        None
    }
}

fn extract_mac_from_text(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.len() < 17 {
        return None;
    }
    for i in 0..=bytes.len() - 17 {
        let slice = &text[i..i + 17];
        let mut ok = true;
        let mut sep: Option<u8> = None;
        for (idx, b) in slice.bytes().enumerate() {
            if idx % 3 == 2 {
                if b == b':' || b == b'_' || b == b'-' {
                    if let Some(s) = sep {
                        if s != b {
                            ok = false;
                            break;
                        }
                    } else {
                        sep = Some(b);
                    }
                } else {
                    ok = false;
                    break;
                }
            } else if !b.is_ascii_hexdigit() {
                ok = false;
                break;
            }
        }
        if ok && sep.is_some() {
            return normalize_mac_key(slice);
        }
    }
    None
}

fn infer_battery_part_label(hints: &[&str]) -> String {
    let combined = hints.join(" ").to_ascii_lowercase();
    if combined.contains("case") || combined.contains("cradle") || combined.contains("dock") {
        "Case".to_string()
    } else if combined.contains("left")
        || combined.contains("_l_")
        || combined.ends_with("_l")
        || combined.contains("bud l")
        || combined.contains("earbud l")
    {
        "Left".to_string()
    } else if combined.contains("right")
        || combined.contains("_r_")
        || combined.ends_with("_r")
        || combined.contains("bud r")
        || combined.contains("earbud r")
    {
        "Right".to_string()
    } else {
        "Battery".to_string()
    }
}

/// Parses `upower -d` output to capture Bluetooth headset, earbud (L/R/Case), mouse, keyboard,
/// and controller batteries alongside BlueZ `Battery1`.
pub fn parse_upower_bt_batteries(raw: &str) -> Vec<ParsedBtBatterySample> {
    let mut out = Vec::new();
    let mut cur_dev = String::new();
    let mut cur_native = String::new();
    let mut cur_model = String::new();
    let mut cur_serial = String::new();
    let mut cur_state = String::new();
    let mut cur_pct: Option<u8> = None;
    let mut in_block = false;

    let flush = |out: &mut Vec<ParsedBtBatterySample>,
                 dev: &str,
                 native: &str,
                 model: &str,
                 serial: &str,
                 state: &str,
                 pct_opt: Option<u8>| {
        let Some(pct) = pct_opt else {
            return;
        };
        let dev_low = dev.to_ascii_lowercase();
        let nat_low = native.to_ascii_lowercase();
        if dev_low.contains("displaydevice")
            || dev_low.contains("line_power")
            || nat_low.starts_with("bat")
            || nat_low == "ac"
            || nat_low.starts_with("acad")
        {
            return;
        }
        let mac = normalize_mac_key(serial)
            .or_else(|| extract_mac_from_text(dev))
            .or_else(|| extract_mac_from_text(native));
        let is_bt = mac.is_some()
            || dev_low.contains("bluez")
            || dev_low.contains("headset")
            || dev_low.contains("headphones")
            || nat_low.contains("bluez")
            || nat_low.contains("hid");
        if !is_bt {
            return;
        }
        let st_low = state.trim().to_ascii_lowercase();
        let charging = st_low.contains("charging") && !st_low.contains("discharging");
        let status_text = if charging {
            "Charging".to_string()
        } else if st_low.contains("fully-charged") {
            "Full".to_string()
        } else {
            String::new()
        };
        out.push(ParsedBtBatterySample {
            mac,
            model_hint: model.trim().to_string(),
            part_label: infer_battery_part_label(&[dev, native, model]),
            pct,
            charging,
            status_text,
        });
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(dev_path) = trimmed.strip_prefix("Device:") {
            if in_block {
                flush(
                    &mut out,
                    &cur_dev,
                    &cur_native,
                    &cur_model,
                    &cur_serial,
                    &cur_state,
                    cur_pct,
                );
            }
            in_block = true;
            cur_dev = dev_path.trim().to_string();
            cur_native.clear();
            cur_model.clear();
            cur_serial.clear();
            cur_state.clear();
            cur_pct = None;
            continue;
        }
        if !in_block {
            continue;
        }
        if let Some(v) = trimmed.strip_prefix("native-path:") {
            cur_native = v.trim().to_string();
        } else if let Some(v) = trimmed.strip_prefix("model:") {
            cur_model = v.trim().to_string();
        } else if let Some(v) = trimmed.strip_prefix("serial:") {
            cur_serial = v.trim().to_string();
        } else if let Some(v) = trimmed.strip_prefix("state:") {
            cur_state = v.trim().to_string();
        } else if let Some(v) = trimmed.strip_prefix("percentage:") {
            let num_s = v.trim().trim_end_matches('%').trim();
            if let Ok(f) = num_s.parse::<f32>() {
                cur_pct = Some(f.round().clamp(0.0, 100.0) as u8);
            }
        }
    }
    if in_block {
        flush(
            &mut out,
            &cur_dev,
            &cur_native,
            &cur_model,
            &cur_serial,
            &cur_state,
            cur_pct,
        );
    }
    out
}

fn query_sysfs_bt_batteries() -> Vec<ParsedBtBatterySample> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return out;
    };
    for ent in entries.flatten() {
        let dir = ent.path();
        let name = ent.file_name().to_string_lossy().to_string();
        let low = name.to_ascii_lowercase();
        let scope = fs::read_to_string(dir.join("scope")).unwrap_or_default();
        let serial = fs::read_to_string(dir.join("serial_number")).unwrap_or_default();
        let model = fs::read_to_string(dir.join("model_name")).unwrap_or_default();
        let dev_uevent = fs::read_to_string(dir.join("device/uevent")).unwrap_or_default();
        let mac = normalize_mac_key(&serial)
            .or_else(|| extract_mac_from_text(&name))
            .or_else(|| extract_mac_from_text(&dev_uevent));
        let is_bt = mac.is_some()
            || low.contains("bluez")
            || (scope.trim().eq_ignore_ascii_case("Device")
                && (dev_uevent.to_ascii_lowercase().contains("bluetooth")
                    || dev_uevent.to_ascii_lowercase().contains("hid")));
        if !is_bt {
            continue;
        }
        let Ok(cap_raw) = fs::read_to_string(dir.join("capacity")) else {
            continue;
        };
        let Ok(pct) = cap_raw.trim().parse::<u16>() else {
            continue;
        };
        let status_raw = fs::read_to_string(dir.join("status")).unwrap_or_default();
        let st_low = status_raw.trim().to_ascii_lowercase();
        let charging = st_low == "charging";
        let status_text = if charging {
            "Charging".to_string()
        } else if st_low == "full" {
            "Full".to_string()
        } else {
            String::new()
        };
        out.push(ParsedBtBatterySample {
            mac,
            model_hint: model.trim().to_string(),
            part_label: infer_battery_part_label(&[&name, &model, &dev_uevent]),
            pct: pct.min(100) as u8,
            charging,
            status_text,
        });
    }
    out
}

fn is_mouse_battery_hint(dev_low: &str, nat_low: &str, model_low: &str, uevent_low: &str) -> bool {
    let blocked = dev_low.contains("keyboard")
        || model_low.contains("keyboard")
        || dev_low.contains("headset")
        || dev_low.contains("headphones")
        || model_low.contains("headset")
        || model_low.contains("controller");
    if blocked {
        return false;
    }
    dev_low.contains("/mouse")
        || dev_low.contains("mouse_")
        || dev_low.contains("gaming_input")
        || nat_low.contains("hidpp_battery")
        || nat_low.contains("mouse")
        || model_low.contains("mouse")
        || uevent_low.contains("mouse")
}

/// Parses `upower -d` output for directly connected wireless/wired mouse batteries
/// (e.g. Logitech Lightspeed `hidpp_battery`, Razer, Pulsar, Keychron, or BT mice).
pub fn parse_upower_mouse_batteries(raw: &str) -> Vec<MouseBatteryInfo> {
    let mut out = Vec::new();
    let mut cur_dev = String::new();
    let mut cur_native = String::new();
    let mut cur_model = String::new();
    let mut cur_state = String::new();
    let mut cur_pct: Option<u8> = None;
    let mut has_mouse_section = false;
    let mut in_block = false;

    let flush = |out: &mut Vec<MouseBatteryInfo>,
                 dev: &str,
                 native: &str,
                 model: &str,
                 state: &str,
                 pct_opt: Option<u8>,
                 mouse_sec: bool| {
        let Some(pct) = pct_opt else {
            return;
        };
        let dev_low = dev.to_ascii_lowercase();
        let nat_low = native.to_ascii_lowercase();
        let model_low = model.to_ascii_lowercase();
        if dev_low.contains("displaydevice")
            || dev_low.contains("line_power")
            || nat_low.starts_with("bat")
            || nat_low == "ac"
            || nat_low.starts_with("acad")
        {
            return;
        }
        if !mouse_sec && !is_mouse_battery_hint(&dev_low, &nat_low, &model_low, "") {
            return;
        }
        let st_low = state.trim().to_ascii_lowercase();
        let charging = st_low.contains("charging") && !st_low.contains("discharging");
        let status_text = if charging {
            "Charging".to_string()
        } else if st_low.contains("fully-charged") {
            "Full".to_string()
        } else {
            "Discharging".to_string()
        };
        let label = if !model.trim().is_empty() {
            model.trim().to_string()
        } else {
            native.trim().to_string()
        };
        out.push(MouseBatteryInfo {
            model: label,
            pct,
            charging,
            status_text,
        });
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(dev_path) = trimmed.strip_prefix("Device:") {
            if in_block {
                flush(
                    &mut out,
                    &cur_dev,
                    &cur_native,
                    &cur_model,
                    &cur_state,
                    cur_pct,
                    has_mouse_section,
                );
            }
            in_block = true;
            cur_dev = dev_path.trim().to_string();
            cur_native.clear();
            cur_model.clear();
            cur_state.clear();
            cur_pct = None;
            has_mouse_section = false;
            continue;
        }
        if !in_block {
            continue;
        }
        if trimmed == "mouse" || trimmed == "gaming-input" {
            has_mouse_section = true;
        } else if let Some(v) = trimmed.strip_prefix("native-path:") {
            cur_native = v.trim().to_string();
        } else if let Some(v) = trimmed.strip_prefix("model:") {
            cur_model = v.trim().to_string();
        } else if let Some(v) = trimmed.strip_prefix("state:") {
            cur_state = v.trim().to_string();
        } else if let Some(v) = trimmed.strip_prefix("percentage:") {
            let num_s = v.trim().trim_end_matches('%').trim();
            if let Ok(f) = num_s.parse::<f32>() {
                cur_pct = Some(f.round().clamp(0.0, 100.0) as u8);
            }
        }
    }
    if in_block {
        flush(
            &mut out,
            &cur_dev,
            &cur_native,
            &cur_model,
            &cur_state,
            cur_pct,
            has_mouse_section,
        );
    }
    out
}

fn query_mouse_batteries(bt_devices: &[BluetoothDevice]) -> Vec<MouseBatteryInfo> {
    let mut out = if let Some(up_raw) = run_stdout("upower", &["-d"]) {
        parse_upower_mouse_batteries(&up_raw)
    } else {
        Vec::new()
    };

    if out.is_empty() {
        if let Ok(entries) = fs::read_dir("/sys/class/power_supply") {
            for ent in entries.flatten() {
                let dir = ent.path();
                let name = ent.file_name().to_string_lossy().to_string();
                let scope = fs::read_to_string(dir.join("scope")).unwrap_or_default();
                if !scope.trim().eq_ignore_ascii_case("Device") {
                    continue;
                }
                let model = fs::read_to_string(dir.join("model_name")).unwrap_or_default();
                let dev_uevent = fs::read_to_string(dir.join("device/uevent")).unwrap_or_default();
                if !is_mouse_battery_hint(
                    &name.to_ascii_lowercase(),
                    &name.to_ascii_lowercase(),
                    &model.to_ascii_lowercase(),
                    &dev_uevent.to_ascii_lowercase(),
                ) {
                    continue;
                }
                let Ok(cap_raw) = fs::read_to_string(dir.join("capacity")) else {
                    continue;
                };
                let Ok(pct) = cap_raw.trim().parse::<u16>() else {
                    continue;
                };
                let status_raw = fs::read_to_string(dir.join("status")).unwrap_or_default();
                let st_low = status_raw.trim().to_ascii_lowercase();
                let charging = st_low == "charging";
                let label = if !model.trim().is_empty() {
                    model.trim().to_string()
                } else {
                    name
                };
                out.push(MouseBatteryInfo {
                    model: label,
                    pct: pct.min(100) as u8,
                    charging,
                    status_text: if charging {
                        "Charging".to_string()
                    } else {
                        "Discharging".to_string()
                    },
                });
            }
        }
    }

    if out.is_empty() {
        for dev in bt_devices
            .iter()
            .filter(|d| d.connected && !d.has_audio && !d.has_mic)
        {
            let nl = dev.name.to_ascii_lowercase();
            if !is_mouse_battery_hint("", "", &nl, "") {
                continue;
            }
            if let Some(pct) = dev.battery_pct {
                out.push(MouseBatteryInfo {
                    model: dev.name.clone(),
                    pct,
                    charging: dev.battery_status.eq_ignore_ascii_case("charging"),
                    status_text: if dev.battery_status.is_empty() {
                        "Connected".to_string()
                    } else {
                        dev.battery_status.clone()
                    },
                });
            }
        }
    }

    out
}

/// Merges UPower / sysfs multi-part battery telemetry with BlueZ device entries cleanly.
pub fn merge_bt_device_batteries(
    devs: &mut [BluetoothDevice],
    samples: &[ParsedBtBatterySample],
) {
    let connected_count = devs.iter().filter(|d| d.connected).count();
    for dev in devs.iter_mut() {
        let dev_mac_key = normalize_mac_key(&dev.mac);
        let dev_name_low = dev.name.trim().to_ascii_lowercase();
        let mut matched: Vec<&ParsedBtBatterySample> = samples
            .iter()
            .filter(|s| {
                if let (Some(sm), Some(dm)) = (&s.mac, &dev_mac_key) {
                    return sm == dm;
                }
                if !dev.connected {
                    return false;
                }
                let mh = s.model_hint.trim().to_ascii_lowercase();
                !mh.is_empty()
                    && !dev_name_low.is_empty()
                    && (mh == dev_name_low
                        || (connected_count == 1
                            && (mh.contains(&dev_name_low) || dev_name_low.contains(&mh))))
            })
            .collect();

        if let Some(bluez_pct) = dev.battery_pct {
            if dev.battery_parts.is_empty() {
                dev.battery_parts.push(BluetoothBatteryPart {
                    label: "Battery".to_string(),
                    pct: bluez_pct,
                    charging: dev.battery_status.eq_ignore_ascii_case("charging"),
                });
            }
        }

        if !matched.is_empty() {
            let has_named_subparts = matched.iter().any(|s| s.part_label != "Battery");
            if has_named_subparts {
                dev.battery_parts.retain(|p| p.label != "Battery");
            }
            for s in matched.drain(..) {
                if has_named_subparts && s.part_label == "Battery" {
                    continue;
                }
                if let Some(existing) = dev.battery_parts.iter_mut().find(|p| p.label == s.part_label) {
                    existing.pct = s.pct;
                    existing.charging |= s.charging;
                } else {
                    dev.battery_parts.push(BluetoothBatteryPart {
                        label: s.part_label.clone(),
                        pct: s.pct,
                        charging: s.charging,
                    });
                }
                if dev.battery_status.is_empty() && !s.status_text.is_empty() {
                    dev.battery_status = s.status_text.clone();
                }
            }
        }

        let rank_part = |lbl: &str| match lbl {
            "Left" => 0u8,
            "Right" => 1,
            "Battery" => 2,
            "Case" => 3,
            _ => 4,
        };
        dev.battery_parts
            .sort_by(|a, b| rank_part(&a.label).cmp(&rank_part(&b.label)).then_with(|| a.label.cmp(&b.label)));

        if let Some(primary) = dev
            .battery_parts
            .iter()
            .filter(|p| p.label != "Case")
            .map(|p| p.pct)
            .min()
            .or_else(|| dev.battery_parts.first().map(|p| p.pct))
        {
            dev.battery_pct = Some(primary);
        }
    }
}

/// Parses BlueZ `ObjectManager.GetManagedObjects` GVariant output to obtain live device RSSI,
/// audio capabilities, `Battery1` level, paired status, and connection state in one IPC call.
pub fn parse_bluez_managed_objects(
    raw: &str,
    bt_audio: &[BluetoothAudioDevice],
) -> Vec<BluetoothDevice> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    let marker = "objectpath '/org/bluez/";
    while let Some(pos) = raw[cursor..].find(marker) {
        let path_start = cursor + pos + "objectpath '".len();
        let Some(path_end_rel) = raw[path_start..].find("': ") else {
            cursor = path_start;
            continue;
        };
        let obj_path = &raw[path_start..path_start + path_end_rel];
        let start = path_start + path_end_rel + "': ".len();
        if !raw[start..].starts_with('{') {
            cursor = start;
            continue;
        }
        let mut depth = 0i32;
        let mut in_quote = false;
        let mut escaped = false;
        let mut end = start;
        for (i, ch) in raw[start..].char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            if ch == '\\' && in_quote {
                escaped = true;
                continue;
            }
            if ch == '\'' {
                in_quote = !in_quote;
                continue;
            }
            if in_quote {
                continue;
            }
            if ch == '{' {
                depth += 1;
            } else if ch == '}' {
                depth -= 1;
                if depth == 0 {
                    end = start + i + 1;
                    break;
                }
            }
        }
        if end <= start {
            break;
        }
        let obj_block = &raw[start..end];
        cursor = end;
        if !obj_path.contains("/dev_") || !obj_block.contains("'org.bluez.Device1'") {
            continue;
        }

        let extract_str = |block: &str, key: &str| -> Option<String> {
            let needle = format!("'{key}': <'");
            let p = block.find(&needle)? + needle.len();
            let q = block[p..].find("'>")?;
            Some(block[p..p + q].to_string())
        };
        let extract_bool = |block: &str, key: &str| -> bool {
            let needle = format!("'{key}': <true>");
            block.contains(&needle)
        };
        let extract_rssi = |block: &str| -> Option<i16> {
            for pat in ["'RSSI': <int16 ", "'RSSI': <"] {
                if let Some(p) = block.find(pat) {
                    let s = p + pat.len();
                    if let Some(q) = block[s..].find('>') {
                        if let Ok(v) = block[s..s + q].trim().parse::<i16>() {
                            return Some(v);
                        }
                    }
                }
            }
            None
        };
        let extract_battery = |block: &str| -> Option<u8> {
            let bp = block.find("'org.bluez.Battery1'")?;
            let sub = &block[bp..];
            for pat in ["'Percentage': <byte ", "'Percentage': <"] {
                if let Some(p) = sub.find(pat) {
                    let s = p + pat.len();
                    if let Some(q) = sub[s..].find('>') {
                        let tok = sub[s..s + q].trim();
                        if let Some(hex) = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")) {
                            if let Ok(v) = u16::from_str_radix(hex, 16) {
                                return Some(v.min(100) as u8);
                            }
                        } else if let Ok(v) = tok.parse::<u16>() {
                            return Some(v.min(100) as u8);
                        }
                    }
                }
            }
            None
        };

        let Some(mac) = extract_str(obj_block, "Address") else {
            continue;
        };
        let alias = extract_str(obj_block, "Name")
            .or_else(|| extract_str(obj_block, "Alias"))
            .unwrap_or_else(|| mac.clone());
        let paired = extract_bool(obj_block, "Paired");
        let connected = extract_bool(obj_block, "Connected");
        if !paired && !connected && looks_like_raw_mac_alias(&alias, &mac) {
            continue;
        }
        let icon = extract_str(obj_block, "Icon")
            .unwrap_or_default()
            .to_ascii_lowercase();
        let low_block = obj_block.to_ascii_lowercase();
        let audio = bt_audio.iter().find(|a| a.mac.eq_ignore_ascii_case(&mac));
        let has_audio = audio.is_some_and(|a| a.has_audio)
            || low_block.contains("0000110b-")
            || low_block.contains("0000110a-")
            || icon.contains("audio")
            || icon.contains("headset")
            || icon.contains("headphone");
        let has_mic = audio.is_some_and(|a| a.has_mic)
            || low_block.contains("0000111e-")
            || low_block.contains("00001108-")
            || icon.contains("headset");
        let battery_pct = extract_battery(obj_block);
        let battery_parts = battery_pct
            .map(|pct| {
                vec![BluetoothBatteryPart {
                    label: "Battery".to_string(),
                    pct,
                    charging: false,
                }]
            })
            .unwrap_or_default();

        out.push(BluetoothDevice {
            mac,
            name: alias,
            paired,
            connected,
            has_audio,
            has_mic,
            rssi: extract_rssi(obj_block),
            battery_pct,
            battery_parts,
            battery_status: String::new(),
        });
    }
    sort_bt_devices_by_proximity(&mut out);
    out
}

/// Removes out-of-range devices dynamically and keeps closest/strongest signals near the adapter.
/// Returns `(kept_devices, out_of_range_unpaired_macs_to_prune)`.
pub fn filter_bt_devices_by_proximity(
    devices: Vec<BluetoothDevice>,
    active_scan: bool,
) -> (Vec<BluetoothDevice>, Vec<String>) {
    let any_rssi = devices.iter().any(|d| d.rssi.is_some());
    let max_unpaired_rssi = devices
        .iter()
        .filter(|d| !d.paired && !d.connected)
        .filter_map(|d| d.rssi)
        .max();

    let mut kept = Vec::new();
    let mut prune_macs = Vec::new();

    for dev in devices {
        if dev.connected {
            kept.push(dev);
            continue;
        }
        if !dev.paired && looks_like_raw_mac_alias(&dev.name, &dev.mac) {
            prune_macs.push(dev.mac);
            continue;
        }
        if !any_rssi && !active_scan {
            kept.push(dev);
            continue;
        }
        if dev.paired {
            // Keep paired devices only when they are currently detected in range (or no RSSI info exists)
            let in_range = match dev.rssi {
                Some(r) => r >= -84,
                None => !any_rssi && !active_scan,
            };
            if in_range {
                kept.push(dev);
            }
        } else {
            let strong_enough = match (dev.rssi, max_unpaired_rssi) {
                (Some(r), Some(best)) => {
                    if best >= -58 {
                        r >= -78 && r >= best - 28
                    } else {
                        r >= -82
                    }
                }
                (Some(r), None) => r >= -82,
                (None, _) => false,
            };
            if strong_enough {
                kept.push(dev);
            } else {
                prune_macs.push(dev.mac);
            }
        }
    }

    sort_bt_devices_by_proximity(&mut kept);
    (kept, prune_macs)
}

fn query_bt_devices(bt_audio: &[BluetoothAudioDevice]) -> Vec<BluetoothDevice> {
    query_bt_devices_for_scan(bt_audio, false)
}

fn query_bt_devices_for_scan(
    bt_audio: &[BluetoothAudioDevice],
    active_scan: bool,
) -> Vec<BluetoothDevice> {
    if let Some(dbus_raw) = run_stdout(
        "gdbus",
        &[
            "call",
            "--system",
            "--dest",
            "org.bluez",
            "--object-path",
            "/",
            "--method",
            "org.freedesktop.DBus.ObjectManager.GetManagedObjects",
        ],
    ) {
        let managed = parse_bluez_managed_objects(&dbus_raw, bt_audio);
        if !managed.is_empty() {
            let (mut kept, prune_macs) = filter_bt_devices_by_proximity(managed, active_scan);
            if active_scan {
                for mac in prune_macs.into_iter().take(12) {
                    let _ = run_ok("bluetoothctl", &["remove", &mac]);
                }
            }
            if kept.iter().any(|d| d.connected) {
                let mut samples = query_sysfs_bt_batteries();
                if let Some(up_raw) = run_stdout("upower", &["-d"]) {
                    samples.extend(parse_upower_bt_batteries(&up_raw));
                }
                merge_bt_device_batteries(&mut kept, &samples);
            }
            return kept;
        }
    }

    let connected_raw = run_stdout("bluetoothctl", &["devices", "Connected"]).unwrap_or_default();
    let paired_raw = run_stdout("bluetoothctl", &["devices", "Paired"])
        .filter(|s| !s.trim().is_empty())
        .or_else(|| run_stdout("bluetoothctl", &["paired-devices"]))
        .unwrap_or_default();
    let all_raw = run_stdout("bluetoothctl", &["devices"]).unwrap_or_default();
    let mut devs = parse_bluetooth_devices_list(&all_raw, &paired_raw, &connected_raw, bt_audio);
    for dev in devs.iter_mut().take(16) {
        if let Some(info) = run_stdout("bluetoothctl", &["info", &dev.mac]) {
            dev.rssi = parse_bluez_info_rssi(&info);
            if let Some(bat) = parse_bluez_info_battery(&info) {
                dev.battery_pct = Some(bat);
            }
            let low = info.to_ascii_lowercase();
            if low.contains("0000110b-") || low.contains("audio sink") {
                dev.has_audio = true;
            }
            if low.contains("0000111e-") || low.contains("handsfree") {
                dev.has_mic = true;
            }
        }
    }
    let (mut kept, prune_macs) = filter_bt_devices_by_proximity(devs, active_scan);
    if active_scan {
        for mac in prune_macs.into_iter().take(12) {
            let _ = run_ok("bluetoothctl", &["remove", &mac]);
        }
    }
    if kept.iter().any(|d| d.connected) {
        let mut samples = query_sysfs_bt_batteries();
        if let Some(up_raw) = run_stdout("upower", &["-d"]) {
            samples.extend(parse_upower_bt_batteries(&up_raw));
        }
        merge_bt_device_batteries(&mut kept, &samples);
    }
    kept
}

/// Strips ANSI CSI/OSC terminal escape sequences cleanly from `bluetoothctl` PTY output.
pub fn strip_ansi_escapes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    let _ = chars.next();
                    while let Some(nc) = chars.next() {
                        if ('@'..='~').contains(&nc) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    let _ = chars.next();
                    while let Some(nc) = chars.next() {
                        if nc == '\x07' {
                            break;
                        }
                        if nc == '\x1b' && chars.peek() == Some(&'\\') {
                            let _ = chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if c != '\x01' && c != '\x02' && c != '\r' {
            out.push(c);
        }
    }
    out
}

/// Parses interactive `[agent]` PIN, passkey entry, or numeric confirmation prompts from `bluetoothctl`.
pub fn detect_bt_agent_prompt(clean_line: &str) -> Option<BtPairingPromptKind> {
    let t = clean_line.trim();
    if t.is_empty() {
        return None;
    }
    let low = t.to_ascii_lowercase();
    if low.contains("confirm passkey") {
        let code = t
            .split_whitespace()
            .find(|tok| tok.chars().all(|c| c.is_ascii_digit()) && tok.len() >= 4)
            .unwrap_or("------")
            .to_string();
        return Some(BtPairingPromptKind::ConfirmPasskey(code));
    }
    if low.contains("enter pin") || low.contains("pin code:") {
        return Some(BtPairingPromptKind::EnterPin);
    }
    if low.contains("enter passkey") {
        return Some(BtPairingPromptKind::EnterPasskey);
    }
    None
}

fn connect_bluetooth_async(
    mac: &str,
    snapshot: &Arc<Mutex<SystemSnapshot>>,
    version_atomic: &Arc<AtomicU64>,
    pairing: &Arc<PairingResponder>,
    tx_refresh: &mpsc::Sender<SysCommand>,
) {
    if !query_bluetooth_status().0 {
        let (on, msg) = set_bluetooth_power(true);
        if !on {
            let mut g = snapshot.lock().unwrap();
            g.bluetooth_on = false;
            g.bt_pairing_prompt = None;
            g.bt_status_msg = msg;
            g.version = version_atomic.fetch_add(1, Ordering::Relaxed) + 1;
            return;
        }
    }

    let info = run_stdout("bluetoothctl", &["info", mac]).unwrap_or_default();
    let is_paired = info.lines().any(|l| l.trim() == "Paired: yes");
    let dev_name = info
        .lines()
        .find_map(|l| l.trim().strip_prefix("Name:"))
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|| mac.to_string());

    let (ok, msg) = if is_paired {
        let _ = run_ok("bluetoothctl", &["trust", mac]);
        let (ok, out) = run_output_text("bluetoothctl", &["connect", mac]);
        if ok {
            (true, String::new())
        } else {
            let low = out.to_ascii_lowercase();
            let err = if low.contains("not available") || low.contains("page timeout") {
                format!("{dev_name} out of range or powered off")
            } else {
                format!("Could not connect to {dev_name}")
            };
            (false, err)
        }
    } else {
        pair_and_connect_with_pty(mac, &dev_name, snapshot, version_atomic, pairing)
    };

    if ok {
        thread::sleep(Duration::from_millis(350));
    }
    let audio_snapshot = snapshot.lock().unwrap().bt_audio_devices.clone();
    let (now_on, connected_name) = query_bluetooth_status();
    let devs = query_bt_devices(&audio_snapshot);
    {
        let mut g = snapshot.lock().unwrap();
        g.bluetooth_on = now_on;
        g.bluetooth_connected_device = connected_name;
        g.bt_devices = devs;
        g.bt_pairing_prompt = None;
        g.bt_scanning = false;
        g.bt_status_msg = msg;
        g.version = version_atomic.fetch_add(1, Ordering::Relaxed) + 1;
    }
    let _ = tx_refresh.send(SysCommand::RefreshNow);
}

fn pair_and_connect_with_pty(
    mac: &str,
    dev_name: &str,
    snapshot: &Arc<Mutex<SystemSnapshot>>,
    version_atomic: &Arc<AtomicU64>,
    pairing: &Arc<PairingResponder>,
) -> (bool, String) {
    pairing.clear_stale();
    let mut master_fd: libc::c_int = -1;
    let mut slave_fd: libc::c_int = -1;
    let pty_rc = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if pty_rc != 0 || master_fd < 0 || slave_fd < 0 {
        let _ = run_ok("bluetoothctl", &["--timeout", "12", "pair", mac]);
        let _ = run_ok("bluetoothctl", &["trust", mac]);
        let (ok, _) = run_output_text("bluetoothctl", &["connect", mac]);
        return (
            ok,
            if ok {
                String::new()
            } else {
                format!("Could not pair with {dev_name}")
            },
        );
    }

    let master = unsafe { OwnedFd::from_raw_fd(master_fd) };
    let slave = unsafe { OwnedFd::from_raw_fd(slave_fd) };
    let slave_raw = slave.as_raw_fd();

    let mut cmd = Command::new("bluetoothctl");
    unsafe {
        cmd.stdin(Stdio::from_raw_fd(libc::dup(slave_raw)))
            .stdout(Stdio::from_raw_fd(libc::dup(slave_raw)))
            .stderr(Stdio::from_raw_fd(libc::dup(slave_raw)))
            .pre_exec(move || {
                libc::setsid();
                libc::ioctl(slave_raw, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
    }
    drop(slave);

    let Ok(mut child) = cmd.spawn() else {
        return (false, format!("Failed to start bluetoothctl for {dev_name}"));
    };

    let mut master_file = unsafe { fs::File::from_raw_fd(libc::dup(master.as_raw_fd())) };
    let init_cmds = format!("agent KeyboardDisplay\ndefault-agent\ntrust {mac}\npair {mac}\n");
    let _ = master_file.write_all(init_cmds.as_bytes());
    let _ = master_file.flush();

    let deadline = Instant::now() + Duration::from_secs(50);
    let mut acc = String::new();
    let mut pair_succeeded = false;
    let mut pair_failed_reason = String::new();
    let mut auth_sent = false;
    let mut handled_prompt_lines: usize = 0;

    while Instant::now() < deadline {
        let mut pfd = libc::pollfd {
            fd: master.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let pr = unsafe { libc::poll(&mut pfd, 1, 150) };
        if pr > 0 && (pfd.revents & libc::POLLIN) != 0 {
            let mut buf = [0u8; 2048];
            let n = unsafe {
                libc::read(
                    master.as_raw_fd(),
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                )
            };
            if n > 0 {
                let chunk = String::from_utf8_lossy(&buf[..n as usize]);
                acc.push_str(&strip_ansi_escapes(&chunk));
                let lines: Vec<&str> = acc.lines().collect();
                for line in lines.iter().skip(handled_prompt_lines) {
                    let low = line.to_ascii_lowercase();
                    if low.contains("authorize service") && !auth_sent {
                        auth_sent = true;
                        let _ = master_file.write_all(b"yes\n");
                        let _ = master_file.flush();
                    } else if let Some(kind) = detect_bt_agent_prompt(line) {
                        let prompt_id = pairing.alloc_prompt_id();
                        {
                            let mut g = snapshot.lock().unwrap();
                            g.bt_pairing_prompt = Some(BtPairingPrompt {
                                id: prompt_id,
                                mac: mac.to_string(),
                                device_name: dev_name.to_string(),
                                kind: kind.clone(),
                            });
                            g.bt_status_msg = format!("Pairing verification required for {dev_name}");
                            g.version = version_atomic.fetch_add(1, Ordering::Relaxed) + 1;
                        }
                        let reply = pairing.wait_for_prompt(prompt_id, Duration::from_secs(40));
                        let answer = match (kind, reply) {
                            (BtPairingPromptKind::ConfirmPasskey(_), Some(rep)) => {
                                if rep.accepted {
                                    "yes\n".to_string()
                                } else {
                                    "no\n".to_string()
                                }
                            }
                            (_, Some(rep)) if rep.accepted && !rep.input.trim().is_empty() => {
                                format!("{}\n", rep.input.trim())
                            }
                            _ => "\n".to_string(),
                        };
                        let _ = master_file.write_all(answer.as_bytes());
                        let _ = master_file.flush();
                        if answer.trim() == "no" || answer == "\n" {
                            pair_failed_reason = format!("Pairing cancelled for {dev_name}");
                        }
                    } else if low.contains("pairing successful") {
                        pair_succeeded = true;
                    } else if low.contains("failed to pair") || low.contains("authentication failed") {
                        pair_failed_reason = if low.contains("not available") || low.contains("timeout") {
                            format!("{dev_name} out of range or timed out")
                        } else {
                            format!("Pairing failed for {dev_name} (check PIN/confirmation)")
                        };
                    }
                }
                handled_prompt_lines = lines.len().saturating_sub(1);
                if acc.len() > 8192 {
                    let tail_start = acc.len() - 4096;
                    acc.drain(..tail_start);
                    handled_prompt_lines = 0;
                }
                if pair_succeeded || !pair_failed_reason.is_empty() {
                    break;
                }
            } else if n == 0 {
                break;
            }
        }
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
    }

    let _ = master_file.write_all(b"quit\n");
    let _ = master_file.flush();
    thread::sleep(Duration::from_millis(60));
    let _ = child.kill();
    let _ = child.wait();
    {
        let mut g = snapshot.lock().unwrap();
        g.bt_pairing_prompt = None;
    }

    if !pair_failed_reason.is_empty() && !pair_succeeded {
        return (false, pair_failed_reason);
    }

    let _ = run_ok("bluetoothctl", &["trust", mac]);
    let (ok, out) = run_output_text("bluetoothctl", &["connect", mac]);
    if ok {
        (true, String::new())
    } else {
        let low = out.to_ascii_lowercase();
        let msg = if low.contains("not available") || low.contains("page timeout") {
            format!("{dev_name} out of range or powered off")
        } else {
            format!("Could not connect to {dev_name}")
        };
        (false, msg)
    }
}

fn disconnect_bluetooth_device(mac: &str) -> String {
    if run_ok("bluetoothctl", &["disconnect", mac]) {
        String::new()
    } else {
        "Failed to disconnect Bluetooth device".to_string()
    }
}

fn forget_bluetooth_device(mac: &str) -> String {
    if run_ok("bluetoothctl", &["remove", mac]) {
        String::new()
    } else {
        "Failed to remove paired Bluetooth device".to_string()
    }
}

fn query_bluetooth_status() -> (bool, String) {
    let powered = run_stdout("bluetoothctl", &["show"])
        .map(|out| {
            out.lines().any(|l| {
                let t = l.trim();
                t == "Powered: yes" || t == "PowerState: on"
            })
        })
        .unwrap_or(false);
    if !powered {
        return (false, String::new());
    }
    let connected = run_stdout("bluetoothctl", &["devices", "Connected"])
        .and_then(|out| {
            out.lines().next().and_then(|line| {
                // Format: `Device XX:XX:XX:XX:XX:XX DeviceName`
                let mut parts = line.splitn(3, ' ');
                let _ = parts.next()?;
                let _ = parts.next()?;
                parts.next().map(|s| s.trim().to_string())
            })
        })
        .unwrap_or_default();
    (true, connected)
}

fn is_ignored_mpris_player(raw_or_bus: &str, status: &str, title: &str, artist: &str) -> bool {
    let trimmed = raw_or_bus.trim();
    let short = trimmed
        .strip_prefix("org.mpris.MediaPlayer2.")
        .unwrap_or(trimmed);
    let base = short.split('.').next().unwrap_or(short);
    if base.eq_ignore_ascii_case("playerctld") {
        return true;
    }
    let st = status.trim();
    if st.eq_ignore_ascii_case("stopped") {
        return true;
    }
    !st.eq_ignore_ascii_case("playing") && title.trim().is_empty() && artist.trim().is_empty()
}

fn query_mpris_players() -> Vec<MediaPlayerInfo> {
    // 1. Try playerctl if installed (fast, structured)
    if let Some(list_out) = run_stdout("playerctl", &["-l"]) {
        let mut players = Vec::new();
        for raw_name in list_out.lines().map(str::trim).filter(|s| !s.is_empty()) {
            if is_ignored_mpris_player(raw_name, "Playing", "_", "_") {
                continue;
            }
            let status = run_stdout("playerctl", &["-p", raw_name, "status"])
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| "Paused".to_string());
            let meta = run_stdout(
                "playerctl",
                &[
                    "-p",
                    raw_name,
                    "metadata",
                    "--format",
                    "{{xesam:title}}\t{{xesam:artist}}",
                ],
            )
            .unwrap_or_default();
            let mut cols = meta.trim_end_matches('\n').splitn(2, '\t');
            let title = cols.next().unwrap_or("").trim().to_string();
            let artist = cols.next().unwrap_or("").trim().to_string();
            if is_ignored_mpris_player(raw_name, &status, &title, &artist) {
                continue;
            }
            let identity = raw_name
                .split('.')
                .next()
                .unwrap_or(raw_name)
                .to_string();
            players.push(MediaPlayerInfo {
                bus_name: format!("org.mpris.MediaPlayer2.{raw_name}"),
                identity,
                playback_status: status,
                title,
                artist,
            });
        }
        players.sort_by_key(|p| !p.is_playing());
        if !players.is_empty() {
            return players;
        }
    }

    // 2. Fallback to D-Bus session bus (`busctl --user`) without external playerctl dependency
    let Some(bus_list) = run_stdout("busctl", &["--user", "list", "--no-legend"]) else {
        return Vec::new();
    };
    let mut players = Vec::new();
    for line in bus_list.lines() {
        let Some(bus_name) = line.split_whitespace().next() else {
            continue;
        };
        if !bus_name.starts_with("org.mpris.MediaPlayer2.") {
            continue;
        }
        if is_ignored_mpris_player(bus_name, "Playing", "_", "_") {
            continue;
        }
        let short_id = bus_name
            .strip_prefix("org.mpris.MediaPlayer2.")
            .unwrap_or(bus_name)
            .split('.')
            .next()
            .unwrap_or("Player")
            .to_string();
        let status = run_stdout(
            "busctl",
            &[
                "--user",
                "get-property",
                bus_name,
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
                "PlaybackStatus",
            ],
        )
        .and_then(|s| parse_busctl_quoted(&s))
        .unwrap_or_else(|| "Paused".to_string());

        let meta_raw = run_stdout(
            "busctl",
            &[
                "--user",
                "get-property",
                bus_name,
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
                "Metadata",
            ],
        )
        .unwrap_or_default();
        let (title, artist) = parse_busctl_mpris_metadata(&meta_raw);
        if is_ignored_mpris_player(bus_name, &status, &title, &artist) {
            continue;
        }

        players.push(MediaPlayerInfo {
            bus_name: bus_name.to_string(),
            identity: short_id,
            playback_status: status,
            title,
            artist,
        });
    }
    players.sort_by_key(|p| !p.is_playing());
    players
}

fn parse_busctl_quoted(s: &str) -> Option<String> {
    let first = s.find('"')?;
    let rest = &s[first + 1..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

pub fn parse_busctl_mpris_metadata(raw: &str) -> (String, String) {
    let extract_after = |key: &str| -> String {
        let Some(pos) = raw.find(key) else {
            return String::new();
        };
        let tail = &raw[pos + key.len()..];
        let Some(q1) = tail.find('"') else {
            return String::new();
        };
        let after_q1 = &tail[q1 + 1..];
        let Some(q2) = after_q1.find('"') else {
            return String::new();
        };
        after_q1[..q2].to_string()
    };
    (extract_after("\"xesam:title\""), extract_after("\"xesam:artist\""))
}

fn send_mpris_method(bus_name: Option<&str>, method: &str) {
    let playerctl_cmd = match method {
        "PlayPause" => "play-pause",
        "Next" => "next",
        "Previous" => "previous",
        _ => "play-pause",
    };
    if let Some(bus) = bus_name {
        let short = bus.strip_prefix("org.mpris.MediaPlayer2.").unwrap_or(bus);
        if run_ok("playerctl", &["-p", short, playerctl_cmd]) {
            return;
        }
        if run_ok(
            "busctl",
            &[
                "--user",
                "call",
                bus,
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player",
                method,
            ],
        ) {
            return;
        }
        let m = format!("org.mpris.MediaPlayer2.Player.{method}");
        let _ = run_ok(
            "gdbus",
            &[
                "call",
                "--session",
                "--dest",
                bus,
                "--object-path",
                "/org/mpris/MediaPlayer2",
                "--method",
                &m,
            ],
        );
    } else {
        let _ = run_ok("playerctl", &[playerctl_cmd]);
    }
}

fn query_power_profile() -> String {
    run_stdout("powerprofilesctl", &["get"])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "balanced".to_string())
}

fn run_stdout(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        None
    }
}

fn run_output_text(bin: &str, args: &[&str]) -> (bool, String) {
    match Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .output()
    {
        Ok(out) => {
            let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
            if !out.stderr.is_empty() {
                if !combined.is_empty() {
                    combined.push('\n');
                }
                combined.push_str(&String::from_utf8_lossy(&out.stderr));
            }
            (out.status.success(), combined)
        }
        Err(_) => (false, String::new()),
    }
}

fn run_ok(bin: &str, args: &[&str]) -> bool {
    Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn effective_dac_quantum(requested_quantum: u32, sample_rate: u32) -> u32 {
    let q = requested_quantum.clamp(128, 2048);
    if sample_rate >= 176400 {
        q.max(2048)
    } else {
        q
    }
}

pub fn effective_dac_sample_rate_for_sink(hw_sink: &str, requested_sr: u32) -> u32 {
    let low = hw_sink.to_ascii_lowercase();
    // Avoid pushing 96/192 kHz clocks onto Bluetooth or 48 kHz-locked USB gaming dongles.
    if low.starts_with("bluez_")
        || (low.contains("pro_x") && !low.contains("pci-"))
        || low.contains("xtrfy")
        || low.contains("_sc1")
    {
        48000
    } else {
        requested_sr.clamp(44100, 192000)
    }
}

fn sync_pipewire_clock_for_dac(hw_sink: &str, requested_sr: u32, requested_quantum: u32) {
    let target_rate = effective_dac_sample_rate_for_sink(hw_sink, requested_sr);
    let allowed = if target_rate >= 176400 {
        "[ 44100 48000 88200 96000 192000 ]"
    } else {
        "[ 44100 48000 88200 96000 ]"
    };
    let _ = run_ok(
        "pw-metadata",
        &["-n", "settings", "0", "clock.allowed-rates", allowed],
    );
    let rate_str = target_rate.to_string();
    let _ = run_ok("pw-metadata", &["-n", "settings", "0", "clock.rate", &rate_str]);
    let eff_q = effective_dac_quantum(requested_quantum, target_rate);
    let q_str = eff_q.to_string();
    let _ = run_ok("pw-metadata", &["-n", "settings", "0", "clock.quantum", &q_str]);
}

fn maximize_hardware_dac(target_sink: Option<&str>, sample_rate: u32) {
    let hw = target_sink.filter(|s| !s.is_empty() && !is_velox_virtual_device(s));
    if let Some(sink) = hw {
        let _ = run_ok("pactl", &["set-sink-mute", sink, "0"]);
        let _ = run_ok("pactl", &["set-sink-volume", sink, "100%"]);
        sync_pipewire_clock_for_dac(sink, sample_rate, 1024);
    } else {
        let _ = run_ok("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "0"]);
        let _ = run_ok("pactl", &["set-sink-volume", "@DEFAULT_SINK@", "100%"]);
    }
    // Unclamp internal motherboard HDA PCH ALSA mixer stages (Master/PCM/Front -> 100% 0.00 dB full swing)
    if let Ok(entries) = fs::read_dir("/proc/asound") {
        for ent in entries.flatten() {
            let name = ent.file_name();
            let Some(name_s) = name.to_str() else {
                continue;
            };
            let Some(card_idx) = name_s.strip_prefix("card") else {
                continue;
            };
            if card_idx.chars().any(|c| !c.is_ascii_digit()) {
                continue;
            }
            let id_txt = fs::read_to_string(ent.path().join("id")).unwrap_or_default();
            let id_low = id_txt.trim().to_ascii_lowercase();
            if id_low.contains("pch") || id_low.contains("hda") || id_low.contains("alc") {
                let _ = run_ok("amixer", &["-c", card_idx, "sset", "Master", "100%", "unmute"]);
                let _ = run_ok("amixer", &["-c", card_idx, "sset", "PCM", "100%"]);
                let _ = run_ok("amixer", &["-c", card_idx, "sset", "Front", "100%", "unmute"]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pactl_json_devices_and_streams() {
        let sinks_json = r#"[
          {
            "index": 42,
            "name": "alsa_output.pci-0000_00_1f.3.analog-stereo",
            "description": "Built-in Audio Analog Stereo",
            "mute": false,
            "volume": {
              "front-left": { "value_percent": "74%" },
              "front-right": { "value_percent": "74%" }
            }
          }
        ]"#;
        let sinks = parse_pactl_devices(
            sinks_json,
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
            false,
        );
        assert_eq!(sinks.len(), 1);
        assert_eq!(sinks[0].volume_pct, 74);
        assert!(sinks[0].is_default);
        assert!(!sinks[0].disabled);

        let streams_json = r#"[
          {
            "index": 91,
            "sink": 42,
            "mute": false,
            "volume": { "front-left": { "value_percent": "85%" } },
            "properties": {
              "application.name": "Discord",
              "media.name": "Voice Playback"
            }
          }
        ]"#;
        let streams = parse_pactl_streams(streams_json, "sink");
        assert_eq!(streams.len(), 1);
        assert_eq!(streams[0].app_name, "Discord");
        assert_eq!(streams[0].volume_pct, 85);
        assert!(streams[0].is_comms);
    }

    #[test]
    fn classifies_expanded_comms_apps_overrides_and_bt_capabilities() {
        assert!(classify_auto_comms_stream("TeamSpeak 5", "ts5", "", ""));
        assert!(classify_auto_comms_stream("Microsoft Teams", "teams-for-linux", "", ""));
        assert!(classify_auto_comms_stream(
            "Chromium",
            "chromium",
            "Google Meet - Weekly Sync",
            ""
        ));
        assert!(!classify_auto_comms_stream("Spotify", "spotify", "Track", "music"));

        let mut overrides = BTreeMap::new();
        overrides.insert("spotify".to_string(), "comms".to_string());
        overrides.insert("discord".to_string(), "playback".to_string());
        assert!(resolve_stream_role_with_overrides("Spotify", "spotify", false, &overrides));
        assert!(!resolve_stream_role_with_overrides("Discord", "discord", true, &overrides));

        let bt_raw = "Device AA:BB:CC:DD:EE:FF Sony WH-1000XM5\n";
        let cards_json = r#"[{
            "name": "bluez_card.AA_BB_CC_DD_EE_FF",
            "active_profile": "a2dp-sink",
            "properties": {
                "api.bluez5.codec": "ldac"
            },
            "profiles": {
                "a2dp-sink": {"description": "High Fidelity Playback (A2DP Sink, codec LDAC)", "available": true},
                "a2dp-sink-ldac": {"description": "High Fidelity Playback (A2DP Sink, codec LDAC)", "available": true},
                "a2dp-sink-aac": {"description": "High Fidelity Playback (A2DP Sink, codec AAC)", "available": true},
                "headset-head-unit-msbc": {"description": "Headset Head Unit (HSP/HFP, codec mSBC)", "available": true}
            }
        }]"#;
        let devs = parse_bt_audio_devices_from_data(bt_raw, cards_json, &[], &[]);
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].name, "Sony WH-1000XM5");
        assert!(devs[0].has_audio);
        assert!(devs[0].has_mic);
        assert_eq!(devs[0].active_codec_label, "LDAC");
        assert_eq!(devs[0].available_codecs.len(), 4);
        let ldac_opt = devs[0]
            .available_codecs
            .iter()
            .find(|c| c.profile_id == "a2dp-sink-ldac")
            .unwrap();
        let msbc_opt = devs[0]
            .available_codecs
            .iter()
            .find(|c| c.profile_id == "headset-head-unit-msbc")
            .unwrap();
        let to_msbc = describe_bt_codec_switch_impact("LDAC", false, msbc_opt);
        assert!(to_msbc.iter().any(|l| l.contains("microphone turns ON")));
        let to_ldac = describe_bt_codec_switch_impact("mSBC", true, ldac_opt);
        assert!(to_ldac.iter().any(|l| l.contains("mic will turn OFF")));
        assert!(to_ldac.iter().any(|l| l.contains("LDAC")));
    }

    #[test]
    fn filters_dev_dummy_monitor_unplugged_and_virtual_role_devices() {
        let sinks_json = r#"[
          {
            "index": 1,
            "name": "alsa_output.pci-0000_00_1f.3.analog-stereo",
            "description": "Speakers",
            "mute": false,
            "volume": { "front-left": { "value_percent": "80%" } },
            "ports": [{ "name": "analog-output-speaker", "availability": "available" }]
          },
          {
            "index": 2,
            "name": "alsa_output.pci-0000_01_00.1.hdmi-stereo",
            "description": "GA104 HDMI Audio",
            "mute": false,
            "volume": { "front-left": { "value_percent": "100%" } },
            "ports": [{ "name": "hdmi-output-0", "availability": "not available" }]
          },
          {
            "index": 3,
            "name": "auto_null",
            "description": "Dummy Output",
            "mute": false
          },
          {
            "index": 4,
            "name": "velox_comms_out",
            "description": "Comms: Speakers",
            "mute": false
          }
        ]"#;
        let sinks = parse_pactl_devices(
            sinks_json,
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
            false,
        );
        // Hardware speaker + tracked virtual role sink stay in `sinks`, while unplugged HDMI and Dummy are skipped.
        assert_eq!(sinks.len(), 2);
        let mut snap = SystemSnapshot::default();
        snap.sinks = sinks;
        // UI helper exposes only real user hardware sinks, hiding `velox_comms_out`.
        let ui_sinks: Vec<_> = snap.visible_sinks().collect();
        assert_eq!(ui_sinks.len(), 1);
        assert_eq!(ui_sinks[0].description, "Speakers");

        let sources_json = r#"[
          {
            "index": 10,
            "name": "alsa_output.pci-0000_00_1f.3.analog-stereo.monitor",
            "description": "Monitor of Speakers",
            "mute": false
          },
          {
            "index": 11,
            "name": "alsa_input.usb-Blue_Microphones.mono-fallback",
            "description": "Yeti Stereo Microphone",
            "mute": false
          },
          {
            "index": 12,
            "name": "velox_comms_in",
            "description": "Comms Mic: Yeti",
            "mute": false
          }
        ]"#;
        snap.sources = parse_pactl_devices(sources_json, "", true);
        let ui_sources: Vec<_> = snap.visible_sources().collect();
        assert_eq!(ui_sources.len(), 1);
        assert_eq!(ui_sources[0].description, "Yeti Stereo Microphone");
    }

    #[test]
    fn filters_playerctld_and_idle_stopped_mpris_entries() {
        assert!(is_ignored_mpris_player("playerctld", "Playing", "Song", "Artist"));
        assert!(is_ignored_mpris_player(
            "org.mpris.MediaPlayer2.playerctld.instance2",
            "Paused",
            "Song",
            ""
        ));
        assert!(is_ignored_mpris_player("spotify", "Stopped", "Song", "Artist"));
        assert!(is_ignored_mpris_player("firefox.instance1", "Paused", "", ""));
        assert!(!is_ignored_mpris_player("firefox.instance1", "Playing", "Track", ""));
        assert!(!is_ignored_mpris_player("spotify", "Paused", "Album Track", "Artist"));

        let mut snap = SystemSnapshot::default();
        snap.media_players.push(MediaPlayerInfo {
            bus_name: "org.mpris.MediaPlayer2.spotify".into(),
            identity: "Spotify".into(),
            playback_status: "Paused".into(),
            title: "Paused Song".into(),
            artist: "".into(),
        });
        assert!(snap.playing_media_player().is_none());
        snap.media_players.push(MediaPlayerInfo {
            bus_name: "org.mpris.MediaPlayer2.firefox.instance1".into(),
            identity: "Firefox".into(),
            playback_status: "Playing".into(),
            title: "Active Mix".into(),
            artist: "".into(),
        });
        assert_eq!(
            snap.playing_media_player().map(|p| p.identity.as_str()),
            Some("Firefox")
        );
    }

    #[test]
    fn parses_nmcli_wifi_networks_dedups_unescapes_and_sorts_connected_saved_signal() {
        let raw = r#" :Cafe\:Guest:48:WPA2
*:HomeFiber-5G:86:WPA2 WPA3
 :HomeFiber-5G:61:WPA2
 :NeighborNet:72:WPA2
 :FreeAirport:39:--
 ::95:WPA2
"#;
        let saved = "HomeFiber-5G:802-11-wireless\nCafe\\:Guest:802-11-wireless\nvpn0:wireguard\n";
        let list = parse_nmcli_wifi_list(raw, saved);
        assert_eq!(list.len(), 4);
        assert_eq!(list[0].ssid, "HomeFiber-5G");
        assert!(list[0].in_use);
        assert!(list[0].saved);
        assert_eq!(list[0].signal, 86);
        assert_eq!(list[1].ssid, "Cafe:Guest");
        assert!(list[1].saved);
        assert!(!list[1].in_use);
        assert_eq!(list[2].ssid, "NeighborNet");
        assert!(!list[2].saved);
        assert_eq!(list[3].ssid, "FreeAirport");
        assert_eq!(list[3].security, "Open");
    }

    #[test]
    fn dsp_filter_chain_conf_hardware_target_and_stream_filtering_work() {
        let params = velox_dsp::DspPreset::AudiophileStudio.params();
        let ladspa_conf = build_filter_chain_conf(
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
            1024,
            48000,
            true,
            &params,
        );
        assert!(ladspa_conf.contains("plugin = libvelox_dsp"));
        assert!(ladspa_conf.contains("label  = velox_audiophile_dsp"));
        assert!(ladspa_conf.contains("node.name        = \"velox_audiophile_dsp\""));
        assert!(ladspa_conf.contains("target.object    = \"alsa_output.pci-0000_00_1f.3.analog-stereo\""));

        let builtin_conf = build_filter_chain_conf("bluez_output.AA", 512, 96000, false, &params);
        assert!(builtin_conf.contains("type  = builtin"));
        assert!(builtin_conf.contains("bq_lowshelf"));
        assert!(builtin_conf.contains("bq_highshelf"));
        assert!(builtin_conf.contains("node.latency     = \"512/96000\""));

        let mut params_51 = params;
        params_51.spatial_mode = velox_dsp::SpatialMode::ThxSpatial;
        params_51.spatial_channels = velox_dsp::SpatialChannelsMode::Surround51;
        let conf_51 = build_filter_chain_conf("alsa_output.usb-pro-x", 1024, 48000, true, &params_51);
        assert!(conf_51.contains("label  = velox_spatial_51"));
        assert!(conf_51.contains("audio.channels   = 6"));
        assert!(conf_51.contains("[ FL FR FC LFE RL RR ]"));
        assert!(conf_51.contains("velox_dsp:Input LFE"));

        let mut params_71 = params;
        params_71.spatial_mode = velox_dsp::SpatialMode::DtsXHeadphone;
        params_71.spatial_channels = velox_dsp::SpatialChannelsMode::Surround71;
        let conf_71 = build_filter_chain_conf("alsa_output.usb-pro-x", 1024, 48000, true, &params_71);
        assert!(conf_71.contains("label  = velox_spatial_71"));
        assert!(conf_71.contains("audio.channels   = 8"));
        assert!(conf_71.contains("[ FL FR FC LFE RL RR SL SR ]"));
        assert!(conf_71.contains("velox_dsp:Input SR"));
        assert!(conf_71.contains("audio.channels   = 2"));

        // Internal DSP + PipeWire loopback + Pulse loopback streams must be filtered out while real app streams remain visible
        let streams_json = r#"[
          {
            "index": 1,
            "sink": 5,
            "mute": false,
            "driver": "module-loopback.c",
            "volume": { "front-left": { "value_percent": "100%" } },
            "properties": {
              "application.name": "Velox Audiophile DSP",
              "node.name": "velox_audiophile_dsp_out",
              "media.name": "Velox DSP Out"
            }
          },
          {
            "index": 2,
            "sink": 75,
            "mute": false,
            "driver": "PipeWire",
            "volume": { "front-left": { "value_percent": "100%" } },
            "properties": {
              "node.name": "output.loopback-1387-14",
              "media.name": "loopback-1387-14 output",
              "node.link-group": "loopback-1387-14"
            }
          },
          {
            "index": 3,
            "sink": 78,
            "mute": false,
            "driver": "PipeWire",
            "volume": { "front-left": { "value_percent": "100%" } },
            "properties": {
              "application.name": "Velox Audio Router",
              "node.name": "velox_playback_out_stream",
              "media.name": "Playback Output"
            }
          },
          {
            "index": 4,
            "sink": 6,
            "mute": false,
            "volume": { "front-left": { "value_percent": "80%" } },
            "properties": {
              "application.name": "Tidal",
              "media.name": "HiRes Audio"
            }
          }
        ]"#;
        let parsed = parse_pactl_streams_with_overrides(streams_json, "sink", &BTreeMap::new());
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].app_name, "Tidal");

        // Stale PulseAudio loopback cleanup parses short module IDs reliably
        let short_mods = "22\tlibpipewire-module-session-manager\t\n\
            536870916\tmodule-remap-source\tsource_name=velox_comms_in master=usb\n\
            536870917\tmodule-null-sink\tsink_name=velox_comms_out\n\
            536870918\tmodule-loopback\tsource=velox_comms_out.monitor sink=pci latency_msec=10\n\
            536870919\tmodule-always-sink\t\n";
        assert_eq!(
            parse_stale_velox_module_ids(short_mods),
            vec![536870916, 536870917, 536870918]
        );

        // Unified native PipeWire graph hosts DSP + virtual role nodes together without PulseAudio loopbacks
        let roles = VirtualRoleGraphSpec {
            comms_out: Some(("alsa_output.usb".into(), "Comms: USB".into())),
            playback_out: Some(("alsa_output.pci".into(), "Playback: PCI".into())),
            comms_in: Some(("alsa_input.usb".into(), "Comms Mic: USB".into())),
            playback_in: None,
        };
        let unified = build_audio_graph_conf(
            true,
            Some("alsa_output.pci"),
            1024,
            48000,
            true,
            &params,
            &roles,
            false,
        );
        assert!(unified.contains("libpipewire-module-filter-chain"));
        assert!(unified.contains("libpipewire-module-loopback"));
        assert!(unified.contains("node.name        = \"velox_playback_out\""));
        assert!(unified.contains("target.object    = \"velox_audiophile_dsp\""));
        assert!(unified.contains("target.object    = \"alsa_output.usb\""));
        assert!(unified.contains("media.class      = Audio/Source"));

        // Hardware volume resolution targets real DAC when DSP virtual sink owns PipeWire default
        let mut snap = SystemSnapshot::default();
        snap.prevent_clipping = true;
        snap.dsp_active = true;
        snap.default_sink = VELOX_DSP_SINK.to_string();
        snap.dsp_target_sink = Some("alsa_output.usb-dac".to_string());
        snap.sinks = vec![
            AudioDevice {
                index: 1,
                name: VELOX_DSP_SINK.to_string(),
                description: "Velox DSP".to_string(),
                volume_pct: 100,
                muted: false,
                is_default: true,
                disabled: false,
                is_virtual_role: true,
            },
            AudioDevice {
                index: 2,
                name: "alsa_output.pci-hdmi".to_string(),
                description: "HDMI".to_string(),
                volume_pct: 100,
                muted: false,
                is_default: false,
                disabled: false,
                is_virtual_role: false,
            },
            AudioDevice {
                index: 3,
                name: "alsa_output.usb-dac".to_string(),
                description: "USB DAC".to_string(),
                volume_pct: 64,
                muted: false,
                is_default: false,
                disabled: false,
                is_virtual_role: false,
            },
        ];
        assert_eq!(snap.max_volume_pct(), 100);
        assert_eq!(snap.default_output_vol(), (64, false));
        assert_eq!(snap.resolve_sink_target_name("@DEFAULT_SINK@"), "alsa_output.usb-dac");
        assert_eq!(
            resolve_dsp_target_sink(None, None, None, &snap.sinks).as_deref(),
            Some("alsa_output.usb-dac")
        );
    }

    #[test]
    fn parses_rfkill_bluetooth_devices_and_dac_clock_safety() {
        let rf = "\
0: hci0: Bluetooth\n\
\tSoft blocked: yes\n\
\tHard blocked: no\n\
1: phy0: Wireless LAN\n\
\tSoft blocked: no\n\
\tHard blocked: no\n";
        let (ids, soft, hard) = parse_rfkill_bluetooth_state(rf);
        assert_eq!(ids, vec!["0".to_string()]);
        assert!(soft);
        assert!(!hard);

        let all = "\
Device AA:BB:CC:DD:EE:01 WH-1000XM5\n\
Device AA:BB:CC:DD:EE:02 AA-BB-CC-DD-EE-02\n\
Device AA:BB:CC:DD:EE:03 Keychron K8\n\
Device AA:BB:CC:DD:EE:04 JBL Charge 5\n";
        let paired = "\
Device AA:BB:CC:DD:EE:01 WH-1000XM5\n\
Device AA:BB:CC:DD:EE:03 Keychron K8\n";
        let connected = "Device AA:BB:CC:DD:EE:01 WH-1000XM5\n";
        let audio = vec![BluetoothAudioDevice {
            mac: "AA:BB:CC:DD:EE:01".into(),
            name: "WH-1000XM5".into(),
            has_audio: true,
            has_mic: true,
            ..Default::default()
        }];
        let devs = parse_bluetooth_devices_list(all, paired, connected, &audio);
        assert_eq!(devs.len(), 3);
        assert_eq!(devs[0].name, "WH-1000XM5");
        assert!(devs[0].connected && devs[0].paired && devs[0].has_audio && devs[0].has_mic);
        assert_eq!(devs[1].name, "Keychron K8");
        assert!(devs[1].paired && !devs[1].connected);
        assert_eq!(devs[2].name, "JBL Charge 5");
        assert!(!devs[2].paired && !devs[2].connected);

        assert_eq!(effective_dac_quantum(1024, 96000), 1024);
        assert_eq!(effective_dac_quantum(1024, 192000), 2048);
        assert_eq!(effective_dac_sample_rate_for_sink("alsa_output.pci-0000_00_1f.3.analog-stereo", 96000), 96000);
        assert_eq!(effective_dac_sample_rate_for_sink("alsa_output.usb-Logitech_PRO_X-00.analog-stereo", 96000), 48000);
        assert_eq!(effective_dac_sample_rate_for_sink("alsa_output.usb-Xtrfy_SC1-00.analog-stereo", 96000), 48000);
    }

    #[test]
    fn parses_bluez_rssi_prunes_out_of_range_and_detects_pairing_prompts() {
        assert_eq!(parse_bluez_info_rssi("RSSI: 0xffffffca (-54)"), Some(-54));
        assert_eq!(parse_bluez_info_rssi("RSSI: -72"), Some(-72));

        let gvariant = "({objectpath '/org/bluez/hci0/dev_AA': {'org.bluez.Device1': {'Address': <'AA:BB:CC:00:00:01'>, 'Alias': <'JBL Xtreme 3'>, 'Paired': <false>, 'Connected': <false>, 'RSSI': <int16 -44>, 'UUIDs': <['0000110b-0000-1000-8000-00805f9b34fb']>}}, objectpath '/org/bluez/hci0/dev_BB': {'org.bluez.Device1': {'Address': <'AA:BB:CC:00:00:02'>, 'Alias': <'Far TV'>, 'Paired': <false>, 'Connected': <false>, 'RSSI': <int16 -92>}}, objectpath '/org/bluez/hci0/dev_CC': {'org.bluez.Battery1': {'Percentage': <byte 0x55>}, 'org.bluez.Device1': {'Address': <'AA:BB:CC:00:00:03'>, 'Alias': <'Galaxy Buds'>, 'Paired': <true>, 'Connected': <true>, 'RSSI': <int16 -52>, 'UUIDs': <['0000110b-0000-1000-8000-00805f9b34fb', '0000111e-0000-1000-8000-00805f9b34fb']>}}, objectpath '/org/bluez/hci0/dev_DD': {'org.bluez.Device1': {'Address': <'AA:BB:CC:00:00:04'>, 'Alias': <'Offline Speaker'>, 'Paired': <true>, 'Connected': <false>}}},)";
        let mut parsed = parse_bluez_managed_objects(gvariant, &[]);
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0].name, "Galaxy Buds");
        assert_eq!(parsed[0].battery_pct, Some(85));
        assert_eq!(parse_bluez_info_battery("Battery Percentage: 0x5a (90)\n"), Some(90));

        let upower_sample = "\
Device: /org/freedesktop/UPower/devices/headset_dev_AA_BB_CC_00_00_03_left
  native-path:          /org/bluez/hci0/dev_AA_BB_CC_00_00_03_left
  model:                Galaxy Buds Left
  serial:               AA:BB:CC:00:00:03
  state:                discharging
  percentage:           80%

Device: /org/freedesktop/UPower/devices/headset_dev_AA_BB_CC_00_00_03_right
  native-path:          /org/bluez/hci0/dev_AA_BB_CC_00_00_03_right
  model:                Galaxy Buds Right
  serial:               AA:BB:CC:00:00:03
  state:                charging
  percentage:           90%

Device: /org/freedesktop/UPower/devices/headset_dev_AA_BB_CC_00_00_03_case
  native-path:          /org/bluez/hci0/dev_AA_BB_CC_00_00_03_case
  model:                Galaxy Buds Case
  serial:               AA:BB:CC:00:00:03
  state:                charging
  percentage:           60%
";
        let up_samples = parse_upower_bt_batteries(upower_sample);
        assert_eq!(up_samples.len(), 3);
        merge_bt_device_batteries(&mut parsed, &up_samples);
        assert_eq!(parsed[0].battery_pct, Some(80));
        assert_eq!(parsed[0].battery_parts.len(), 3);
        assert_eq!(parsed[0].battery_parts[0].label, "Left");
        assert_eq!(parsed[0].battery_parts[1].label, "Right");
        assert!(parsed[0].battery_parts[1].charging);
        assert_eq!(parsed[0].battery_parts[2].label, "Case");

        let (kept, pruned) = filter_bt_devices_by_proximity(parsed, true);
        // Connected Galaxy Buds + closest unpaired (-44) kept; far -92 & offline pruned out
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].name, "Galaxy Buds");
        assert_eq!(kept[1].name, "JBL Xtreme 3");
        assert!(kept[1].has_audio);
        assert!(kept[0].has_mic && kept[0].has_audio);
        assert!(pruned.contains(&"AA:BB:CC:00:00:02".to_string()));

        let clean = strip_ansi_escapes("\x1b[0;94m[agent]\x1b[0m Confirm passkey 482913 (yes/no):");
        assert_eq!(
            detect_bt_agent_prompt(&clean),
            Some(BtPairingPromptKind::ConfirmPasskey("482913".into()))
        );
        assert_eq!(
            detect_bt_agent_prompt("[agent] Enter PIN code:"),
            Some(BtPairingPromptKind::EnterPin)
        );
        assert_eq!(
            detect_bt_agent_prompt("[agent] Enter passkey (number in 0-999999):"),
            Some(BtPairingPromptKind::EnterPasskey)
        );

        let sinks = vec![
            AudioDevice {
                index: 1,
                name: "alsa_output.pci.analog-stereo".into(),
                description: "Realtek ALC897".into(),
                volume_pct: 70,
                muted: false,
                is_default: false,
                disabled: false,
                is_virtual_role: false,
            },
            AudioDevice {
                index: 2,
                name: "alsa_output.pci.hdmi".into(),
                description: "HDMI".into(),
                volume_pct: 100,
                muted: false,
                is_default: false,
                disabled: false,
                is_virtual_role: false,
            },
        ];
        let hist = vec![
            "bluez_output.AA_BB_CC.a2dp-sink".to_string(),
            "alsa_output.pci.analog-stereo".to_string(),
        ];
        assert_eq!(
            pick_fallback_sink_from_history("bluez_output.AA_BB_CC.headset-head-unit", &hist, &sinks).as_deref(),
            Some("alsa_output.pci.analog-stereo")
        );

        let bt_sinks = vec![AudioDevice {
            index: 10,
            name: "bluez_output.AA_BB_CC.a2dp-sink".into(),
            description: "Galaxy Buds".into(),
            volume_pct: 80,
            muted: false,
            is_default: true,
            disabled: false,
            is_virtual_role: false,
        }];
        assert_eq!(
            resolve_dsp_target_sink(
                Some("bluez_output.AA_BB_CC.headset-head-unit"),
                None,
                None,
                &bt_sinks
            )
            .as_deref(),
            Some("bluez_output.AA_BB_CC.a2dp-sink")
        );

        let mut bt_modes = BTreeMap::new();
        bt_modes.insert("bluez_output.aa_bb_cc".to_string(), "auto".to_string());
        assert_eq!(
            lookup_bt_preferred_mode("AA:BB:CC", None, &bt_modes, &BTreeMap::new()).as_deref(),
            Some("auto")
        );

        let capture_streams = vec![
            AudioStream {
                index: 1,
                app_name: "pavucontrol".into(),
                app_binary: "pavucontrol".into(),
                media_name: "Peak detect".into(),
                device_index: 1,
                volume_pct: 100,
                muted: false,
                is_comms: false,
                auto_is_comms: false,
                corked: false,
                dont_move: false,
                is_monitor: false,
            },
            AudioStream {
                index: 2,
                app_name: "Discord".into(),
                app_binary: "Discord".into(),
                media_name: "RecordStream".into(),
                device_index: 1,
                volume_pct: 100,
                muted: false,
                is_comms: true,
                auto_is_comms: true,
                corked: true,
                dont_move: false,
                is_monitor: false,
            },
            AudioStream {
                index: 3,
                app_name: "Discord".into(),
                app_binary: "Discord".into(),
                media_name: "ScreenAudioCapture".into(),
                device_index: 99,
                volume_pct: 100,
                muted: false,
                is_comms: true,
                auto_is_comms: true,
                corked: false,
                dont_move: false,
                is_monitor: true,
            },
        ];
        assert!(!has_live_comms_mic_capture(&capture_streams, &[]));
        let discord_capture = vec![AudioStream {
            index: 4,
            app_name: "Discord".into(),
            app_binary: "Discord".into(),
            media_name: "RecordStream".into(),
            device_index: 1,
            volume_pct: 100,
            muted: false,
            is_comms: true,
            auto_is_comms: true,
            corked: false,
            dont_move: false,
            is_monitor: false,
        }];
        assert!(has_live_comms_mic_capture(&discord_capture, &[]));

        let sources_json = r#"[
          {"index": 10, "name": "alsa_output.pci.monitor", "description": "Monitor of Speakers"},
          {"index": 11, "name": "alsa_input.usb-Mic", "description": "USB Mic"}
        ]"#;
        let monitor_ids = collect_monitor_source_indices(sources_json);
        assert!(monitor_ids.contains(&10));
        assert!(!monitor_ids.contains(&11));

        let outputs_json = r#"[
          {
            "index": 50,
            "source": 10,
            "mute": false,
            "corked": false,
            "properties": {"application.name": "OBS", "media.name": "Desktop Audio"}
          },
          {
            "index": 51,
            "source": 11,
            "mute": false,
            "corked": false,
            "properties": {"application.process.binary": "pipewire", "media.name": "Playback Mic: Onboard"}
          },
          {
            "index": 52,
            "source": 11,
            "mute": false,
            "corked": true,
            "properties": {"application.name": "Zen", "media.name": "Audio"}
          }
        ]"#;
        let parsed = parse_pactl_streams_with_monitors_and_overrides(
            outputs_json,
            "source",
            &monitor_ids,
            &BTreeMap::new(),
        );
        assert_eq!(parsed.len(), 2);
        assert!(parsed.iter().any(|s| s.index == 50 && s.is_monitor));
        assert!(parsed.iter().any(|s| s.index == 52 && s.corked));
        assert!(!has_live_comms_mic_capture(&parsed, &[]));
    }

    #[test]
    fn parse_ddcutil_vcp10_handles_hdmi_tv_zero_and_scales_max() {
        assert_eq!(parse_ddcutil_vcp10_brief("VCP 10 C 0 100\n"), None);
        assert_eq!(parse_ddcutil_vcp10_brief("VCP 10 ERR\n"), None);
        assert_eq!(parse_ddcutil_vcp10_brief("VCP 10 C 75 100\n"), Some(75));
        assert_eq!(parse_ddcutil_vcp10_brief("VCP 10 C 128 255\n"), Some(50));
        assert_eq!(parse_ddcutil_vcp10_brief("VCP 10 C 2 100\n"), Some(5));
    }

    #[test]
    fn parse_ddcutil_detect_displays_extracts_numeric_ids() {
        let sample = "\
Display 1
   I2C bus:  /dev/i2c-4
   Monitor:  SAM:Odyssey G6:ABC
Display 2
   I2C bus:  /dev/i2c-5
   Monitor:  LG:TV:XYZ
Invalid display
   I2C bus:  /dev/i2c-6
Display 2
";
        assert_eq!(parse_ddcutil_detect_displays(sample), vec!["1", "2"]);
        assert!(parse_ddcutil_detect_displays("No displays found\n").is_empty());
    }

    #[test]
    fn reconcile_polled_brightness_never_resets_saved_five_pct_to_80() {
        // Unsupported DDC / HDMI TV fallback `(80, false)` must keep user's 5%.
        assert_eq!(
            reconcile_polled_brightness(5, Some(5), false, false, (80, false), Duration::from_secs(300)),
            (5, false, false)
        );
        // Settle window after explicit slider change preserves 5% even if hardware momentarily reads 80%.
        assert_eq!(
            reconcile_polled_brightness(5, Some(5), true, false, (80, true), Duration::from_secs(2)),
            (5, true, false)
        );
        // During startup restore window, stale 80% from waking monitor triggers re-apply of 5%.
        assert_eq!(
            reconcile_polled_brightness(5, Some(5), false, true, (80, true), Duration::from_secs(10)),
            (5, true, true)
        );
        // On desktop DDC monitors after restore window, stale/ignored 80% must not overwrite saved 5%.
        assert_eq!(
            reconcile_polled_brightness(5, Some(5), false, false, (80, true), Duration::from_secs(40)),
            (5, true, false)
        );
        // Without an explicit target, supported hardware brightness is adopted normally.
        assert_eq!(
            reconcile_polled_brightness(80, None, false, false, (65, true), Duration::from_secs(20)),
            (65, true, false)
        );
        // On sysfs laptop backlights outside restore window, hardware key changes are reflected.
        assert_eq!(
            reconcile_polled_brightness(5, Some(5), true, false, (35, true), Duration::from_secs(20)),
            (35, true, false)
        );
    }

    #[test]
    fn wifi_secrets_use_private_0600_passwd_file_and_validate_ssids() {
        assert!(validate_wifi_ssid("Home-5G").is_ok());
        assert!(validate_wifi_ssid("-FlagLike").is_ok());
        assert!(validate_wifi_ssid("").is_err());
        assert!(validate_wifi_ssid(&"a".repeat(33)).is_err());
        assert!(validate_wifi_ssid("bad\nssid").is_err());

        assert!(validate_wifi_password("pass word \"quote\" $hash").is_ok());
        assert!(validate_wifi_password("bad\npass").is_err());
        assert!(validate_wifi_password("bad\0pass").is_err());

        assert_eq!(determine_wifi_key_mgmt("WPA2"), "wpa-psk");
        assert_eq!(determine_wifi_key_mgmt("WPA2 SAE"), "wpa-psk");
        assert_eq!(determine_wifi_key_mgmt("SAE"), "sae");
        assert_eq!(determine_wifi_key_mgmt("WEP"), "none");
        assert_eq!(
            format_nmcli_passwd_line("wpa-psk", "p@ss:123"),
            "802-11-wireless-security.psk:p@ss:123\n"
        );
        assert_eq!(
            format_nmcli_passwd_line("none", "abcde"),
            "802-11-wireless-security.wep-key0:abcde\n"
        );

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("velox_nm_pw_test_{nanos}"));
        let _ = fs::remove_dir_all(&dir);
        let created_path = {
            let ef = EphemeralPasswdFile::create_in(&dir, "wpa-psk", "SuperSecret#WiFi")
                .expect("create ephemeral passwd-file");
            let meta = fs::symlink_metadata(&ef.path).unwrap();
            use std::os::unix::fs::PermissionsExt;
            assert!(!meta.file_type().is_symlink());
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
            assert_eq!(
                fs::read_to_string(&ef.path).unwrap(),
                "802-11-wireless-security.psk:SuperSecret#WiFi\n"
            );
            ef.path.clone()
        };
        assert!(!created_path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn upower_mouse_battery_parser_reads_wireless_dongle_and_bt_mice() {
        let sample = "\
Device: /org/freedesktop/UPower/devices/mouse_hidpp_battery_0
  native-path:          hidpp_battery_0
  model:                PRO X SUPERLIGHT 2
  mouse
    present:             yes
    state:               discharging
    percentage:          74%
Device: /org/freedesktop/UPower/devices/keyboard_hid_dev
  native-path:          hid-001122334455-battery
  model:                Wireless Keyboard
  keyboard
    percentage:          88%
Device: /org/freedesktop/UPower/devices/battery_BAT0
  native-path:          BAT0
  battery
    percentage:          55%
";
        let mice = parse_upower_mouse_batteries(sample);
        assert_eq!(mice.len(), 1);
        assert_eq!(mice[0].model, "PRO X SUPERLIGHT 2");
        assert_eq!(mice[0].pct, 74);
        assert!(!mice[0].charging);
    }
}
