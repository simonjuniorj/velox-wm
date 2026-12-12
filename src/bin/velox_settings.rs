use std::time::{Duration, Instant};

use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopSignal,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
        protocols::xdg::shell::client::xdg_toplevel::ResizeEdge,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{BTN_LEFT, BTN_RIGHT, PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};
use xkbcommon::xkb;

use velox_wm::{
    apps::{
        AppCategory, AppLibraryStore, AppOverrideEntry, CustomAppEntry, CustomCategoryRule,
        DesktopApp, desktop_dirs_signature, executable_exists, generate_custom_id, parse_exec_args,
        scan_desktop_apps, scan_desktop_apps_including_hidden, trim_icon_cache,
    },
    config::{
        ACCENT_PRESETS, Config, DisplaySleepMode, DisplayTelemetry, DynamicBrightnessMode,
        LayoutMode, LockScreenMode, MultiMonitorTaskbarMode, OutputTelemetry, PanelPosition,
        SHORTCUT_CATALOG, SUPPORTED_FILES_APPS, ShelfStyle, TaskbarAppAlignment,
        TaskbarAppTileStyle, TaskbarExpansionMode, VrrMode, WALLPAPER_PRESETS, WorkspaceTelemetry,
        canonical_audio_device_key, format_shortcut_combo, quick_tile_label,
    },
    font::{UiPainter, fill_circle, fill_rounded_rect, stroke_rounded_rect},
    keyboard::{layout_display_name, polish_programmer_altgr_char, system_xkb_catalog},
    mem_cache::trim_process_heaps,
    notifications::{
        clear_persisted_notification_history, load_notification_store,
        notification_store_modified_nanos, normalize_app_key, NotificationHistoryEntry,
        ORGANIZER_SILENCEABLE_CATEGORIES,
    },
    system_ctrl::{
        AudioDevice, BtPairingPromptKind, SysCommand, SystemController, SystemSnapshot,
    },
    updates::{send_external_cmd, take_settings_cmd, wrap_release_note_lines, UpdateStatus},
};

const SIDEBAR_W: i32 = 216;
const TITLEBAR_H: i32 = 48;
const WINDOW_RADIUS: i32 = 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Personalize,
    Display,
    Multitasking,
    Audio,
    Notifications,
    NetworkPower,
    AppsStartup,
    Processes,
    MemoryCache,
}

impl SettingsTab {
    const ALL: [SettingsTab; 9] = [
        SettingsTab::Personalize,
        SettingsTab::Display,
        SettingsTab::Multitasking,
        SettingsTab::Audio,
        SettingsTab::Notifications,
        SettingsTab::NetworkPower,
        SettingsTab::AppsStartup,
        SettingsTab::Processes,
        SettingsTab::MemoryCache,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Personalize => "Personalize",
            Self::Display => "Display & Speed",
            Self::Multitasking => "Multitasking & Keys",
            Self::Audio => "Audio & Roles",
            Self::Notifications => "Notifications",
            Self::NetworkPower => "Network & Power",
            Self::AppsStartup => "Apps & Startup",
            Self::Processes => "Processes",
            Self::MemoryCache => "RAM & Cache",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Personalize => "Theme, wallpaper, shelf style",
            Self::Display => "Refresh Hz & zero-blink sync",
            Self::Multitasking => "Tiling, dimming & shortcuts",
            Self::Audio => "Audiophile DSP, EQ & roles",
            Self::Notifications => "Organizer, AI recaps & apps",
            Self::NetworkPower => "Wi-Fi, Bluetooth & brightness",
            Self::AppsStartup => "Default apps & autostart",
            Self::Processes => "Active background apps",
            Self::MemoryCache => "RAM cleaner & launch cache",
        }
    }

    fn from_arg(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "personalize" | "appearance" | "theme" => Some(Self::Personalize),
            "display" | "monitor" => Some(Self::Display),
            "multitasking" | "windows" | "keys" => Some(Self::Multitasking),
            "audio" | "dsp" | "sound" => Some(Self::Audio),
            "notifications" | "notif" => Some(Self::Notifications),
            "network" | "power" | "bt" | "wifi" => Some(Self::NetworkPower),
            "apps" | "startup" => Some(Self::AppsStartup),
            "processes" | "procs" => Some(Self::Processes),
            "memory" | "ram" | "cache" => Some(Self::MemoryCache),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HitRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl HitRect {
    fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    fn contains(self, px: i32, py: i32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SliderTarget {
    CornerRadius,
    BorderWidth,
    PanelHeight,
    PanelOpacity,
    AnimationSpeed,
    WindowGap,
    MasterRatio,
    MinWindowWidth,
    MinWindowHeight,
    MasterOutVolume,
    MasterInVolume,
    SinkVolume { index: u32 },
    SourceVolume { index: u32 },
    Brightness,
    DynamicContrastStrength,
    DynamicBlackFloor,
    DynamicVisibilityBoost,
    IdleDimLevel,
    MouseSensitivity,
    MouseJumpThresholdPx,
    UnfocusedDimOpacity,
    UnfocusedWindowAlpha,
    RamThresholdPct,
    StreamVolume { index: u32 },
    CaptureStreamVolume { index: u32 },
    DspPreampDb,
    DspSubsonicHz,
    DspDynBassDb,
    DspDynBassFreq,
    DspDynBassPunch,
    DspMudCutDb,
    DspVocalPresDb,
    DspClearTrebleDb,
    DspTrebleFreq,
    DspAirShimmerDb,
    DspDeEssAmount,
    DspDynVolAmount,
    DspDynVolTarget,
    DspDynVolMaxBoost,
    DspNormalizeStrength,
    DspPowerUtilization,
    DspStereoWidth,
    DspCrossfeed,
    DspChannelBalance,
    DspTubeWarmth,
    DspLimiterCeiling,
    DspLimiterRelease,
    DspSpatialIntensity,
    DspSubBassDepth,
    DspEqBand { band: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppTextField {
    LibSearch,
    EditName,
    EditComment,
    EditExec,
    EditKeywords,
    EditCustomCategory,
    EditBadgeHex,
    NewAppName,
    NewAppComment,
    NewAppExec,
    NewAppCustomCategory,
    NewAppKeywords,
    NewRuleCategory,
    NewRuleKeywords,
    KbLayoutSearch,
    DspDeviceSearch,
    BtPinInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioStudioSubTab {
    AllOverview,
    RebassStage,
    DeviceLibrary,
    EqRouting,
}

impl AudioStudioSubTab {
    const ALL: [AudioStudioSubTab; 4] = [
        AudioStudioSubTab::AllOverview,
        AudioStudioSubTab::RebassStage,
        AudioStudioSubTab::DeviceLibrary,
        AudioStudioSubTab::EqRouting,
    ];

    fn label(self) -> &'static str {
        match self {
            AudioStudioSubTab::AllOverview => "All Controls",
            AudioStudioSubTab::RebassStage => "Rebass & 3D Stage",
            AudioStudioSubTab::DeviceLibrary => "Device Library",
            AudioStudioSubTab::EqRouting => "10-Band EQ & Routing",
        }
    }
}

#[derive(Debug, Clone)]
enum HitAction {
    WindowMinimize,
    WindowMaximizeToggle,
    WindowClose,
    SelectTab(SettingsTab),
    ResetDefaults,
    SetAccent(String),
    SetWallpaperPreset(String),
    ToggleCustomWallpaper,
    SetPanelPos(PanelPosition),
    SetShelfStyle(ShelfStyle),
    ToggleDynamicClassicOnExpand,
    SetInitialVisibleWorkspaces(usize),
    SetTaskbarAppAlignment(TaskbarAppAlignment),
    SetTaskbarExpansionMode(TaskbarExpansionMode),
    SetTaskbarAppTileStyle(TaskbarAppTileStyle),
    SetMultiMonitorTaskbar(MultiMonitorTaskbarMode),
    ToggleTaskbarPerMonitorWindows,
    ToggleTaskbarSingleTray,
    ToggleTaskbarDynamicWidth,
    ToggleAltTabMonitorOnly,
    SelectMonitor(String),
    RequestMonitorRes { name: String, width: i32, height: i32 },
    RequestRefreshHz { name: String, hz: u32 },
    SetMonitorScale { name: String, scale: f32 },
    SetPrimaryMonitor(String),
    RequestVrrMode { name: String, mode: VrrMode },
    ConfirmDisplayModal,
    CancelRevertDisplayModal,
    ToggleConfirmBeforeDisplay,
    ToggleSeamlessRefreshOverlay,
    ToggleShowRefreshOverlay,
    ToggleVideoBatterySaver,
    ToggleLowLatencyMode,
    SetIdleRefreshHz(u32),
    ToggleBatterySaverModeset,
    SetIdleDimSecs(u32),
    SetIdleSleepSecs(u32),
    ToggleIdleSleepMode,
    ToggleIdleInhibitVideo,
    SetDynamicBrightnessMode(DynamicBrightnessMode),
    ToggleDynamicBacklightSync,
    ToggleDynamicBrightnessInGames,
    ToggleVaBurnInGuard,
    ToggleLockOnSleep,
    ToggleLockScreenMode,
    LockScreenNow,
    ToggleAnimations,
    SetLayoutMode(LayoutMode),
    ToggleAutoTile,
    ToggleEdgeSnap,
    ToggleFocusFollowsMouse,
    ToggleGamePointerLock,
    SetMouseAccelEnabled(bool),
    ToggleMouseRawInput,
    ToggleMouseAntiJump,
    ToggleLockFullscreenTaskbar,
    ToggleDimUnfocused,
    ToggleDimExcludeFullscreen,
    ToggleFreezeHidden,
    ToggleWindowsShortcuts,
    ToggleAutoCleanRam,
    ToggleAppPrewarm,
    CleanRamCache { deep_kernel: bool },
    ToggleAutoRouteAudio,
    ToggleVirtualRoleDevices,
    TogglePreventClipping,
    ToggleDspEnabled,
    ToggleDspApplyComms,
    ToggleDspAutoHeadroom,
    ToggleDspDynBass,
    ToggleDspClarity,
    ToggleDspDynVol,
    ToggleDspNormalize,
    ToggleDspBandPeakGuard,
    ToggleDspMembraneGuard,
    SetDspSplCap(u8),
    ToggleDspLimiter,
    ToggleDspSoftClip,
    SelectDspPreset(velox_dsp::DspPreset),
    SetDspDeviceBrand(String),
    SetDspDevicePage(usize),
    ClearDspDeviceSearch,
    SelectAcousticDeviceProfile(String),
    SetAudioSubTab(AudioStudioSubTab),
    SaveProfileTuning,
    RequestRevertProfileTuning,
    ConfirmRevertProfileTuning { to_factory: bool },
    CancelRevertProfileTuning,
    MaximizeMoboDac,
    SetDspQuantum(u32),
    SetDspSampleRate(u32),
    ResetDspEqFlat,
    SetSpatialChannels(u8),
    SetSpatialMode(velox_dsp::SpatialMode),
    ToggleOutMute(String),
    ToggleInMute(String),
    SetDefaultOut(String),
    SetDefaultIn(String),
    ToggleAudioDisabled { is_input: bool, name: String, disabled: bool },
    SetCommsRole(String),
    SetMediaRole(String),
    SetCommsInRole(String),
    SetMediaInRole(String),
    ClearRoles,
    SetAppAudioRoleOverride { app_key: String, role: Option<String> },
    ApplyBluetoothAudioMode { mac: String, name: String, mode: String },
    ToggleStreamMute { is_input: bool, index: u32 },
    CycleStreamDevice { is_input: bool, index: u32 },
    ToggleWifi,
    ToggleBluetooth,
    ScanBluetooth,
    ConnectBluetooth(String),
    DisconnectBluetooth(String),
    ForgetBluetooth(String),
    RespondBtPairing { prompt_id: u64, accepted: bool, use_input: bool },
    SubmitBtPinCode { prompt_id: u64, pin: String },
    SetPowerProfile(String),
    SetTerminal(String),
    SetBrowser(String),
    SetFiles(String),
    SetLauncher(String),
    ToggleAutoTerminalLogin,
    ToggleAutostart(String),
    ToggleDnd,
    ToggleNotifSnooze,
    ToggleHideSilentStatusBar,
    ToggleNotifCooldown,
    ToggleNotifOrganizer,
    ToggleOrganizerSilenceCat(String),
    ToggleNotifSummaries,
    ToggleNotifHistory,
    ClearNotifHistory,
    TogglePriorityConversation(String),
    ToggleAppNotifDisabled(String),
    ToggleAppNotifSilent(String),
    FocusTextField(AppTextField),
    AppLibFilterCategory(AppCategory),
    AppLibSearchAllCategories,
    ClearAppLibSearch,
    SelectAppForEdit(String),
    EditSetCategory(AppCategory),
    EditSetBadgeColor([u8; 3]),
    EditToggleTerminal,
    EditToggleHidden,
    EditCycleGameOverride,
    SaveAppEdit,
    ResetAppOverride,
    DeleteCustomApp(String),
    ToggleNewAppForm,
    NewAppSetCategory(AppCategory),
    NewAppToggleTerminal,
    CreateCustomApp,
    ToggleNewRuleForm,
    NewRuleSetBuiltinCat(Option<AppCategory>),
    CreateCategoryRule,
    DeleteCategoryRule(usize),
    RescanAppLibraryNow,
    ToggleCheckGithubUpdates,
    CheckUpdatesNow,
    DownloadUpdateOnly,
    DownloadAndInstallUpdate,
    OpenGitHubReleasesPage,
    OpenVeloxWebPage,
    SeamlessReloadWm,
    ToggleShowSystemProcs,
    KillProcess { pids: Vec<u32>, force: bool },
    RefreshSnapshot,
    MoveTaskbarTile { tile: String, delta: isize },
    ToggleTaskbarTile(String),
    ResetTaskbarTiles,
    MoveQuickPanelTile { tile: String, delta: isize },
    ToggleMinimalViewConfig,
    SetKbLayout(String),
    SetKbVariant(String),
    SetKbOptions(String),
    ToggleExtraKbLayout(String),
    CycleKbLayoutNow,
    StepKbLayoutPage(isize),
    ClearKbLayoutSearch,
    StartCaptureShortcut(String),
    ResetShortcut(String),
    ResetAllShortcuts,
    OpenAppCtxMenu { app_id: String, x: i32, y: i32 },
    CloseAppCtxMenu,
    AppCtxSelectForEdit(String),
    AppCtxLaunch(String),
    AppCtxToggleTerminal(String),
    AppCtxCycleGame(String),
    AppCtxToggleHidden(String),
    SliderTrack { target: SliderTarget, rect: HitRect },
}

#[derive(Debug, Clone)]
struct HitRegion {
    rect: HitRect,
    action: HitAction,
}

fn open_trusted_https_url(url: &str) {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://github.com/")
        || trimmed.starts_with("https://simonjuniorj.github.io/"))
    {
        return;
    }
    let _ = std::process::Command::new("xdg-open")
        .arg(trimmed)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

fn slider_ratio(px: i32, rect: HitRect) -> f32 {
    if rect.w <= 1 {
        return 0.0;
    }
    ((px - rect.x) as f32 / rect.w as f32).clamp(0.0, 1.0)
}

fn rgba_to_argb8888(rgba: &[u8], dst: &mut [u8]) {
    for (src_px, dst_px) in rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        dst_px.copy_from_slice(&[src_px[2], src_px[1], src_px[0], src_px[3]]);
    }
}

fn format_mode_mhz(mhz: i32) -> String {
    if mhz <= 0 {
        return "Auto".to_string();
    }
    let whole = mhz / 1000;
    let frac = (mhz % 1000) / 10;
    if frac == 0 {
        format!("{whole} Hz")
    } else {
        format!("{whole}.{frac:02} Hz")
    }
}

#[derive(Debug, Clone)]
struct DisplayConfirmModal {
    monitor_name: String,
    pending_width: i32,
    pending_height: i32,
    prev_width: i32,
    prev_height: i32,
    pending_hz: u32,
    prev_hz: u32,
    pending_vrr: VrrMode,
    prev_vrr: VrrMode,
}

struct SettingsApp {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    loop_signal: LoopSignal,

    pool: SlotPool,
    window: Window,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    seat: Option<wl_seat::WlSeat>,
    xkb_context: xkb::Context,
    xkb_state: Option<xkb::State>,

    width: u32,
    height: u32,
    scale: i32,
    configured: bool,
    maximized: bool,
    needs_redraw: bool,
    frame_pending: bool,
    drawing_content: bool,

    pointer_x: i32,
    pointer_y: i32,
    hovered_idx: Option<usize>,
    active_drag: Option<(SliderTarget, HitRect)>,
    last_slider_ipc: Instant,
    last_slider_quantized: Option<(SliderTarget, i32)>,
    scroll_y: i32,
    max_scroll_y: i32,

    active_tab: SettingsTab,
    config: Config,
    desktop_apps: Vec<DesktopApp>,
    app_store: AppLibraryStore,
    active_text_field: Option<AppTextField>,
    kb_search_query: String,
    kb_layout_page: usize,
    dsp_device_query: String,
    dsp_device_brand: String,
    dsp_device_page: usize,
    bt_pin_draft: String,
    last_bt_pairing_prompt_id: u64,
    last_device_restore_seq: u64,
    capturing_shortcut_id: Option<String>,
    capturing_pending_super: bool,
    audio_subtab: AudioStudioSubTab,
    confirm_revert_profile: bool,
    dsp_shm: Option<velox_dsp::ShmMapping>,
    live_telem: velox_dsp::DspLiveTelemetry,
    last_shm_active_frames: u64,
    last_shm_frame_at: Instant,
    ui_out_peak_l_db: f32,
    ui_out_peak_r_db: f32,
    ui_band_level_db: [f32; 4],
    ui_band_gr_db: [f32; 4],
    ui_limiter_gr_db: f32,
    ui_dyn_bass_db: f32,
    ui_power_pct: f32,
    ui_membrane_pct: f32,
    app_filter_query: String,
    app_filter_category: AppCategory,
    selected_app_id: Option<String>,
    edit_name: String,
    edit_comment: String,
    edit_exec: String,
    edit_keywords: String,
    edit_custom_cat: String,
    edit_badge_hex: String,
    edit_badge_color: [u8; 3],
    edit_category: AppCategory,
    edit_terminal: bool,
    edit_hidden: bool,
    edit_game_override: Option<bool>,
    show_new_app_form: bool,
    new_app_name: String,
    new_app_comment: String,
    new_app_exec: String,
    new_app_custom_cat: String,
    new_app_keywords: String,
    new_app_category: AppCategory,
    new_app_terminal: bool,
    show_new_rule_form: bool,
    new_rule_category: String,
    new_rule_keywords: String,
    new_rule_builtin: Option<AppCategory>,
    notif_history: Vec<NotificationHistoryEntry>,
    notif_seen_apps: Vec<String>,
    display_telemetry: DisplayTelemetry,
    workspace_telemetry: WorkspaceTelemetry,
    update_status: UpdateStatus,
    selected_monitor: Option<String>,
    display_modal: Option<DisplayConfirmModal>,
    sys_ctrl: SystemController,
    snapshot: SystemSnapshot,
    painter: UiPainter,
    rgba_buf: Vec<u8>,
    hit_regions: Vec<HitRegion>,
    app_row_rects: Vec<(HitRect, String)>,
    app_ctx_menu: Option<(String, i32, i32)>,
    last_saved_at: Option<Instant>,
    telemetry_mtime_nanos: u128,
    workspace_tel_mtime_nanos: u128,
    update_status_mtime_nanos: u128,
    notif_store_mtime_nanos: u128,
    config_mtime_nanos: u128,
    apps_dir_sig: String,
    last_apps_dir_check: Instant,
    last_mem_trim_at: Instant,
    status_note: String,
    dirty_config: bool,
}

impl SettingsApp {
    fn select_app_for_edit(&mut self, id: &str) {
        if let Some(app) = self.desktop_apps.iter().find(|a| a.id == id).cloned() {
            self.selected_app_id = Some(app.id.clone());
            self.edit_name = app.name;
            self.edit_comment = app.comment;
            self.edit_exec = app.exec_args.join(" ");
            self.edit_keywords = app.keywords.join(", ");
            self.edit_custom_cat = app.custom_category.unwrap_or_default();
            self.edit_badge_color = app.badge_color;
            self.edit_badge_hex = format!(
                "#{:02X}{:02X}{:02X}",
                app.badge_color[0], app.badge_color[1], app.badge_color[2]
            );
            self.edit_category = app.category;
            self.edit_terminal = app.terminal;
            self.edit_hidden = app.hidden;
            self.edit_game_override = app.is_game_override;
        }
    }

    fn reload_app_library(&mut self, note: &str) {
        self.desktop_apps = scan_desktop_apps_including_hidden();
        if let Some(ref sel) = self.selected_app_id.clone() {
            self.select_app_for_edit(sel);
        } else if let Some(first) = self.desktop_apps.first() {
            let id = first.id.clone();
            self.select_app_for_edit(&id);
        }
        self.status_note = note.to_string();
        self.needs_redraw = true;
    }

    fn text_field_mut(&mut self, field: AppTextField) -> &mut String {
        match field {
            AppTextField::LibSearch => &mut self.app_filter_query,
            AppTextField::EditName => &mut self.edit_name,
            AppTextField::EditComment => &mut self.edit_comment,
            AppTextField::EditExec => &mut self.edit_exec,
            AppTextField::EditKeywords => &mut self.edit_keywords,
            AppTextField::EditCustomCategory => &mut self.edit_custom_cat,
            AppTextField::EditBadgeHex => &mut self.edit_badge_hex,
            AppTextField::NewAppName => &mut self.new_app_name,
            AppTextField::NewAppComment => &mut self.new_app_comment,
            AppTextField::NewAppExec => &mut self.new_app_exec,
            AppTextField::NewAppCustomCategory => &mut self.new_app_custom_cat,
            AppTextField::NewAppKeywords => &mut self.new_app_keywords,
            AppTextField::NewRuleCategory => &mut self.new_rule_category,
            AppTextField::NewRuleKeywords => &mut self.new_rule_keywords,
            AppTextField::KbLayoutSearch => &mut self.kb_search_query,
            AppTextField::DspDeviceSearch => &mut self.dsp_device_query,
            AppTextField::BtPinInput => &mut self.bt_pin_draft,
        }
    }

    fn draw_text_input(
        &mut self,
        x: i32,
        y: i32,
        w_box: i32,
        label: &str,
        value: &str,
        placeholder: &str,
        field: AppTextField,
    ) {
        if self.drawing_content && !self.is_y_visible(y, 50) {
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;
        let accent = self.config.accent_rgb();
        let focused = self.active_text_field == Some(field);
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            x,
            y,
            w_box,
            label,
            11.0,
            [168, 186, 218, 240],
        );
        let box_y = y + 17;
        let rect = HitRect::new(x, box_y, w_box, 30);
        fill_rounded_rect(&mut self.rgba_buf, w, h, rect.x, rect.y, rect.w, rect.h, 7, [13, 18, 32, 244]);
        stroke_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            7,
            1,
            if focused {
                [accent[0], accent[1], accent[2], 235]
            } else {
                [56, 72, 108, 175]
            },
        );
        let display = if value.is_empty() && !focused {
            placeholder.to_string()
        } else if focused {
            format!("{value}_")
        } else {
            value.to_string()
        };
        let col = if value.is_empty() && !focused {
            [120, 134, 166, 220]
        } else {
            [240, 246, 255, 255]
        };
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            rect.x + 10,
            rect.y + 8,
            rect.w - 20,
            &display,
            12.0,
            col,
        );
        self.hit_regions.push(HitRegion {
            rect,
            action: HitAction::FocusTextField(field),
        });
    }

    fn remember_current_device_audio_state(&mut self, bt_mode: Option<&str>) {
        let hw_sink = self.snapshot.effective_hardware_output_sink_name();
        if hw_sink.is_empty() {
            return;
        }
        let (vol, muted) = self.snapshot.default_output_vol();
        let eff_vol = self.config.saved_volume_pct.or(Some(vol));
        let eff_muted = self.config.saved_muted.or(Some(muted));
        let resolved_bt_mode = bt_mode.map(str::to_string).or_else(|| {
            let key = canonical_audio_device_key(&hw_sink);
            self.snapshot
                .bt_audio_devices
                .iter()
                .find(|b| key.contains(&b.mac.replace(':', "_").to_ascii_lowercase()))
                .map(|b| b.active_mode.clone())
        });
        self.config.record_recent_output_device(&hw_sink);
        self.config.remember_device_audio_state(
            &hw_sink,
            eff_vol,
            eff_muted,
            resolved_bt_mode.as_deref(),
        );
    }

    fn save_config(&mut self, note: &str) {
        if self.config.save() {
            self.last_saved_at = Some(Instant::now());
            self.config_mtime_nanos = Config::config_modified_nanos();
            self.status_note = format!("Saved • {note} (live applied)");
        } else {
            self.status_note = "Failed to save ~/.config/velox-wm/config.toml".to_string();
        }
        self.dirty_config = false;
        self.needs_redraw = true;
    }

    fn selected_output(&self) -> Option<OutputTelemetry> {
        if let Some(ref sel) = self.selected_monitor {
            if let Some(found) = self.display_telemetry.outputs.iter().find(|o| o.name == *sel) {
                return Some(found.clone());
            }
        }
        self.display_telemetry
            .outputs
            .iter()
            .find(|o| o.primary)
            .or_else(|| self.display_telemetry.outputs.first())
            .cloned()
    }

    fn is_primary_or_only_monitor(&self, name: &str) -> bool {
        self.display_telemetry.outputs.len() <= 1
            || self
                .display_telemetry
                .outputs
                .iter()
                .any(|o| o.name == name && o.primary)
    }

    fn effective_monitor_settings(&self, out: &OutputTelemetry) -> (i32, i32, u32, f32, VrrMode) {
        let mon_cfg = self.config.monitor_cfg(&out.name);
        let (w, h) = mon_cfg
            .filter(|m| m.width > 0 && m.height > 0)
            .map(|m| (m.width, m.height))
            .unwrap_or((out.width, out.height));
        let hz = mon_cfg
            .filter(|m| m.refresh_hz > 0)
            .map(|m| m.refresh_hz)
            .unwrap_or_else(|| {
                if self.is_primary_or_only_monitor(&out.name) {
                    self.config.output_refresh_hz
                } else {
                    0
                }
            });
        let scale = mon_cfg
            .filter(|m| (0.75..=3.0).contains(&m.scale))
            .map(|m| m.scale)
            .unwrap_or_else(|| {
                if out.scale_x100 >= 75 {
                    out.scale_x100 as f32 / 100.0
                } else {
                    1.0
                }
            });
        let vrr = mon_cfg
            .and_then(|m| m.vrr_mode)
            .unwrap_or(self.config.vrr_mode);
        (w, h, hz, scale, vrr)
    }

    fn apply_display_change(&mut self, change: DisplayConfirmModal) {
        let sync_global = change.monitor_name.is_empty()
            || self.is_primary_or_only_monitor(&change.monitor_name);
        let compat_hz = if !change.monitor_name.is_empty()
            && change.pending_width > 0
            && change.pending_height > 0
            && change.pending_hz > 0
        {
            self.display_telemetry
                .outputs
                .iter()
                .find(|o| o.name == change.monitor_name)
                .and_then(|o| {
                    o.resolution_modes
                        .iter()
                        .find(|r| r.width == change.pending_width && r.height == change.pending_height)
                })
                .map(|r| {
                    if r.hz.contains(&change.pending_hz) {
                        change.pending_hz
                    } else {
                        0
                    }
                })
                .unwrap_or(change.pending_hz)
        } else {
            change.pending_hz
        };
        if !change.monitor_name.is_empty() {
            let mon = self.config.monitor_cfg_mut(&change.monitor_name);
            if change.pending_width > 0 && change.pending_height > 0 {
                mon.width = change.pending_width;
                mon.height = change.pending_height;
            }
            mon.refresh_hz = compat_hz;
            mon.vrr_mode = Some(change.pending_vrr);
        }
        if sync_global {
            self.config.output_refresh_hz = compat_hz;
            self.config.vrr_mode = change.pending_vrr;
        }
        let hz_txt = if compat_hz == 0 {
            "Auto Max".to_string()
        } else {
            format!("{compat_hz} Hz")
        };
        let label = if change.monitor_name.is_empty() {
            "Display".to_string()
        } else {
            change.monitor_name
        };
        let res_txt = if change.pending_width > 0 && change.pending_height > 0 {
            format!(" {}x{}", change.pending_width, change.pending_height)
        } else {
            String::new()
        };
        self.save_config(&format!(
            "{label}{res_txt} @ {hz_txt} ({})",
            change.pending_vrr.short_label()
        ));
    }

    fn request_or_apply_display(&mut self, change: DisplayConfirmModal) {
        if !self.config.confirm_before_display_apply {
            self.apply_display_change(change);
            return;
        }
        self.display_modal = Some(change);
        self.needs_redraw = true;
    }

    fn is_y_visible(&self, y: i32, elem_h: i32) -> bool {
        let bottom = self.height as i32;
        y + elem_h > TITLEBAR_H && y < bottom
    }

    fn present_if_needed(&mut self, qh: &QueueHandle<Self>) {
        if self.needs_redraw && !self.frame_pending && self.configured {
            self.render_ui(qh);
        }
    }

    /// Reads 60 Hz LADSPA shared-memory telemetry directly (zero IPC wait) and smoothly decays
    /// output/band meters to silent rest whenever PipeWire suspends the DSP node on pause/stop.
    fn poll_live_dsp_telemetry(&mut self) -> (bool, bool) {
        if !self.config.audio_dsp_enabled || !self.snapshot.dsp_active {
            let mut silent =
                velox_dsp::DspLiveTelemetry::silent(self.config.effective_dsp_sample_rate());
            silent.clipped_peaks_saved = self.live_telem.clipped_peaks_saved;
            self.live_telem = silent;
            let mut changed = false;
            let snap_decay = |cur: &mut f32, rest: f32, eps: f32| -> bool {
                if (*cur - rest).abs() <= eps {
                    let was = (*cur - rest).abs() > 1e-6;
                    *cur = rest;
                    was
                } else {
                    *cur += (rest - *cur) * 0.36;
                    true
                }
            };
            changed |= snap_decay(&mut self.ui_out_peak_l_db, -96.0, 0.25);
            changed |= snap_decay(&mut self.ui_out_peak_r_db, -96.0, 0.25);
            for k in 0..4 {
                changed |= snap_decay(&mut self.ui_band_level_db[k], -96.0, 0.25);
                changed |= snap_decay(&mut self.ui_band_gr_db[k], 0.0, 0.05);
            }
            changed |= snap_decay(&mut self.ui_limiter_gr_db, 0.0, 0.05);
            changed |= snap_decay(&mut self.ui_dyn_bass_db, 0.0, 0.05);
            changed |= snap_decay(&mut self.ui_power_pct, 100.0, 0.25);
            changed |= snap_decay(&mut self.ui_membrane_pct, 0.0, 0.25);
            let still_moving = (self.ui_out_peak_l_db - (-96.0)).abs() > 0.25
                || self.ui_band_level_db.iter().any(|&v| v > -95.75);
            return (changed, still_moving);
        }

        if self.dsp_shm.is_none() {
            self.dsp_shm = velox_dsp::ShmMapping::open_or_create_default();
        }
        let raw = self
            .dsp_shm
            .as_ref()
            .map(|shm| shm.as_ref().read_telemetry())
            .unwrap_or(self.snapshot.dsp_telemetry);

        let now = Instant::now();
        let mut target = raw;
        let active_now = if raw.active_frames != self.last_shm_active_frames {
            self.last_shm_active_frames = raw.active_frames;
            self.last_shm_frame_at = now;
            true
        } else if now.duration_since(self.last_shm_frame_at) >= Duration::from_millis(90) {
            let mut silent = velox_dsp::DspLiveTelemetry::silent(raw.sample_rate_hz);
            silent.seq = raw.seq;
            silent.active_frames = raw.active_frames;
            silent.clipped_peaks_saved = raw.clipped_peaks_saved;
            target = silent;
            false
        } else {
            return (false, true);
        };

        self.live_telem = target;
        let follow = |cur: &mut f32, tgt: f32, atk: f32, rel: f32, eps: f32| -> bool {
            let diff = tgt - *cur;
            if diff.abs() <= eps {
                let changed = diff.abs() > 1e-6;
                *cur = tgt;
                changed
            } else {
                let a = if diff > 0.0 { atk } else { rel };
                *cur += diff * a;
                true
            }
        };

        let mut redraw = false;
        redraw |= follow(&mut self.ui_out_peak_l_db, target.out_peak_l_db, 0.88, 0.34, 0.20);
        redraw |= follow(&mut self.ui_out_peak_r_db, target.out_peak_r_db, 0.88, 0.34, 0.20);
        for k in 0..4 {
            redraw |= follow(
                &mut self.ui_band_level_db[k],
                target.band_level_db[k],
                0.88,
                0.32,
                0.20,
            );
            redraw |= follow(&mut self.ui_band_gr_db[k], target.band_gr_db[k], 0.35, 0.65, 0.04);
        }
        redraw |= follow(&mut self.ui_limiter_gr_db, target.limiter_gr_db, 0.35, 0.65, 0.04);
        redraw |= follow(&mut self.ui_dyn_bass_db, target.dyn_bass_active_db, 0.50, 0.34, 0.04);
        redraw |= follow(
            &mut self.ui_power_pct,
            target.active_power_pct.max(100.0),
            0.50,
            0.34,
            0.25,
        );
        redraw |= follow(&mut self.ui_membrane_pct, target.membrane_load_pct, 0.60, 0.34, 0.25);

        let keep_fast = active_now
            || self.ui_out_peak_l_db > -95.5
            || self.ui_out_peak_r_db > -95.5
            || self.ui_band_level_db.iter().any(|&v| v > -95.5)
            || self.ui_membrane_pct > 0.25;
        (redraw, keep_fast)
    }

    fn push_live_dsp_to_shm(&mut self) {
        if self.dsp_shm.is_none() {
            self.dsp_shm = velox_dsp::ShmMapping::open_or_create_default();
        }
        if let Some(ref shm) = self.dsp_shm {
            shm.as_ref().write_params(&self.config.to_dsp_params());
        }
    }

    fn apply_slider_at(&mut self, target: SliderTarget, rect: HitRect, px: i32, persist: bool) {
        let t = slider_ratio(px, rect);
        let max_vol = self.config.max_hardware_volume_pct() as f32;
        let qval = match target {
            SliderTarget::CornerRadius => (t * 24.0).round() as i32,
            SliderTarget::BorderWidth => (t * 6.0).round() as i32,
            SliderTarget::PanelHeight => 34 + (t * 30.0).round() as i32,
            SliderTarget::PanelOpacity => (140.0 + t * 115.0).round().clamp(140.0, 255.0) as i32,
            SliderTarget::AnimationSpeed => ((0.10 + t * 0.55).clamp(0.10, 0.65) * 100.0).round() as i32,
            SliderTarget::WindowGap => (t * 28.0).round() as i32,
            SliderTarget::MasterRatio => ((0.35 + t * 0.40).clamp(0.35, 0.75) * 100.0).round() as i32,
            SliderTarget::MinWindowWidth => (160.0 + t * 740.0).round().clamp(160.0, 900.0) as i32,
            SliderTarget::MinWindowHeight => (120.0 + t * 580.0).round().clamp(120.0, 700.0) as i32,
            SliderTarget::MasterOutVolume
            | SliderTarget::MasterInVolume
            | SliderTarget::SinkVolume { .. }
            | SliderTarget::SourceVolume { .. }
            | SliderTarget::StreamVolume { .. }
            | SliderTarget::CaptureStreamVolume { .. } => (t * max_vol).round().clamp(0.0, max_vol) as i32,
            SliderTarget::Brightness => (5.0 + t * 95.0).round().clamp(5.0, 100.0) as i32,
            SliderTarget::DynamicContrastStrength
            | SliderTarget::DynamicBlackFloor
            | SliderTarget::DynamicVisibilityBoost => (t * 100.0).round().clamp(0.0, 100.0) as i32,
            SliderTarget::IdleDimLevel => (40.0 + t * 54.0).round().clamp(40.0, 94.0) as i32,
            SliderTarget::MouseSensitivity => (-100.0 + t * 200.0).round().clamp(-100.0, 100.0) as i32,
            SliderTarget::MouseJumpThresholdPx => (60.0 + t * 340.0).round().clamp(60.0, 400.0) as i32,
            SliderTarget::UnfocusedDimOpacity => ((t * 0.60).clamp(0.0, 0.60) * 100.0).round() as i32,
            SliderTarget::UnfocusedWindowAlpha => {
                ((0.65 + t * 0.35).clamp(0.65, 1.0) * 100.0).round() as i32
            }
            SliderTarget::RamThresholdPct => (55.0 + t * 37.0).round().clamp(55.0, 92.0) as i32,
            SliderTarget::DspPreampDb => (-180.0 + t * 240.0).round().clamp(-180.0, 60.0) as i32,
            SliderTarget::DspSubsonicHz => (t * 180.0).round().clamp(0.0, 180.0) as i32,
            SliderTarget::DspDynBassDb => (t * 140.0).round().clamp(0.0, 140.0) as i32,
            SliderTarget::DspDynBassFreq => (28.0 + t * 112.0).round().clamp(28.0, 140.0) as i32,
            SliderTarget::DspDynBassPunch => (t * 100.0).round().clamp(0.0, 100.0) as i32,
            SliderTarget::DspMudCutDb => (-80.0 + t * 120.0).round().clamp(-80.0, 40.0) as i32,
            SliderTarget::DspVocalPresDb => (-60.0 + t * 140.0).round().clamp(-60.0, 80.0) as i32,
            SliderTarget::DspClearTrebleDb => (-60.0 + t * 180.0).round().clamp(-60.0, 120.0) as i32,
            SliderTarget::DspTrebleFreq => (3800.0 + t * 10200.0).round().clamp(3800.0, 14000.0) as i32,
            SliderTarget::DspAirShimmerDb => (-40.0 + t * 140.0).round().clamp(-40.0, 100.0) as i32,
            SliderTarget::DspDeEssAmount => (t * 100.0).round().clamp(0.0, 100.0) as i32,
            SliderTarget::DspDynVolAmount => (t * 100.0).round().clamp(0.0, 100.0) as i32,
            SliderTarget::DspDynVolTarget => (-240.0 + t * 150.0).round().clamp(-240.0, -90.0) as i32,
            SliderTarget::DspDynVolMaxBoost => (t * 140.0).round().clamp(0.0, 140.0) as i32,
            SliderTarget::DspNormalizeStrength => (t * 100.0).round().clamp(0.0, 100.0) as i32,
            SliderTarget::DspPowerUtilization => (100.0 + t * 100.0).round().clamp(100.0, 200.0) as i32,
            SliderTarget::DspStereoWidth => (50.0 + t * 170.0).round().clamp(50.0, 220.0) as i32,
            SliderTarget::DspCrossfeed => (t * 100.0).round().clamp(0.0, 100.0) as i32,
            SliderTarget::DspChannelBalance => (-50.0 + t * 100.0).round().clamp(-50.0, 50.0) as i32,
            SliderTarget::DspTubeWarmth => (t * 100.0).round().clamp(0.0, 100.0) as i32,
            SliderTarget::DspLimiterCeiling => (-160.0 + t * 159.0).round().clamp(-160.0, -1.0) as i32,
            SliderTarget::DspLimiterRelease => (15.0 + t * 235.0).round().clamp(15.0, 250.0) as i32,
            SliderTarget::DspSpatialIntensity | SliderTarget::DspSubBassDepth => {
                (t * 100.0).round().clamp(0.0, 100.0) as i32
            }
            SliderTarget::DspEqBand { .. } => (-120.0 + t * 240.0).round().clamp(-120.0, 120.0) as i32,
        };
        if !persist && self.last_slider_quantized == Some((target, qval)) {
            return;
        }
        self.confirm_revert_profile = false;
        self.last_slider_quantized = Some((target, qval));
        let send_ipc = persist || self.last_slider_ipc.elapsed() >= Duration::from_millis(24);
        if send_ipc {
            self.last_slider_ipc = Instant::now();
        }

        match target {
            SliderTarget::CornerRadius => {
                self.config.corner_radius = qval;
                self.dirty_config = true;
            }
            SliderTarget::BorderWidth => {
                self.config.border_width = qval;
                self.dirty_config = true;
            }
            SliderTarget::PanelHeight => {
                self.config.panel_height = qval;
                self.dirty_config = true;
            }
            SliderTarget::PanelOpacity => {
                self.config.panel_opacity = qval as u8;
                self.dirty_config = true;
            }
            SliderTarget::AnimationSpeed => {
                self.config.animation_speed = qval as f32 / 100.0;
                self.dirty_config = true;
            }
            SliderTarget::WindowGap => {
                self.config.gap_px = qval;
                self.dirty_config = true;
            }
            SliderTarget::MasterRatio => {
                self.config.master_ratio = qval as f32 / 100.0;
                self.dirty_config = true;
            }
            SliderTarget::MinWindowWidth => {
                self.config.min_window_size.0 = qval.clamp(160, 900);
                self.dirty_config = true;
                self.status_note = format!(
                    "Minimum window size {}x{} px (will save)",
                    self.config.min_window_size.0, self.config.min_window_size.1
                );
            }
            SliderTarget::MinWindowHeight => {
                self.config.min_window_size.1 = qval.clamp(120, 700);
                self.dirty_config = true;
                self.status_note = format!(
                    "Minimum window size {}x{} px (will save)",
                    self.config.min_window_size.0, self.config.min_window_size.1
                );
            }
            SliderTarget::MasterOutVolume => {
                let pct = qval as u8;
                let sink = self.snapshot.resolve_sink_target_name("@DEFAULT_SINK@");
                if let Some(s) = self
                    .snapshot
                    .sinks
                    .iter_mut()
                    .find(|d| d.name == sink || d.is_default)
                {
                    s.volume_pct = pct;
                }
                if send_ipc {
                    self.sys_ctrl.send(SysCommand::SetSinkVolume {
                        name: "@DEFAULT_SINK@".to_string(),
                        pct,
                    });
                }
                self.config.saved_volume_pct = Some(pct);
                self.dirty_config = true;
                self.status_note = format!("Output volume {pct}% (will save)");
            }
            SliderTarget::MasterInVolume => {
                let pct = qval as u8;
                let src = if self.snapshot.default_source.is_empty() {
                    "@DEFAULT_SOURCE@".to_string()
                } else {
                    self.snapshot.default_source.clone()
                };
                if let Some(s) = self
                    .snapshot
                    .sources
                    .iter_mut()
                    .find(|d| d.name == src || d.is_default)
                {
                    s.volume_pct = pct;
                }
                if send_ipc {
                    self.sys_ctrl.send(SysCommand::SetSourceVolume { name: src, pct });
                }
                self.config.saved_mic_volume_pct = Some(pct);
                self.dirty_config = true;
                self.status_note = format!("Microphone gain {pct}% (will save)");
            }
            SliderTarget::SinkVolume { index } => {
                let pct = qval as u8;
                if let Some((name, is_default, desc)) = self
                    .snapshot
                    .sinks
                    .iter_mut()
                    .find(|d| d.index == index)
                    .map(|d| {
                        d.volume_pct = pct;
                        (d.name.clone(), d.is_default, d.description.clone())
                    })
                {
                    if send_ipc {
                        self.sys_ctrl.send(SysCommand::SetSinkVolume { name, pct });
                    }
                    if is_default {
                        self.config.saved_volume_pct = Some(pct);
                        self.dirty_config = true;
                    }
                    self.status_note = format!("{desc} volume {pct}%");
                }
            }
            SliderTarget::SourceVolume { index } => {
                let pct = qval as u8;
                if let Some((name, is_default, desc)) = self
                    .snapshot
                    .sources
                    .iter_mut()
                    .find(|d| d.index == index)
                    .map(|d| {
                        d.volume_pct = pct;
                        (d.name.clone(), d.is_default, d.description.clone())
                    })
                {
                    if send_ipc {
                        self.sys_ctrl.send(SysCommand::SetSourceVolume { name, pct });
                    }
                    if is_default {
                        self.config.saved_mic_volume_pct = Some(pct);
                        self.dirty_config = true;
                    }
                    self.status_note = format!("{desc} gain {pct}%");
                }
            }
            SliderTarget::Brightness => {
                let pct = qval as u8;
                self.snapshot.brightness_pct = pct;
                if send_ipc {
                    self.sys_ctrl.send(SysCommand::SetBrightness { pct });
                }
                self.config.saved_brightness_pct = Some(pct);
                self.dirty_config = true;
                self.status_note = format!("Brightness {pct}% (will save)");
            }
            SliderTarget::DynamicContrastStrength => {
                self.config.dynamic_contrast_strength = (qval as f32 / 100.0).clamp(0.0, 1.0);
                self.dirty_config = true;
                self.status_note = format!("Dynamic contrast {qval}%");
            }
            SliderTarget::DynamicBlackFloor => {
                self.config.dynamic_black_floor = (qval as f32 / 100.0).clamp(0.0, 1.0);
                self.dirty_config = true;
                self.status_note = format!("OLED black floor sink {qval}%");
            }
            SliderTarget::DynamicVisibilityBoost => {
                self.config.dynamic_visibility_boost = (qval as f32 / 100.0).clamp(0.0, 1.0);
                self.dirty_config = true;
                self.status_note = format!("Visibility protection {qval}%");
            }
            SliderTarget::IdleDimLevel => {
                self.config.idle_dim_level = (qval as f32 / 100.0).clamp(0.40, 0.94);
                self.dirty_config = true;
                self.status_note = format!("Deep idle dim depth {qval}%");
            }
            SliderTarget::MouseSensitivity => {
                self.config.mouse_sensitivity = (qval as f32 / 100.0).clamp(-1.0, 1.0);
                self.dirty_config = true;
                self.status_note = format!("Mouse speed {:.2} (will save)", self.config.mouse_sensitivity);
            }
            SliderTarget::MouseJumpThresholdPx => {
                self.config.mouse_jump_threshold_px = qval.clamp(60, 400) as u16;
                self.dirty_config = true;
                self.status_note = format!(
                    "Anti-jump spike threshold {} px/pkt (will save)",
                    self.config.mouse_jump_threshold_px
                );
            }
            SliderTarget::UnfocusedDimOpacity => {
                self.config.unfocused_dim_opacity = qval as f32 / 100.0;
                self.dirty_config = true;
                self.status_note = format!("Unfocused dim {qval}%");
            }
            SliderTarget::UnfocusedWindowAlpha => {
                self.config.unfocused_window_opacity = qval as f32 / 100.0;
                self.dirty_config = true;
                self.status_note = format!("Inactive opacity {qval}%");
            }
            SliderTarget::RamThresholdPct => {
                let pct = qval as u8;
                self.config.ram_cache_threshold_pct = pct;
                self.dirty_config = true;
                self.status_note = format!("Auto-clean threshold {pct}%");
            }
            SliderTarget::StreamVolume { index } => {
                let pct = qval as u8;
                if let Some(st) = self.snapshot.sink_inputs.iter_mut().find(|s| s.index == index) {
                    st.volume_pct = pct;
                }
                if send_ipc {
                    self.sys_ctrl.send(SysCommand::SetStreamVolume {
                        is_input: false,
                        index,
                        pct,
                    });
                }
            }
            SliderTarget::CaptureStreamVolume { index } => {
                let pct = qval as u8;
                if let Some(st) = self
                    .snapshot
                    .source_outputs
                    .iter_mut()
                    .find(|s| s.index == index)
                {
                    st.volume_pct = pct;
                }
                if send_ipc {
                    self.sys_ctrl.send(SysCommand::SetStreamVolume {
                        is_input: true,
                        index,
                        pct,
                    });
                }
            }
            SliderTarget::DspPreampDb => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_preamp_db = qval as f32 / 10.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("DSP Preamp {:+.1} dB", self.config.audio_dsp_preamp_db);
            }
            SliderTarget::DspSubsonicHz => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_subsonic_hz = qval as f32;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Subsonic HPF {} Hz", qval);
            }
            SliderTarget::DspDynBassDb => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_dynamic_bass_db = qval as f32 / 10.0;
                self.config.audio_dsp_dynamic_bass_enabled = self.config.audio_dsp_dynamic_bass_db > 0.05;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Dynamic Bass +{:.1} dB", self.config.audio_dsp_dynamic_bass_db);
            }
            SliderTarget::DspDynBassFreq => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_dynamic_bass_enabled = true;
                self.config.audio_dsp_dynamic_bass_freq_hz = qval as f32;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Dynamic Bass frequency {} Hz", qval);
            }
            SliderTarget::DspDynBassPunch => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_dynamic_bass_enabled = true;
                self.config.audio_dsp_dynamic_bass_punch = qval as f32 / 100.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Dynamic Bass tightness {}%", qval);
            }
            SliderTarget::DspMudCutDb => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_clarity_enabled = true;
                self.config.audio_dsp_mud_cut_db = qval as f32 / 10.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Low-Mid Mud trim {:+.1} dB", self.config.audio_dsp_mud_cut_db);
            }
            SliderTarget::DspVocalPresDb => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_clarity_enabled = true;
                self.config.audio_dsp_vocal_presence_db = qval as f32 / 10.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Vocal Presence {:+.1} dB", self.config.audio_dsp_vocal_presence_db);
            }
            SliderTarget::DspClearTrebleDb => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_clarity_enabled = true;
                self.config.audio_dsp_clear_treble_db = qval as f32 / 10.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Clear Treble {:+.1} dB", self.config.audio_dsp_clear_treble_db);
            }
            SliderTarget::DspTrebleFreq => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_clarity_enabled = true;
                self.config.audio_dsp_treble_freq_hz = qval as f32;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Treble shelf {:.1} kHz", self.config.audio_dsp_treble_freq_hz / 1000.0);
            }
            SliderTarget::DspAirShimmerDb => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_clarity_enabled = true;
                self.config.audio_dsp_air_shimmer_db = qval as f32 / 10.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Air Shimmer {:+.1} dB", self.config.audio_dsp_air_shimmer_db);
            }
            SliderTarget::DspDeEssAmount => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_clarity_enabled = true;
                self.config.audio_dsp_de_ess_amount = qval as f32 / 100.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("De-Sibilance Guard {}%", qval);
            }
            SliderTarget::DspDynVolAmount => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_dynamic_volume_amount = qval as f32 / 100.0;
                self.config.audio_dsp_dynamic_volume_enabled = qval > 1;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Dynamic Volume intensity {}%", qval);
            }
            SliderTarget::DspDynVolTarget => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_dynamic_volume_enabled = true;
                self.config.audio_dsp_dynamic_volume_target_lufs = qval as f32 / 10.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Target loudness {:.1} dBFS", self.config.audio_dsp_dynamic_volume_target_lufs);
            }
            SliderTarget::DspDynVolMaxBoost => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_dynamic_volume_enabled = true;
                self.config.audio_dsp_dynamic_volume_max_boost_db = qval as f32 / 10.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Dynamic Volume max boost +{:.1} dB", self.config.audio_dsp_dynamic_volume_max_boost_db);
            }
            SliderTarget::DspNormalizeStrength => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_normalize_strength = qval as f32 / 100.0;
                self.config.audio_dsp_normalize_enabled = qval > 1;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Full-Harmony 4-Band Normalize {}%", qval);
            }
            SliderTarget::DspPowerUtilization => {
                self.config.audio_dsp_enabled = true;
                let dev_prof = self.snapshot.effective_device_profile();
                let max_pct = if self.config.audio_dsp_membrane_guard {
                    dev_prof.max_safe_power_pct
                } else {
                    200.0
                };
                self.config.audio_dsp_power_utilization_pct = (qval as f32).clamp(100.0, max_pct);
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!(
                    "Smart Device Power Reserve {:.0}% (safe max {:.0}% for {})",
                    self.config.audio_dsp_power_utilization_pct,
                    max_pct,
                    dev_prof.short_name
                );
            }
            SliderTarget::DspStereoWidth => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_stereo_width = qval as f32 / 100.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Stereo Width {:.2}x", self.config.audio_dsp_stereo_width);
            }
            SliderTarget::DspCrossfeed => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_crossfeed_amount = qval as f32 / 100.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Headphone Crossfeed {}%", qval);
            }
            SliderTarget::DspChannelBalance => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_channel_balance = qval as f32 / 100.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Channel Balance {:+}", qval);
            }
            SliderTarget::DspTubeWarmth => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_tube_warmth = qval as f32 / 100.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Tube Even-Harmonic Warmth {}%", qval);
            }
            SliderTarget::DspLimiterCeiling => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_limiter_enabled = true;
                self.config.audio_dsp_limiter_ceiling_db = qval as f32 / 10.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("True-Peak Limiter Ceiling {:.1} dBFS", self.config.audio_dsp_limiter_ceiling_db);
            }
            SliderTarget::DspLimiterRelease => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_limiter_enabled = true;
                self.config.audio_dsp_limiter_release_ms = qval as f32;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Limiter Release {} ms", qval);
            }
            SliderTarget::DspSpatialIntensity => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_spatial_intensity = qval as f32 / 100.0;
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Spatial Immersion {}%", qval);
            }
            SliderTarget::DspSubBassDepth => {
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_dynamic_bass_enabled = true;
                self.config.audio_dsp_sub_bass_depth = qval as f32 / 100.0;
                self.config.audio_dsp_preset = "custom".to_string();
                self.dirty_config = true;
                if send_ipc {
                    self.push_live_dsp_to_shm();
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.status_note = format!("Tactile Sub-Bass Depth {}%", qval);
            }
            SliderTarget::DspEqBand { band } => {
                if band < 10 {
                    self.config.audio_dsp_enabled = true;
                    let db = qval as f32 / 10.0;
                    self.config.audio_dsp_eq_bands_db[band] = db;
                    self.config.audio_dsp_preset = "custom".to_string();
                    self.dirty_config = true;
                    if send_ipc {
                        self.push_live_dsp_to_shm();
                        self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                    }
                    self.status_note = format!(
                        "EQ {} -> {:+.1} dB",
                        velox_dsp::EQ_BAND_LABELS[band], db
                    );
                }
            }
        }
        if persist && self.dirty_config {
            let is_audio_slider = matches!(
                target,
                SliderTarget::MasterOutVolume
                    | SliderTarget::SinkVolume { .. }
                    | SliderTarget::DspPreampDb
                    | SliderTarget::DspSubsonicHz
                    | SliderTarget::DspDynBassDb
                    | SliderTarget::DspDynBassFreq
                    | SliderTarget::DspDynBassPunch
                    | SliderTarget::DspMudCutDb
                    | SliderTarget::DspVocalPresDb
                    | SliderTarget::DspClearTrebleDb
                    | SliderTarget::DspTrebleFreq
                    | SliderTarget::DspAirShimmerDb
                    | SliderTarget::DspDeEssAmount
                    | SliderTarget::DspDynVolAmount
                    | SliderTarget::DspDynVolTarget
                    | SliderTarget::DspDynVolMaxBoost
                    | SliderTarget::DspNormalizeStrength
                    | SliderTarget::DspPowerUtilization
                    | SliderTarget::DspStereoWidth
                    | SliderTarget::DspCrossfeed
                    | SliderTarget::DspChannelBalance
                    | SliderTarget::DspTubeWarmth
                    | SliderTarget::DspLimiterCeiling
                    | SliderTarget::DspLimiterRelease
                    | SliderTarget::DspSpatialIntensity
                    | SliderTarget::DspSubBassDepth
                    | SliderTarget::DspEqBand { .. }
            );
            if is_audio_slider {
                self.remember_current_device_audio_state(None);
                self.save_config("Preference updated");
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
            } else {
                self.save_config("Preference updated");
            }
        } else {
            self.needs_redraw = true;
        }
    }

    fn execute_action(&mut self, action: HitAction) {
        match action {
            HitAction::WindowMinimize => {
                self.window.set_minimized();
            }
            HitAction::WindowMaximizeToggle => {
                if self.maximized {
                    self.window.unset_maximized();
                } else {
                    self.window.set_maximized();
                }
            }
            HitAction::WindowClose => {
                self.loop_signal.stop();
            }
            HitAction::SelectTab(tab) => {
                self.active_tab = tab;
                self.scroll_y = 0;
                self.confirm_revert_profile = false;
                self.needs_redraw = true;
            }
            HitAction::ResetDefaults => {
                self.config = Config::default();
                self.save_config("Reset to defaults");
            }
            HitAction::SetAccent(name) => {
                self.config.accent_theme = name.clone();
                self.save_config(&format!("Accent {name}"));
            }
            HitAction::SetWallpaperPreset(preset) => {
                self.config.wallpaper_preset = preset.clone();
                self.config.use_custom_wallpaper = false;
                self.save_config(&format!("Wallpaper {preset}"));
            }
            HitAction::ToggleCustomWallpaper => {
                self.config.use_custom_wallpaper = !self.config.use_custom_wallpaper;
                self.save_config("Wallpaper source");
            }
            HitAction::SetPanelPos(pos) => {
                self.config.panel_position = pos;
                self.save_config(&format!("Taskbar {}", pos.label()));
            }
            HitAction::SetShelfStyle(style) => {
                self.config.shelf_style = style;
                self.save_config(&format!("Shelf {}", style.label()));
            }
            HitAction::SelectMonitor(name) => {
                self.selected_monitor = Some(name.clone());
                self.status_note = format!("Selected monitor {name}");
                self.needs_redraw = true;
            }
            HitAction::RequestMonitorRes { name, width, height } => {
                let (prev_w, prev_h, cur_hz, _, cur_vrr) = self
                    .display_telemetry
                    .outputs
                    .iter()
                    .find(|o| o.name == name)
                    .map(|o| self.effective_monitor_settings(o))
                    .unwrap_or((width, height, self.config.output_refresh_hz, 1.0, self.config.vrr_mode));
                if prev_w == width && prev_h == height {
                    return;
                }
                self.request_or_apply_display(DisplayConfirmModal {
                    monitor_name: name,
                    pending_width: width,
                    pending_height: height,
                    prev_width: prev_w,
                    prev_height: prev_h,
                    pending_hz: cur_hz,
                    prev_hz: cur_hz,
                    pending_vrr: cur_vrr,
                    prev_vrr: cur_vrr,
                });
            }
            HitAction::RequestRefreshHz { name, hz } => {
                let (cur_w, cur_h, prev_hz, _, cur_vrr) = self
                    .display_telemetry
                    .outputs
                    .iter()
                    .find(|o| o.name == name)
                    .map(|o| self.effective_monitor_settings(o))
                    .unwrap_or((0, 0, self.config.output_refresh_hz, 1.0, self.config.vrr_mode));
                if hz == prev_hz {
                    return;
                }
                self.request_or_apply_display(DisplayConfirmModal {
                    monitor_name: name,
                    pending_width: cur_w,
                    pending_height: cur_h,
                    prev_width: cur_w,
                    prev_height: cur_h,
                    pending_hz: hz,
                    prev_hz,
                    pending_vrr: cur_vrr,
                    prev_vrr: cur_vrr,
                });
            }
            HitAction::SetMonitorScale { name, scale } => {
                self.config.monitor_cfg_mut(&name).scale = scale;
                self.save_config(&format!("{name} scale {:.0}%", scale * 100.0));
            }
            HitAction::SetPrimaryMonitor(name) => {
                for m in &mut self.config.monitors {
                    m.primary = m.name == name;
                }
                self.config.monitor_cfg_mut(&name).primary = true;
                self.selected_monitor = Some(name.clone());
                self.save_config(&format!("{name} set as primary display"));
            }
            HitAction::RequestVrrMode { name, mode } => {
                let (cur_w, cur_h, cur_hz, _, prev_vrr) = self
                    .display_telemetry
                    .outputs
                    .iter()
                    .find(|o| o.name == name)
                    .map(|o| self.effective_monitor_settings(o))
                    .unwrap_or((0, 0, self.config.output_refresh_hz, 1.0, self.config.vrr_mode));
                if mode == prev_vrr {
                    return;
                }
                self.request_or_apply_display(DisplayConfirmModal {
                    monitor_name: name,
                    pending_width: cur_w,
                    pending_height: cur_h,
                    prev_width: cur_w,
                    prev_height: cur_h,
                    pending_hz: cur_hz,
                    prev_hz: cur_hz,
                    pending_vrr: mode,
                    prev_vrr,
                });
            }
            HitAction::ConfirmDisplayModal => {
                if let Some(modal) = self.display_modal.take() {
                    self.apply_display_change(modal);
                }
            }
            HitAction::CancelRevertDisplayModal => {
                self.display_modal = None;
                self.status_note = "Cancelled display change".to_string();
                self.needs_redraw = true;
            }
            HitAction::ToggleConfirmBeforeDisplay => {
                self.config.confirm_before_display_apply =
                    !self.config.confirm_before_display_apply;
                self.save_config(if self.config.confirm_before_display_apply {
                    "Display confirmation popup ON"
                } else {
                    "Direct instant display changes ON"
                });
            }
            HitAction::ToggleSeamlessRefreshOverlay => {
                self.config.seamless_refresh_overlay = !self.config.seamless_refresh_overlay;
                self.save_config(if self.config.seamless_refresh_overlay {
                    "Zero-black-screen seamless refresh overlay ON"
                } else {
                    "Direct KMS modeset allowed on refresh changes"
                });
            }
            HitAction::ToggleShowRefreshOverlay => {
                self.config.show_refresh_overlay = !self.config.show_refresh_overlay;
                self.save_config(if self.config.show_refresh_overlay {
                    "Refresh & battery-saver status overlay HUD ON"
                } else {
                    "Refresh & battery-saver status overlay HUD hidden"
                });
            }
            HitAction::ToggleVideoBatterySaver => {
                self.config.video_battery_saver = !self.config.video_battery_saver;
                self.save_config(if self.config.video_battery_saver {
                    "Video & Idle Battery Saver ON"
                } else {
                    "Video & Idle Battery Saver OFF"
                });
            }
            HitAction::ToggleLowLatencyMode => {
                self.config.low_latency_mode = !self.config.low_latency_mode;
                self.save_config(if self.config.low_latency_mode {
                    "Low Latency Mode ON (direct scanout, zero refresh throttling)"
                } else {
                    "Low Latency Mode OFF"
                });
            }
            HitAction::SetIdleRefreshHz(hz) => {
                self.config.idle_refresh_hz = hz;
                let note = if hz == 0 {
                    "Idle downclock disabled".to_string()
                } else {
                    format!("Idle refresh target {hz} Hz")
                };
                self.save_config(&note);
            }
            HitAction::ToggleBatterySaverModeset => {
                self.config.battery_saver_modeset = !self.config.battery_saver_modeset;
                self.save_config(if self.config.battery_saver_modeset {
                    "Non-VRR hardware modeset saver ON"
                } else {
                    "Software-only pacing on non-VRR outputs"
                });
            }
            HitAction::SetIdleDimSecs(secs) => {
                self.config.idle_dim_secs = secs;
                self.save_config(&if secs == 0 {
                    "Idle screen dim disabled".to_string()
                } else {
                    format!("Idle screen dim after {}m", secs / 60)
                });
            }
            HitAction::SetIdleSleepSecs(secs) => {
                self.config.idle_sleep_secs = secs;
                self.save_config(&if secs == 0 {
                    "Display sleep / blackout disabled".to_string()
                } else {
                    format!("Display sleep after {}m", secs / 60)
                });
            }
            HitAction::ToggleIdleSleepMode => {
                self.config.idle_sleep_mode = self.config.idle_sleep_mode.toggle();
                self.save_config(self.config.idle_sleep_mode.label());
            }
            HitAction::ToggleIdleInhibitVideo => {
                self.config.idle_inhibit_on_video = !self.config.idle_inhibit_on_video;
                self.save_config("Video idle inhibit updated");
            }
            HitAction::SetDynamicBrightnessMode(mode) => {
                self.config.dynamic_brightness_mode = mode;
                let lbl = mode.label().to_string();
                self.save_config(&format!("Dynamic brightness -> {lbl}"));
            }
            HitAction::ToggleDynamicBacklightSync => {
                self.config.dynamic_power_backlight_sync = !self.config.dynamic_power_backlight_sync;
                self.save_config(if self.config.dynamic_power_backlight_sync {
                    "Auto hardware backlight power sync ON"
                } else {
                    "Auto hardware backlight power sync OFF"
                });
            }
            HitAction::ToggleDynamicBrightnessInGames => {
                self.config.dynamic_brightness_in_games = !self.config.dynamic_brightness_in_games;
                self.save_config(if self.config.dynamic_brightness_in_games {
                    "OLED dynamic contrast enabled in fullscreen games"
                } else {
                    "Fullscreen games bypass dynamic shader (zero latency)"
                });
            }
            HitAction::ToggleVaBurnInGuard => {
                self.config.va_burnin_guard = !self.config.va_burnin_guard;
                self.save_config(if self.config.va_burnin_guard {
                    "VA Anti-Burnout 3-stage idle + pixel shift ON"
                } else {
                    "VA Anti-Burnout Guard OFF"
                });
            }
            HitAction::ToggleLockOnSleep => {
                self.config.lock_on_sleep = !self.config.lock_on_sleep;
                self.save_config("Lock screen on sleep updated");
            }
            HitAction::ToggleLockScreenMode => {
                self.config.lock_screen_mode = match self.config.lock_screen_mode {
                    LockScreenMode::LightDm => LockScreenMode::BuiltInLegacy,
                    LockScreenMode::BuiltInLegacy => LockScreenMode::LightDm,
                };
                let label = self.config.lock_screen_mode.label().to_string();
                self.save_config(&format!("Lock screen -> {label}"));
            }
            HitAction::LockScreenNow => {
                send_external_cmd("lock-screen");
                self.status_note =
                    format!("Locking screen via {}", self.config.lock_screen_mode.label());
                self.needs_redraw = true;
            }
            HitAction::ToggleAnimations => {
                self.config.animations_enabled = !self.config.animations_enabled;
                self.save_config(if self.config.animations_enabled {
                    "Animations ON"
                } else {
                    "Animations OFF"
                });
            }
            HitAction::SetLayoutMode(mode) => {
                self.config.layout_mode = mode;
                self.config.auto_tile = mode != LayoutMode::Floating;
                self.save_config(&format!("Layout {}", mode.label()));
            }
            HitAction::ToggleAutoTile => {
                self.config.auto_tile = !self.config.auto_tile;
                self.config.layout_mode = if self.config.auto_tile {
                    LayoutMode::MasterStack
                } else {
                    LayoutMode::Floating
                };
                self.save_config("Auto-tile toggled");
            }
            HitAction::ToggleEdgeSnap => {
                self.config.edge_snap = !self.config.edge_snap;
                self.save_config("Edge snap toggled");
            }
            HitAction::ToggleFocusFollowsMouse => {
                self.config.focus_follows_mouse = !self.config.focus_follows_mouse;
                self.save_config("Focus follows mouse");
            }
            HitAction::ToggleGamePointerLock => {
                self.config.game_pointer_lock = !self.config.game_pointer_lock;
                self.save_config(if self.config.game_pointer_lock {
                    "Game cursor lock ON (use Alt+Tab to escape)"
                } else {
                    "Game cursor lock OFF"
                });
            }
            HitAction::SetMouseAccelEnabled(enabled) => {
                self.config.mouse_accel_enabled = enabled;
                self.save_config(if enabled {
                    "Mouse Acceleration -> Adaptive curve"
                } else {
                    "Mouse Acceleration -> OFF (1:1 Flat)"
                });
            }
            HitAction::ToggleMouseRawInput => {
                self.config.mouse_raw_input = !self.config.mouse_raw_input;
                self.save_config(if self.config.mouse_raw_input {
                    "Direct Raw Mouse Sensor Input ON (delta_unaccel)"
                } else {
                    "Direct Raw Mouse Sensor Input OFF"
                });
            }
            HitAction::ToggleMouseAntiJump => {
                self.config.mouse_anti_jump = !self.config.mouse_anti_jump;
                self.save_config(if self.config.mouse_anti_jump {
                    "Mouse Anti-Jump Spike Guard ON"
                } else {
                    "Mouse Anti-Jump Spike Guard OFF"
                });
            }
            HitAction::ToggleLockFullscreenTaskbar => {
                self.config.lock_fullscreen_taskbar = !self.config.lock_fullscreen_taskbar;
                self.save_config(if self.config.lock_fullscreen_taskbar {
                    "Taskbar locked during fullscreen games ON"
                } else {
                    "Taskbar locked during fullscreen games OFF"
                });
            }
            HitAction::ToggleDimUnfocused => {
                self.config.dim_unfocused_windows = !self.config.dim_unfocused_windows;
                self.save_config(if self.config.dim_unfocused_windows {
                    "Unfocused window dim ON"
                } else {
                    "Unfocused window dim OFF"
                });
            }
            HitAction::ToggleDimExcludeFullscreen => {
                self.config.dim_exclude_fullscreen = !self.config.dim_exclude_fullscreen;
                self.save_config("Fullscreen dim exclusion toggled");
            }
            HitAction::ToggleFreezeHidden => {
                self.config.freeze_hidden_windows = !self.config.freeze_hidden_windows;
                self.save_config(if self.config.freeze_hidden_windows {
                    "Off-screen & hidden window views frozen (~1Hz app keepalive)"
                } else {
                    "Off-screen window view freeze OFF"
                });
            }
            HitAction::ToggleWindowsShortcuts => {
                self.config.windows_shortcuts = !self.config.windows_shortcuts;
                self.save_config("Windows shortcuts");
            }
            HitAction::ToggleAutoCleanRam => {
                self.config.auto_clean_ram_cache = !self.config.auto_clean_ram_cache;
                self.save_config(if self.config.auto_clean_ram_cache {
                    "Auto RAM cache cleaner ON"
                } else {
                    "Auto RAM cache cleaner OFF"
                });
            }
            HitAction::ToggleAppPrewarm => {
                self.config.app_prewarm_cache = !self.config.app_prewarm_cache;
                self.save_config(if self.config.app_prewarm_cache {
                    "App launch cache pre-warming ON"
                } else {
                    "App launch cache pre-warming OFF"
                });
            }
            HitAction::CleanRamCache { deep_kernel } => {
                self.painter.trim_glyph_cache(0);
                trim_icon_cache(24);
                trim_process_heaps();
                self.sys_ctrl.send(SysCommand::CleanRamCache { deep_kernel });
                self.snapshot = self.sys_ctrl.snapshot();
                self.status_note = if deep_kernel {
                    "Trimming heaps & kernel page cache...".to_string()
                } else {
                    "Trimming heap & app caches...".to_string()
                };
                self.needs_redraw = true;
            }
            HitAction::ToggleAutoRouteAudio => {
                let next = !self.config.auto_route_audio_roles;
                self.config.auto_route_audio_roles = next;
                self.sys_ctrl.send(SysCommand::SetAutoRouteRoles { enabled: next });
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("Auto role routing");
            }
            HitAction::ToggleVirtualRoleDevices => {
                let next = !self.config.enable_virtual_role_devices;
                self.config.enable_virtual_role_devices = next;
                self.sys_ctrl.send(SysCommand::SetVirtualRoleDevices { enabled: next });
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(if next {
                    "Virtual Comms/Playback devices enabled"
                } else {
                    "Virtual Comms/Playback devices disabled"
                });
            }
            HitAction::TogglePreventClipping => {
                self.config.audio_prevent_clipping = !self.config.audio_prevent_clipping;
                if self.config.audio_prevent_clipping {
                    if let Some(v) = self.config.saved_volume_pct {
                        if v > 100 { self.config.saved_volume_pct = Some(100); }
                    }
                    if let Some(v) = self.config.saved_mic_volume_pct {
                        if v > 100 { self.config.saved_mic_volume_pct = Some(100); }
                    }
                }
                self.remember_current_device_audio_state(None);
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(if self.config.audio_prevent_clipping {
                    "Zero-clipping 100% cap enabled"
                } else {
                    "150% software overdrive unlocked"
                });
            }
            HitAction::ToggleDspEnabled => {
                self.config.audio_dsp_enabled = !self.config.audio_dsp_enabled;
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(if self.config.audio_dsp_enabled {
                    "Audiophile DSP Engine enabled"
                } else {
                    "Audiophile DSP Engine bypassed"
                });
            }
            HitAction::ToggleDspApplyComms => {
                self.config.audio_dsp_apply_to_comms = !self.config.audio_dsp_apply_to_comms;
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("DSP voice/comms processing toggled");
            }
            HitAction::ToggleDspAutoHeadroom => {
                self.config.audio_dsp_auto_headroom = !self.config.audio_dsp_auto_headroom;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config("Auto-headroom EQ compensation toggled");
            }
            HitAction::ToggleDspDynBass => {
                self.config.audio_dsp_dynamic_bass_enabled = !self.config.audio_dsp_dynamic_bass_enabled;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config("Dynamic Bass toggled");
            }
            HitAction::ToggleDspClarity => {
                self.config.audio_dsp_clarity_enabled = !self.config.audio_dsp_clarity_enabled;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config("Clear Treble & Clarity toggled");
            }
            HitAction::ToggleDspDynVol => {
                self.config.audio_dsp_dynamic_volume_enabled = !self.config.audio_dsp_dynamic_volume_enabled;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config("Dynamic Volume leveler toggled");
            }
            HitAction::ToggleDspNormalize => {
                self.config.audio_dsp_normalize_enabled = !self.config.audio_dsp_normalize_enabled;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config(if self.config.audio_dsp_normalize_enabled {
                    "Full-Harmony 4-Band Normalization enabled"
                } else {
                    "4-Band Normalization bypassed"
                });
            }
            HitAction::ToggleDspBandPeakGuard => {
                self.config.audio_dsp_band_peak_guard = !self.config.audio_dsp_band_peak_guard;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config(if self.config.audio_dsp_band_peak_guard {
                    "Per-Hz Selective Peak Guard enabled (full fidelity)"
                } else {
                    "Per-Hz Selective Peak Guard disabled"
                });
            }
            HitAction::ToggleDspMembraneGuard => {
                self.config.audio_dsp_membrane_guard = !self.config.audio_dsp_membrane_guard;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config(if self.config.audio_dsp_membrane_guard {
                    "Speaker Membrane Excursion Guard enabled"
                } else {
                    "Speaker Membrane Excursion Guard bypassed"
                });
            }
            HitAction::SetDspSplCap(cap) => {
                self.config.audio_dsp_spl_cap_db = cap;
                if cap == 75 {
                    self.config.audio_dsp_limiter_ceiling_db = -11.0;
                    self.config.audio_dsp_power_utilization_pct =
                        self.config.audio_dsp_power_utilization_pct.min(125.0);
                } else if cap == 85 {
                    self.config.audio_dsp_limiter_ceiling_db = -5.5;
                    self.config.audio_dsp_power_utilization_pct =
                        self.config.audio_dsp_power_utilization_pct.min(145.0);
                } else if self.config.audio_dsp_limiter_ceiling_db < -3.0 {
                    self.config.audio_dsp_limiter_ceiling_db = -0.3;
                }
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config(&match cap {
                    75 => "Hearing Safe 75 dB Kids ANC ceiling (-11.0 dBFS) applied",
                    85 => "Travel Mode 85 dB SPL ceiling (-5.5 dBFS) applied",
                    _ => "Full Dynamic Range SPL mode restored",
                });
            }
            HitAction::SetDspDeviceBrand(brand) => {
                self.dsp_device_brand = brand;
                self.dsp_device_page = 0;
                self.needs_redraw = true;
            }
            HitAction::SetDspDevicePage(page) => {
                self.dsp_device_page = page;
                self.needs_redraw = true;
            }
            HitAction::ClearDspDeviceSearch => {
                self.dsp_device_query.clear();
                self.dsp_device_brand = "All".to_string();
                self.dsp_device_page = 0;
                self.needs_redraw = true;
            }
            HitAction::SelectAcousticDeviceProfile(profile_id) => {
                let hw_sink = self
                    .snapshot
                    .hardware_output_sink()
                    .map(|s| s.name.clone());
                let prof = velox_dsp::profile_by_id(&profile_id);
                self.config
                    .bind_and_apply_device_profile(hw_sink.as_deref(), prof.id);
                self.confirm_revert_profile = false;
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(&format!(
                    "Applied acoustic tuning & membrane safety: {}",
                    prof.display_title()
                ));
            }
            HitAction::SetAudioSubTab(sub) => {
                self.audio_subtab = sub;
                self.scroll_y = 0;
                self.confirm_revert_profile = false;
                self.needs_redraw = true;
            }
            HitAction::SaveProfileTuning => {
                let hw_sink = self
                    .snapshot
                    .hardware_output_sink()
                    .map(|s| s.name.clone());
                let prof = self.snapshot.effective_device_profile();
                self.config
                    .save_active_profile_tuning(hw_sink.as_deref(), prof.id);
                self.confirm_revert_profile = false;
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(&format!("Saved custom tuning to {}", prof.short_name));
            }
            HitAction::RequestRevertProfileTuning => {
                self.confirm_revert_profile = true;
                self.status_note =
                    "Double-check: click Confirm Revert to restore profile or Cancel".to_string();
                self.needs_redraw = true;
            }
            HitAction::ConfirmRevertProfileTuning { to_factory } => {
                let prof = self.snapshot.effective_device_profile();
                self.config.revert_profile_tuning(prof.id, to_factory);
                self.confirm_revert_profile = false;
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                let msg = if to_factory {
                    format!("Reverted {} to factory defaults", prof.short_name)
                } else {
                    format!("Restored saved tuning for {}", prof.short_name)
                };
                self.save_config(&msg);
            }
            HitAction::CancelRevertProfileTuning => {
                self.confirm_revert_profile = false;
                self.status_note = "Revert cancelled — current tuning kept".to_string();
                self.needs_redraw = true;
            }
            HitAction::ToggleDspLimiter => {
                self.confirm_revert_profile = false;
                self.config.audio_dsp_limiter_enabled = !self.config.audio_dsp_limiter_enabled;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config("5ms Lookahead True-Peak Limiter toggled");
            }
            HitAction::ToggleDspSoftClip => {
                self.confirm_revert_profile = false;
                self.config.audio_dsp_soft_clip_enabled = !self.config.audio_dsp_soft_clip_enabled;
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config("Analog soft-knee limiter curve toggled");
            }
            HitAction::SelectDspPreset(preset) => {
                self.confirm_revert_profile = false;
                self.config.apply_dsp_preset(preset);
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(&format!("Loaded DSP preset: {}", preset.label()));
            }
            HitAction::MaximizeMoboDac => {
                self.confirm_revert_profile = false;
                let mobo_sink = self
                    .snapshot
                    .sinks
                    .iter()
                    .find(|s| {
                        !s.disabled
                            && !s.is_virtual_role
                            && s.name != "velox_audiophile_dsp"
                            && s.name.contains("pci-")
                            && !s.name.to_ascii_lowercase().contains("hdmi")
                    })
                    .map(|s| s.name.clone())
                    .or_else(|| self.snapshot.hardware_output_sink().map(|s| s.name.clone()));
                self.config
                    .bind_and_apply_device_profile(mobo_sink.as_deref(), "mobo_alc_hiend");
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_clarity_enabled = true;
                self.config.audio_dsp_dynamic_bass_enabled = true;
                self.config.audio_dsp_normalize_enabled = true;
                self.config.audio_dsp_band_peak_guard = true;
                self.config.audio_dsp_limiter_enabled = true;
                self.config.audio_dsp_power_utilization_pct = 200.0;
                self.config.audio_dsp_sample_rate = 96000;
                self.config.audio_dsp_quantum = 1024;
                self.config.saved_volume_pct = Some(100);
                self.config.saved_muted = Some(false);
                if let Some(ref s) = mobo_sink {
                    self.config.record_recent_output_device(s);
                    self.config
                        .remember_device_audio_state(s, Some(100), Some(false), None);
                } else {
                    self.remember_current_device_audio_state(None);
                }
                self.sys_ctrl.send(SysCommand::MaximizeHardwareDac {
                    sink: mobo_sink,
                    sample_rate: 96000,
                });
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("Motherboard DAC unlocked: 100% (0 dB), 96 kHz Hi-Res & 200% Mobo Hi-End DSP");
            }
            HitAction::SetDspQuantum(q) => {
                self.config.audio_dsp_quantum = q;
                self.remember_current_device_audio_state(None);
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config(&format!("DSP buffer quantum set to {q} samples"));
            }
            HitAction::SetDspSampleRate(sr) => {
                self.config.audio_dsp_sample_rate = sr;
                if sr >= 176400 && self.config.audio_dsp_quantum < 2048 {
                    self.config.audio_dsp_quantum = 2048;
                }
                self.remember_current_device_audio_state(None);
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config(&if sr >= 176400 {
                    format!("DSP sample rate set to {sr} Hz (quantum raised to 2048 for stability)")
                } else {
                    format!("DSP sample rate set to {sr} Hz")
                });
            }
            HitAction::ResetDspEqFlat => {
                self.confirm_revert_profile = false;
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_eq_bands_db = [0.0; 10];
                self.config.audio_dsp_preset = "custom".to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config("10-band EQ reset to flat 0.0 dB");
            }
            HitAction::SetSpatialChannels(ch) => {
                self.confirm_revert_profile = false;
                self.config.audio_dsp_enabled = true;
                let mode = velox_dsp::SpatialChannelsMode::from_channels(ch);
                self.config.audio_dsp_spatial_channels = mode.channel_count();
                if mode != velox_dsp::SpatialChannelsMode::Stereo20
                    && velox_dsp::SpatialMode::from_key(&self.config.audio_dsp_spatial_mode)
                        == velox_dsp::SpatialMode::Off
                {
                    self.config.audio_dsp_spatial_mode =
                        velox_dsp::SpatialMode::DtsXHeadphone.as_key().to_string();
                }
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config(&format!("Audio channel layout set to {}", mode.label()));
            }
            HitAction::SetSpatialMode(mode) => {
                self.confirm_revert_profile = false;
                self.config.audio_dsp_enabled = true;
                self.config.audio_dsp_spatial_mode = mode.as_key().to_string();
                self.remember_current_device_audio_state(None);
                self.push_live_dsp_to_shm();
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.save_config(&format!("Spatial audio engine set to {}", mode.label()));
            }
            HitAction::ToggleOutMute(name) => {
                let next_muted = self
                    .snapshot
                    .sinks
                    .iter()
                    .find(|s| s.name == name || (name == "@DEFAULT_SINK@" && s.is_default))
                    .map(|s| !s.muted)
                    .unwrap_or(!self.snapshot.default_output_vol().1);
                self.sys_ctrl.send(SysCommand::ToggleSinkMute { name });
                self.config.saved_muted = Some(next_muted);
                self.remember_current_device_audio_state(None);
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(if next_muted { "Output muted" } else { "Output unmuted" });
            }
            HitAction::ToggleInMute(name) => {
                let next_muted = self
                    .snapshot
                    .sources
                    .iter()
                    .find(|s| s.name == name || (name == "@DEFAULT_SOURCE@" && s.is_default))
                    .map(|s| !s.muted)
                    .unwrap_or(!self.snapshot.default_input_vol().1);
                self.sys_ctrl.send(SysCommand::ToggleSourceMute { name });
                self.config.saved_mic_muted = Some(next_muted);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(if next_muted { "Microphone muted" } else { "Microphone unmuted" });
            }
            HitAction::SetDefaultOut(name) => {
                self.remember_current_device_audio_state(None);
                self.save_config("Saved current output device settings");
                self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                self.sys_ctrl.send(SysCommand::SetDefaultSink { name: name.clone() });
                send_external_cmd(&format!("dsp-target:{name}"));
                self.snapshot = self.sys_ctrl.snapshot();
                self.status_note = "Default output switched".to_string();
                self.needs_redraw = true;
            }
            HitAction::SetDefaultIn(name) => {
                self.sys_ctrl.send(SysCommand::SetDefaultSource { name });
                self.snapshot = self.sys_ctrl.snapshot();
                self.status_note = "Default input microphone switched".to_string();
                self.needs_redraw = true;
            }
            HitAction::ToggleAudioDisabled {
                is_input,
                name,
                disabled,
            } => {
                let list = if is_input {
                    &mut self.config.disabled_audio_sources
                } else {
                    &mut self.config.disabled_audio_sinks
                };
                if disabled {
                    if !list.contains(&name) {
                        list.push(name.clone());
                    }
                    if is_input {
                        if self.config.comms_input_device.as_deref() == Some(name.as_str()) {
                            self.config.comms_input_device = None;
                        }
                        if self.config.media_input_device.as_deref() == Some(name.as_str()) {
                            self.config.media_input_device = None;
                        }
                    } else {
                        if self.config.comms_output_device.as_deref() == Some(name.as_str()) {
                            self.config.comms_output_device = None;
                        }
                        if self.config.media_output_device.as_deref() == Some(name.as_str()) {
                            self.config.media_output_device = None;
                        }
                    }
                } else {
                    list.retain(|n| n != &name);
                }
                self.sys_ctrl.send(SysCommand::SetAudioDeviceDisabled {
                    is_input,
                    name: name.clone(),
                    disabled,
                });
                self.snapshot = self.sys_ctrl.snapshot();
                let kind = if is_input { "Input device" } else { "Output device" };
                let note = if disabled {
                    format!("{kind} disabled")
                } else {
                    format!("{kind} enabled")
                };
                self.save_config(&note);
            }
            HitAction::SetCommsRole(name) => {
                self.config.comms_output_device = Some(name.clone());
                self.sys_ctrl.send(SysCommand::RouteRole {
                    is_comms: true,
                    target_sink: Some(name),
                });
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("Comms audio output updated");
            }
            HitAction::SetMediaRole(name) => {
                self.config.media_output_device = Some(name.clone());
                self.sys_ctrl.send(SysCommand::RouteRole {
                    is_comms: false,
                    target_sink: Some(name),
                });
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("Playback audio output updated");
            }
            HitAction::SetCommsInRole(name) => {
                self.config.comms_input_device = Some(name.clone());
                self.sys_ctrl.send(SysCommand::RouteInputRole {
                    is_comms: true,
                    target_source: Some(name),
                });
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("Comms microphone updated");
            }
            HitAction::SetMediaInRole(name) => {
                self.config.media_input_device = Some(name.clone());
                self.sys_ctrl.send(SysCommand::RouteInputRole {
                    is_comms: false,
                    target_source: Some(name),
                });
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("Playback microphone updated");
            }
            HitAction::ClearRoles => {
                self.config.comms_output_device = None;
                self.config.media_output_device = None;
                self.config.comms_input_device = None;
                self.config.media_input_device = None;
                self.sys_ctrl.send(SysCommand::RouteRole {
                    is_comms: true,
                    target_sink: None,
                });
                self.sys_ctrl.send(SysCommand::RouteRole {
                    is_comms: false,
                    target_sink: None,
                });
                self.sys_ctrl.send(SysCommand::RouteInputRole {
                    is_comms: true,
                    target_source: None,
                });
                self.sys_ctrl.send(SysCommand::RouteInputRole {
                    is_comms: false,
                    target_source: None,
                });
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("Cleared output & mic role overrides");
            }
            HitAction::SetAppAudioRoleOverride { app_key, role } => {
                self.config.set_audio_app_role(&app_key, role.as_deref());
                self.sys_ctrl.send(SysCommand::SetAudioRoleOverrides {
                    overrides: self.config.audio_app_role_overrides.clone(),
                });
                self.snapshot = self.sys_ctrl.snapshot();
                let lbl = role.as_deref().unwrap_or("auto");
                self.save_config(&format!("App '{app_key}' role -> {lbl}"));
            }
            HitAction::ApplyBluetoothAudioMode { mac, name, mode } => {
                if matches!(
                    mode.as_str(),
                    "auto" | "mic_audio" | "audio_only" | "mic_only"
                ) {
                    let bt_key = canonical_audio_device_key(&format!(
                        "bluez_output.{}",
                        mac.replace(':', "_")
                    ));
                    self.config.remember_device_audio_state(
                        &bt_key,
                        self.config.saved_volume_pct,
                        self.config.saved_muted,
                        Some(&mode),
                    );
                    self.save_config("Bluetooth audio profile mode saved");
                    self.sys_ctrl.sync_audio_dsp_from_config(&self.config);
                }
                self.sys_ctrl
                    .send(SysCommand::ApplyBluetoothAudioMode { mac, name, mode });
                self.snapshot = self.sys_ctrl.snapshot();
                self.status_note = "Bluetooth audio mode updated".to_string();
                self.needs_redraw = true;
            }
            HitAction::ToggleStreamMute { is_input, index } => {
                self.sys_ctrl
                    .send(SysCommand::ToggleStreamMute { is_input, index });
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::CycleStreamDevice { is_input, index } => {
                let devices: Vec<&AudioDevice> = if is_input {
                    self.snapshot.visible_sources().collect()
                } else {
                    self.snapshot.visible_sinks().collect()
                };
                if !devices.is_empty() {
                    let stream_opt = if is_input {
                        self.snapshot.source_outputs.iter().find(|s| s.index == index)
                    } else {
                        self.snapshot.sink_inputs.iter().find(|s| s.index == index)
                    };
                    if let Some(stream) = stream_opt {
                        let cur_pos = devices
                            .iter()
                            .position(|d| d.index == stream.device_index)
                            .unwrap_or(0);
                        let next_dev = devices[(cur_pos + 1) % devices.len()];
                        self.sys_ctrl.send(SysCommand::MoveStream {
                            is_input,
                            index,
                            target: next_dev.name.clone(),
                        });
                        self.snapshot = self.sys_ctrl.snapshot();
                        self.needs_redraw = true;
                    }
                }
            }
            HitAction::ToggleWifi => {
                self.sys_ctrl.send(SysCommand::ToggleWifi);
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::ToggleBluetooth => {
                let next_on = !self.snapshot.bluetooth_on;
                self.sys_ctrl.send(SysCommand::SetBluetoothPower {
                    enabled: next_on,
                    startup_enforce: false,
                });
                self.config.saved_bluetooth_enabled = Some(next_on);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(if next_on {
                    "Bluetooth enabled (saved)"
                } else {
                    "Bluetooth disabled (saved)"
                });
            }
            HitAction::ScanBluetooth => {
                self.sys_ctrl.send(SysCommand::ScanBluetooth);
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::ConnectBluetooth(mac) => {
                self.sys_ctrl.send(SysCommand::ConnectBluetooth { mac });
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::DisconnectBluetooth(mac) => {
                self.sys_ctrl.send(SysCommand::DisconnectBluetooth { mac });
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::ForgetBluetooth(mac) => {
                self.sys_ctrl.send(SysCommand::ForgetBluetooth { mac });
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::RespondBtPairing {
                prompt_id,
                accepted,
                use_input,
            } => {
                let input = if accepted && use_input {
                    let trimmed = self.bt_pin_draft.trim();
                    if !trimmed.is_empty() {
                        Some(trimmed.to_string())
                    } else {
                        None
                    }
                } else {
                    None
                };
                self.bt_pin_draft.clear();
                self.active_text_field = None;
                self.sys_ctrl.send(SysCommand::RespondBluetoothPairing {
                    prompt_id,
                    accepted,
                    input,
                });
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::SubmitBtPinCode { prompt_id, pin } => {
                self.bt_pin_draft.clear();
                self.active_text_field = None;
                self.sys_ctrl.send(SysCommand::RespondBluetoothPairing {
                    prompt_id,
                    accepted: true,
                    input: Some(pin),
                });
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::SetPowerProfile(profile) => {
                self.sys_ctrl.send(SysCommand::SetPowerProfile {
                    profile: profile.clone(),
                });
                self.config.saved_power_profile = Some(profile.clone());
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config(&format!("Power profile: {profile}"));
            }
            HitAction::SetTerminal(cmd) => {
                self.config.terminal_cmd = cmd.clone();
                self.save_config(&format!("Terminal -> {cmd}"));
            }
            HitAction::SetBrowser(cmd) => {
                self.config.browser_cmd = cmd.clone();
                self.save_config(&format!("Browser -> {cmd}"));
            }
            HitAction::SetFiles(cmd) => {
                self.config.files_cmd = cmd.clone();
                self.save_config(&format!("Files -> {cmd}"));
            }
            HitAction::SetLauncher(cmd) => {
                self.config.launcher_cmd = cmd.clone();
                self.save_config(&format!("Launcher -> {cmd}"));
            }
            HitAction::ToggleAutoTerminalLogin => {
                self.config.auto_launch_terminal_on_login =
                    !self.config.auto_launch_terminal_on_login;
                self.save_config("Login terminal toggled");
            }
            HitAction::ToggleAutostart(cmd) => {
                if let Some(pos) = self.config.autostart.iter().position(|c| c == &cmd) {
                    self.config.autostart.remove(pos);
                } else {
                    self.config.autostart.push(cmd);
                }
                self.save_config("Autostart updated");
            }
            HitAction::ToggleDnd => {
                self.config.notifications_dnd = !self.config.notifications_dnd;
                self.save_config(if self.config.notifications_dnd {
                    "Notifications Do Not Disturb ON"
                } else {
                    "Notifications Do Not Disturb OFF"
                });
            }
            HitAction::ToggleNotifSnooze => {
                self.config.allow_notification_snooze = !self.config.allow_notification_snooze;
                self.save_config("Notification snooze updated");
            }
            HitAction::ToggleHideSilentStatusBar => {
                self.config.hide_silent_notifications_in_status_bar =
                    !self.config.hide_silent_notifications_in_status_bar;
                self.save_config("Status bar silent visibility updated");
            }
            HitAction::ToggleNotifCooldown => {
                self.config.notification_cooldown_enabled = !self.config.notification_cooldown_enabled;
                self.save_config("Notification cooldown updated");
            }
            HitAction::ToggleNotifOrganizer => {
                self.config.notification_organizer_enabled = !self.config.notification_organizer_enabled;
                self.save_config("Notification Organizer updated");
            }
            HitAction::ToggleOrganizerSilenceCat(cat) => {
                if let Some(pos) = self
                    .config
                    .organized_silenced_categories
                    .iter()
                    .position(|c| c.eq_ignore_ascii_case(&cat))
                {
                    self.config.organized_silenced_categories.remove(pos);
                } else {
                    self.config.organized_silenced_categories.push(cat);
                }
                self.save_config("Organizer silenced categories updated");
            }
            HitAction::ToggleNotifSummaries => {
                self.config.notification_summaries_enabled = !self.config.notification_summaries_enabled;
                self.save_config("Notification summaries updated");
            }
            HitAction::ToggleNotifHistory => {
                self.config.notification_history_enabled = !self.config.notification_history_enabled;
                self.save_config("Notification history updated");
            }
            HitAction::ClearNotifHistory => {
                clear_persisted_notification_history();
                self.notif_history.clear();
                self.status_note = "Cleared notification history".to_string();
                self.needs_redraw = true;
            }
            HitAction::TogglePriorityConversation(key) => {
                if let Some(pos) = self
                    .config
                    .priority_conversations
                    .iter()
                    .position(|k| k.eq_ignore_ascii_case(&key))
                {
                    self.config.priority_conversations.remove(pos);
                } else {
                    self.config.priority_conversations.push(key);
                }
                self.save_config("Priority conversations updated");
            }
            HitAction::ToggleAppNotifDisabled(app_name) => {
                let key = normalize_app_key(&app_name);
                if let Some(pos) = self
                    .config
                    .disabled_notification_apps
                    .iter()
                    .position(|a| normalize_app_key(a) == key)
                {
                    self.config.disabled_notification_apps.remove(pos);
                } else {
                    self.config.disabled_notification_apps.push(key);
                }
                self.save_config("App notification toggle updated");
            }
            HitAction::ToggleAppNotifSilent(app_name) => {
                let key = normalize_app_key(&app_name);
                if let Some(pos) = self
                    .config
                    .silent_notification_apps
                    .iter()
                    .position(|a| normalize_app_key(a) == key)
                {
                    self.config.silent_notification_apps.remove(pos);
                } else {
                    self.config.silent_notification_apps.push(key);
                }
                self.save_config("App silent notification toggle updated");
            }
            HitAction::FocusTextField(field) => {
                self.active_text_field = Some(field);
                self.status_note = "Typing active — press Enter or click another control when done".to_string();
                self.needs_redraw = true;
            }
            HitAction::AppLibFilterCategory(cat) => {
                self.app_filter_category = cat;
                self.needs_redraw = true;
            }
            HitAction::AppLibSearchAllCategories => {
                self.app_filter_category = AppCategory::All;
                self.needs_redraw = true;
            }
            HitAction::ClearAppLibSearch => {
                self.app_filter_query.clear();
                self.needs_redraw = true;
            }
            HitAction::SelectAppForEdit(id) => {
                self.active_text_field = None;
                self.select_app_for_edit(&id);
                self.needs_redraw = true;
            }
            HitAction::EditSetCategory(cat) => {
                self.edit_category = cat;
                self.needs_redraw = true;
            }
            HitAction::EditSetBadgeColor(col) => {
                self.edit_badge_color = col;
                self.edit_badge_hex = format!("#{:02X}{:02X}{:02X}", col[0], col[1], col[2]);
                self.needs_redraw = true;
            }
            HitAction::EditToggleTerminal => {
                self.edit_terminal = !self.edit_terminal;
                self.needs_redraw = true;
            }
            HitAction::EditToggleHidden => {
                self.edit_hidden = !self.edit_hidden;
                self.needs_redraw = true;
            }
            HitAction::EditCycleGameOverride => {
                self.edit_game_override = match self.edit_game_override {
                    None => Some(true),
                    Some(true) => Some(false),
                    Some(false) => None,
                };
                self.needs_redraw = true;
            }
            HitAction::SaveAppEdit => {
                let Some(id) = self.selected_app_id.clone() else {
                    return;
                };
                if let Some(parsed) = parse_hex_rgb(&self.edit_badge_hex) {
                    self.edit_badge_color = parsed;
                }
                let kws: Vec<String> = self
                    .edit_keywords
                    .split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .map(str::to_string)
                    .collect();
                let is_custom = self
                    .desktop_apps
                    .iter()
                    .find(|a| a.id == id)
                    .is_some_and(|a| a.is_custom);
                if is_custom {
                    self.app_store.upsert_custom_app(CustomAppEntry {
                        id: id.clone(),
                        name: self.edit_name.trim().to_string(),
                        comment: self.edit_comment.trim().to_string(),
                        exec_line: self.edit_exec.trim().to_string(),
                        terminal: self.edit_terminal,
                        category: self.edit_category,
                        custom_category: if self.edit_custom_cat.trim().is_empty() {
                            None
                        } else {
                            Some(self.edit_custom_cat.trim().to_string())
                        },
                        badge_color: self.edit_badge_color,
                        keywords: kws,
                        is_game_override: self.edit_game_override,
                    });
                } else {
                    self.app_store.upsert_override(AppOverrideEntry {
                        id: id.clone(),
                        name: Some(self.edit_name.trim().to_string()),
                        comment: Some(self.edit_comment.trim().to_string()),
                        exec_line: Some(self.edit_exec.trim().to_string()),
                        terminal: Some(self.edit_terminal),
                        category: Some(self.edit_category),
                        custom_category: Some(self.edit_custom_cat.trim().to_string()),
                        badge_color: Some(self.edit_badge_color),
                        keywords: Some(kws),
                        hidden: self.edit_hidden,
                        is_game_override: self.edit_game_override,
                    });
                }
                if self.app_store.save() {
                    self.reload_app_library("Saved app library changes (live in Start Menu)");
                }
            }
            HitAction::ResetAppOverride => {
                if let Some(ref id) = self.selected_app_id.clone() {
                    self.app_store.remove_override(id);
                    if self.app_store.save() {
                        self.reload_app_library("Reset app values to detected defaults");
                    }
                }
            }
            HitAction::DeleteCustomApp(id) => {
                self.app_store.remove_custom_app(&id);
                if self.app_store.save() {
                    if self.selected_app_id.as_deref() == Some(&id) {
                        self.selected_app_id = None;
                    }
                    self.reload_app_library("Removed custom app");
                }
            }
            HitAction::ToggleNewAppForm => {
                self.show_new_app_form = !self.show_new_app_form;
                if self.show_new_app_form {
                    self.active_text_field = Some(AppTextField::NewAppName);
                }
                self.needs_redraw = true;
            }
            HitAction::NewAppSetCategory(cat) => {
                self.new_app_category = cat;
                self.needs_redraw = true;
            }
            HitAction::NewAppToggleTerminal => {
                self.new_app_terminal = !self.new_app_terminal;
                self.needs_redraw = true;
            }
            HitAction::CreateCustomApp => {
                if self.new_app_name.trim().is_empty()
                    || parse_exec_args(&self.new_app_exec).is_empty()
                {
                    self.status_note = "Enter both Name and Exec command to add an app".to_string();
                    self.needs_redraw = true;
                    return;
                }
                let id = generate_custom_id(&self.new_app_name);
                let kws = self
                    .new_app_keywords
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                self.app_store.upsert_custom_app(CustomAppEntry {
                    id: id.clone(),
                    name: self.new_app_name.trim().to_string(),
                    comment: self.new_app_comment.trim().to_string(),
                    exec_line: self.new_app_exec.trim().to_string(),
                    terminal: self.new_app_terminal,
                    category: self.new_app_category,
                    custom_category: if self.new_app_custom_cat.trim().is_empty() {
                        None
                    } else {
                        Some(self.new_app_custom_cat.trim().to_string())
                    },
                    badge_color: self.config.accent_rgb(),
                    keywords: kws,
                    is_game_override: None,
                });
                if self.app_store.save() {
                    self.new_app_name.clear();
                    self.new_app_comment.clear();
                    self.new_app_exec.clear();
                    self.new_app_custom_cat.clear();
                    self.new_app_keywords.clear();
                    self.show_new_app_form = false;
                    self.active_text_field = None;
                    self.selected_app_id = Some(id);
                    self.reload_app_library("Added custom app to library");
                }
            }
            HitAction::ToggleNewRuleForm => {
                self.show_new_rule_form = !self.show_new_rule_form;
                if self.show_new_rule_form {
                    self.active_text_field = Some(AppTextField::NewRuleCategory);
                }
                self.needs_redraw = true;
            }
            HitAction::NewRuleSetBuiltinCat(cat) => {
                self.new_rule_builtin = cat;
                self.needs_redraw = true;
            }
            HitAction::CreateCategoryRule => {
                let kws: Vec<String> = self
                    .new_rule_keywords
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                if self.new_rule_category.trim().is_empty() || kws.is_empty() {
                    self.status_note = "Enter category name and comma-separated keywords".to_string();
                    self.needs_redraw = true;
                    return;
                }
                self.app_store.category_rules.push(CustomCategoryRule {
                    category_name: self.new_rule_category.trim().to_string(),
                    keywords: kws,
                    builtin_category: self.new_rule_builtin,
                });
                if self.app_store.save() {
                    self.new_rule_category.clear();
                    self.new_rule_keywords.clear();
                    self.show_new_rule_form = false;
                    self.active_text_field = None;
                    self.reload_app_library("Added category detection rule");
                }
            }
            HitAction::DeleteCategoryRule(idx) => {
                if idx < self.app_store.category_rules.len() {
                    self.app_store.category_rules.remove(idx);
                    if self.app_store.save() {
                        self.reload_app_library("Removed category rule");
                    }
                }
            }
            HitAction::RescanAppLibraryNow => {
                let _ = scan_desktop_apps();
                self.reload_app_library("Rescanned desktop apps & overrides");
            }
            HitAction::ToggleCheckGithubUpdates => {
                self.config.check_github_updates = !self.config.check_github_updates;
                self.save_config("GitHub release check toggled");
            }
            HitAction::CheckUpdatesNow => {
                send_external_cmd("check-updates");
                self.status_note = "Checking GitHub releases & local build...".to_string();
                self.needs_redraw = true;
            }
            HitAction::DownloadUpdateOnly => {
                send_external_cmd("download-update");
                self.status_note = "Downloading & verifying GitHub update archive...".to_string();
                self.needs_redraw = true;
            }
            HitAction::DownloadAndInstallUpdate => {
                send_external_cmd("install-update");
                self.status_note = "Downloading, verifying & installing update...".to_string();
                self.needs_redraw = true;
            }
            HitAction::OpenGitHubReleasesPage => {
                let url = self
                    .update_status
                    .github_release_url
                    .clone()
                    .or_else(|| self.update_status.github_known_release_url.clone())
                    .unwrap_or_else(|| {
                        let repo = self.config.github_update_repo.trim();
                        if repo.is_empty() {
                            "https://github.com/simonjuniorj/velox-wm/releases".to_string()
                        } else {
                            format!("https://github.com/{repo}/releases")
                        }
                    });
                open_trusted_https_url(&url);
                self.status_note = format!("Opened {url}");
                self.needs_redraw = true;
            }
            HitAction::OpenVeloxWebPage => {
                let url = "https://simonjuniorj.github.io/velox-wm/";
                open_trusted_https_url(url);
                self.status_note = format!("Opened {url}");
                self.needs_redraw = true;
            }
            HitAction::SeamlessReloadWm => {
                send_external_cmd("confirm-reload");
                self.status_note =
                    "Opened snapshot & reload confirmation dialog in Velox WM".to_string();
                self.needs_redraw = true;
            }
            HitAction::ToggleShowSystemProcs => {
                let next = !self.config.show_system_processes;
                self.config.show_system_processes = next;
                self.sys_ctrl.send(SysCommand::SetShowSystemProcesses { enabled: next });
                self.sys_ctrl.send(SysCommand::RefreshNow);
                self.snapshot = self.sys_ctrl.snapshot();
                self.save_config("Background filter updated");
            }
            HitAction::KillProcess { pids, force } => {
                self.sys_ctrl.send(SysCommand::KillProcess { pids, force });
                self.snapshot = self.sys_ctrl.snapshot();
                self.status_note = if force {
                    "Force-terminated background app".to_string()
                } else {
                    "Closing background app cleanly...".to_string()
                };
                self.needs_redraw = true;
            }
            HitAction::RefreshSnapshot => {
                self.sys_ctrl.send(SysCommand::RefreshNow);
                self.snapshot = self.sys_ctrl.snapshot();
                self.needs_redraw = true;
            }
            HitAction::MoveTaskbarTile { tile, delta } => {
                if self.config.move_taskbar_tile(&tile, delta) {
                    self.save_config("Taskbar tile order updated");
                }
            }
            HitAction::ToggleTaskbarTile(tile) => {
                if self.config.toggle_taskbar_tile_visible(&tile) {
                    self.save_config("Taskbar tile visibility updated");
                }
            }
            HitAction::ResetTaskbarTiles => {
                self.config.reset_taskbar_tiles();
                self.save_config("Taskbar tiles reset to default");
            }
            HitAction::MoveQuickPanelTile { tile, delta } => {
                if self.config.move_quick_panel_tile(&tile, delta) {
                    self.save_config("Quick panel tile order updated");
                }
            }
            HitAction::ToggleMinimalViewConfig => {
                self.config.minimal_view_enabled = !self.config.minimal_view_enabled;
                self.save_config("Compact window Minimal View updated");
            }
            HitAction::SetKbLayout(code) => {
                if self.config.kb_layout != code {
                    self.config.kb_layout = code.clone();
                    self.config.kb_variant.clear();
                    self.config.kb_extra_layouts.retain(|c| c != &code);
                }
                self.save_config(&format!("Keyboard layout: {code}"));
            }
            HitAction::SetKbVariant(variant) => {
                self.config.kb_variant = variant.clone();
                let label = if variant.is_empty() {
                    "default (Programmer)".to_string()
                } else {
                    variant
                };
                self.save_config(&format!("Keyboard variant: {label}"));
            }
            HitAction::SetKbOptions(opts) => {
                self.config.kb_options = opts.clone();
                self.save_config("XKB layout switch shortcut updated");
            }
            HitAction::ToggleExtraKbLayout(code) => {
                if self.config.toggle_extra_kb_layout(&code) {
                    self.save_config(&format!(
                        "Keyboard layouts: {}",
                        self.config.effective_kb_layouts_csv()
                    ));
                }
            }
            HitAction::CycleKbLayoutNow => {
                let next = self.config.cycle_kb_layout();
                self.save_config(&format!("Switched active layout to: {next}"));
            }
            HitAction::StepKbLayoutPage(delta) => {
                let next = (self.kb_layout_page as isize + delta).max(0) as usize;
                self.kb_layout_page = next;
                self.needs_redraw = true;
            }
            HitAction::ClearKbLayoutSearch => {
                self.kb_search_query.clear();
                self.kb_layout_page = 0;
                self.needs_redraw = true;
            }
            HitAction::StartCaptureShortcut(id) => {
                self.active_text_field = None;
                self.capturing_pending_super = false;
                if self.capturing_shortcut_id.as_deref() == Some(id.as_str()) {
                    self.capturing_shortcut_id = None;
                    self.status_note = "Shortcut capture cancelled".to_string();
                } else {
                    self.capturing_shortcut_id = Some(id);
                    self.status_note =
                        "Press desired key combination (Esc to cancel)".to_string();
                }
                self.needs_redraw = true;
            }
            HitAction::ResetShortcut(id) => {
                self.capturing_shortcut_id = None;
                self.capturing_pending_super = false;
                self.config.set_custom_shortcut(&id, None);
                self.save_config("Shortcut reset to default");
            }
            HitAction::ResetAllShortcuts => {
                self.capturing_shortcut_id = None;
                self.capturing_pending_super = false;
                self.config.custom_shortcuts.clear();
                self.save_config("All shortcuts reset to defaults");
            }
            HitAction::SetTaskbarAppAlignment(align) => {
                self.config.taskbar_app_alignment = align;
                self.save_config(&format!("Taskbar app alignment: {}", align.short_label()));
            }
            HitAction::ToggleDynamicClassicOnExpand => {
                self.config.dynamic_classic_on_expand = !self.config.dynamic_classic_on_expand;
                self.save_config(if self.config.dynamic_classic_on_expand {
                    "Auto Classic Dock on Expanded Apps ON (Anti Burn-In)"
                } else {
                    "Auto Classic Dock on Expanded Apps OFF"
                });
            }
            HitAction::SetInitialVisibleWorkspaces(count) => {
                self.config.initial_visible_workspaces = count.clamp(1, 9);
                self.save_config(&format!("Initial workspaces shown: {}", self.config.initial_visible_workspaces));
            }
            HitAction::SetTaskbarExpansionMode(mode) => {
                self.config.taskbar_expansion_mode = mode;
                self.save_config(&format!("Tile expansion mode: {}", mode.label()));
            }
            HitAction::SetTaskbarAppTileStyle(style) => {
                self.config.taskbar_app_tile_style = style;
                self.save_config(&format!("Taskbar app tiles: {}", style.label()));
            }
            HitAction::SetMultiMonitorTaskbar(mode) => {
                self.config.multi_monitor_taskbar = mode;
                self.save_config(&format!("Multi-monitor taskbar: {}", mode.short_label()));
            }
            HitAction::ToggleTaskbarPerMonitorWindows => {
                self.config.taskbar_per_monitor_windows = !self.config.taskbar_per_monitor_windows;
                self.save_config(if self.config.taskbar_per_monitor_windows {
                    "Taskbar filters open apps per monitor ON"
                } else {
                    "Taskbars show all active workspace apps"
                });
            }
            HitAction::ToggleTaskbarSingleTray => {
                self.config.taskbar_single_tray = !self.config.taskbar_single_tray;
                self.save_config(if self.config.taskbar_single_tray {
                    "Quick tray shown only on rightmost monitor ON"
                } else {
                    "Quick tray duplicated on every monitor"
                });
            }
            HitAction::ToggleTaskbarDynamicWidth => {
                self.config.taskbar_dynamic_width = !self.config.taskbar_dynamic_width;
                self.save_config(if self.config.taskbar_dynamic_width {
                    "Dynamic window-matched taskbar width ON"
                } else {
                    "Full-width taskbar ON"
                });
            }
            HitAction::ToggleAltTabMonitorOnly => {
                self.config.alt_tab_current_monitor_only =
                    !self.config.alt_tab_current_monitor_only;
                self.save_config(if self.config.alt_tab_current_monitor_only {
                    "Alt+Tab scoped to active monitor ON"
                } else {
                    "Alt+Tab shows windows across all monitors"
                });
            }
            HitAction::OpenAppCtxMenu { app_id, x, y } => {
                self.app_ctx_menu = Some((app_id, x, y));
                self.needs_redraw = true;
            }
            HitAction::CloseAppCtxMenu => {
                self.app_ctx_menu = None;
                self.needs_redraw = true;
            }
            HitAction::AppCtxSelectForEdit(id) => {
                self.app_ctx_menu = None;
                self.select_app_for_edit(&id);
                self.active_text_field = Some(AppTextField::EditName);
                self.status_note = format!("Editing {id} properties");
                self.needs_redraw = true;
            }
            HitAction::AppCtxLaunch(id) => {
                self.app_ctx_menu = None;
                if let Some(app) = self.desktop_apps.iter().find(|a| a.id == id).cloned() {
                    let wd = std::env::var("WAYLAND_DISPLAY").ok();
                    let xd = std::env::var("DISPLAY").ok();
                    app.launch(&self.config.terminal_cmd, wd.as_deref(), xd.as_deref());
                    self.status_note = format!("Launched {}", app.name);
                }
                self.needs_redraw = true;
            }
            HitAction::AppCtxToggleTerminal(id) => {
                self.app_ctx_menu = None;
                self.select_app_for_edit(&id);
                self.edit_terminal = !self.edit_terminal;
                self.execute_action(HitAction::SaveAppEdit);
            }
            HitAction::AppCtxCycleGame(id) => {
                self.app_ctx_menu = None;
                self.select_app_for_edit(&id);
                self.edit_game_override = match self.edit_game_override {
                    None => Some(true),
                    Some(true) => Some(false),
                    Some(false) => None,
                };
                self.execute_action(HitAction::SaveAppEdit);
            }
            HitAction::AppCtxToggleHidden(id) => {
                self.app_ctx_menu = None;
                self.select_app_for_edit(&id);
                self.edit_hidden = !self.edit_hidden;
                self.execute_action(HitAction::SaveAppEdit);
            }
            HitAction::SliderTrack { .. } => {}
        }
    }

    fn draw_toggle_pill(
        &mut self,
        x: i32,
        y: i32,
        label: &str,
        sub: &str,
        active: bool,
        action: HitAction,
    ) {
        let accent = self.config.accent_rgb();
        if self.drawing_content && !self.is_y_visible(y, 56) {
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;
        let card_w = (w - SIDEBAR_W - 60).max(260);
        let row_h = 54;
        let hovered = self.hovered_rect(HitRect::new(x, y, card_w, row_h));
        let bg = if hovered {
            [30, 42, 68, 235]
        } else {
            [20, 29, 49, 225]
        };
        fill_rounded_rect(&mut self.rgba_buf, w, h, x, y, card_w, row_h, 11, bg);
        stroke_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            x,
            y,
            card_w,
            row_h,
            11,
            1,
            if active {
                [accent[0], accent[1], accent[2], 145]
            } else {
                [72, 92, 132, 95]
            },
        );
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            x + 14,
            y + 10,
            card_w - 92,
            label,
            14.0,
            [236, 242, 255, 255],
        );
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            x + 14,
            y + 30,
            card_w - 92,
            sub,
            11.5,
            [154, 170, 200, 235],
        );

        let sw = 48;
        let sh = 24;
        let sx = x + card_w - sw - 14;
        let sy = y + (row_h - sh) / 2;
        let track_col = if active {
            [accent[0], accent[1], accent[2], 245]
        } else {
            [56, 68, 96, 235]
        };
        fill_rounded_rect(&mut self.rgba_buf, w, h, sx, sy, sw, sh, 12, track_col);
        let knob_cx = if active { sx + sw - 12 } else { sx + 12 };
        fill_circle(
            &mut self.rgba_buf,
            w,
            h,
            knob_cx,
            sy + sh / 2,
            8,
            [245, 249, 255, 255],
        );

        self.hit_regions.push(HitRegion {
            rect: HitRect::new(x, y, card_w, row_h),
            action,
        });
    }

    fn draw_slider_row(
        &mut self,
        x: i32,
        y: i32,
        label: &str,
        value_label: &str,
        ratio: f32,
        target: SliderTarget,
    ) {
        let accent = self.config.accent_rgb();
        if self.drawing_content && !self.is_y_visible(y, 60) {
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;
        let card_w = (w - SIDEBAR_W - 60).max(260);
        let row_h = 58;
        fill_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            x,
            y,
            card_w,
            row_h,
            11,
            [20, 29, 49, 225],
        );
        stroke_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            x,
            y,
            card_w,
            row_h,
            11,
            1,
            [72, 92, 132, 95],
        );
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            x + 14,
            y + 9,
            card_w - 130,
            label,
            13.5,
            [236, 242, 255, 255],
        );
        let val_w = self.painter.measure_text(value_label, 13.0);
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            x + card_w - val_w - 14,
            y + 9,
            110,
            value_label,
            13.0,
            [accent[0], accent[1], accent[2], 255],
        );

        let track_x = x + 14;
        let track_y = y + 36;
        let track_w = card_w - 28;
        self.draw_inline_slider_track(track_x, track_y, track_w, ratio, target);
    }

    fn draw_inline_slider_track(
        &mut self,
        track_x: i32,
        track_y: i32,
        track_w: i32,
        ratio: f32,
        target: SliderTarget,
    ) {
        let accent = self.config.accent_rgb();
        if self.drawing_content && !self.is_y_visible(track_y - 12, 28) {
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;
        let track_h = 8;
        fill_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            track_x,
            track_y,
            track_w,
            track_h,
            4,
            [44, 58, 88, 240],
        );
        let fill_w = ((track_w as f32 * ratio.clamp(0.0, 1.0)).round() as i32).max(6);
        fill_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            track_x,
            track_y,
            fill_w,
            track_h,
            4,
            [accent[0], accent[1], accent[2], 245],
        );
        let knob_x = track_x + (track_w as f32 * ratio.clamp(0.0, 1.0)).round() as i32;
        let knob_min = track_x + 6;
        let knob_max = (track_x + track_w - 6).max(knob_min);
        fill_circle(
            &mut self.rgba_buf,
            w,
            h,
            knob_x.clamp(knob_min, knob_max),
            track_y + track_h / 2,
            7,
            [246, 250, 255, 255],
        );

        let hit = HitRect::new(track_x, track_y - 12, track_w, 28);
        self.hit_regions.push(HitRegion {
            rect: hit,
            action: HitAction::SliderTrack { target, rect: hit },
        });
    }

    fn draw_chip_button(
        &mut self,
        x: i32,
        y: i32,
        cw: i32,
        ch: i32,
        text: &str,
        selected: bool,
        dot_rgb: Option<[u8; 3]>,
        action: HitAction,
    ) {
        let accent = self.config.accent_rgb();
        if self.drawing_content && !self.is_y_visible(y, ch + 2) {
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;
        let rect = HitRect::new(x, y, cw, ch);
        let hovered = self.hovered_rect(rect);
        let bg = if selected {
            [accent[0], accent[1], accent[2], 210]
        } else if hovered {
            [42, 58, 92, 235]
        } else {
            [25, 36, 60, 225]
        };
        fill_rounded_rect(&mut self.rgba_buf, w, h, x, y, cw, ch, 9, bg);
        stroke_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            x,
            y,
            cw,
            ch,
            9,
            1,
            if selected {
                [235, 245, 255, 190]
            } else {
                [84, 108, 150, 105]
            },
        );
        let text_x = if let Some(rgb) = dot_rgb {
            fill_circle(
                &mut self.rgba_buf,
                w,
                h,
                x + 15,
                y + ch / 2,
                6,
                [rgb[0], rgb[1], rgb[2], 255],
            );
            x + 27
        } else {
            x + 11
        };
        let ty = y + ((ch - 13) / 2).max(2);
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            text_x,
            ty,
            cw - (text_x - x) - 8,
            text,
            12.5,
            [244, 248, 255, 255],
        );
        self.hit_regions.push(HitRegion { rect, action });
    }

    fn hovered_rect(&self, rect: HitRect) -> bool {
        rect.contains(self.pointer_x, self.pointer_y)
    }

    fn render_ui(&mut self, qh: &QueueHandle<Self>) {
        if !self.configured || self.width == 0 || self.height == 0 {
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;
        let byte_len = (w * h * 4) as usize;
        if self.rgba_buf.len() != byte_len {
            self.rgba_buf.resize(byte_len, 0);
        } else {
            self.rgba_buf.fill(0);
        }
        self.hit_regions.clear();
        self.app_row_rects.clear();

        let accent = self.config.accent_rgb();
        let radius = if self.maximized { 0 } else { WINDOW_RADIUS };

        // Outer glass-dark shell backdrop + outer border
        fill_rounded_rect(&mut self.rgba_buf, w, h, 0, 0, w, h, radius, [10, 15, 28, 246]);
        stroke_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            0,
            0,
            w,
            h,
            radius,
            1,
            [92, 126, 192, 128],
        );

        // Sidebar panel
        fill_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            8,
            TITLEBAR_H + 4,
            SIDEBAR_W - 14,
            h - TITLEBAR_H - 12,
            11,
            [14, 21, 38, 238],
        );

        // Sidebar tabs
        let mut tab_y = TITLEBAR_H + 12;
        for tab in SettingsTab::ALL {
            let active = self.active_tab == tab;
            let rect = HitRect::new(16, tab_y, SIDEBAR_W - 30, 44);
            let hovered = self.hovered_rect(rect);
            let bg = if active {
                [accent[0], accent[1], accent[2], 210]
            } else if hovered {
                [32, 46, 76, 225]
            } else {
                [20, 30, 52, 185]
            };
            fill_rounded_rect(&mut self.rgba_buf, w, h, rect.x, rect.y, rect.w, rect.h, 10, bg);
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                rect.x + 12,
                rect.y + 6,
                rect.w - 20,
                tab.title(),
                12.5,
                [246, 249, 255, 255],
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                rect.x + 12,
                rect.y + 24,
                rect.w - 20,
                tab.subtitle(),
                9.5,
                if active {
                    [236, 244, 255, 240]
                } else {
                    [150, 168, 200, 220]
                },
            );
            self.hit_regions.push(HitRegion {
                rect,
                action: HitAction::SelectTab(tab),
            });
            tab_y += 49;
        }

        // Content area (scrolled vertically, clipped via top/bottom masking before titlebar & footer)
        let cx = SIDEBAR_W + 18;
        let card_w = (w - SIDEBAR_W - 60).max(260);
        let mut cy = TITLEBAR_H + 18 - self.scroll_y;
        let content_top = TITLEBAR_H + 4;
        self.drawing_content = true;

        match self.active_tab {
            SettingsTab::Personalize => {
                self.draw_section_header(cx, &mut cy, "Theme Accent Color");
                let cols = ((card_w + 10) / 138).max(2);
                let chip_w = (card_w - (cols - 1) * 10) / cols;
                for (i, (name, rgb)) in ACCENT_PRESETS.iter().enumerate() {
                    let row = (i as i32) / cols;
                    let col = (i as i32) % cols;
                    let selected = self.config.accent_theme.eq_ignore_ascii_case(name);
                    self.draw_chip_button(
                        cx + col * (chip_w + 10),
                        cy + row * 40,
                        chip_w,
                        32,
                        name,
                        selected,
                        Some(*rgb),
                        HitAction::SetAccent((*name).to_string()),
                    );
                }
                let rows = ((ACCENT_PRESETS.len() as i32 + cols - 1) / cols).max(1);
                cy += rows * 40 + 10;

                self.draw_section_header(cx, &mut cy, "Wallpaper Preset & Source");
                let wcols = ((card_w + 10) / 138).max(2);
                let wchip_w = (card_w - (wcols - 1) * 10) / wcols;
                for (i, preset) in WALLPAPER_PRESETS.iter().enumerate() {
                    let row = (i as i32) / wcols;
                    let col = (i as i32) % wcols;
                    let selected = !self.config.use_custom_wallpaper
                        && self.config.wallpaper_preset.eq_ignore_ascii_case(preset);
                    self.draw_chip_button(
                        cx + col * (wchip_w + 10),
                        cy + row * 40,
                        wchip_w,
                        32,
                        preset,
                        selected,
                        None,
                        HitAction::SetWallpaperPreset((*preset).to_string()),
                    );
                }
                let wrows = ((WALLPAPER_PRESETS.len() as i32 + wcols - 1) / wcols).max(1);
                cy += wrows * 40 + 8;

                let wp_sub = self
                    .config
                    .resolve_wallpaper_path()
                    .map(|p| format!("Found: {}", p.display()))
                    .unwrap_or_else(|| {
                        "Place ~/.config/velox-wm/wallpaper.jpg or .png to use custom image"
                            .to_string()
                    });
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Use Custom Wallpaper Image",
                    &wp_sub,
                    self.config.use_custom_wallpaper,
                    HitAction::ToggleCustomWallpaper,
                );
                cy += 64;

                self.draw_section_header(cx, &mut cy, "ChromeOS Shelf & Window Styling");
                let half = (card_w - 10) / 2;
                self.draw_chip_button(
                    cx,
                    cy,
                    half,
                    34,
                    "Shelf: Bottom",
                    self.config.panel_position == PanelPosition::Bottom,
                    None,
                    HitAction::SetPanelPos(PanelPosition::Bottom),
                );
                self.draw_chip_button(
                    cx + half + 10,
                    cy,
                    half,
                    34,
                    "Shelf: Top",
                    self.config.panel_position == PanelPosition::Top,
                    None,
                    HitAction::SetPanelPos(PanelPosition::Top),
                );
                cy += 42;
                self.draw_chip_button(
                    cx,
                    cy,
                    half,
                    34,
                    "Style: ChromeOS Pill",
                    self.config.shelf_style == ShelfStyle::Floating,
                    None,
                    HitAction::SetShelfStyle(ShelfStyle::Floating),
                );
                self.draw_chip_button(
                    cx + half + 10,
                    cy,
                    half,
                    34,
                    "Style: Full Width Bar",
                    self.config.shelf_style == ShelfStyle::Full,
                    None,
                    HitAction::SetShelfStyle(ShelfStyle::Full),
                );
                cy += 44;

                let corner_val = format!("{} px", self.config.corner_radius);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Window Corner Radius",
                    &corner_val,
                    self.config.corner_radius as f32 / 24.0,
                    SliderTarget::CornerRadius,
                );
                cy += 66;
                let bw_val = format!("{} px", self.config.border_width);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Focused Window Border Width",
                    &bw_val,
                    self.config.border_width as f32 / 6.0,
                    SliderTarget::BorderWidth,
                );
                cy += 66;
                let ph_val = format!("{} px", self.config.panel_height);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Taskbar Height",
                    &ph_val,
                    (self.config.panel_height - 34) as f32 / 30.0,
                    SliderTarget::PanelHeight,
                );
                cy += 66;
                let po_val = format!("{} / 255", self.config.panel_opacity);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Taskbar Opacity",
                    &po_val,
                    (self.config.panel_opacity.saturating_sub(140)) as f32 / 115.0,
                    SliderTarget::PanelOpacity,
                );
                cy += 68;

                self.draw_section_header(cx, &mut cy, "Taskbar Open App Alignment");
                let align_w = (card_w - 20) / 3;
                for (i, align) in [
                    TaskbarAppAlignment::Left,
                    TaskbarAppAlignment::Center,
                    TaskbarAppAlignment::Right,
                ]
                .into_iter()
                .enumerate()
                {
                    self.draw_chip_button(
                        cx + i as i32 * (align_w + 10),
                        cy,
                        align_w,
                        34,
                        align.label(),
                        self.config.taskbar_app_alignment == align,
                        None,
                        HitAction::SetTaskbarAppAlignment(align),
                    );
                }
                cy += 46;

                self.draw_section_header(cx, &mut cy, "Quick Tile Click Behavior (Dynamic Expansion)");
                let exp_w = (card_w - 10) / 2;
                for (i, mode) in [
                    TaskbarExpansionMode::DynamicInline,
                    TaskbarExpansionMode::AnchoredPopover,
                ]
                .into_iter()
                .enumerate()
                {
                    self.draw_chip_button(
                        cx + i as i32 * (exp_w + 10),
                        cy,
                        exp_w,
                        34,
                        mode.label(),
                        self.config.taskbar_expansion_mode == mode,
                        None,
                        HitAction::SetTaskbarExpansionMode(mode),
                    );
                }
                cy += 46;

                self.draw_section_header(cx, &mut cy, "Taskbar App Tiles (Expanded vs Compact Smart)");
                let style_w = (card_w - 10) / 2;
                for (i, style) in [
                    TaskbarAppTileStyle::Expanded,
                    TaskbarAppTileStyle::CompactSmart,
                ]
                .into_iter()
                .enumerate()
                {
                    self.draw_chip_button(
                        cx + i as i32 * (style_w + 10),
                        cy,
                        style_w,
                        34,
                        style.label(),
                        self.config.taskbar_app_tile_style == style,
                        None,
                        HitAction::SetTaskbarAppTileStyle(style),
                    );
                }
                cy += 46;

                self.draw_section_header(cx, &mut cy, "Multi-Monitor Taskbar");
                let mm_w = (card_w - 20) / 3;
                for (i, mode) in [
                    MultiMonitorTaskbarMode::PrimaryOnly,
                    MultiMonitorTaskbarMode::IndependentAll,
                    MultiMonitorTaskbarMode::SpannedAcross,
                ]
                .into_iter()
                .enumerate()
                {
                    self.draw_chip_button(
                        cx + i as i32 * (mm_w + 10),
                        cy,
                        mm_w,
                        34,
                        mode.short_label(),
                        self.config.multi_monitor_taskbar == mode,
                        None,
                        HitAction::SetMultiMonitorTaskbar(mode),
                    );
                }
                cy += 42;
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 2,
                    cy,
                    card_w - 4,
                    &format!("Mode: {} · Drag taskbar window buttons with LMB to reorder anytime", self.config.multi_monitor_taskbar.label()),
                    11.5,
                    [168, 184, 218, 235],
                );
                cy += 22;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Show Only Each Monitor's Open Apps on Its Taskbar",
                    "Splits open window buttons per monitor when taskbars appear on secondary displays",
                    self.config.taskbar_per_monitor_windows,
                    HitAction::ToggleTaskbarPerMonitorWindows,
                );
                cy += 64;

                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Single Quick Tray Only on Rightmost Monitor",
                    "Shows Wi-Fi, Bluetooth, Brightness, Volume, Clock & Power once on the rightmost bar",
                    self.config.taskbar_single_tray,
                    HitAction::ToggleTaskbarSingleTray,
                );
                cy += 64;

                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Dynamic Taskbar Width Matching Open Windows",
                    "Smoothly shrinks the floating taskbar to hug open apps and expands as windows open",
                    self.config.taskbar_dynamic_width,
                    HitAction::ToggleTaskbarDynamicWidth,
                );
                cy += 64;

                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Auto Classic Dock When Non-Game App Expands (Anti-Burn-In)",
                    "Switches taskbar to full edge-to-edge opaque dark bar when non-game windows maximize",
                    self.config.dynamic_classic_on_expand,
                    HitAction::ToggleDynamicClassicOnExpand,
                );
                cy += 64;

                self.draw_section_header(cx, &mut cy, "Visible Workspaces Before (+) Expander");
                let ws_w = (card_w - 20) / 3;
                for (i, (cnt, lbl)) in [(5usize, "5 Workspaces + (+)"), (6usize, "6 Workspaces + (+)"), (9usize, "All 9 Workspaces")]
                    .into_iter()
                    .enumerate()
                {
                    self.draw_chip_button(
                        cx + i as i32 * (ws_w + 10),
                        cy,
                        ws_w,
                        32,
                        lbl,
                        self.config.effective_initial_visible_workspaces() == cnt,
                        None,
                        HitAction::SetInitialVisibleWorkspaces(cnt),
                    );
                }
                cy += 44;

                self.draw_section_header(cx, &mut cy, "Taskbar Quick Access Tile Placement (or Right-Click Bar -> Unlock Drag & Drop)");
                let tiles_all = self.config.all_taskbar_tiles_ordered();
                for (tile, visible) in tiles_all {
                    let hidden = !visible;
                    let row_bg = if hidden { [16, 22, 38, 190] } else { [20, 29, 49, 232] };
                    fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 38, 9, row_bg);
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + 12,
                        cy + 11,
                        card_w - 230,
                        quick_tile_label(&tile),
                        12.5,
                        if hidden { [140, 152, 180, 220] } else { [240, 245, 255, 255] },
                    );
                    self.draw_chip_button(
                        cx + card_w - 208,
                        cy + 5,
                        56,
                        28,
                        "< Left",
                        false,
                        None,
                        HitAction::MoveTaskbarTile { tile: tile.clone(), delta: -1 },
                    );
                    self.draw_chip_button(
                        cx + card_w - 146,
                        cy + 5,
                        60,
                        28,
                        "Right >",
                        false,
                        None,
                        HitAction::MoveTaskbarTile { tile: tile.clone(), delta: 1 },
                    );
                    self.draw_chip_button(
                        cx + card_w - 80,
                        cy + 5,
                        70,
                        28,
                        if hidden { "Hidden" } else { "Shown" },
                        !hidden,
                        None,
                        HitAction::ToggleTaskbarTile(tile),
                    );
                    cy += 44;
                }
                self.draw_chip_button(
                    cx,
                    cy,
                    220,
                    32,
                    "Reset Taskbar Tile Order",
                    false,
                    None,
                    HitAction::ResetTaskbarTiles,
                );
                cy += 44;

                self.draw_section_header(cx, &mut cy, "Quick Settings Top Toggle Tile Order");
                for tile in self.config.effective_quick_panel_tiles() {
                    let lbl = match tile.as_str() {
                        "wifi" => "Wi-Fi Toggle Tile",
                        "bluetooth" => "Bluetooth Toggle Tile",
                        "layout" => "Tiling Mode Toggle Tile",
                        "edge_snap" => "Edge Snap Toggle Tile",
                        "dim_inactive" => "Dim Inactive Windows Tile",
                        "video_saver" => "Video Battery Saver Tile",
                        "low_latency" => "Low Latency Mode Tile",
                        other => other,
                    };
                    fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 34, 8, [18, 26, 44, 225]);
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + 12,
                        cy + 10,
                        card_w - 140,
                        lbl,
                        12.0,
                        [232, 240, 255, 245],
                    );
                    self.draw_chip_button(
                        cx + card_w - 122,
                        cy + 4,
                        54,
                        26,
                        "Up",
                        false,
                        None,
                        HitAction::MoveQuickPanelTile { tile: tile.clone(), delta: -1 },
                    );
                    self.draw_chip_button(
                        cx + card_w - 62,
                        cy + 4,
                        54,
                        26,
                        "Down",
                        false,
                        None,
                        HitAction::MoveQuickPanelTile { tile, delta: 1 },
                    );
                    cy += 40;
                }
                cy += 12;
            }
            SettingsTab::Display => {
                self.draw_section_header(cx, &mut cy, "Detected Monitors (Click a Monitor to Configure)");
                let selected_out = self.selected_output();
                let selected_name = selected_out
                    .as_ref()
                    .map(|o| o.name.clone())
                    .unwrap_or_default();

                if !self.display_telemetry.outputs.is_empty() {
                    let multi_out = self.display_telemetry.outputs.len() > 1;
                    for out in self.display_telemetry.outputs.clone() {
                        let is_selected = out.name == selected_name;
                        let card_rect = HitRect::new(cx, cy, card_w, 56);
                        let hovered = self.hovered_rect(card_rect);
                        let bg = if is_selected {
                            [28, 42, 74, 240]
                        } else if hovered {
                            [25, 37, 64, 236]
                        } else {
                            [20, 30, 52, 232]
                        };
                        fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 56, 11, bg);
                        stroke_rounded_rect(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx,
                            cy,
                            card_w,
                            56,
                            11,
                            if is_selected { 2 } else { 1 },
                            if is_selected {
                                [accent[0], accent[1], accent[2], 235]
                            } else {
                                [84, 108, 150, 115]
                            },
                        );
                        let vrr_txt = if out.vrr_capable {
                            if out.vrr_enabled {
                                "VRR Active"
                            } else if out.vrr_requires_modeset {
                                "VRR Ready (HDMI)"
                            } else {
                                "VRR Ready"
                            }
                        } else {
                            "Fixed Mode (Paced)"
                        };
                        let pace_hz = if out.active_pacing_hz > 0 {
                            out.active_pacing_hz
                        } else {
                            out.current_hz
                        };
                        let badge = if out.primary { " • Primary" } else { "" };
                        let title = format!(
                            "{}{} • {}x{} ({:.0}%)",
                            out.name,
                            badge,
                            out.width,
                            out.height,
                            out.scale_x100.max(100) as f32
                        );
                        let desc = format!(
                            "KMS {} Hz • Paced {} Hz • Max {} Hz • {} • {}",
                            out.current_hz, pace_hz, out.preferred_hz, vrr_txt, out.battery_saver_state
                        );
                        self.painter.draw_text(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx + 14,
                            cy + 9,
                            card_w - 28,
                            &title,
                            14.0,
                            [240, 246, 255, 255],
                        );
                        self.painter.draw_text(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx + 14,
                            cy + 30,
                            card_w - 28,
                            &desc,
                            11.5,
                            [150, 212, 184, 245],
                        );
                        self.hit_regions.push(HitRegion {
                            rect: card_rect,
                            action: HitAction::SelectMonitor(out.name),
                        });
                        cy += 64;
                    }
                    if multi_out && !selected_name.is_empty() {
                        let is_pri = selected_out.as_ref().map(|o| o.primary).unwrap_or(false);
                        self.draw_chip_button(
                            cx,
                            cy,
                            card_w,
                            32,
                            &format!("Set {selected_name} as Primary Monitor"),
                            is_pri,
                            None,
                            HitAction::SetPrimaryMonitor(selected_name.clone()),
                        );
                        cy += 42;
                    }
                } else {
                    let mut fallback_cards = Vec::new();
                    for out in self.output_state.outputs() {
                        if let Some(info) = self.output_state.info(&out) {
                            let cur_mode = info.modes.iter().find(|m| m.current);
                            let max_mhz = info.modes.iter().map(|m| m.refresh_rate).max().unwrap_or(0);
                            let res_text = cur_mode
                                .map(|m| {
                                    format!(
                                        "{}x{} @ {} (Max {})",
                                        m.dimensions.0,
                                        m.dimensions.1,
                                        format_mode_mhz(m.refresh_rate),
                                        format_mode_mhz(max_mhz),
                                    )
                                })
                                .unwrap_or_else(|| "Active output".to_string());
                            let label = format!("{} {}", info.make, info.model).trim().to_string();
                            fallback_cards.push((
                                if label.is_empty() {
                                    format!("Output #{}", info.id)
                                } else {
                                    label
                                },
                                res_text,
                            ));
                        }
                    }
                    if fallback_cards.is_empty() {
                        fallback_cards.push((
                            "Primary Display".to_string(),
                            "Awaiting compositor output info".to_string(),
                        ));
                    }
                    for (name, desc) in fallback_cards {
                        fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 52, 11, [22, 34, 58, 232]);
                        stroke_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 52, 11, 1, [accent[0], accent[1], accent[2], 130]);
                        self.painter.draw_text(&mut self.rgba_buf, w, h, cx + 14, cy + 8, card_w - 28, &name, 14.0, [240, 246, 255, 255]);
                        self.painter.draw_text(&mut self.rgba_buf, w, h, cx + 14, cy + 28, card_w - 28, &desc, 11.5, [150, 212, 184, 245]);
                        cy += 60;
                    }
                }

                let (eff_w, eff_h, eff_hz, eff_scale, eff_vrr) = selected_out
                    .as_ref()
                    .map(|o| self.effective_monitor_settings(o))
                    .unwrap_or((0, 0, self.config.output_refresh_hz, 1.0, self.config.vrr_mode));
                let target_hdr = if selected_name.is_empty() {
                    "Primary Display".to_string()
                } else {
                    selected_name.clone()
                };

                if let Some(ref out) = selected_out {
                    if !out.resolution_modes.is_empty() {
                        self.draw_section_header(cx, &mut cy, &format!("Resolution — {target_hdr}"));
                        let r_cols = 3;
                        let rw = (card_w - 20) / r_cols;
                        for (i, mode) in out.resolution_modes.iter().take(12).enumerate() {
                            let row = (i as i32) / r_cols;
                            let col = (i as i32) % r_cols;
                            let lbl = format!("{}x{}", mode.width, mode.height);
                            self.draw_chip_button(
                                cx + col * (rw + 10),
                                cy + row * 40,
                                rw,
                                32,
                                &lbl,
                                eff_w == mode.width && eff_h == mode.height,
                                None,
                                HitAction::RequestMonitorRes {
                                    name: selected_name.clone(),
                                    width: mode.width,
                                    height: mode.height,
                                },
                            );
                        }
                        let shown = out.resolution_modes.len().min(12) as i32;
                        let r_rows = ((shown + r_cols - 1) / r_cols).max(1);
                        cy += r_rows * 40 + 8;
                    }
                }

                if !selected_name.is_empty() {
                    self.draw_section_header(cx, &mut cy, &format!("Display Scale — {target_hdr}"));
                    let scales: &[(f32, &str)] = &[(1.0, "100%"), (1.25, "125%"), (1.5, "150%"), (2.0, "200%")];
                    let sw = (card_w - 30) / 4;
                    let eff_scale_x100 = (eff_scale * 100.0).round() as i32;
                    for (i, (sc, lbl)) in scales.iter().enumerate() {
                        self.draw_chip_button(
                            cx + i as i32 * (sw + 10),
                            cy,
                            sw,
                            32,
                            lbl,
                            eff_scale_x100 == (*sc * 100.0).round() as i32,
                            None,
                            HitAction::SetMonitorScale {
                                name: selected_name.clone(),
                                scale: *sc,
                            },
                        );
                    }
                    cy += 42;
                }

                self.draw_section_header(
                    cx,
                    &mut cy,
                    &format!("Refresh Rate — {target_hdr} (Zero-Black-Screen Pacing)"),
                );
                let mut hz_choices: Vec<u32> = selected_out
                    .as_ref()
                    .and_then(|o| {
                        o.resolution_modes
                            .iter()
                            .find(|r| r.width == eff_w && r.height == eff_h)
                            .map(|r| r.hz.clone())
                            .or_else(|| (!o.available_hz.is_empty()).then(|| o.available_hz.clone()))
                    })
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| vec![60, 120, 144, 165, 240]);
                hz_choices.retain(|&hz| hz > 0);
                hz_choices.sort_unstable();
                hz_choices.dedup();
                let mut hz_opts: Vec<(u32, String)> = vec![(0, "Auto Max".to_string())];
                for hz in hz_choices {
                    hz_opts.push((hz, format!("{hz} Hz")));
                }
                let cols = 3;
                let cw = (card_w - 20) / cols;
                for (i, (hz, label)) in hz_opts.iter().enumerate() {
                    let row = (i as i32) / cols;
                    let col = (i as i32) % cols;
                    self.draw_chip_button(
                        cx + col * (cw + 10),
                        cy + row * 40,
                        cw,
                        32,
                        label,
                        eff_hz == *hz,
                        None,
                        HitAction::RequestRefreshHz {
                            name: selected_name.clone(),
                            hz: *hz,
                        },
                    );
                }
                let hz_rows = ((hz_opts.len() as i32 + cols - 1) / cols).max(1);
                cy += hz_rows * 40 + 8;

                self.draw_section_header(cx, &mut cy, &format!("Variable Refresh Rate (VRR) — {target_hdr}"));
                let vrr_modes = [VrrMode::Auto, VrrMode::AlwaysOn, VrrMode::Off];
                let vc = (card_w - 20) / 3;
                for (i, mode) in vrr_modes.iter().enumerate() {
                    self.draw_chip_button(
                        cx + i as i32 * (vc + 10),
                        cy,
                        vc,
                        34,
                        mode.label(),
                        eff_vrr == *mode,
                        None,
                        HitAction::RequestVrrMode {
                            name: selected_name.clone(),
                            mode: *mode,
                        },
                    );
                }
                cy += 44;

                self.draw_section_header(cx, &mut cy, "Seamless Refresh Overlay & Battery Saver");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Zero-Black-Screen Seamless Overlay (No Modeset Blink)",
                    "Keeps DRM panel mode steady and paces video/idle refresh cleanly without black screens",
                    self.config.seamless_refresh_overlay,
                    HitAction::ToggleSeamlessRefreshOverlay,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Show Refresh & Battery-Saver Overlay Pill",
                    "Compact corner HUD showing KMS Hz, live paced Hz, Video fps & Idle saver state",
                    self.config.show_refresh_overlay,
                    HitAction::ToggleShowRefreshOverlay,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Low Latency Mode (Direct Scanout & Zero Downclocking)",
                    "Bypass FBO shader pass and lock native refresh for lowest input-to-photon latency",
                    self.config.low_latency_mode,
                    HitAction::ToggleLowLatencyMode,
                );
                cy += 62;
                let vid_sub = if self.display_telemetry.detected_video_fps > 0 {
                    format!(
                        "Smooth {} fps video playback detected (zero-stutter sync; downclocks on static idle or VRR)",
                        self.display_telemetry.detected_video_fps
                    )
                } else {
                    "Matches refresh dynamically for smooth playback and downclocks static screens seamlessly"
                        .to_string()
                };
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Video & Idle Battery Saver",
                    &vid_sub,
                    self.config.video_battery_saver,
                    HitAction::ToggleVideoBatterySaver,
                );
                cy += 62;

                self.draw_section_header(cx, &mut cy, "Idle Downclock Refresh Target (After 3s Idle)");
                let idle_opts: &[(u32, &str)] = &[(0, "Off (Native)"), (24, "24 Hz"), (10, "10 Hz")];
                for (i, (hz, lbl)) in idle_opts.iter().enumerate() {
                    self.draw_chip_button(
                        cx + i as i32 * (vc + 10),
                        cy,
                        vc,
                        32,
                        lbl,
                        self.config.idle_refresh_hz == *hz,
                        None,
                        HitAction::SetIdleRefreshHz(*hz),
                    );
                }
                cy += 42;

                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Confirm Before Resolution / Refresh / VRR Changes",
                    "Prompt once before applying display changes (off = instant apply)",
                    self.config.confirm_before_display_apply,
                    HitAction::ToggleConfirmBeforeDisplay,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Optional Non-VRR Physical Modeset",
                    "Off by default to prevent monitor blackouts; seamless overlay handles Hz pacing safely",
                    self.config.battery_saver_modeset,
                    HitAction::ToggleBatterySaverModeset,
                );
                cy += 64;

                self.draw_section_header(
                    cx,
                    &mut cy,
                    "OLED Dynamic Brightness & Contrast (LCD / VA Panel -> OLED Look)",
                );
                let live_dyn_text = if self.config.dynamic_brightness_mode.is_active() {
                    format!(
                        "{} • Scene APL {}% • Dyn Gain {}% • Est. Power Saved ~{}% • Stage: {}",
                        self.config.dynamic_brightness_mode.label(),
                        self.display_telemetry.dynamic_scene_apl_pct,
                        self.display_telemetry.dynamic_gain_pct,
                        self.display_telemetry.dynamic_power_saved_pct,
                        self.display_telemetry.idle_dim_stage_label,
                    )
                } else {
                    format!(
                        "Dynamic shader bypassed (direct scanout) • Stage: {}",
                        self.display_telemetry.idle_dim_stage_label
                    )
                };
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    &live_dyn_text,
                    12.0,
                    [138, 224, 192, 248],
                );
                cy += 22;

                let dm4 = (card_w - 30) / 4;
                for (i, mode) in DynamicBrightnessMode::ALL.iter().enumerate() {
                    self.draw_chip_button(
                        cx + i as i32 * (dm4 + 10),
                        cy,
                        dm4,
                        34,
                        mode.label(),
                        self.config.dynamic_brightness_mode == *mode,
                        None,
                        HitAction::SetDynamicBrightnessMode(*mode),
                    );
                }
                cy += 42;
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    self.config.dynamic_brightness_mode.description(),
                    11.5,
                    [172, 190, 222, 235],
                );
                cy += 24;

                let dc_lbl = format!(
                    "{}%",
                    (self.config.dynamic_contrast_strength * 100.0).round() as i32
                );
                self.draw_slider_row(
                    cx,
                    cy,
                    "Samsung Contrast Enhancer (Midtone & Highlight Pop)",
                    &dc_lbl,
                    self.config.dynamic_contrast_strength.clamp(0.0, 1.0),
                    SliderTarget::DynamicContrastStrength,
                );
                cy += 64;
                let bf_lbl = format!(
                    "{}%",
                    (self.config.dynamic_black_floor * 100.0).round() as i32
                );
                self.draw_slider_row(
                    cx,
                    cy,
                    "VA True-Black Floor Sink (Cuts Grey Backlight Bleed)",
                    &bf_lbl,
                    self.config.dynamic_black_floor.clamp(0.0, 1.0),
                    SliderTarget::DynamicBlackFloor,
                );
                cy += 64;
                let vb_lbl = format!(
                    "{}%",
                    (self.config.dynamic_visibility_boost * 100.0).round() as i32
                );
                self.draw_slider_row(
                    cx,
                    cy,
                    "Dynamic Visibility Guard (Keeps Text, HUD & Details Crisp)",
                    &vb_lbl,
                    self.config.dynamic_visibility_boost.clamp(0.0, 1.0),
                    SliderTarget::DynamicVisibilityBoost,
                );
                cy += 66;
                let bl_sub = if self.snapshot.brightness_supported {
                    format!(
                        "Automatically scales panel backlight ({}% -> {}%) cleanly when scenes turn dark",
                        self.snapshot.brightness_pct, self.display_telemetry.effective_backlight_pct
                    )
                } else {
                    "GPU OLED shader saves luminance on dark regions (hardware DDC/sysfs backlight not detected)"
                        .to_string()
                };
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Auto Hardware Backlight Power Sync (Sysfs / DDC)",
                    &bl_sub,
                    self.config.dynamic_power_backlight_sync,
                    HitAction::ToggleDynamicBacklightSync,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Apply Dynamic OLED Contrast in Fullscreen Games",
                    "Off = zero-latency direct scanout in fullscreen games; On = apply contrast shaping",
                    self.config.dynamic_brightness_in_games,
                    HitAction::ToggleDynamicBrightnessInGames,
                );
                cy += 64;

                self.draw_section_header(cx, &mut cy, "Idle Screen Dimming & Display Sleep (Energy Saver)");
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    "Dim whole screen after inactivity (no keyboard/mouse movement):",
                    12.0,
                    [184, 202, 232, 240],
                );
                cy += 22;
                let dim_opts: &[(u32, &str)] = &[
                    (0, "Off"),
                    (30, "30 s"),
                    (60, "1 min"),
                    (300, "5 min"),
                    (600, "10 min"),
                    (900, "15 min"),
                ];
                let d6 = (card_w - 40) / 6;
                for (i, (secs, lbl)) in dim_opts.iter().enumerate() {
                    self.draw_chip_button(
                        cx + i as i32 * (d6 + 8),
                        cy,
                        d6,
                        32,
                        lbl,
                        self.config.idle_dim_secs == *secs,
                        None,
                        HitAction::SetIdleDimSecs(*secs),
                    );
                }
                let d5 = (card_w - 32) / 5;
                cy += 42;

                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    "Turn off display or switch screen black after longer inactivity:",
                    12.0,
                    [184, 202, 232, 240],
                );
                cy += 22;
                let sleep_opts: &[(u32, &str)] = &[
                    (0, "Off"),
                    (300, "5 min"),
                    (600, "10 min"),
                    (900, "15 min"),
                    (1800, "30 min"),
                ];
                for (i, (secs, lbl)) in sleep_opts.iter().enumerate() {
                    self.draw_chip_button(
                        cx + i as i32 * (d5 + 8),
                        cy,
                        d5,
                        32,
                        lbl,
                        self.config.idle_sleep_secs == *secs,
                        None,
                        HitAction::SetIdleSleepSecs(*secs),
                    );
                }
                cy += 42;

                let s2 = (card_w - 10) / 2;
                self.draw_chip_button(
                    cx,
                    cy,
                    s2,
                    34,
                    "Sleep Mode: Display Sleep (DPMS Off)",
                    self.config.idle_sleep_mode == DisplaySleepMode::DpmsSleep,
                    None,
                    HitAction::ToggleIdleSleepMode,
                );
                self.draw_chip_button(
                    cx + s2 + 10,
                    cy,
                    s2,
                    34,
                    "Sleep Mode: Black Screen Curtain",
                    self.config.idle_sleep_mode == DisplaySleepMode::BlackScreen,
                    None,
                    HitAction::ToggleIdleSleepMode,
                );
                cy += 44;

                self.draw_toggle_pill(
                    cx,
                    cy,
                    "VA Anti-Burnout Guard (3-Stage Ramp + Pixel-Orbit Shift)",
                    "Progressive Soft-Fade -> Deep Dim -> +/-2px slow pixel orbit & peak-white limiter to stop burn-in",
                    self.config.va_burnin_guard,
                    HitAction::ToggleVaBurnInGuard,
                );
                cy += 62;
                let idle_depth_lbl =
                    format!("{}%", (self.config.idle_dim_level * 100.0).round() as i32);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Deep Idle Dim Depth (Stage 2 Target Darkness)",
                    &idle_depth_lbl,
                    ((self.config.idle_dim_level - 0.40) / 0.54).clamp(0.0, 1.0),
                    SliderTarget::IdleDimLevel,
                );
                cy += 64;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Prevent Idle Dim / Sleep During Video Playback",
                    "Keeps screen awake while video motion is actively detected",
                    self.config.idle_inhibit_on_video,
                    HitAction::ToggleIdleInhibitVideo,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Lock Screen Automatically on Display Sleep",
                    "Requires login password (or lock shortcut anytime) after screen powers off",
                    self.config.lock_on_sleep,
                    HitAction::ToggleLockOnSleep,
                );
                cy += 62;
                let dm_tool_ok = std::path::Path::new("/usr/bin/dm-tool").exists();
                let seat_ok = std::env::var_os("XDG_SEAT_PATH").is_some_and(|v| !v.is_empty());
                let lock_backend_desc = format!(
                    "{} • {}",
                    self.config.lock_screen_mode.description(),
                    if dm_tool_ok && seat_ok {
                        "dm-tool + LightDM seat ready"
                    } else if dm_tool_ok {
                        "dm-tool found (XDG_SEAT_PATH unset -> auto-fallback)"
                    } else {
                        "dm-tool missing -> built-in fallback"
                    }
                );
                self.draw_toggle_pill(
                    cx,
                    cy,
                    &format!("Lock Backend: {}", self.config.lock_screen_mode.label()),
                    &lock_backend_desc,
                    self.config.lock_screen_mode == LockScreenMode::LightDm,
                    HitAction::ToggleLockScreenMode,
                );
                cy += 62;
                let lock_sc = self
                    .config
                    .effective_shortcut("lock_screen")
                    .unwrap_or_else(|| "Win+L".to_string());
                self.draw_chip_button(
                    cx,
                    cy,
                    card_w,
                    34,
                    &format!(
                        "Lock Screen Now ({lock_sc} -> {})",
                        self.config.lock_screen_mode.label()
                    ),
                    false,
                    None,
                    HitAction::LockScreenNow,
                );
                cy += 44;

                self.draw_section_header(cx, &mut cy, "Motion, Frame Pacing & Animations");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Smooth Window & Popover Animations",
                    "GPU-friendly motion paced by hardware VBlank (turn off for instant snaps)",
                    self.config.animations_enabled,
                    HitAction::ToggleAnimations,
                );
                cy += 62;
                let sp_val = format!("{:.2}x", self.config.animation_speed);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Animation Interpolation Speed",
                    &sp_val,
                    ((self.config.animation_speed - 0.10) / 0.55).clamp(0.0, 1.0),
                    SliderTarget::AnimationSpeed,
                );
                cy += 68;
            }
            SettingsTab::Multitasking => {
                self.draw_section_header(cx, &mut cy, "Smart Layout Mode Advisor (Live Workspace)");
                let advice = &self.workspace_telemetry.advice;
                fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 86, 12, [20, 29, 49, 236]);
                stroke_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    86,
                    12,
                    1,
                    [accent[0], accent[1], accent[2], 185],
                );
                let out_lbl = if self.workspace_telemetry.focused_output.is_empty() {
                    "Active Monitor"
                } else {
                    self.workspace_telemetry.focused_output.as_str()
                };
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 11,
                    card_w - 235,
                    &format!("Recommended now: {} ({out_lbl})", advice.recommended_mode.label()),
                    13.5,
                    [242, 246, 255, 255],
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 34,
                    card_w - 235,
                    &advice.reason,
                    11.5,
                    [184, 198, 228, 240],
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 56,
                    card_w - 235,
                    &format!("Open state: {}", advice.summary),
                    11.0,
                    [138, 158, 196, 220],
                );
                self.draw_chip_button(
                    cx + card_w - 208,
                    cy + 24,
                    194,
                    36,
                    &format!("Apply {}", advice.recommended_mode.short_label()),
                    self.config.layout_mode == advice.recommended_mode,
                    None,
                    HitAction::SetLayoutMode(advice.recommended_mode),
                );
                cy += 98;

                self.draw_section_header(cx, &mut cy, "Workspace Tiling Mode (6 Layouts)");
                let m3 = (card_w - 20) / 3;
                for (i, mode) in LayoutMode::ALL.into_iter().enumerate() {
                    let row = (i / 3) as i32;
                    let col = (i % 3) as i32;
                    self.draw_chip_button(
                        cx + col * (m3 + 10),
                        cy + row * 40,
                        m3,
                        34,
                        mode.label(),
                        self.config.layout_mode == mode,
                        None,
                        HitAction::SetLayoutMode(mode),
                    );
                }
                cy += 88;

                self.draw_section_header(cx, &mut cy, "Multi-Monitor Switching & Taskbar Scope");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Scope Alt+Tab Window Switcher to Current Monitor",
                    "Quickly cycle only apps opened on your active monitor (toggle anytime inside Alt+Tab too)",
                    self.config.alt_tab_current_monitor_only,
                    HitAction::ToggleAltTabMonitorOnly,
                );
                cy += 64;

                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Auto-Tile New Windows",
                    "Automatically arrange windows on spawn and restore floating rects on Expand/Shrink",
                    self.config.auto_tile,
                    HitAction::ToggleAutoTile,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Aero / Edge Drag Snap Zones",
                    "Drag any window to top edge to expand, or left/right edges for crisp split-screen",
                    self.config.edge_snap,
                    HitAction::ToggleEdgeSnap,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Focus Follows Mouse (Hover Without Raising)",
                    "Move pointer to focus typing/scroll without raising background windows over floating apps",
                    self.config.focus_follows_mouse,
                    HitAction::ToggleFocusFollowsMouse,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Windows-Style Shortcuts Enabled",
                    "Win tap = Start, Win+Arrows = Snap/Expand, Win+Shift+M = Next Monitor, Win+D/E/I, Alt+Tab",
                    self.config.windows_shortcuts,
                    HitAction::ToggleWindowsShortcuts,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Confine Pointer Inside Focused Games",
                    "Prevent cursor escaping to other monitors while playing; switch out with Alt+Tab or shortcuts",
                    self.config.game_pointer_lock,
                    HitAction::ToggleGamePointerLock,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Lock Taskbar in Fullscreen Games",
                    "Block accidental taskbar clicks/shortcuts in fullscreen (stays accessible when not fullscreen)",
                    self.config.lock_fullscreen_taskbar,
                    HitAction::ToggleLockFullscreenTaskbar,
                );
                cy += 68;

                self.draw_section_header(
                    cx,
                    &mut cy,
                    "Mouse, Direct Hardware Sensor & Low Latency",
                );
                let live_dev = if self.display_telemetry.mouse_devices.is_empty() {
                    "Waiting for libinput pointer device".to_string()
                } else {
                    self.display_telemetry.mouse_devices.join(", ")
                };
                let poll_str = if self.display_telemetry.mouse_polling_hz > 0 {
                    format!("{} Hz", self.display_telemetry.mouse_polling_hz)
                } else {
                    "Move mouse to sample".to_string()
                };
                let bat_str = if let Some(b) = self.snapshot.mouse_batteries.first() {
                    format!(
                        "{}: {}% ({})",
                        b.model,
                        b.pct,
                        if b.charging { "Charging" } else { &b.status_text }
                    )
                } else if let Some(pct) = self.display_telemetry.mouse_battery_pct {
                    let lbl = if self.display_telemetry.mouse_battery_model.is_empty() {
                        "Mouse"
                    } else {
                        &self.display_telemetry.mouse_battery_model
                    };
                    format!(
                        "{lbl}: {pct}% ({})",
                        if self.display_telemetry.mouse_battery_charging {
                            "Charging"
                        } else {
                            "Wireless"
                        }
                    )
                } else {
                    "Wired / Battery n/a".to_string()
                };
                fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 60, 10, [16, 24, 42, 232]);
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 12,
                    cy + 10,
                    card_w - 24,
                    &format!("Mouse Hardware: {live_dev}"),
                    12.0,
                    [156, 224, 255, 250],
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 12,
                    cy + 33,
                    card_w - 24,
                    &format!(
                        "Polling Rate: {poll_str} • Spikes Blocked: {} • Battery: {bat_str}",
                        self.display_telemetry.mouse_jumps_blocked
                    ),
                    11.5,
                    [170, 226, 198, 245],
                );
                cy += 70;

                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Low Latency Mode (Instant Cursor & Direct Game Scanout)",
                    "Bypass shader pass, disable idle/video refresh throttling, and keep full native Hz",
                    self.config.low_latency_mode,
                    HitAction::ToggleLowLatencyMode,
                );
                cy += 62;

                let ac2 = (card_w - 10) / 2;
                self.draw_chip_button(
                    cx,
                    cy,
                    ac2,
                    34,
                    "Mouse Accel: OFF (1:1 Flat Curve)",
                    !self.config.mouse_accel_enabled,
                    None,
                    HitAction::SetMouseAccelEnabled(false),
                );
                self.draw_chip_button(
                    cx + ac2 + 10,
                    cy,
                    ac2,
                    34,
                    "Mouse Accel: ON (Adaptive Curve)",
                    self.config.mouse_accel_enabled,
                    None,
                    HitAction::SetMouseAccelEnabled(true),
                );
                cy += 44;

                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Direct Raw Mouse Sensor Input (delta_unaccel)",
                    "Read unaccelerated hardware counts directly from the optical sensor",
                    self.config.mouse_raw_input,
                    HitAction::ToggleMouseRawInput,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Anti-Jump Sensor Spike Guard",
                    "Block optical spinouts, wireless teleport spikes & post-resume jumps while keeping fast flicks",
                    self.config.mouse_anti_jump,
                    HitAction::ToggleMouseAntiJump,
                );
                cy += 64;

                let sens_lbl = format!("{:+.2}", self.config.mouse_sensitivity);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Mouse Pointer Speed / Sensitivity",
                    &sens_lbl,
                    ((self.config.mouse_sensitivity + 1.0) / 2.0).clamp(0.0, 1.0),
                    SliderTarget::MouseSensitivity,
                );
                cy += 66;
                let jmp_lbl = format!("{} px/pkt", self.config.mouse_jump_threshold_px);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Anti-Jump Spike Detection Threshold",
                    &jmp_lbl,
                    ((f32::from(self.config.mouse_jump_threshold_px) - 60.0) / 340.0).clamp(0.0, 1.0),
                    SliderTarget::MouseJumpThresholdPx,
                );
                cy += 68;

                self.draw_section_header(cx, &mut cy, "Focus & Unfocused Window Dimming");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Dim Inactive Windows",
                    "Subtly dim background windows so your active window stands out cleanly across monitors",
                    self.config.dim_unfocused_windows,
                    HitAction::ToggleDimUnfocused,
                );
                cy += 62;
                let dim_lbl = format!("{}%", (self.config.unfocused_dim_opacity * 100.0).round() as i32);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Unfocused Window Dim Intensity",
                    &dim_lbl,
                    (self.config.unfocused_dim_opacity / 0.60).clamp(0.0, 1.0),
                    SliderTarget::UnfocusedDimOpacity,
                );
                cy += 66;
                let alpha_lbl = format!(
                    "{}%",
                    (self.config.unfocused_window_opacity * 100.0).round() as i32
                );
                self.draw_slider_row(
                    cx,
                    cy,
                    "Unfocused Window Opacity",
                    &alpha_lbl,
                    ((self.config.unfocused_window_opacity - 0.65) / 0.35).clamp(0.0, 1.0),
                    SliderTarget::UnfocusedWindowAlpha,
                );
                cy += 66;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Keep Fullscreen Videos & Games Bright",
                    "Skip dimming fullscreen apps (e.g. YouTube or games on a second monitor)",
                    self.config.dim_exclude_fullscreen,
                    HitAction::ToggleDimExcludeFullscreen,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Freeze Off-Screen & Hidden Window Views",
                    "Pause redraws for minimized, other-workspace & behind-fullscreen windows (~1Hz app keepalive)",
                    self.config.freeze_hidden_windows,
                    HitAction::ToggleFreezeHidden,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Minimal View for Compact / Underscaled Windows",
                    "Show a clean compact card instead of glitching when windows shrink below safe size",
                    self.config.minimal_view_enabled,
                    HitAction::ToggleMinimalViewConfig,
                );
                cy += 64;

                let mr_val = format!("{}%", (self.config.master_ratio * 100.0).round() as i32);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Master Pane Split Ratio",
                    &mr_val,
                    ((self.config.master_ratio - 0.35) / 0.40).clamp(0.0, 1.0),
                    SliderTarget::MasterRatio,
                );
                cy += 66;
                let gp_val = format!("{} px", self.config.gap_px);
                self.draw_slider_row(
                    cx,
                    cy,
                    "Outer & Tile Window Gaps",
                    &gp_val,
                    self.config.gap_px as f32 / 28.0,
                    SliderTarget::WindowGap,
                );
                cy += 66;
                let (min_w, min_h) = self.config.effective_min_window_size();
                let mw_val = format!("{min_w} px");
                self.draw_slider_row(
                    cx,
                    cy,
                    "Minimum Window Width (Prevents Electron/Discord UI Collapse)",
                    &mw_val,
                    ((min_w - 160) as f32 / 740.0).clamp(0.0, 1.0),
                    SliderTarget::MinWindowWidth,
                );
                cy += 66;
                let mh_val = format!("{min_h} px");
                self.draw_slider_row(
                    cx,
                    cy,
                    "Minimum Window Height Floor",
                    &mh_val,
                    ((min_h - 120) as f32 / 580.0).clamp(0.0, 1.0),
                    SliderTarget::MinWindowHeight,
                );
                cy += 70;

                // --- MODULE 1: Keyboard / Layout Language Section (Dynamic System XKB Catalog) ---
                self.draw_section_header(cx, &mut cy, "Keyboard / Input Layouts (XKB)");
                let catalog = system_xkb_catalog();
                let active_code = self.config.kb_layout.trim().to_string();
                let active_desc = layout_display_name(&active_code);
                let active_var = if self.config.kb_variant.trim().is_empty() {
                    if active_code == "pl" {
                        "Polish (Programmer — Default)".to_string()
                    } else {
                        "Default (Standard)".to_string()
                    }
                } else {
                    self.config.kb_variant.clone()
                };
                let all_active_csv = self.config.effective_kb_layouts_csv();

                fill_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    58,
                    11,
                    [20, 29, 49, 232],
                );
                stroke_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    58,
                    11,
                    1,
                    [accent[0], accent[1], accent[2], 170],
                );
                let summary_line1 = format!("Active layout: {}  •  Variant: {}", active_desc, active_var);
                let summary_line2 = format!(
                    "Configured layouts: [{}]  •  AltGr Level-3 accents (ą, ć, ę, ł, ń, ó, ś, ź, ż) enabled",
                    all_active_csv
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 10,
                    card_w - 170,
                    &summary_line1,
                    13.0,
                    [238, 245, 255, 255],
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 31,
                    card_w - 170,
                    &summary_line2,
                    11.0,
                    [156, 178, 214, 240],
                );
                if self.config.active_kb_layout_list().len() > 1 {
                    self.draw_chip_button(
                        cx + card_w - 150,
                        cy + 13,
                        138,
                        32,
                        "Switch Layout",
                        true,
                        None,
                        HitAction::CycleKbLayoutNow,
                    );
                }
                cy += 68;

                // Search input across all system XKB layouts
                let kb_search_w = if self.kb_search_query.is_empty() {
                    card_w
                } else {
                    card_w - 82
                };
                let kb_query_val = self.kb_search_query.clone();
                self.draw_text_input(
                    cx,
                    cy,
                    kb_search_w,
                    &format!(
                        "Search language / keyboard layout ({} XKB layouts loaded)",
                        catalog.layouts.len()
                    ),
                    &kb_query_val,
                    "Type e.g. pl, polish, english, us, german, de, ukrainian, dvorak...",
                    AppTextField::KbLayoutSearch,
                );
                if !self.kb_search_query.is_empty() {
                    self.draw_chip_button(
                        cx + card_w - 74,
                        cy + 17,
                        74,
                        30,
                        "Clear",
                        false,
                        None,
                        HitAction::ClearKbLayoutSearch,
                    );
                }
                cy += 56;

                let q_kb = self.kb_search_query.trim().to_ascii_lowercase();
                let filtered_layouts: Vec<_> = catalog
                    .layouts
                    .iter()
                    .filter(|l| {
                        if q_kb.is_empty() {
                            return true;
                        }
                        l.code.to_ascii_lowercase().contains(&q_kb)
                            || l.description.to_ascii_lowercase().contains(&q_kb)
                            || l.variants
                                .iter()
                                .any(|v| v.description.to_ascii_lowercase().contains(&q_kb))
                    })
                    .collect();

                let per_page = 8usize;
                let total_pages = ((filtered_layouts.len() + per_page - 1) / per_page).max(1);
                let cur_page = self.kb_layout_page.min(total_pages - 1);
                let start_idx = cur_page * per_page;

                for layout in filtered_layouts.iter().skip(start_idx).take(per_page) {
                    let is_primary = self.config.kb_layout.trim().eq_ignore_ascii_case(&layout.code);
                    let is_extra = self
                        .config
                        .kb_extra_layouts
                        .iter()
                        .any(|c| c.trim().eq_ignore_ascii_case(&layout.code));
                    let row_w = card_w - 122;
                    let lbl = format!(
                        "{} ({}){}",
                        layout.description,
                        layout.code,
                        if is_primary { "  [Primary]" } else { "" }
                    );
                    self.draw_chip_button(
                        cx,
                        cy,
                        row_w,
                        32,
                        &lbl,
                        is_primary,
                        if is_primary {
                            Some([52, 211, 153])
                        } else {
                            None
                        },
                        HitAction::SetKbLayout(layout.code.clone()),
                    );
                    let extra_lbl = if is_primary {
                        "Active"
                    } else if is_extra {
                        "✓ Extra"
                    } else {
                        "+ Add Extra"
                    };
                    self.draw_chip_button(
                        cx + row_w + 8,
                        cy,
                        114,
                        32,
                        extra_lbl,
                        is_extra,
                        None,
                        HitAction::ToggleExtraKbLayout(layout.code.clone()),
                    );
                    cy += 38;
                }

                if total_pages > 1 {
                    let nav_w = 130;
                    self.draw_chip_button(
                        cx,
                        cy,
                        nav_w,
                        28,
                        "< Previous",
                        cur_page > 0,
                        None,
                        HitAction::StepKbLayoutPage(-1),
                    );
                    let page_txt = format!(
                        "Page {} / {} ({} layouts)",
                        cur_page + 1,
                        total_pages,
                        filtered_layouts.len()
                    );
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + nav_w + 16,
                        cy + 7,
                        card_w - nav_w * 2 - 32,
                        &page_txt,
                        11.5,
                        [180, 198, 228, 240],
                    );
                    self.draw_chip_button(
                        cx + card_w - nav_w,
                        cy,
                        nav_w,
                        28,
                        "Next >",
                        cur_page + 1 < total_pages,
                        None,
                        HitAction::StepKbLayoutPage(1),
                    );
                    cy += 38;
                }

                // Variant selector for the active primary layout
                if let Some(active_layout_info) = catalog
                    .layouts
                    .iter()
                    .find(|l| l.code.eq_ignore_ascii_case(&active_code))
                {
                    self.draw_section_header(
                        cx,
                        &mut cy,
                        &format!("Layout Variant ({})", active_layout_info.code),
                    );
                    let vcols = 2i32;
                    let vbw = (card_w - 8) / vcols;
                    for (vi, var) in active_layout_info.variants.iter().take(10).enumerate() {
                        let r = (vi as i32) / vcols;
                        let c = (vi as i32) % vcols;
                        let is_sel = self.config.kb_variant.trim() == var.code;
                        let vlabel = if var.code.is_empty() {
                            var.description.clone()
                        } else {
                            format!("{} ({})", var.description, var.code)
                        };
                        self.draw_chip_button(
                            cx + c * (vbw + 8),
                            cy + r * 36,
                            vbw,
                            30,
                            &vlabel,
                            is_sel,
                            None,
                            HitAction::SetKbVariant(var.code.clone()),
                        );
                    }
                    let vrows = ((active_layout_info.variants.len().min(10) as i32 + vcols - 1)
                        / vcols)
                        .max(1);
                    cy += vrows * 36 + 10;
                }

                // Keyboard layout switch shortcut options
                self.draw_section_header(cx, &mut cy, "Keyboard Layout Switch Shortcut");
                let opt_presets: &[(&str, &str)] = &[
                    ("grp:alt_shift_toggle", "Alt + Shift"),
                    ("grp:win_space_toggle", "Win + Space"),
                    ("grp:ctrl_shift_toggle", "Ctrl + Shift"),
                    ("grp:caps_toggle", "Caps Lock"),
                ];
                let ocols = 4i32;
                let obw = (card_w - (ocols - 1) * 8) / ocols;
                for (oi, (opt_code, opt_lbl)) in opt_presets.iter().enumerate() {
                    let is_sel = self.config.kb_options.trim() == *opt_code;
                    self.draw_chip_button(
                        cx + (oi as i32) * (obw + 8),
                        cy,
                        obw,
                        32,
                        opt_lbl,
                        is_sel,
                        None,
                        HitAction::SetKbOptions((*opt_code).to_string()),
                    );
                }
                cy += 44;

                self.draw_section_header(
                    cx,
                    &mut cy,
                    "Global & Multitasking Shortcuts (Click Any Shortcut to Rebind)",
                );
                let custom_count = self.config.custom_shortcuts.len();
                let banner_h = 40;
                if !self.drawing_content || self.is_y_visible(cy, banner_h) {
                    fill_rounded_rect(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx,
                        cy,
                        card_w,
                        banner_h,
                        10,
                        [18, 27, 46, 232],
                    );
                    stroke_rounded_rect(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx,
                        cy,
                        card_w,
                        banner_h,
                        10,
                        1,
                        if self.capturing_shortcut_id.is_some() {
                            [accent[0], accent[1], accent[2], 215]
                        } else {
                            [62, 82, 120, 110]
                        },
                    );
                    let banner_txt = if let Some(ref cap_id) = self.capturing_shortcut_id {
                        let lbl = SHORTCUT_CATALOG
                            .iter()
                            .find(|s| s.id == cap_id)
                            .map(|s| s.label)
                            .unwrap_or(cap_id.as_str());
                        format!("Listening for '{lbl}': press new key combination now (Esc cancels)")
                    } else {
                        format!(
                            "All defaults remain active unless rebound • {} custom override(s)",
                            custom_count
                        )
                    };
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + 12,
                        cy + 13,
                        card_w - 196,
                        &banner_txt,
                        11.5,
                        if self.capturing_shortcut_id.is_some() {
                            [130, 224, 255, 255]
                        } else {
                            [184, 202, 232, 240]
                        },
                    );
                }
                self.draw_chip_button(
                    cx + card_w - 172,
                    cy + 6,
                    162,
                    28,
                    "Reset All Defaults",
                    custom_count > 0,
                    None,
                    HitAction::ResetAllShortcuts,
                );
                cy += banner_h + 10;

                let mut categories: Vec<&'static str> = Vec::new();
                for spec in SHORTCUT_CATALOG {
                    if !categories.contains(&spec.category) {
                        categories.push(spec.category);
                    }
                }
                let cols = if card_w >= 640 { 2 } else { 1 };
                let col_w = if cols == 2 { (card_w - 10) / 2 } else { card_w };
                let row_h = 38;
                for cat in categories {
                    if !self.drawing_content || self.is_y_visible(cy, 20) {
                        self.painter.draw_text(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx + 2,
                            cy + 2,
                            card_w,
                            cat,
                            11.5,
                            [152, 184, 236, 240],
                        );
                    }
                    cy += 22;
                    let items: Vec<_> = SHORTCUT_CATALOG
                        .iter()
                        .filter(|s| s.category == cat)
                        .collect();
                    for (idx, spec) in items.iter().enumerate() {
                        let r = (idx as i32) / cols;
                        let c = (idx as i32) % cols;
                        let bx = cx + c * (col_w + 10);
                        let by = cy + r * (row_h + 6);
                        let capturing =
                            self.capturing_shortcut_id.as_deref() == Some(spec.id);
                        let customized = self.config.is_shortcut_customized(spec.id);
                        let combo = self
                            .config
                            .effective_shortcut(spec.id)
                            .unwrap_or_else(|| spec.default_combo.to_string());
                        if !self.drawing_content || self.is_y_visible(by, row_h + 2) {
                            fill_rounded_rect(
                                &mut self.rgba_buf,
                                w,
                                h,
                                bx,
                                by,
                                col_w,
                                row_h,
                                9,
                                if capturing {
                                    [24, 38, 68, 244]
                                } else {
                                    [18, 26, 44, 224]
                                },
                            );
                            stroke_rounded_rect(
                                &mut self.rgba_buf,
                                w,
                                h,
                                bx,
                                by,
                                col_w,
                                row_h,
                                9,
                                1,
                                if capturing {
                                    [accent[0], accent[1], accent[2], 235]
                                } else if customized {
                                    [accent[0], accent[1], accent[2], 145]
                                } else {
                                    [58, 76, 112, 95]
                                },
                            );
                            let reset_w = if customized && !capturing { 50 } else { 0 };
                            let pill_txt = if capturing {
                                "Press keys...".to_string()
                            } else {
                                combo
                            };
                            let pill_w = (self.painter.measure_text(&pill_txt, 11.5) + 22)
                                .clamp(90, (col_w / 2).max(112));
                            let pill_x = bx + col_w - 8 - reset_w - (if reset_w > 0 { 6 } else { 0 }) - pill_w;
                            self.painter.draw_text(
                                &mut self.rgba_buf,
                                w,
                                h,
                                bx + 11,
                                by + 12,
                                (pill_x - bx - 16).max(60),
                                spec.label,
                                11.5,
                                [230, 238, 252, 255],
                            );
                            let pill_rect = HitRect::new(pill_x, by + 6, pill_w, 26);
                            let pill_hover = self.hovered_rect(pill_rect);
                            fill_rounded_rect(
                                &mut self.rgba_buf,
                                w,
                                h,
                                pill_rect.x,
                                pill_rect.y,
                                pill_rect.w,
                                pill_rect.h,
                                7,
                                if capturing {
                                    [accent[0], accent[1], accent[2], 230]
                                } else if customized {
                                    [accent[0], accent[1], accent[2], 165]
                                } else if pill_hover {
                                    [46, 62, 98, 235]
                                } else {
                                    [30, 42, 68, 230]
                                },
                            );
                            self.painter.draw_text(
                                &mut self.rgba_buf,
                                w,
                                h,
                                pill_rect.x + 10,
                                pill_rect.y + 7,
                                pill_rect.w - 16,
                                &pill_txt,
                                11.2,
                                [246, 250, 255, 255],
                            );
                            self.hit_regions.push(HitRegion {
                                rect: pill_rect,
                                action: HitAction::StartCaptureShortcut(spec.id.to_string()),
                            });
                            if reset_w > 0 {
                                let rx = bx + col_w - 8 - reset_w;
                                let r_rect = HitRect::new(rx, by + 6, reset_w, 26);
                                let r_hover = self.hovered_rect(r_rect);
                                fill_rounded_rect(
                                    &mut self.rgba_buf,
                                    w,
                                    h,
                                    r_rect.x,
                                    r_rect.y,
                                    r_rect.w,
                                    r_rect.h,
                                    7,
                                    if r_hover {
                                        [86, 52, 66, 235]
                                    } else {
                                        [46, 36, 52, 215]
                                    },
                                );
                                self.painter.draw_text(
                                    &mut self.rgba_buf,
                                    w,
                                    h,
                                    r_rect.x + 8,
                                    r_rect.y + 7,
                                    r_rect.w - 12,
                                    "Reset",
                                    10.5,
                                    [242, 224, 230, 255],
                                );
                                self.hit_regions.push(HitRegion {
                                    rect: r_rect,
                                    action: HitAction::ResetShortcut(spec.id.to_string()),
                                });
                            }
                        }
                    }
                    let rows = ((items.len() as i32) + cols - 1) / cols;
                    cy += rows * (row_h + 6) + 8;
                }
                cy += 8;
            }
            SettingsTab::Audio => {
                let sub_tabs = AudioStudioSubTab::ALL;
                let st_gap = 8;
                let st_w = (card_w - st_gap * (sub_tabs.len() as i32 - 1)) / sub_tabs.len() as i32;
                for (si, sub) in sub_tabs.into_iter().enumerate() {
                    self.draw_chip_button(
                        cx + si as i32 * (st_w + st_gap),
                        cy,
                        st_w,
                        32,
                        sub.label(),
                        self.audio_subtab == sub,
                        None,
                        HitAction::SetAudioSubTab(sub),
                    );
                }
                cy += 42;

                if !self.config.audio_dsp_enabled {
                    self.draw_chip_button(
                        cx,
                        cy,
                        card_w,
                        36,
                        "DSP Engine is Currently BYPASSED — Click Here to Enable Audiophile DSP & Hear Tweaks",
                        true,
                        Some([236, 134, 52]),
                        HitAction::ToggleDspEnabled,
                    );
                    cy += 44;
                }

                let show_master_vol = matches!(
                    self.audio_subtab,
                    AudioStudioSubTab::AllOverview | AudioStudioSubTab::EqRouting
                );
                let show_routing = show_master_vol;

                if show_master_vol {
                    let max_vol = self.config.max_hardware_volume_pct().max(1) as f32;
                    let (out_vol, out_muted) = self.snapshot.default_output_vol();
                    let (in_vol, in_muted) = self.snapshot.default_input_vol();

                    self.draw_section_header(cx, &mut cy, "Master Output (Destination Volume) & Microphone Levels");
                    let out_lbl = if out_muted {
                        format!("{out_vol}% (MUTED)")
                    } else {
                        format!("{out_vol}% Dest")
                    };
                    self.draw_slider_row(
                        cx,
                        cy,
                        "Destination Output Volume (Dynamic Reserve Stays Transparent)",
                        &out_lbl,
                        out_vol as f32 / max_vol,
                        SliderTarget::MasterOutVolume,
                    );
                    cy += 64;
                    let in_lbl = if in_muted {
                        format!("{in_vol}% (MUTED)")
                    } else {
                        format!("{in_vol}%")
                    };
                    self.draw_slider_row(
                        cx,
                        cy,
                        "Default Microphone Input Gain",
                        &in_lbl,
                        in_vol as f32 / max_vol,
                        SliderTarget::MasterInVolume,
                    );
                    cy += 64;

                    let m2 = (card_w - 10) / 2;
                    let out_name = self.snapshot.resolve_sink_target_name("@DEFAULT_SINK@");
                    let in_name = if self.snapshot.default_source.is_empty() {
                        "@DEFAULT_SOURCE@".to_string()
                    } else {
                        self.snapshot.default_source.clone()
                    };
                    self.draw_chip_button(
                        cx,
                        cy,
                        m2,
                        32,
                        if out_muted { "Unmute Speakers" } else { "Mute Speakers" },
                        out_muted,
                        None,
                        HitAction::ToggleOutMute(out_name),
                    );
                    self.draw_chip_button(
                        cx + m2 + 10,
                        cy,
                        m2,
                        32,
                        if in_muted { "Unmute Mic" } else { "Mute Mic" },
                        in_muted,
                        None,
                        HitAction::ToggleInMute(in_name),
                    );
                    cy += 42;

                    self.draw_toggle_pill(
                        cx,
                        cy,
                        "Zero-Clipping Safe 100% Volume Cap",
                        "Prevent PipeWire >100% digital overdrive so bass/peaks remain undistorted (recommended ON)",
                        self.config.audio_prevent_clipping,
                        HitAction::TogglePreventClipping,
                    );
                    cy += 64;
                }

                self.draw_audiophile_dsp_console(cx, &mut cy, card_w);

                if show_routing {
                    self.draw_toggle_pill(
                        cx,
                        cy,
                        "Auto-Route Apps by Role (Comms vs Playback)",
                        "Route Discord/TeamSpeak/Teams/Meet/Zoom calls & mics to Comms and media apps to Playback",
                        self.config.auto_route_audio_roles,
                        HitAction::ToggleAutoRouteAudio,
                    );
                    cy += 64;

                    self.draw_toggle_pill(
                        cx,
                        cy,
                        "Virtual System Devices (Comms: <dev> / Playback: <dev>)",
                        "Expose dedicated Comms & Playback virtual outputs + mics for apps & mixers",
                        self.config.enable_virtual_role_devices,
                        HitAction::ToggleVirtualRoleDevices,
                    );
                    cy += 64;

                if !self.snapshot.bt_audio_devices.is_empty() {
                    self.draw_section_header(cx, &mut cy, "Connected Bluetooth Audio Devices");
                    for bt in self.snapshot.bt_audio_devices.clone() {
                        if self.drawing_content && !self.is_y_visible(cy, 88) {
                            cy += 94;
                            continue;
                        }
                        fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 86, 10, [20, 30, 52, 232]);
                        stroke_rounded_rect(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx,
                            cy,
                            card_w,
                            86,
                            10,
                            1,
                            [accent[0], accent[1], accent[2], 145],
                        );
                        self.painter.draw_text(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx + 12,
                            cy + 10,
                            card_w - 24,
                            &bt.name,
                            13.0,
                            [240, 246, 255, 255],
                        );
                        let bt_key = canonical_audio_device_key(&format!(
                            "bluez_output.{}",
                            bt.mac.replace(':', "_")
                        ));
                        let bt_pref = self
                            .config
                            .audio_device_states
                            .get(&bt_key)
                            .and_then(|s| s.bt_preferred_mode.as_deref())
                            .or_else(|| self.snapshot.bt_preferred_modes.get(&bt_key).map(String::as_str))
                            .unwrap_or("auto")
                            .to_string();
                        let modes = [
                            ("Auto", "auto", bt.has_audio && bt.has_mic),
                            ("Mic + Audio", "mic_audio", bt.has_audio && bt.has_mic),
                            ("HD Stereo", "audio_only", bt.has_audio),
                            ("Mic Only", "mic_only", bt.has_mic),
                        ];
                        let mw = (card_w - 48) / 4;
                        for (mi, (lbl, mode_key, avail)) in modes.into_iter().enumerate() {
                            let active = if mode_key == "auto" {
                                bt_pref == "auto"
                            } else {
                                bt.active_mode == mode_key
                            };
                            let check = if active { "✓\u{FE0E} " } else if !avail { "(n/a) " } else { "" };
                            self.draw_chip_button(
                                cx + 12 + mi as i32 * (mw + 8),
                                cy + 40,
                                mw,
                                32,
                                &format!("{check}{lbl}"),
                                active,
                                None,
                                HitAction::ApplyBluetoothAudioMode {
                                    mac: bt.mac.clone(),
                                    name: bt.name.clone(),
                                    mode: mode_key.to_string(),
                                },
                            );
                        }
                        cy += 94;
                    }
                }

                self.draw_section_header(cx, &mut cy, "Output Devices, Volume & Comms/Playback Assignment");
                self.draw_audio_device_cards(cx, &mut cy, card_w, false);

                self.draw_section_header(cx, &mut cy, "Input Devices (Microphones), Gain & Comms/Playback Role");
                self.draw_audio_device_cards(cx, &mut cy, card_w, true);
                if self.snapshot.visible_sinks().next().is_some()
                    || self.snapshot.visible_sources().next().is_some()
                {
                    self.draw_chip_button(
                        cx,
                        cy,
                        236,
                        30,
                        "Clear Output & Mic Role Overrides",
                        false,
                        None,
                        HitAction::ClearRoles,
                    );
                    cy += 40;
                }

                // Collect disabled output & input devices so users can re-enable them cleanly.
                let mut disabled_items: Vec<(bool, String, String)> = Vec::new();
                for name in &self.config.disabled_audio_sinks {
                    let desc = self
                        .snapshot
                        .sinks
                        .iter()
                        .find(|s| &s.name == name)
                        .map(|s| s.description.clone())
                        .unwrap_or_else(|| name.clone());
                    disabled_items.push((false, name.clone(), desc));
                }
                for name in &self.config.disabled_audio_sources {
                    let desc = self
                        .snapshot
                        .sources
                        .iter()
                        .find(|s| &s.name == name)
                        .map(|s| s.description.clone())
                        .unwrap_or_else(|| name.clone());
                    disabled_items.push((true, name.clone(), desc));
                }
                for s in &self.snapshot.sinks {
                    if s.disabled && !disabled_items.iter().any(|(inp, n, _)| !*inp && n == &s.name) {
                        disabled_items.push((false, s.name.clone(), s.description.clone()));
                    }
                }
                for s in &self.snapshot.sources {
                    if s.disabled && !disabled_items.iter().any(|(inp, n, _)| *inp && n == &s.name) {
                        disabled_items.push((true, s.name.clone(), s.description.clone()));
                    }
                }
                if !disabled_items.is_empty() {
                    self.draw_section_header(cx, &mut cy, "Disabled Audio Devices");
                    for (is_input, dev_name, dev_desc) in disabled_items {
                        fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 46, 10, [18, 26, 44, 215]);
                        let kind = if is_input { "Input Mic" } else { "Output" };
                        self.painter.draw_text(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx + 12,
                            cy + 15,
                            card_w - 130,
                            &format!("{dev_desc} ({kind} • Disabled)"),
                            12.5,
                            [165, 178, 206, 235],
                        );
                        self.draw_chip_button(
                            cx + card_w - 104,
                            cy + 8,
                            92,
                            30,
                            "Enable",
                            false,
                            Some([72, 226, 152]),
                            HitAction::ToggleAudioDisabled {
                                is_input,
                                name: dev_name,
                                disabled: false,
                            },
                        );
                        cy += 54;
                    }
                }

                self.draw_section_header(cx, &mut cy, "Per-App Output & Microphone Capture Mixer");
                if self.snapshot.sink_inputs.is_empty() && self.snapshot.source_outputs.is_empty() {
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + 6,
                        cy,
                        card_w,
                        "No active audio playback or capture streams running",
                        12.5,
                        [165, 180, 208, 220],
                    );
                    cy += 28;
                } else {
                    for stream in self.snapshot.sink_inputs.clone() {
                        let role = if stream.is_comms { "Comms" } else { "Media" };
                        let dev_desc = self
                            .snapshot
                            .sinks
                            .iter()
                            .find(|s| s.index == stream.device_index)
                            .map(|s| s.description.clone())
                            .unwrap_or_else(|| "Output".to_string());
                        self.draw_stream_mixer_row(
                            cx,
                            &mut cy,
                            card_w,
                            false,
                            stream.index,
                            &format!("{} ({role})", stream.app_name),
                            stream.volume_pct,
                            stream.muted,
                            &dev_desc,
                        );
                    }
                    for stream in self.snapshot.source_outputs.clone() {
                        let role = if stream.is_comms { "Comms Mic" } else { "Playback Mic" };
                        let dev_desc = self
                            .snapshot
                            .sources
                            .iter()
                            .find(|s| s.index == stream.device_index)
                            .map(|s| s.description.clone())
                            .unwrap_or_else(|| "Mic".to_string());
                        self.draw_stream_mixer_row(
                            cx,
                            &mut cy,
                            card_w,
                            true,
                            stream.index,
                            &format!("{} ({role})", stream.app_name),
                            stream.volume_pct,
                            stream.muted,
                            &dev_desc,
                        );
                    }
                }

                self.draw_section_header(cx, &mut cy, "App Category Overrides (Comms vs Playback)");
                let mut role_rows: Vec<(String, String, bool)> = Vec::new();
                let mut push_role_app = |display: &str, key_src: &str, auto_comms: bool| {
                    let key = Config::normalize_audio_app_key(key_src);
                    if key.is_empty() || role_rows.iter().any(|(k, _, _)| k == &key) {
                        return;
                    }
                    role_rows.push((key, display.to_string(), auto_comms));
                };
                for st in self.snapshot.sink_inputs.iter().chain(self.snapshot.source_outputs.iter()) {
                    let key_src = if st.app_binary.is_empty() {
                        st.app_name.as_str()
                    } else {
                        st.app_binary.as_str()
                    };
                    push_role_app(&st.app_name, key_src, st.auto_is_comms);
                }
                for (name, auto_c) in [
                    ("Discord", true),
                    ("Vesktop", true),
                    ("TeamSpeak", true),
                    ("Microsoft Teams", true),
                    ("Zoom", true),
                    ("Slack", true),
                    ("Telegram Desktop", true),
                    ("Signal", true),
                    ("OBS Studio", false),
                    ("Spotify", false),
                    ("Chromium", false),
                    ("Firefox", false),
                    ("Zen Browser", false),
                ] {
                    push_role_app(name, name, auto_c);
                }
                for (k, _) in &self.config.audio_app_role_overrides {
                    if !role_rows.iter().any(|(rk, _, _)| rk == k) {
                        role_rows.push((k.clone(), k.clone(), false));
                    }
                }
                for (app_key, label, auto_comms) in role_rows {
                    if self.drawing_content && !self.is_y_visible(cy, 44) {
                        cy += 48;
                        continue;
                    }
                    let ov = self.config.audio_app_role_overrides.get(&app_key).cloned();
                    fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 42, 9, [19, 27, 46, 224]);
                    let auto_lbl = if auto_comms { "Auto: Comms" } else { "Auto: Playback" };
                    let text_line = format!("{label}  •  {auto_lbl}");
                    let btn_w = 74;
                    let right_zone = btn_w * 3 + 16;
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + 12,
                        cy + 14,
                        card_w - right_zone - 24,
                        &text_line,
                        12.0,
                        [236, 242, 255, 255],
                    );
                    let bx = cx + card_w - right_zone - 8;
                    self.draw_chip_button(
                        bx,
                        cy + 7,
                        btn_w,
                        28,
                        "Auto",
                        ov.is_none(),
                        None,
                        HitAction::SetAppAudioRoleOverride {
                            app_key: app_key.clone(),
                            role: None,
                        },
                    );
                    self.draw_chip_button(
                        bx + btn_w + 6,
                        cy + 7,
                        btn_w,
                        28,
                        "Comms",
                        ov.as_deref() == Some("comms"),
                        Some([52, 211, 153]),
                        HitAction::SetAppAudioRoleOverride {
                            app_key: app_key.clone(),
                            role: Some("comms".to_string()),
                        },
                    );
                    self.draw_chip_button(
                        bx + (btn_w + 6) * 2,
                        cy + 7,
                        btn_w,
                        28,
                        "Playback",
                        ov.as_deref() == Some("playback"),
                        Some([66, 135, 245]),
                        HitAction::SetAppAudioRoleOverride {
                            app_key,
                            role: Some("playback".to_string()),
                        },
                    );
                    cy += 48;
                }
                } // end if show_routing
            }
            SettingsTab::NetworkPower => {
                self.draw_section_header(cx, &mut cy, "Wireless & Bluetooth");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Wi-Fi Networking",
                    &format!("Status: {}", self.snapshot.network_label),
                    self.snapshot.wifi_enabled,
                    HitAction::ToggleWifi,
                );
                cy += 62;
                let bt_sub = if !self.snapshot.bt_status_msg.is_empty() {
                    self.snapshot.bt_status_msg.clone()
                } else if self.snapshot.bluetooth_on
                    && !self.snapshot.bluetooth_connected_device.is_empty()
                {
                    self.snapshot.bluetooth_connected_device.clone()
                } else if self.snapshot.bluetooth_on {
                    "Bluetooth controller powered ON".to_string()
                } else {
                    "Bluetooth controller powered OFF".to_string()
                };
                let bt_on = self.snapshot.bluetooth_on;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Bluetooth Radio",
                    &bt_sub,
                    bt_on,
                    HitAction::ToggleBluetooth,
                );
                cy += 60;
                self.draw_chip_button(
                    cx,
                    cy,
                    168,
                    30,
                    if self.snapshot.bt_scanning {
                        "Scanning Bluetooth..."
                    } else {
                        "Scan Bluetooth Devices"
                    },
                    self.snapshot.bt_scanning,
                    Some([74, 178, 252]),
                    HitAction::ScanBluetooth,
                );
                cy += 38;
                if let Some(ref prompt) = self.snapshot.bt_pairing_prompt.clone() {
                    match &prompt.kind {
                        BtPairingPromptKind::ConfirmPasskey(passkey) => {
                            if self.drawing_content && self.is_y_visible(cy, 76) {
                                fill_rounded_rect(
                                    &mut self.rgba_buf,
                                    w,
                                    h,
                                    cx,
                                    cy,
                                    card_w,
                                    72,
                                    10,
                                    [24, 36, 62, 238],
                                );
                                stroke_rounded_rect(
                                    &mut self.rgba_buf,
                                    w,
                                    h,
                                    cx,
                                    cy,
                                    card_w,
                                    72,
                                    10,
                                    1,
                                    [accent[0], accent[1], accent[2], 210],
                                );
                                self.painter.draw_text(
                                    &mut self.rgba_buf,
                                    w,
                                    h,
                                    cx + 14,
                                    cy + 10,
                                    card_w - 220,
                                    &format!("Confirm Pairing · {}", prompt.device_name),
                                    13.0,
                                    [242, 247, 255, 255],
                                );
                                self.painter.draw_text(
                                    &mut self.rgba_buf,
                                    w,
                                    h,
                                    cx + 14,
                                    cy + 34,
                                    card_w - 220,
                                    &format!("Passkey / PIN on device: {passkey}"),
                                    14.0,
                                    [114, 238, 184, 255],
                                );
                            }
                            self.draw_chip_button(
                                cx + card_w - 196,
                                cy + 20,
                                84,
                                32,
                                "Decline",
                                false,
                                None,
                                HitAction::RespondBtPairing {
                                    prompt_id: prompt.id,
                                    accepted: false,
                                    use_input: false,
                                },
                            );
                            self.draw_chip_button(
                                cx + card_w - 104,
                                cy + 20,
                                90,
                                32,
                                "Confirm",
                                true,
                                Some([72, 224, 152]),
                                HitAction::RespondBtPairing {
                                    prompt_id: prompt.id,
                                    accepted: true,
                                    use_input: false,
                                },
                            );
                            cy += 80;
                        }
                        BtPairingPromptKind::EnterPin | BtPairingPromptKind::EnterPasskey => {
                            let kind_lbl = match prompt.kind {
                                BtPairingPromptKind::EnterPin => "Enter Bluetooth PIN",
                                _ => "Enter Bluetooth Passkey",
                            };
                            if self.drawing_content && self.is_y_visible(cy, 118) {
                                fill_rounded_rect(
                                    &mut self.rgba_buf,
                                    w,
                                    h,
                                    cx,
                                    cy,
                                    card_w,
                                    114,
                                    10,
                                    [24, 36, 62, 238],
                                );
                                stroke_rounded_rect(
                                    &mut self.rgba_buf,
                                    w,
                                    h,
                                    cx,
                                    cy,
                                    card_w,
                                    114,
                                    10,
                                    1,
                                    [accent[0], accent[1], accent[2], 210],
                                );
                            }
                            let draft_val = self.bt_pin_draft.clone();
                            self.draw_text_input(
                                cx + 14,
                                cy + 10,
                                card_w - 28,
                                &format!("{kind_lbl} · {}", prompt.device_name),
                                &draft_val,
                                "Type PIN / passkey & press Enter...",
                                AppTextField::BtPinInput,
                            );
                            for (qi, quick_pin) in ["0000", "1234"].into_iter().enumerate() {
                                self.draw_chip_button(
                                    cx + 14 + qi as i32 * 76,
                                    cy + 70,
                                    68,
                                    30,
                                    quick_pin,
                                    false,
                                    None,
                                    HitAction::SubmitBtPinCode {
                                        prompt_id: prompt.id,
                                        pin: quick_pin.to_string(),
                                    },
                                );
                            }
                            self.draw_chip_button(
                                cx + card_w - 196,
                                cy + 70,
                                84,
                                30,
                                "Cancel",
                                false,
                                None,
                                HitAction::RespondBtPairing {
                                    prompt_id: prompt.id,
                                    accepted: false,
                                    use_input: false,
                                },
                            );
                            self.draw_chip_button(
                                cx + card_w - 104,
                                cy + 70,
                                90,
                                30,
                                "Pair",
                                true,
                                Some([72, 224, 152]),
                                HitAction::RespondBtPairing {
                                    prompt_id: prompt.id,
                                    accepted: true,
                                    use_input: true,
                                },
                            );
                            cy += 122;
                        }
                    }
                }
                for dev in self.snapshot.bt_devices.clone().into_iter().take(10) {
                    if self.drawing_content && self.is_y_visible(cy, 48) {
                        fill_rounded_rect(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx,
                            cy,
                            card_w,
                            46,
                            10,
                            [20, 28, 48, 225],
                        );
                        if dev.connected {
                            stroke_rounded_rect(
                                &mut self.rgba_buf,
                                w,
                                h,
                                cx,
                                cy,
                                card_w,
                                46,
                                10,
                                1,
                                [accent[0], accent[1], accent[2], 145],
                            );
                        }
                        self.painter.draw_text(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx + 14,
                            cy + 8,
                            card_w - 190,
                            &dev.name,
                            12.5,
                            [240, 245, 255, 255],
                        );
                        let rssi_tag = match dev.rssi {
                            Some(r) if r >= -55 => Some(format!("Closest {r} dBm")),
                            Some(r) if r >= -68 => Some(format!("Near {r} dBm")),
                            Some(r) if r >= -80 => Some(format!("Fair {r} dBm")),
                            Some(r) => Some(format!("Weak {r} dBm")),
                            None => None,
                        };
                        let st_sub = if dev.connected {
                            match rssi_tag {
                                Some(t) => format!("Connected · {t} · {}", dev.mac),
                                None => format!("Connected · {}", dev.mac),
                            }
                        } else if dev.paired {
                            match rssi_tag {
                                Some(t) => format!("Paired · {t} · {}", dev.mac),
                                None => format!("Paired · {}", dev.mac),
                            }
                        } else {
                            match rssi_tag {
                                Some(t) => format!("Nearby · {t} · {}", dev.mac),
                                None => format!("Available · {}", dev.mac),
                            }
                        };
                        self.painter.draw_text(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx + 14,
                            cy + 26,
                            card_w - 190,
                            &st_sub,
                            10.5,
                            if dev.connected {
                                [112, 232, 178, 245]
                            } else {
                                [152, 168, 200, 225]
                            },
                        );
                    }
                    self.draw_chip_button(
                        cx + card_w - if dev.paired && !dev.connected { 166 } else { 104 },
                        cy + 9,
                        92,
                        28,
                        if dev.connected { "Disconnect" } else { "Connect" },
                        dev.connected,
                        None,
                        if dev.connected {
                            HitAction::DisconnectBluetooth(dev.mac.clone())
                        } else {
                            HitAction::ConnectBluetooth(dev.mac.clone())
                        },
                    );
                    if dev.paired && !dev.connected {
                        self.draw_chip_button(
                            cx + card_w - 68,
                            cy + 9,
                            54,
                            28,
                            "Forget",
                            false,
                            None,
                            HitAction::ForgetBluetooth(dev.mac),
                        );
                    }
                    cy += 52;
                }
                cy += 8;

                self.draw_section_header(cx, &mut cy, "Display Brightness & OLED Power");
                let b_lbl = if self.config.dynamic_brightness_mode.is_active() {
                    format!(
                        "{}% (Save ~{}% · APL {}%)",
                        self.snapshot.brightness_pct,
                        self.display_telemetry.dynamic_power_saved_pct,
                        self.display_telemetry.dynamic_scene_apl_pct
                    )
                } else if self.snapshot.brightness_supported {
                    format!("{}%", self.snapshot.brightness_pct)
                } else {
                    format!("{}% (auto/DDC)", self.snapshot.brightness_pct)
                };
                self.draw_slider_row(
                    cx,
                    cy,
                    "Monitor / Backlight Brightness",
                    &b_lbl,
                    ((self.snapshot.brightness_pct as f32 - 5.0) / 95.0).clamp(0.0, 1.0),
                    SliderTarget::Brightness,
                );
                cy += 68;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    &format!(
                        "OLED Dynamic Brightness: {}",
                        self.config.dynamic_brightness_mode.label()
                    ),
                    self.config.dynamic_brightness_mode.description(),
                    self.config.dynamic_brightness_mode.is_active(),
                    HitAction::SetDynamicBrightnessMode(self.config.dynamic_brightness_mode.cycle()),
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "VA Anti-Burnout Guard (3-Stage Dim + Pixel Shift)",
                    "Multi-stage progressive dim, static white peak limiter, and slow +/-2px pixel orbit",
                    self.config.va_burnin_guard,
                    HitAction::ToggleVaBurnInGuard,
                );
                cy += 64;

                self.draw_section_header(cx, &mut cy, "System Performance Profile");
                let p3 = (card_w - 20) / 3;
                for (i, (id, lbl)) in [
                    ("power-saver", "Power Saver"),
                    ("balanced", "Balanced"),
                    ("performance", "Performance"),
                ]
                .into_iter()
                .enumerate()
                {
                    self.draw_chip_button(
                        cx + i as i32 * (p3 + 10),
                        cy,
                        p3,
                        36,
                        lbl,
                        self.snapshot.power_profile == id,
                        None,
                        HitAction::SetPowerProfile(id.to_string()),
                    );
                }
                cy += 50;
            }
            SettingsTab::Notifications => {
                self.draw_section_header(cx, &mut cy, "General & Interruptions");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Do Not Disturb (DND)",
                    "Suppress popup banners except critical alerts & Priority Conversations",
                    self.config.notifications_dnd,
                    HitAction::ToggleDnd,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Allow Notification Snoozing",
                    "Show snooze action (15m reminder) on notification toasts and drawer cards",
                    self.config.allow_notification_snooze,
                    HitAction::ToggleNotifSnooze,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Hide Silent Notifications in Status Bar",
                    "Keep taskbar notification pill quiet when only silent or bundled alerts arrive",
                    self.config.hide_silent_notifications_in_status_bar,
                    HitAction::ToggleHideSilentStatusBar,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Notification Cooldown (Up to 1 Min)",
                    "When many arrive quickly, lowers volume & minimizes alerts; view received items in Notification pill",
                    self.config.notification_cooldown_enabled,
                    HitAction::ToggleNotifCooldown,
                );
                cy += 66;

                self.draw_section_header(cx, &mut cy, "Notification Organizer (On-Device AI)");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Enable Notification Organizer",
                    "Uses AI on your device (may make mistakes). Notifications are never sent to Google.",
                    self.config.notification_organizer_enabled,
                    HitAction::ToggleNotifOrganizer,
                );
                cy += 62;
                if self.config.notification_organizer_enabled {
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx,
                        cy,
                        card_w,
                        "Choose notification types to silence & bundle together:",
                        12.0,
                        [184, 202, 232, 240],
                    );
                    cy += 22;
                    let cols = 4.min(ORGANIZER_SILENCEABLE_CATEGORIES.len()).max(2) as i32;
                    let bw = (card_w - (cols - 1) * 8) / cols;
                    for (i, cat) in ORGANIZER_SILENCEABLE_CATEGORIES.iter().enumerate() {
                        let active = self
                            .config
                            .organized_silenced_categories
                            .iter()
                            .any(|c| c.eq_ignore_ascii_case(cat));
                        let col_i = (i as i32) % cols;
                        let row_i = (i as i32) / cols;
                        self.draw_chip_button(
                            cx + col_i * (bw + 8),
                            cy + row_i * 40,
                            bw,
                            34,
                            cat,
                            active,
                            None,
                            HitAction::ToggleOrganizerSilenceCat((*cat).to_string()),
                        );
                    }
                    cy += 44;
                }

                self.draw_section_header(cx, &mut cy, "Notification Summaries (On-Device AI)");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Summarize Long Messages & Group Conversations",
                    "Generates quick recaps locally. Summaries use AI on your device, which can make mistakes.",
                    self.config.notification_summaries_enabled,
                    HitAction::ToggleNotifSummaries,
                );
                cy += 66;

                self.draw_section_header(cx, &mut cy, "Conversations & Priority Contacts");
                let mut conv_keys = self.config.priority_conversations.clone();
                for entry in &self.notif_history {
                    if let Some(ref ck) = entry.conversation_key {
                        if !conv_keys.iter().any(|p| p.eq_ignore_ascii_case(ck)) {
                            conv_keys.push(ck.clone());
                        }
                    }
                }
                if conv_keys.is_empty() {
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx,
                        cy + 4,
                        card_w,
                        "No conversations recorded yet — click ★ in the Notification Drawer to mark Priority.",
                        12.0,
                        [162, 180, 214, 235],
                    );
                    cy += 34;
                } else {
                    for ck in conv_keys.into_iter().take(8) {
                        let is_pri = self
                            .config
                            .priority_conversations
                            .iter()
                            .any(|p| p.eq_ignore_ascii_case(&ck));
                        self.draw_toggle_pill(
                            cx,
                            cy,
                            &format!("★ {ck}"),
                            "Priority conversations bypass cooldown and stay pinned at the top",
                            is_pri,
                            HitAction::TogglePriorityConversation(ck),
                        );
                        cy += 58;
                    }
                }

                self.draw_section_header(cx, &mut cy, "Notification History");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Record Notification History",
                    &format!("{} recent entries stored locally", self.notif_history.len()),
                    self.config.notification_history_enabled,
                    HitAction::ToggleNotifHistory,
                );
                cy += 62;
                self.draw_chip_button(
                    cx,
                    cy,
                    180,
                    32,
                    "Clear Saved History",
                    false,
                    None,
                    HitAction::ClearNotifHistory,
                );
                cy += 42;
                for h_item in self.notif_history.iter().take(5) {
                    fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 46, 8, [18, 25, 44, 224]);
                    let hdr = format!("{} • {} [{}]", h_item.app_name, h_item.category.label(), h_item.status);
                    self.painter.draw_text(&mut self.rgba_buf, w, h, cx + 12, cy + 7, card_w - 24, &hdr, 10.5, [154, 178, 214, 235]);
                    self.painter.draw_text(&mut self.rgba_buf, w, h, cx + 12, cy + 24, card_w - 24, &h_item.summary, 12.0, [238, 244, 255, 255]);
                    cy += 52;
                }

                self.draw_section_header(cx, &mut cy, "Per-App Notification Toggles");
                let mut app_names: Vec<String> = self.notif_seen_apps.clone();
                for dapp in &self.desktop_apps {
                    if !app_names.iter().any(|n| n.eq_ignore_ascii_case(&dapp.name)) {
                        app_names.push(dapp.name.clone());
                    }
                }
                for app_name in app_names.into_iter().take(24) {
                    let key = normalize_app_key(&app_name);
                    let disabled = self
                        .config
                        .disabled_notification_apps
                        .iter()
                        .any(|a| normalize_app_key(a) == key);
                    let silent = !disabled
                        && self
                            .config
                            .silent_notification_apps
                            .iter()
                            .any(|a| normalize_app_key(a) == key);
                    fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, 44, 8, [20, 27, 46, 232]);
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + 12,
                        cy + 14,
                        card_w - 190,
                        &app_name,
                        12.5,
                        [240, 246, 255, 255],
                    );
                    let sil_x = cx + card_w - 166;
                    self.draw_chip_button(
                        sil_x,
                        cy + 7,
                        74,
                        30,
                        if silent { "Silent" } else { "Normal" },
                        silent,
                        None,
                        HitAction::ToggleAppNotifSilent(app_name.clone()),
                    );
                    let ena_x = cx + card_w - 84;
                    self.draw_chip_button(
                        ena_x,
                        cy + 7,
                        74,
                        30,
                        if disabled { "Blocked" } else { "Allowed" },
                        !disabled,
                        None,
                        HitAction::ToggleAppNotifDisabled(app_name),
                    );
                    cy += 50;
                }
            }
            SettingsTab::AppsStartup => {
                self.draw_section_header(cx, &mut cy, "Default Terminal");
                self.draw_app_picker_row(
                    cx,
                    &mut cy,
                    card_w,
                    &["alacritty", "xfce4-terminal", "konsole", "kitty", "foot", "wezterm", "ghostty"],
                    &self.config.terminal_cmd.clone(),
                    |cmd| HitAction::SetTerminal(cmd),
                );
                self.draw_section_header(cx, &mut cy, "Default Web Browser");
                self.draw_app_picker_row(
                    cx,
                    &mut cy,
                    card_w,
                    &["zen-browser", "firefox", "chromium", "brave", "google-chrome"],
                    &self.config.browser_cmd.clone(),
                    |cmd| HitAction::SetBrowser(cmd),
                );
                self.draw_section_header(cx, &mut cy, "Default File Manager (Win+E)");
                self.draw_app_picker_row(
                    cx,
                    &mut cy,
                    card_w,
                    SUPPORTED_FILES_APPS,
                    &self.config.files_cmd.clone(),
                    |cmd| HitAction::SetFiles(cmd),
                );
                self.draw_section_header(cx, &mut cy, "Default External App Launcher");
                self.draw_app_picker_row(
                    cx,
                    &mut cy,
                    card_w,
                    &["fuzzel", "rofi", "wofi", "bemenu"],
                    &self.config.launcher_cmd.clone(),
                    |cmd| HitAction::SetLauncher(cmd),
                );

                self.draw_section_header(cx, &mut cy, "Login & Background Agents");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Auto-Launch Terminal on Login",
                    "Open your preferred terminal immediately when entering Velox WM",
                    self.config.auto_launch_terminal_on_login,
                    HitAction::ToggleAutoTerminalLogin,
                );
                cy += 64;

                let agents = [
                    (
                        "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1",
                        "Polkit Auth Agent",
                    ),
                    ("nm-applet", "NetworkManager Tray Applet"),
                    ("dunst", "Dunst Notification Daemon"),
                    ("mako", "Mako Wayland Notifications"),
                ];
                for (cmd, label) in agents {
                    let active = self.config.autostart.iter().any(|c| c == cmd);
                    self.draw_toggle_pill(
                        cx,
                        cy,
                        label,
                        cmd,
                        active,
                        HitAction::ToggleAutostart(cmd.to_string()),
                    );
                    cy += 60;
                }

                self.draw_section_header(cx, &mut cy, "System Updates, GitHub Releases & Release Notes");
                let cur_ver = if self.update_status.current_version.is_empty() {
                    env!("CARGO_PKG_VERSION").to_string()
                } else {
                    self.update_status.current_version.clone()
                };
                let gh_badge = if let Some(ref tag) = self.update_status.github_latest_tag {
                    format!("Update Available: {tag}")
                } else if let Some(ref known) = self.update_status.github_latest_known_tag {
                    format!("Latest on GitHub: {known} (Up to date)")
                } else if !self.config.github_update_repo.trim().is_empty() {
                    format!("Watching github.com/{}", self.config.github_update_repo.trim())
                } else {
                    "Set github_update_repo in config.toml".to_string()
                };
                let repo_note = format!("Velox v{cur_ver} • {gh_badge}");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Notifications Do Not Disturb (DND)",
                    &repo_note,
                    self.config.notifications_dnd,
                    HitAction::ToggleDnd,
                );
                cy += 62;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Auto-Check GitHub Releases & Installer Binary",
                    "Watches /usr/local/bin/velox-wm (after install.sh) & GitHub releases for live reload notices",
                    self.config.check_github_updates,
                    HitAction::ToggleCheckGithubUpdates,
                );
                cy += 62;

                let has_new_release = self.update_status.github_latest_tag.is_some();
                let u3 = (card_w - 20) / 3;
                self.draw_chip_button(
                    cx,
                    cy,
                    u3,
                    34,
                    if self.update_status.checking {
                        "Checking..."
                    } else {
                        "Check Updates Now"
                    },
                    false,
                    None,
                    HitAction::CheckUpdatesNow,
                );
                self.draw_chip_button(
                    cx + u3 + 10,
                    cy,
                    u3,
                    34,
                    if self.update_status.downloading || self.update_status.install_in_progress {
                        "Updating..."
                    } else if has_new_release {
                        "Download & Install"
                    } else {
                        "Reload WM Seamlessly"
                    },
                    has_new_release || self.update_status.local_update_ready,
                    None,
                    if has_new_release {
                        HitAction::DownloadAndInstallUpdate
                    } else {
                        HitAction::SeamlessReloadWm
                    },
                );
                self.draw_chip_button(
                    cx + (u3 + 10) * 2,
                    cy,
                    u3,
                    34,
                    if has_new_release {
                        "Just Download"
                    } else {
                        "GitHub Releases"
                    },
                    false,
                    None,
                    if has_new_release {
                        HitAction::DownloadUpdateOnly
                    } else {
                        HitAction::OpenGitHubReleasesPage
                    },
                );
                cy += 42;

                let status_line = if let Some(ref err) = self.update_status.install_error {
                    err.clone()
                } else if !self.update_status.last_check_note.is_empty() {
                    self.update_status.last_check_note.clone()
                } else {
                    format!("Installed Velox v{cur_ver} • GitHub Pages & Release updater ready")
                };
                let notes_lines = if self.update_status.github_release_notes.trim().is_empty() {
                    vec![
                        "Push a GitHub tag release (e.g. v0.7.2) to inspect live GitHub release notes here.".to_string(),
                        "Prebuilt .tar.gz + SHA-256 checksums verify automatically before installing.".to_string(),
                    ]
                } else {
                    wrap_release_note_lines(&self.update_status.github_release_notes, ((card_w - 30) / 7).max(42) as usize, 8)
                };
                let box_h = 44 + (notes_lines.len() as i32 * 17) + 38;
                fill_rounded_rect(&mut self.rgba_buf, w, h, cx, cy, card_w, box_h, 10, [16, 24, 42, 232]);
                let release_lbl = self
                    .update_status
                    .github_latest_tag
                    .as_deref()
                    .or(self.update_status.github_latest_known_tag.as_deref())
                    .unwrap_or("Latest Release Notes");
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 12,
                    cy + 10,
                    card_w - 24,
                    &format!("What Was Changed ({release_lbl}) — {status_line}"),
                    12.0,
                    if self.update_status.install_error.is_some() {
                        [242, 134, 134, 250]
                    } else {
                        [156, 224, 255, 250]
                    },
                );
                let mut ny = cy + 32;
                for line in notes_lines {
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + 14,
                        ny,
                        card_w - 28,
                        &line,
                        11.0,
                        [194, 210, 236, 240],
                    );
                    ny += 17;
                }
                let link_w = (card_w - 34) / 2;
                self.draw_chip_button(
                    cx + 12,
                    cy + box_h - 34,
                    link_w,
                    26,
                    "Open GitHub Page (simonjuniorj.github.io/velox-wm)",
                    false,
                    None,
                    HitAction::OpenVeloxWebPage,
                );
                self.draw_chip_button(
                    cx + 22 + link_w,
                    cy + box_h - 34,
                    link_w,
                    26,
                    "Open GitHub Releases & Full Changelog",
                    false,
                    None,
                    HitAction::OpenGitHubReleasesPage,
                );
                cy += box_h + 14;

                self.draw_app_library_editor(cx, &mut cy, card_w);
            }
            SettingsTab::Processes => {
                self.draw_section_header(cx, &mut cy, "Background App Manager (Single-Click Close)");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Show System & Infrastructure Daemons",
                    "Keep off to show only clean user apps (auto-escalates SIGTERM -> SIGKILL cleanly)",
                    self.config.show_system_processes,
                    HitAction::ToggleShowSystemProcs,
                );
                cy += 62;
                self.draw_chip_button(
                    cx,
                    cy,
                    150,
                    30,
                    "Refresh Now",
                    false,
                    None,
                    HitAction::RefreshSnapshot,
                );
                cy += 38;

                if self.snapshot.bg_apps.is_empty() {
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        cx + 6,
                        cy + 8,
                        card_w,
                        "No background apps matched current filter",
                        13.0,
                        [165, 180, 210, 230],
                    );
                    cy += 34;
                } else {
                    for proc in self.snapshot.bg_apps.clone() {
                        fill_rounded_rect(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx,
                            cy,
                            card_w,
                            46,
                            9,
                            [20, 30, 52, 232],
                        );
                        let label = if proc.pids.len() > 1 {
                            format!(
                                "{}  ({} procs • {} MB)",
                                proc.name,
                                proc.pids.len(),
                                proc.rss_mb
                            )
                        } else {
                            format!(
                                "{}  (PID {} • {} MB)",
                                proc.name, proc.pid, proc.rss_mb
                            )
                        };
                        self.painter.draw_text(
                            &mut self.rgba_buf,
                            w,
                            h,
                            cx + 12,
                            cy + 15,
                            card_w - 178,
                            &label,
                            13.0,
                            [238, 244, 255, 255],
                        );
                        self.draw_chip_button(
                            cx + card_w - 160,
                            cy + 9,
                            72,
                            28,
                            "End",
                            false,
                            None,
                            HitAction::KillProcess {
                                pids: proc.pids.clone(),
                                force: false,
                            },
                        );
                        self.draw_chip_button(
                            cx + card_w - 82,
                            cy + 9,
                            72,
                            28,
                            "Kill!",
                            true,
                            None,
                            HitAction::KillProcess {
                                pids: proc.pids,
                                force: true,
                            },
                        );
                        cy += 52;
                    }
                }
            }
            SettingsTab::MemoryCache => {
                let m = self.snapshot.memory.clone();
                self.draw_section_header(cx, &mut cy, "Live RAM & Page-Cache Telemetry");
                fill_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    108,
                    12,
                    [20, 30, 52, 232],
                );
                stroke_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    108,
                    12,
                    1,
                    [accent[0], accent[1], accent[2], 140],
                );
                let l1 = format!(
                    "System Memory: {}% used  •  {} MB free / {} MB total",
                    m.used_pct, m.available_mb, m.total_mb
                );
                let l2 = format!(
                    "Linux Page Cache: {} MB  •  Reclaimable Slab: {} MB  •  Velox WM RSS: {} MB",
                    m.cached_mb, m.reclaimable_mb, m.wm_rss_mb
                );
                let l3 = format!(
                    "Swap/ZRAM: {} / {} MB  •  PSI Stall (10s): {:.1}%  •  Hot Launch: {}",
                    m.swap_used_mb,
                    m.swap_total_mb,
                    m.psi_some_avg10_x100 as f32 / 100.0,
                    m.prewarmed_count
                );
                let l4 = format!(
                    "Auto-Clean Runs: {}  •  Last Reclaimed: {} MB",
                    m.cleanups_done, m.last_reclaimed_mb
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 12,
                    card_w - 28,
                    &l1,
                    13.5,
                    [242, 248, 255, 255],
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 36,
                    card_w - 28,
                    &l2,
                    11.5,
                    [168, 214, 198, 245],
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 58,
                    card_w - 28,
                    &l3,
                    11.5,
                    [168, 192, 232, 240],
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 14,
                    cy + 80,
                    card_w - 28,
                    &l4,
                    11.0,
                    [150, 178, 218, 230],
                );
                cy += 120;

                let b2 = (card_w - 12) / 2;
                self.draw_chip_button(
                    cx,
                    cy,
                    b2,
                    36,
                    "Trim App & Heap Caches Now",
                    true,
                    None,
                    HitAction::CleanRamCache { deep_kernel: false },
                );
                self.draw_chip_button(
                    cx + b2 + 12,
                    cy,
                    b2,
                    36,
                    "Deep Clean + Kernel Page Cache",
                    false,
                    None,
                    HitAction::CleanRamCache { deep_kernel: true },
                );
                cy += 48;

                self.draw_section_header(cx, &mut cy, "Automatic Hygiene & App Launch Cache");
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Auto-Clean Memory Cache Above Threshold",
                    "Trim glibc heap arenas, glyph/buffer caches & stale temp files automatically",
                    self.config.auto_clean_ram_cache,
                    HitAction::ToggleAutoCleanRam,
                );
                cy += 62;
                let thr_lbl = format!("{}%", self.config.ram_cache_threshold_pct);
                self.draw_slider_row(
                    cx,
                    cy,
                    "RAM Cleanup Trigger Threshold",
                    &thr_lbl,
                    ((self.config.ram_cache_threshold_pct as f32 - 55.0) / 37.0).clamp(0.0, 1.0),
                    SliderTarget::RamThresholdPct,
                );
                cy += 66;
                self.draw_toggle_pill(
                    cx,
                    cy,
                    "Seamless App Launch Pre-Warm Cache",
                    "Cache desktop app index & pre-fault frequent app binaries while RAM headroom is healthy",
                    self.config.app_prewarm_cache,
                    HitAction::ToggleAppPrewarm,
                );
                cy += 64;
            }
        }
        self.drawing_content = false;

        let total_content_bottom = cy + self.scroll_y;
        let visible_h = h - 18;
        self.max_scroll_y = (total_content_bottom - visible_h).max(0);
        if self.scroll_y > self.max_scroll_y {
            self.scroll_y = self.max_scroll_y;
        }

        // Clip out scrolled hit-regions tucked behind the titlebar, then paint the opaque titlebar on top.
        self.hit_regions.retain(|r| r.rect.y >= TITLEBAR_H);
        fill_rounded_rect(&mut self.rgba_buf, w, h, 0, 0, w, TITLEBAR_H, 0, [10, 15, 28, 255]);
        fill_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            0,
            0,
            w,
            TITLEBAR_H,
            radius,
            [16, 24, 44, 250],
        );
        fill_rounded_rect(&mut self.rgba_buf, w, h, 0, TITLEBAR_H - 1, w, 1, 0, [74, 98, 144, 95]);
        fill_circle(
            &mut self.rgba_buf,
            w,
            h,
            24,
            TITLEBAR_H / 2,
            9,
            [accent[0], accent[1], accent[2], 245],
        );
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            42,
            15,
            240,
            "Velox System Settings",
            15.5,
            [244, 248, 255, 255],
        );

        let badge_col = if self
            .last_saved_at
            .map(|t| t.elapsed() < Duration::from_secs(2))
            .unwrap_or(false)
        {
            [36, 185, 126, 225]
        } else {
            [42, 58, 90, 210]
        };
        let reset_x = w - 216;
        self.draw_chip_button(
            reset_x,
            10,
            94,
            28,
            "Defaults",
            false,
            None,
            HitAction::ResetDefaults,
        );

        let btn_y = 10;
        let btn_h = 28;
        let min_x = w - 114;
        let max_x = w - 78;
        let close_x = w - 42;
        self.draw_chip_button(min_x, btn_y, 30, btn_h, "_", false, None, HitAction::WindowMinimize);
        self.draw_chip_button(
            max_x,
            btn_y,
            30,
            btn_h,
            if self.maximized { "><" } else { "[]" },
            self.maximized,
            None,
            HitAction::WindowMaximizeToggle,
        );
        let close_rect = HitRect::new(close_x, btn_y, 30, btn_h);
        let close_bg = if self.hovered_rect(close_rect) {
            [225, 68, 92, 235]
        } else {
            [70, 34, 48, 220]
        };
        fill_rounded_rect(&mut self.rgba_buf, w, h, close_x, btn_y, 30, btn_h, 8, close_bg);
        self.painter
            .draw_text(&mut self.rgba_buf, w, h, close_x + 10, btn_y + 7, 20, "X", 12.5, [255, 240, 244, 255]);
        self.hit_regions.push(HitRegion {
            rect: close_rect,
            action: HitAction::WindowClose,
        });

        let status_max_w = (reset_x - 290).max(80);
        if status_max_w > 110 {
            fill_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                274,
                11,
                status_max_w,
                26,
                8,
                badge_col,
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                284,
                17,
                status_max_w - 18,
                &self.status_note,
                11.5,
                [242, 248, 255, 255],
            );
        }

        // Re-stroke top outer border after titlebar draw
        stroke_rounded_rect(
            &mut self.rgba_buf,
            w,
            h,
            0,
            0,
            w,
            h,
            radius,
            1,
            [92, 126, 192, 128],
        );

        // Clean bottom-right resize grip indicator
        if !self.maximized {
            for i in 0..3 {
                let d = 6 + i * 4;
                fill_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    w - d - 4,
                    h - 6,
                    2,
                    2,
                    0,
                    [150, 174, 214, 180],
                );
                fill_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    w - 6,
                    h - d - 4,
                    2,
                    2,
                    0,
                    [150, 174, 214, 180],
                );
            }
        }

        // Double-check / 15-second keep-or-revert modal overlay for Display Settings changes.
        if let Some(modal) = self.display_modal.clone() {
            // Keep titlebar window controls clickable while blocking accidental background clicks.
            self.hit_regions.retain(|r| r.rect.y < TITLEBAR_H);
            fill_rounded_rect(&mut self.rgba_buf, w, h, 0, TITLEBAR_H, w, h - TITLEBAR_H, 0, [6, 10, 20, 190]);
            let mw = 460.min(w - 40).max(320);
            let mh = 200;
            let mx = (w - mw) / 2;
            let my = TITLEBAR_H + (h - TITLEBAR_H - mh) / 2;
            fill_rounded_rect(&mut self.rgba_buf, w, h, mx, my, mw, mh, 14, [16, 24, 44, 250]);
            stroke_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                mx,
                my,
                mw,
                mh,
                14,
                2,
                [accent[0], accent[1], accent[2], 220],
            );

            let res_chg = if modal.pending_width > 0 && modal.pending_height > 0 {
                format!(
                    "{}x{} -> {}x{} ",
                    modal.prev_width, modal.prev_height, modal.pending_width, modal.pending_height
                )
            } else {
                String::new()
            };
            let pending_hz = if modal.pending_hz == 0 {
                "Auto Max".to_string()
            } else {
                format!("{} Hz", modal.pending_hz)
            };
            let prev_hz = if modal.prev_hz == 0 {
                "Auto Max".to_string()
            } else {
                format!("{} Hz", modal.prev_hz)
            };

            let title = if modal.monitor_name.is_empty() {
                "Apply Display Settings?".to_string()
            } else {
                format!("Apply {} Display Settings?", modal.monitor_name)
            };
            let body = format!(
                "{res_chg}{prev_hz} ({}) -> {pending_hz} ({})?",
                modal.prev_vrr.short_label(),
                modal.pending_vrr.short_label()
            );
            let ok_lbl = "Apply";
            let ok_act = HitAction::ConfirmDisplayModal;
            let cancel_lbl = "Cancel";

            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                mx + 22,
                my + 22,
                mw - 44,
                &title,
                16.5,
                [244, 248, 255, 255],
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                mx + 22,
                my + 58,
                mw - 44,
                &body,
                12.5,
                [188, 206, 236, 245],
            );
            let bw = (mw - 56) / 2;
            let by = my + mh - 56;
            self.draw_chip_button(mx + 20, by, bw, 36, ok_lbl, true, None, ok_act);
            self.draw_chip_button(
                mx + 20 + bw + 16,
                by,
                bw,
                36,
                cancel_lbl,
                false,
                None,
                HitAction::CancelRevertDisplayModal,
            );
        } else if let Some((ctx_id, raw_x, raw_y)) = self.app_ctx_menu.clone() {
            if self.active_tab == SettingsTab::AppsStartup {
                self.hit_regions.retain(|r| r.rect.y < TITLEBAR_H);
                let app_opt = self.desktop_apps.iter().find(|a| a.id == ctx_id).cloned();
                let is_term = app_opt.as_ref().is_some_and(|a| a.terminal);
                let is_hid = app_opt.as_ref().is_some_and(|a| a.hidden);
                let game_lbl = match app_opt.as_ref().and_then(|a| a.is_game_override) {
                    None => "Game Detect: Auto",
                    Some(true) => "Game Detect: Force ON",
                    Some(false) => "Game Detect: Force OFF",
                };
                let items: [(&str, HitAction, bool); 6] = [
                    ("Edit Properties Below", HitAction::AppCtxSelectForEdit(ctx_id.clone()), true),
                    ("Launch App", HitAction::AppCtxLaunch(ctx_id.clone()), false),
                    (
                        if is_term { "Run in Terminal: ON" } else { "Run in Terminal: OFF" },
                        HitAction::AppCtxToggleTerminal(ctx_id.clone()),
                        is_term,
                    ),
                    (game_lbl, HitAction::AppCtxCycleGame(ctx_id.clone()), false),
                    (
                        if is_hid { "Unhide in Library" } else { "Hide from Library" },
                        HitAction::AppCtxToggleHidden(ctx_id),
                        is_hid,
                    ),
                    ("Close Menu", HitAction::CloseAppCtxMenu, false),
                ];
                let mw = 236;
                let mh = items.len() as i32 * 32 + 16;
                let mx = raw_x.clamp(12, (w - mw - 12).max(12));
                let my = raw_y.clamp(TITLEBAR_H + 8, (h - mh - 12).max(TITLEBAR_H + 8));
                fill_rounded_rect(&mut self.rgba_buf, w, h, mx, my, mw, mh, 10, [14, 20, 38, 250]);
                stroke_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    mx,
                    my,
                    mw,
                    mh,
                    10,
                    1,
                    [accent[0], accent[1], accent[2], 210],
                );
                for (idx, (lbl, act, active)) in items.into_iter().enumerate() {
                    let iy = my + 8 + idx as i32 * 32;
                    self.draw_chip_button(mx + 8, iy, mw - 16, 27, lbl, active, None, act);
                }
            } else {
                self.app_ctx_menu = None;
            }
        }

        // Mask any scrolled items that poked above the content viewport border before re-drawing titlebar region cleanly
        if content_top > 0 {
            let stride = w * 4;
            if let Ok((buffer, canvas)) = self.pool.create_buffer(
                w,
                h,
                stride,
                wl_shm::Format::Argb8888,
            ) {
                rgba_to_argb8888(&self.rgba_buf, canvas);
                let surf = self.window.wl_surface();
                surf.set_buffer_scale(1);
                surf.damage_buffer(0, 0, w, h);
                surf.frame(qh, surf.clone());
                if buffer.attach_to(surf).is_ok() {
                    self.frame_pending = true;
                }
                surf.commit();
            }
        }
        self.needs_redraw = false;
    }

    fn maybe_auto_switch_app_search(&mut self, field: AppTextField) {
        if field != AppTextField::LibSearch || self.app_filter_category == AppCategory::All {
            return;
        }
        let q = self.app_filter_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return;
        }
        let matches_cat = self.desktop_apps.iter().any(|app| {
            app.category == self.app_filter_category && Self::app_matches_query(app, &q)
        });
        if !matches_cat && self.desktop_apps.iter().any(|app| Self::app_matches_query(app, &q)) {
            self.app_filter_category = AppCategory::All;
            self.status_note = "No matches in category — auto-switched to All Apps".to_string();
        }
    }

    fn app_matches_query(app: &DesktopApp, q: &str) -> bool {
        if q.is_empty() {
            return true;
        }
        app.name.to_ascii_lowercase().contains(q)
            || app.id.to_ascii_lowercase().contains(q)
            || app.comment.to_ascii_lowercase().contains(q)
            || app.effective_category_label().to_ascii_lowercase().contains(q)
            || app.keywords.iter().any(|k| k.to_ascii_lowercase().contains(q))
            || app.exec_args.iter().any(|a| a.to_ascii_lowercase().contains(q))
    }

    fn draw_app_library_editor(&mut self, cx: i32, cy: &mut i32, card_w: i32) {
        let w = self.width as i32;
        let h = self.height as i32;
        let accent = self.config.accent_rgb();

        self.draw_section_header(cx, cy, "App Library, Categories & Detection Editor");
        let b3 = (card_w - 20) / 3;
        self.draw_chip_button(
            cx,
            *cy,
            b3,
            32,
            if self.show_new_app_form { "Close New App" } else { "+ Add Custom App" },
            self.show_new_app_form,
            None,
            HitAction::ToggleNewAppForm,
        );
        self.draw_chip_button(
            cx + b3 + 10,
            *cy,
            b3,
            32,
            if self.show_new_rule_form { "Close Cat Rule" } else { "+ Add Category Rule" },
            self.show_new_rule_form,
            None,
            HitAction::ToggleNewRuleForm,
        );
        self.draw_chip_button(
            cx + (b3 + 10) * 2,
            *cy,
            b3,
            32,
            "Rescan Library",
            false,
            None,
            HitAction::RescanAppLibraryNow,
        );
        *cy += 42;

        // Add Custom App inline form
        if self.show_new_app_form {
            fill_rounded_rect(&mut self.rgba_buf, w, h, cx, *cy, card_w, 336, 10, [18, 25, 44, 240]);
            stroke_rounded_rect(&mut self.rgba_buf, w, h, cx, *cy, card_w, 336, 10, 1, [accent[0], accent[1], accent[2], 180]);
            let fx = cx + 14;
            let fw = card_w - 28;
            let mut fy = *cy + 12;
            let half = (fw - 10) / 2;
            self.draw_text_input(fx, fy, half, "App Name", &self.new_app_name.clone(), "e.g. Steam Big Picture", AppTextField::NewAppName);
            self.draw_text_input(fx + half + 10, fy, half, "Command (Exec)", &self.new_app_exec.clone(), "e.g. steam -tenfoot", AppTextField::NewAppExec);
            fy += 54;
            self.draw_text_input(fx, fy, half, "Description / Comment", &self.new_app_comment.clone(), "Optional description", AppTextField::NewAppComment);
            self.draw_text_input(fx + half + 10, fy, half, "Custom Category Label", &self.new_app_custom_cat.clone(), "Optional custom tab", AppTextField::NewAppCustomCategory);
            fy += 54;
            self.draw_text_input(fx, fy, fw, "Keywords (comma-separated)", &self.new_app_keywords.clone(), "e.g. game, proton, sandbox", AppTextField::NewAppKeywords);
            fy += 54;
            self.painter.draw_text(&mut self.rgba_buf, w, h, fx, fy, fw, "Category:", 11.0, [172, 190, 224, 240]);
            fy += 18;
            let cols = 5i32;
            let cw = (fw - (cols - 1) * 6) / cols;
            for (i, &cat) in AppCategory::ASSIGNABLE.iter().enumerate() {
                let r = (i as i32) / cols;
                let c = (i as i32) % cols;
                self.draw_chip_button(
                    fx + c * (cw + 6),
                    fy + r * 30,
                    cw,
                    26,
                    cat.label(),
                    self.new_app_category == cat,
                    None,
                    HitAction::NewAppSetCategory(cat),
                );
            }
            fy += 66;
            self.draw_chip_button(
                fx,
                fy,
                half,
                32,
                if self.new_app_terminal { "Run in Terminal: YES" } else { "Run in Terminal: NO" },
                self.new_app_terminal,
                None,
                HitAction::NewAppToggleTerminal,
            );
            self.draw_chip_button(
                fx + half + 10,
                fy,
                half,
                32,
                "Create Custom App",
                true,
                None,
                HitAction::CreateCustomApp,
            );
            *cy += 348;
        }

        // Add Category Detection Rule inline form & active rules list
        if self.show_new_rule_form || !self.app_store.category_rules.is_empty() {
            if self.show_new_rule_form {
                fill_rounded_rect(&mut self.rgba_buf, w, h, cx, *cy, card_w, 220, 10, [18, 25, 44, 240]);
                stroke_rounded_rect(&mut self.rgba_buf, w, h, cx, *cy, card_w, 220, 10, 1, [accent[0], accent[1], accent[2], 180]);
                let fx = cx + 14;
                let fw = card_w - 28;
                let mut fy = *cy + 12;
                let half = (fw - 10) / 2;
                self.draw_text_input(fx, fy, half, "Category Name", &self.new_rule_category.clone(), "e.g. Emulators or Simulators", AppTextField::NewRuleCategory);
                self.draw_text_input(fx + half + 10, fy, half, "Detection Keywords (comma-separated)", &self.new_rule_keywords.clone(), "e.g. yuzu, pcsx2, transport", AppTextField::NewRuleKeywords);
                fy += 54;
                self.painter.draw_text(&mut self.rgba_buf, w, h, fx, fy, fw, "Optional Built-in Parent Group:", 11.0, [172, 190, 224, 240]);
                fy += 18;
                let cols = 5i32;
                let cw = (fw - (cols - 1) * 6) / cols;
                self.draw_chip_button(fx, fy, cw, 26, "Custom Only", self.new_rule_builtin.is_none(), None, HitAction::NewRuleSetBuiltinCat(None));
                for (i, &cat) in AppCategory::ASSIGNABLE.iter().take(4).enumerate() {
                    self.draw_chip_button(
                        fx + ((i as i32) + 1) * (cw + 6),
                        fy,
                        cw,
                        26,
                        cat.label(),
                        self.new_rule_builtin == Some(cat),
                        None,
                        HitAction::NewRuleSetBuiltinCat(Some(cat)),
                    );
                }
                fy += 34;
                for (i, &cat) in AppCategory::ASSIGNABLE.iter().skip(4).enumerate() {
                    self.draw_chip_button(
                        fx + (i as i32) * (cw + 6),
                        fy,
                        cw,
                        26,
                        cat.label(),
                        self.new_rule_builtin == Some(cat),
                        None,
                        HitAction::NewRuleSetBuiltinCat(Some(cat)),
                    );
                }
                fy += 36;
                self.draw_chip_button(fx, fy, fw, 32, "Save Category Detection Rule", true, None, HitAction::CreateCategoryRule);
                *cy += 232;
            }
            for (idx, rule) in self.app_store.category_rules.clone().into_iter().enumerate() {
                fill_rounded_rect(&mut self.rgba_buf, w, h, cx, *cy, card_w, 36, 8, [20, 27, 46, 225]);
                let txt = format!("Rule: {}  ←  {}", rule.category_name, rule.keywords.join(", "));
                self.painter.draw_text(&mut self.rgba_buf, w, h, cx + 12, *cy + 11, card_w - 104, &txt, 11.5, [224, 236, 255, 245]);
                self.draw_chip_button(cx + card_w - 84, *cy + 4, 74, 28, "Delete", false, None, HitAction::DeleteCategoryRule(idx));
                *cy += 42;
            }
        }

        // Filter search + category row
        let search_w = if self.app_filter_query.is_empty() { card_w } else { card_w - 78 };
        self.draw_text_input(
            cx,
            *cy,
            search_w,
            "Search Installed & Custom Apps (click to type)",
            &self.app_filter_query.clone(),
            "Filter by name, command, keyword, category...",
            AppTextField::LibSearch,
        );
        if !self.app_filter_query.is_empty() {
            self.draw_chip_button(cx + card_w - 70, *cy + 17, 70, 30, "Clear", false, None, HitAction::ClearAppLibSearch);
        }
        *cy += 56;

        let cat_cols = 5i32;
        let cat_bw = (card_w - (cat_cols - 1) * 6) / cat_cols;
        for (i, &cat) in AppCategory::TABS.iter().enumerate() {
            let r = (i as i32) / cat_cols;
            let c = (i as i32) % cat_cols;
            self.draw_chip_button(
                cx + c * (cat_bw + 6),
                *cy + r * 32,
                cat_bw,
                26,
                cat.label(),
                self.app_filter_category == cat,
                None,
                HitAction::AppLibFilterCategory(cat),
            );
        }
        *cy += ((AppCategory::TABS.len() as i32 + cat_cols - 1) / cat_cols) * 32 + 6;

        let q = self.app_filter_query.trim().to_ascii_lowercase();
        let filtered: Vec<DesktopApp> = self
            .desktop_apps
            .iter()
            .filter(|app| {
                let cat_ok = self.app_filter_category == AppCategory::All
                    || app.category == self.app_filter_category;
                cat_ok && Self::app_matches_query(app, &q)
            })
            .cloned()
            .collect();

        if self.app_filter_category != AppCategory::All && !q.is_empty() {
            let all_cnt = self
                .desktop_apps
                .iter()
                .filter(|app| Self::app_matches_query(app, &q))
                .count();
            if all_cnt > filtered.len() {
                self.draw_chip_button(
                    cx,
                    *cy,
                    card_w,
                    30,
                    &format!("Search in All Categories ({all_cnt})"),
                    true,
                    None,
                    HitAction::AppLibSearchAllCategories,
                );
                *cy += 38;
            }
        }

        if filtered.is_empty() {
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + 4,
                *cy + 4,
                card_w - 8,
                "No apps match current filter.",
                12.0,
                [162, 178, 212, 235],
            );
            *cy += 32;
        } else {
            for app in filtered.iter().take(7) {
                let sel = self.selected_app_id.as_deref() == Some(app.id.as_str());
                let row_rect = HitRect::new(cx, *cy, card_w, 46);
                self.app_row_rects.push((row_rect, app.id.clone()));
                let bg = if sel {
                    [accent[0], accent[1], accent[2], 78]
                } else {
                    [19, 26, 44, 228]
                };
                fill_rounded_rect(&mut self.rgba_buf, w, h, row_rect.x, row_rect.y, row_rect.w, row_rect.h, 8, bg);
                if sel {
                    stroke_rounded_rect(&mut self.rgba_buf, w, h, row_rect.x, row_rect.y, row_rect.w, row_rect.h, 8, 1, [accent[0], accent[1], accent[2], 210]);
                }
                let bc = app.badge_color;
                fill_rounded_rect(&mut self.rgba_buf, w, h, cx + 10, *cy + 11, 24, 24, 6, [bc[0], bc[1], bc[2], 240]);
                if app.is_terminal_app() {
                    self.painter.draw_text(&mut self.rgba_buf, w, h, cx + 14, *cy + 17, 20, ">_", 10.0, [246, 250, 255, 255]);
                }
                let term_tag = if app.is_terminal_app() { " · Term" } else { "" };
                let title = format!(
                    "{}{}{}",
                    app.name,
                    term_tag,
                    if app.hidden { " [Hidden]" } else { "" }
                );
                let sub = format!(
                    "{}  •  {}  (right-click for quick edit)",
                    app.effective_category_label(),
                    app.exec_args.join(" ")
                );
                self.painter.draw_text(&mut self.rgba_buf, w, h, cx + 44, *cy + 7, card_w - 60, &title, 12.5, [242, 247, 255, 255]);
                self.painter.draw_text(&mut self.rgba_buf, w, h, cx + 44, *cy + 25, card_w - 60, &sub, 10.5, [152, 174, 212, 235]);
                self.hit_regions.push(HitRegion {
                    rect: row_rect,
                    action: HitAction::SelectAppForEdit(app.id.clone()),
                });
                *cy += 52;
            }
        }

        // Selected App Full Field Editor
        if let Some(sel_id) = self.selected_app_id.clone() {
            let is_custom = self
                .desktop_apps
                .iter()
                .find(|a| a.id == sel_id)
                .is_some_and(|a| a.is_custom);
            self.draw_section_header(cx, cy, &format!("Edit App Values ({sel_id})"));
            let half = (card_w - 10) / 2;
            self.draw_text_input(cx, *cy, half, "Name", &self.edit_name.clone(), "Display Name", AppTextField::EditName);
            self.draw_text_input(cx + half + 10, *cy, half, "Command (Exec)", &self.edit_exec.clone(), "Executable + flags", AppTextField::EditExec);
            *cy += 56;
            self.draw_text_input(cx, *cy, half, "Comment / Description", &self.edit_comment.clone(), "App subtitle", AppTextField::EditComment);
            self.draw_text_input(cx + half + 10, *cy, half, "Custom Category Label", &self.edit_custom_cat.clone(), "Leave blank for built-in", AppTextField::EditCustomCategory);
            *cy += 56;
            self.draw_text_input(cx, *cy, half, "Keywords (comma-separated)", &self.edit_keywords.clone(), "tag1, tag2", AppTextField::EditKeywords);
            self.draw_text_input(cx + half + 10, *cy, half, "Badge Color (#RRGGBB)", &self.edit_badge_hex.clone(), "#4287F5", AppTextField::EditBadgeHex);
            *cy += 56;

            // Quick color swatches
            self.painter.draw_text(&mut self.rgba_buf, w, h, cx, *cy, card_w, "Badge Color Presets:", 11.0, [170, 188, 222, 240]);
            *cy += 18;
            let sw = (card_w - 7 * 6) / 8;
            for (i, (cname, rgb)) in ACCENT_PRESETS.iter().enumerate() {
                self.draw_chip_button(
                    cx + (i as i32) * (sw + 6),
                    *cy,
                    sw,
                    26,
                    cname,
                    self.edit_badge_color == *rgb,
                    Some(*rgb),
                    HitAction::EditSetBadgeColor(*rgb),
                );
            }
            *cy += 34;

            self.painter.draw_text(&mut self.rgba_buf, w, h, cx, *cy, card_w, "Assigned Category:", 11.0, [170, 188, 222, 240]);
            *cy += 18;
            let e_cols = 5i32;
            let e_cw = (card_w - (e_cols - 1) * 6) / e_cols;
            for (i, &cat) in AppCategory::ASSIGNABLE.iter().enumerate() {
                let r = (i as i32) / e_cols;
                let c = (i as i32) % e_cols;
                self.draw_chip_button(
                    cx + c * (e_cw + 6),
                    *cy + r * 30,
                    e_cw,
                    26,
                    cat.label(),
                    self.edit_category == cat,
                    None,
                    HitAction::EditSetCategory(cat),
                );
            }
            *cy += 66;

            let c3 = (card_w - 16) / 3;
            self.draw_chip_button(
                cx,
                *cy,
                c3,
                30,
                if self.edit_terminal { "Terminal: YES" } else { "Terminal: NO" },
                self.edit_terminal,
                None,
                HitAction::EditToggleTerminal,
            );
            self.draw_chip_button(
                cx + c3 + 8,
                *cy,
                c3,
                30,
                if self.edit_hidden { "Visibility: Hidden" } else { "Visibility: Visible" },
                self.edit_hidden,
                None,
                HitAction::EditToggleHidden,
            );
            let gm_lbl = match self.edit_game_override {
                None => "Game Detect: Auto",
                Some(true) => "Game Detect: Force ON",
                Some(false) => "Game Detect: Force OFF",
            };
            self.draw_chip_button(
                cx + (c3 + 8) * 2,
                *cy,
                c3,
                30,
                gm_lbl,
                self.edit_game_override.is_some(),
                None,
                HitAction::EditCycleGameOverride,
            );
            *cy += 38;

            let half2 = (card_w - 10) / 2;
            self.draw_chip_button(cx, *cy, half2, 34, "Save App Values", true, None, HitAction::SaveAppEdit);
            if is_custom {
                self.draw_chip_button(cx + half2 + 10, *cy, half2, 34, "Delete Custom App", false, None, HitAction::DeleteCustomApp(sel_id));
            } else {
                self.draw_chip_button(cx + half2 + 10, *cy, half2, 34, "Reset to Auto", false, None, HitAction::ResetAppOverride);
            }
            *cy += 44;
        }
    }

    fn draw_section_header(&mut self, x: i32, y: &mut i32, title: &str) {
        if self.drawing_content && !self.is_y_visible(*y, 24) {
            *y += 24;
            return;
        }
        let w = self.width as i32;
        let h = self.height as i32;
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            x + 2,
            *y,
            (w - SIDEBAR_W - 60).max(200),
            title,
            13.5,
            [176, 198, 236, 250],
        );
        *y += 24;
    }

    fn draw_audio_device_cards(&mut self, cx: i32, cy: &mut i32, card_w: i32, is_input: bool) {
        let w = self.width as i32;
        let h = self.height as i32;
        let accent = self.config.accent_rgb();
        let devices: Vec<AudioDevice> = if is_input {
            self.snapshot.visible_sources().cloned().collect()
        } else {
            self.snapshot.visible_sinks().cloned().collect()
        };
        if devices.is_empty() {
            let empty_msg = if is_input {
                "No active PipeWire/PulseAudio input microphones available"
            } else {
                "No active PipeWire/PulseAudio output devices available"
            };
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + 6,
                *cy,
                card_w,
                empty_msg,
                12.5,
                [165, 180, 208, 220],
            );
            *cy += 28;
            return;
        }
        for dev in devices {
            if self.drawing_content && !self.is_y_visible(*cy, 112) {
                *cy += 118;
                continue;
            }
            let is_comms = if is_input {
                self.config.comms_input_device.as_deref() == Some(&dev.name)
            } else {
                self.config.comms_output_device.as_deref() == Some(&dev.name)
            };
            let is_media = if is_input {
                self.config.media_input_device.as_deref() == Some(&dev.name)
            } else {
                self.config.media_output_device.as_deref() == Some(&dev.name)
            };
            fill_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                cx,
                *cy,
                card_w,
                110,
                10,
                [20, 30, 52, 232],
            );
            stroke_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                cx,
                *cy,
                card_w,
                110,
                10,
                1,
                if dev.is_default {
                    [accent[0], accent[1], accent[2], 140]
                } else {
                    [72, 92, 132, 95]
                },
            );
            let title = if dev.description.is_empty() {
                dev.name.as_str()
            } else {
                dev.description.as_str()
            };
            let mut tags = vec![format!("{}%", dev.volume_pct)];
            if dev.muted {
                tags.push("MUTED".to_string());
            }
            if dev.is_default {
                tags.push("Default".to_string());
            }
            if is_comms {
                tags.push("Comms".to_string());
            }
            if is_media {
                tags.push("Playback".to_string());
            }
            if dev.is_virtual_role {
                tags.push("Virtual Role".to_string());
            }
            let status = tags.join(" • ");
            let status_w = self.painter.measure_text(&status, 12.0).min(220);
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + 12,
                *cy + 9,
                (card_w - status_w - 30).max(120),
                title,
                13.0,
                [238, 244, 255, 255],
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + card_w - status_w - 12,
                *cy + 10,
                status_w + 4,
                &status,
                12.0,
                if dev.muted {
                    [242, 128, 132, 255]
                } else {
                    [accent[0], accent[1], accent[2], 255]
                },
            );
            let slider_target = if is_input {
                SliderTarget::SourceVolume { index: dev.index }
            } else {
                SliderTarget::SinkVolume { index: dev.index }
            };
            let max_vol = self.config.max_hardware_volume_pct().max(1) as f32;
            self.draw_inline_slider_track(
                cx + 12,
                *cy + 36,
                card_w - 24,
                dev.volume_pct as f32 / max_vol,
                slider_target,
            );

            let is_default_hw = if is_input {
                dev.is_default
            } else {
                self.snapshot
                    .hardware_output_sink()
                    .is_some_and(|hw| hw.name == dev.name)
                    || dev.is_default
            };
            let mut buttons: Vec<(&str, bool, HitAction)> = vec![
                (
                    "Default",
                    is_default_hw,
                    if is_input {
                        HitAction::SetDefaultIn(dev.name.clone())
                    } else {
                        HitAction::SetDefaultOut(dev.name.clone())
                    },
                ),
                (
                    if dev.muted { "Unmute" } else { "Mute" },
                    dev.muted,
                    if is_input {
                        HitAction::ToggleInMute(dev.name.clone())
                    } else {
                        HitAction::ToggleOutMute(dev.name.clone())
                    },
                ),
            ];
            if !dev.is_virtual_role {
                if is_input {
                    buttons.push(("Comms", is_comms, HitAction::SetCommsInRole(dev.name.clone())));
                    buttons.push(("Playback", is_media, HitAction::SetMediaInRole(dev.name.clone())));
                } else {
                    buttons.push(("Comms", is_comms, HitAction::SetCommsRole(dev.name.clone())));
                    buttons.push(("Playback", is_media, HitAction::SetMediaRole(dev.name.clone())));
                }
            }
            buttons.push((
                "Disable",
                false,
                HitAction::ToggleAudioDisabled {
                    is_input,
                    name: dev.name.clone(),
                    disabled: true,
                },
            ));
            let gap = 8;
            let count = buttons.len() as i32;
            let bw = (card_w - 24 - gap * (count - 1)) / count;
            for (i, (lbl, selected, act)) in buttons.into_iter().enumerate() {
                self.draw_chip_button(
                    cx + 12 + i as i32 * (bw + gap),
                    *cy + 64,
                    bw,
                    32,
                    lbl,
                    selected,
                    None,
                    act,
                );
            }
            *cy += 118;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_stream_mixer_row(
        &mut self,
        cx: i32,
        cy: &mut i32,
        card_w: i32,
        is_input: bool,
        index: u32,
        title: &str,
        volume_pct: u8,
        muted: bool,
        dev_desc: &str,
    ) {
        let pct_lbl = if muted {
            format!("{volume_pct}% (MUTED)")
        } else {
            format!("{volume_pct}%")
        };
        let target = if is_input {
            SliderTarget::CaptureStreamVolume { index }
        } else {
            SliderTarget::StreamVolume { index }
        };
        let max_vol = self.config.max_hardware_volume_pct().max(1) as f32;
        self.draw_slider_row(cx, *cy, title, &pct_lbl, volume_pct as f32 / max_vol, target);
        *cy += 62;
        let half = (card_w - 10) / 2;
        self.draw_chip_button(
            cx,
            *cy,
            half,
            28,
            if muted { "Unmute Stream" } else { "Mute Stream" },
            muted,
            None,
            HitAction::ToggleStreamMute { is_input, index },
        );
        let route_prefix = if is_input { "Mic" } else { "Out" };
        let short_dev: String = dev_desc.chars().take(18).collect();
        self.draw_chip_button(
            cx + half + 10,
            *cy,
            half,
            28,
            &format!("{route_prefix}: {short_dev}"),
            false,
            None,
            HitAction::CycleStreamDevice { is_input, index },
        );
        *cy += 38;
    }

    fn draw_acoustic_device_profiler_tile(&mut self, cx: i32, cy: &mut i32, card_w: i32) {
        let w = self.width as i32;
        let h = self.height as i32;
        let accent = self.config.accent_rgb();
        let active_prof = self.snapshot.effective_device_profile();
        let hw_desc = self
            .snapshot
            .hardware_output_sink()
            .map(|s| {
                if s.description.is_empty() {
                    s.name.as_str()
                } else {
                    s.description.as_str()
                }
            })
            .unwrap_or("Default Output DAC");

        let unsaved = self.config.has_unsaved_profile_edits(active_prof.id);
        let has_saved = self.config.has_saved_profile_override(active_prof.id);
        let show_catalog = matches!(
            self.audio_subtab,
            AudioStudioSubTab::AllOverview | AudioStudioSubTab::DeviceLibrary
        );

        let header_h = 148;
        if !self.drawing_content || self.is_y_visible(*cy, header_h) {
            fill_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                cx,
                *cy,
                card_w,
                header_h,
                11,
                [17, 25, 44, 240],
            );
            stroke_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                cx,
                *cy,
                card_w,
                header_h,
                11,
                1,
                [accent[0], accent[1], accent[2], 125],
            );
            let state_badge = if unsaved {
                " • Unsaved Edits"
            } else if has_saved {
                " • Saved Custom"
            } else {
                " • Factory"
            };
            let title_txt = format!(
                "Acoustic Device & Membrane Profiler  •  {}{state_badge}",
                active_prof.display_title()
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + 12,
                *cy + 10,
                card_w - 24,
                &title_txt,
                12.5,
                [238, 244, 255, 255],
            );
            let chassis_tag = if self.snapshot.is_laptop_chassis {
                "Laptop Chassis Safe Guard"
            } else {
                "Desktop / Full Acoustic Mode"
            };
            let sub_txt = format!(
                "Output DAC: {}  |  {}  |  HPF {:.0} Hz  |  Max Safe Power {:.0}%",
                hw_desc,
                chassis_tag,
                active_prof.subsonic_hpf_hz,
                active_prof.max_safe_power_pct
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + 12,
                *cy + 30,
                card_w - 24,
                &sub_txt,
                10.5,
                [162, 188, 224, 235],
            );

            // SPL Hearing & Membrane Protection Modes (Full Dynamic vs 85dB Travel vs 75dB Kids Safe)
            let spl_modes = [
                ("Full Dynamic Range", 0u8),
                ("Travel Safe (85 dB SPL Cap)", 85u8),
                ("Kids Safe (75 dB SPL Cap)", 75u8),
            ];
            let sw = (card_w - 40) / 3;
            for (si, (lbl, cap_val)) in spl_modes.into_iter().enumerate() {
                let active_spl = self.config.audio_dsp_spl_cap_db == cap_val;
                self.draw_chip_button(
                    cx + 12 + si as i32 * (sw + 8),
                    *cy + 54,
                    sw,
                    32,
                    lbl,
                    active_spl,
                    None,
                    HitAction::SetDspSplCap(cap_val),
                );
            }

            // Save Custom Profile Tuning + Double-Check Revert Confirmation Bar
            let row4_y = *cy + 96;
            let third_w = (card_w - 40) / 3;
            let save_lbl = if unsaved {
                "Save Tuning to Profile"
            } else if has_saved {
                "Update Saved Profile"
            } else {
                "Save Current to Profile"
            };
            self.draw_chip_button(
                cx + 12,
                row4_y,
                third_w,
                34,
                save_lbl,
                unsaved,
                if unsaved { Some([44, 196, 138]) } else { None },
                HitAction::SaveProfileTuning,
            );
            self.draw_chip_button(
                cx + 20 + third_w,
                row4_y,
                third_w,
                34,
                "Max Mobo DAC (0dB / 96k)",
                false,
                Some([74, 178, 252]),
                HitAction::MaximizeMoboDac,
            );

            let rx = cx + 28 + third_w * 2;
            if self.confirm_revert_profile {
                let cw = (third_w - 6) / 2;
                let to_factory = !unsaved || !has_saved;
                let conf_lbl = if to_factory {
                    "Confirm Reset"
                } else {
                    "Restore Saved"
                };
                self.draw_chip_button(
                    rx,
                    row4_y,
                    cw,
                    34,
                    conf_lbl,
                    true,
                    Some([236, 134, 52]),
                    HitAction::ConfirmRevertProfileTuning { to_factory },
                );
                self.draw_chip_button(
                    rx + cw + 6,
                    row4_y,
                    cw,
                    34,
                    "Cancel",
                    false,
                    None,
                    HitAction::CancelRevertProfileTuning,
                );
            } else {
                let rev_lbl = if unsaved && has_saved {
                    "Revert Unsaved..."
                } else {
                    "Factory Revert..."
                };
                self.draw_chip_button(
                    rx,
                    row4_y,
                    third_w,
                    34,
                    rev_lbl,
                    unsaved || has_saved,
                    None,
                    HitAction::RequestRevertProfileTuning,
                );
            }
        }
        *cy += header_h + 10;

        if !show_catalog {
            return;
        }

        // Search input bar for ANY speaker / headphones / IEM / laptop device
        let q_val = self.dsp_device_query.clone();
        let has_q = !q_val.is_empty() || self.dsp_device_brand != "All";
        let sw_box = if has_q { card_w - 92 } else { card_w };
        self.draw_text_input(
            cx,
            *cy,
            sw_box,
            "Search Audio Device Library (All Brands, Headphones, 2.1 Speakers, Kids ANC, Laptops)",
            &q_val,
            "Search e.g. Logitech Z623, Philips TAK5500AL, Sony, Sennheiser, OnePlus, JBL, UGREEN, Xiaomi, Laptop...",
            AppTextField::DspDeviceSearch,
        );
        if has_q {
            self.draw_chip_button(
                cx + sw_box + 8,
                *cy + 16,
                84,
                32,
                "Clear",
                false,
                None,
                HitAction::ClearDspDeviceSearch,
            );
        }
        *cy += 58;

        // Brand filter strip
        let brands = velox_dsp::BRAND_FILTER_TABS;
        let cols = 6i32;
        let bw = (card_w - (cols - 1) * 6) / cols;
        let rows_brand = ((brands.len() as i32) + cols - 1) / cols;
        for (bi, &brand) in brands.iter().enumerate() {
            let r = (bi as i32) / cols;
            let c = (bi as i32) % cols;
            self.draw_chip_button(
                cx + c * (bw + 6),
                *cy + r * 30,
                bw,
                26,
                brand,
                self.dsp_device_brand.eq_ignore_ascii_case(brand),
                None,
                HitAction::SetDspDeviceBrand(brand.to_string()),
            );
        }
        *cy += rows_brand * 30 + 6;

        // Paged matching device cards
        let matches = velox_dsp::search_device_profiles(&self.dsp_device_query, &self.dsp_device_brand);
        const PER_PAGE: usize = 6;
        let total_pages = matches.len().div_ceil(PER_PAGE).max(1);
        let page = self.dsp_device_page.min(total_pages - 1);
        let start = page * PER_PAGE;
        let end = (start + PER_PAGE).min(matches.len());

        for prof in &matches[start..end] {
            let card_h = 74;
            if !self.drawing_content || self.is_y_visible(*cy, card_h) {
                let is_selected = self.config.audio_active_device_profile == prof.id
                    || self.snapshot.resolved_device_profile == prof.id;
                fill_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    *cy,
                    card_w,
                    card_h,
                    9,
                    if is_selected { [24, 38, 66, 240] } else { [18, 26, 44, 230] },
                );
                stroke_rounded_rect(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx,
                    *cy,
                    card_w,
                    card_h,
                    9,
                    1,
                    if is_selected {
                        [accent[0], accent[1], accent[2], 210]
                    } else {
                        [68, 86, 126, 95]
                    },
                );
                let spl_txt = match prof.spl_cap_db {
                    75 => " • 75dB Safe".to_string(),
                    85 => " • 85dB Travel".to_string(),
                    _ => String::new(),
                };
                let title = format!(
                    "{}  [{}]{}",
                    prof.display_title(),
                    prof.category.short_badge(),
                    spl_txt
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 12,
                    *cy + 8,
                    card_w - 146,
                    &title,
                    12.0,
                    [240, 246, 255, 255],
                );
                let specs = format!(
                    "HPF {:.0}Hz • Power {:.0}% (max {:.0}%) • {}",
                    prof.subsonic_hpf_hz,
                    prof.power_utilization_pct,
                    prof.max_safe_power_pct,
                    prof.notes
                );
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    cx + 12,
                    *cy + 28,
                    card_w - 146,
                    &specs,
                    10.0,
                    [164, 186, 222, 232],
                );
                self.draw_chip_button(
                    cx + card_w - 126,
                    *cy + 20,
                    114,
                    32,
                    if is_selected { "Active Profile" } else { "Apply & Bind" },
                    is_selected,
                    None,
                    HitAction::SelectAcousticDeviceProfile(prof.id.to_string()),
                );
            }
            *cy += card_h + 6;
        }

        if total_pages > 1 {
            let pw = 110;
            self.draw_chip_button(
                cx,
                *cy,
                pw,
                28,
                "< Prev Devices",
                false,
                None,
                HitAction::SetDspDevicePage(page.saturating_sub(1)),
            );
            let pg_lbl = format!(
                "Page {} / {}  ({} matching profiles)",
                page + 1,
                total_pages,
                matches.len()
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + pw + 14,
                *cy + 6,
                card_w - (pw + 14) * 2,
                &pg_lbl,
                11.0,
                [172, 194, 228, 240],
            );
            self.draw_chip_button(
                cx + card_w - pw,
                *cy,
                pw,
                28,
                "Next Devices >",
                false,
                None,
                HitAction::SetDspDevicePage((page + 1).min(total_pages - 1)),
            );
            *cy += 36;
        } else {
            *cy += 6;
        }
    }

    fn draw_audiophile_dsp_console(&mut self, cx: i32, cy: &mut i32, card_w: i32) {
        let w = self.width as i32;
        let h = self.height as i32;
        let accent = self.config.accent_rgb();
        let dsp = self.config.to_dsp_params();
        let sample_rate = self.config.effective_dsp_sample_rate();
        let quantum = self.config.effective_dsp_quantum();

        let show_graph = !matches!(self.audio_subtab, AudioStudioSubTab::DeviceLibrary);
        let show_presets = matches!(
            self.audio_subtab,
            AudioStudioSubTab::AllOverview
                | AudioStudioSubTab::RebassStage
                | AudioStudioSubTab::EqRouting
        );
        let show_engine_cfg = matches!(self.audio_subtab, AudioStudioSubTab::AllOverview);
        let show_stage_rebass = matches!(
            self.audio_subtab,
            AudioStudioSubTab::AllOverview | AudioStudioSubTab::RebassStage
        );
        let show_eq = matches!(
            self.audio_subtab,
            AudioStudioSubTab::AllOverview
                | AudioStudioSubTab::RebassStage
                | AudioStudioSubTab::EqRouting
        );

        self.draw_section_header(cx, cy, "Audiophile DSP Studio & Acoustic Engine");

        // 1. Live 60 FPS Frequency Response & Real-Time Spectral Telemetry Card
        let telemetry_h = 228;
        if show_graph && (!self.drawing_content || self.is_y_visible(*cy, telemetry_h)) {
            fill_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                cx,
                *cy,
                card_w,
                telemetry_h,
                12,
                [15, 22, 39, 240],
            );
            stroke_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                cx,
                *cy,
                card_w,
                telemetry_h,
                12,
                1,
                [accent[0], accent[1], accent[2], 125],
            );

            let backend_lbl = if !dsp.enabled {
                "BYPASS (Raw PipeWire)"
            } else if self.snapshot.dsp_active && self.snapshot.dsp_using_ladspa {
                "LIVE 60 FPS • 64-bit LADSPA AudiophileEngine"
            } else if self.snapshot.dsp_active {
                "ACTIVE • PipeWire SPA Filter Chain"
            } else {
                "CONFIGURED • Waiting for Playback Sink"
            };
            let latency_ms = (quantum as f32 / sample_rate as f32) * 1000.0;
            let hdr_txt = format!(
                "{backend_lbl}  •  {} Hz / {} samp ({latency_ms:.1} ms)",
                sample_rate, quantum
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + 14,
                *cy + 10,
                card_w - 28,
                &hdr_txt,
                12.0,
                if dsp.enabled { [186, 222, 255, 255] } else { [170, 180, 200, 220] },
            );

            // Analytical 20 Hz - 20 kHz Frequency Response Curve Plot + Live 4-Band Spectrum Overlay
            let gx = cx + 14;
            let gy = *cy + 34;
            let gw = card_w - 28;
            let gh = 112;
            fill_rounded_rect(&mut self.rgba_buf, w, h, gx, gy, gw, gh, 8, [10, 15, 28, 245]);

            // Zero dB horizontal line & +/- 12 dB guides
            let mid_y = gy + gh / 2;
            fill_rounded_rect(&mut self.rgba_buf, w, h, gx + 4, mid_y, gw - 8, 1, 0, [70, 88, 122, 160]);
            fill_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                gx + 4,
                gy + gh / 4,
                gw - 8,
                1,
                0,
                [46, 58, 86, 95],
            );
            fill_rounded_rect(
                &mut self.rgba_buf,
                w,
                h,
                gx + 4,
                gy + (gh * 3) / 4,
                gw - 8,
                1,
                0,
                [46, 58, 86, 95],
            );

            // Vertical log frequency markers (62 Hz, 250 Hz, 1 kHz, 4 kHz, 12 kHz)
            for (freq, lbl) in [
                (62.5f32, "62"),
                (250.0, "250"),
                (1000.0, "1k"),
                (4000.0, "4k"),
                (12000.0, "12k"),
            ] {
                let norm = (freq / 20.0).ln() / (1000.0f32).ln();
                let fx = gx + ((gw - 8) as f32 * norm) as i32 + 4;
                fill_rounded_rect(&mut self.rgba_buf, w, h, fx, gy + 4, 1, gh - 18, 0, [48, 62, 92, 90]);
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    fx - 10,
                    gy + gh - 14,
                    32,
                    lbl,
                    9.5,
                    [132, 150, 186, 210],
                );
            }

            // Live 4-band real-time audio spectrum columns behind EQ curve (drops cleanly to 0 when paused)
            let band_bounds: [(f32, f32); 4] = [
                (22.0, 136.0),
                (144.0, 635.0),
                (665.0, 3520.0),
                (3680.0, 19200.0),
            ];
            let graph_bottom = gy + gh - 16;
            let max_bar_h = (gh - 24).max(16);
            let ln1000 = (1000.0f32).ln();
            for (bi, (f_lo, f_hi)) in band_bounds.into_iter().enumerate() {
                let lvl_norm = ((self.ui_band_level_db[bi] + 62.0) / 62.0).clamp(0.0, 1.0);
                if dsp.enabled && lvl_norm > 0.015 {
                    let x0 = gx + 6 + (((gw - 12) as f32) * (f_lo / 20.0).ln() / ln1000).round() as i32;
                    let x1 = gx + 6 + (((gw - 12) as f32) * (f_hi / 20.0).ln() / ln1000).round() as i32;
                    let bw_vis = (x1 - x0).max(12);
                    let bh = (lvl_norm * max_bar_h as f32).round().max(2.0) as i32;
                    let top_y = (graph_bottom - bh).max(gy + 6);
                    let guarded = self.ui_band_gr_db[bi] < -0.25;
                    let fill_col = if guarded {
                        [246, 174, 68, 92]
                    } else {
                        [accent[0], accent[1], accent[2], 74]
                    };
                    fill_rounded_rect(
                        &mut self.rgba_buf,
                        w,
                        h,
                        x0,
                        top_y,
                        bw_vis,
                        graph_bottom - top_y,
                        4,
                        fill_col,
                    );
                    let cap_col = if guarded {
                        [248, 196, 86, 220]
                    } else {
                        [82, 226, 248, 210]
                    };
                    fill_rounded_rect(&mut self.rgba_buf, w, h, x0, top_y, bw_vis, 2, 1, cap_col);
                }
            }

            let samples = 96usize;
            for i in 0..samples {
                let t = i as f32 / (samples - 1) as f32;
                let freq = 20.0 * 1000.0_f32.powf(t);
                let db = dsp.magnitude_response_db(freq, sample_rate as f32).clamp(-15.0, 15.0);
                let px = gx + 4 + (((gw - 8) as f32) * t).round() as i32;
                let py = mid_y - ((db / 16.0) * (gh as f32 * 0.44)).round() as i32;
                let py_min = gy + 4;
                let py_max = (gy + gh - 16).max(py_min);
                let py_clamped = py.clamp(py_min, py_max);
                let dot_col = if !dsp.enabled {
                    [120, 132, 158, 190]
                } else if db >= 0.0 {
                    [accent[0], accent[1], accent[2], 245]
                } else {
                    [74, 178, 252, 235]
                };
                if py_clamped < mid_y {
                    fill_rounded_rect(
                        &mut self.rgba_buf,
                        w,
                        h,
                        px,
                        py_clamped,
                        3,
                        (mid_y - py_clamped).max(1),
                        0,
                        [dot_col[0], dot_col[1], dot_col[2], 32],
                    );
                }
                fill_circle(&mut self.rgba_buf, w, h, px, py_clamped, 2, dot_col);
            }
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                gx + 8,
                gy + 4,
                72,
                "+15 dB",
                9.5,
                [145, 165, 198, 210],
            );
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                gx + 8,
                mid_y - 11,
                48,
                "0 dB",
                9.5,
                [145, 165, 198, 185],
            );

            // Real-time Output L/R Meters + Limiter Gain Reduction readout (60 FPS smooth decay to silent rest)
            let my = gy + gh + 10;
            let bar_w = (gw - 220).max(110);
            let peak_l = self.ui_out_peak_l_db.clamp(-60.0, 0.0);
            let peak_r = self.ui_out_peak_r_db.clamp(-60.0, 0.0);
            for (ch_i, (ch_lbl, ch_db)) in [("OUT L", peak_l), ("OUT R", peak_r)].into_iter().enumerate() {
                let row_y = my + ch_i as i32 * 14;
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    gx,
                    row_y - 1,
                    44,
                    ch_lbl,
                    9.5,
                    [175, 194, 226, 230],
                );
                fill_rounded_rect(&mut self.rgba_buf, w, h, gx + 46, row_y + 1, bar_w, 7, 3, [26, 34, 54, 235]);
                let fill_w = (((ch_db + 60.0) / 60.0).clamp(0.0, 1.0) * bar_w as f32).round() as i32;
                if fill_w > 2 && dsp.enabled {
                    let col = if ch_db > -2.5 {
                        [242, 146, 56, 240]
                    } else if ch_db > -12.0 {
                        [accent[0], accent[1], accent[2], 240]
                    } else {
                        [44, 196, 138, 240]
                    };
                    fill_rounded_rect(&mut self.rgba_buf, w, h, gx + 46, row_y + 1, fill_w, 7, 3, col);
                }
            }
            let active_prof = self.snapshot.effective_device_profile();
            let stats_txt = format!(
                "Lim: {:.1} dB  |  Pwr: {:.0}%  |  Mem: {:.0}%\nBass: +{:.1} | Saved: {} | {}",
                self.ui_limiter_gr_db,
                self.ui_power_pct.max(100.0),
                self.ui_membrane_pct,
                self.ui_dyn_bass_db,
                self.live_telem.clipped_peaks_saved,
                active_prof.short_name
            );
            for (li, line) in stats_txt.lines().enumerate() {
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    gx + bar_w + 58,
                    my - 2 + li as i32 * 14,
                    220,
                    line,
                    10.0,
                    if self.ui_limiter_gr_db < -0.2
                        || self.ui_band_gr_db.iter().any(|&b| b < -0.3)
                    {
                        [246, 196, 94, 255]
                    } else {
                        [188, 212, 244, 240]
                    },
                );
            }

            // Per-Hz 4-Band Selective Peak Guard Live Strip (<140, 140..650, 650..3.6k, >3.6k)
            let by = my + 30;
            let bw4 = (gw - 24) / 4;
            let band_names = ["Sub <140Hz", "Body 140-650", "Voice 650-3.6k", "Air >3.6kHz"];
            for (bi, bname) in band_names.into_iter().enumerate() {
                let bx = gx + bi as i32 * (bw4 + 8);
                let gr = self.ui_band_gr_db[bi];
                fill_rounded_rect(&mut self.rgba_buf, w, h, bx, by, bw4, 22, 5, [19, 27, 46, 230]);
                let lbl = if gr < -0.15 {
                    format!("{bname} {gr:.1}dB")
                } else {
                    format!("{bname} Clean")
                };
                self.painter.draw_text(
                    &mut self.rgba_buf,
                    w,
                    h,
                    bx + 6,
                    by + 5,
                    bw4 - 10,
                    &lbl,
                    9.5,
                    if gr < -0.5 { [248, 190, 92, 255] } else { [120, 220, 178, 235] },
                );
            }
        }
        if show_graph {
            *cy += telemetry_h + 12;
        }

        // 1B. Searchable Universal Acoustic Device Profiler, Save/Revert & Membrane/SPL Guard
        self.draw_acoustic_device_profiler_tile(cx, cy, card_w);

        // 2. Preset Grid (2 rows x 4 cols covering all 8 presets incl. Hi-End, Clean Rebass, 3D Detail)
        if show_presets {
            let presets = velox_dsp::DspPreset::SELECTABLE;
            let p_cols = 4i32;
            let p_gap = 8;
            let pw = (card_w - p_gap * (p_cols - 1)) / p_cols;
            let p_rows = ((presets.len() as i32) + p_cols - 1) / p_cols;
            for (pi, preset) in presets.iter().enumerate() {
                let r = (pi as i32) / p_cols;
                let c = (pi as i32) % p_cols;
                self.draw_chip_button(
                    cx + c * (pw + p_gap),
                    *cy + r * 40,
                    pw,
                    34,
                    preset.label(),
                    dsp.preset == *preset,
                    None,
                    HitAction::SelectDspPreset(*preset),
                );
            }
            *cy += p_rows * 40;
            self.painter.draw_text(
                &mut self.rgba_buf,
                w,
                h,
                cx + 4,
                *cy,
                card_w - 8,
                dsp.preset.description(),
                11.0,
                [162, 184, 222, 235],
            );
            *cy += 24;
        }

        // 3. Master Engine, Headroom, Sample Rate & Quantum
        if show_engine_cfg {
            self.draw_toggle_pill(
                cx,
                *cy,
                "Audiophile DSP Engine Active",
                "Process PipeWire playback with Dynamic Bass, Clear Treble, EQ & 5ms Lookahead True-Peak Limiter",
                self.config.audio_dsp_enabled,
                HitAction::ToggleDspEnabled,
            );
            *cy += 62;
            let trim_db = dsp.computed_headroom_trim_db();
            self.draw_toggle_pill(
                cx,
                *cy,
                &format!("Auto EQ Headroom Protection ({trim_db:.1} dB active trim)"),
                "Automatically offsets positive bass/treble/EQ boosts so internal stages never saturate",
                self.config.audio_dsp_auto_headroom,
                HitAction::ToggleDspAutoHeadroom,
            );
            *cy += 62;
            self.draw_toggle_pill(
                cx,
                *cy,
                "Apply DSP To Comms Output (When Sharing DAC)",
                "Also route voice calls through De-Ess + Dynamic Volume + Limiter when Comms shares your Playback DAC",
                self.config.audio_dsp_apply_to_comms,
                HitAction::ToggleDspApplyComms,
            );
            *cy += 62;

            // Buffer Quantum & Sample Rate selectors
            let q_choices = [256u32, 512, 1024, 2048];
            let qw = (card_w - 24) / 4;
            for (qi, &q) in q_choices.iter().enumerate() {
                self.draw_chip_button(
                    cx + qi as i32 * (qw + 8),
                    *cy,
                    qw,
                    32,
                    &format!("Quantum {q}"),
                    quantum == q,
                    None,
                    HitAction::SetDspQuantum(q),
                );
            }
            *cy += 40;
            let sr_choices = [
                (44100u32, "44.1 kHz"),
                (48000, "48 kHz"),
                (96000, "96 kHz Hi-Res"),
                (192000, "192 kHz (Heavy)"),
            ];
            let sw = (card_w - 24) / 4;
            for (si, (sr_val, sr_lbl)) in sr_choices.into_iter().enumerate() {
                self.draw_chip_button(
                    cx + si as i32 * (sw + 8),
                    *cy,
                    sw,
                    32,
                    sr_lbl,
                    sample_rate == sr_val,
                    None,
                    HitAction::SetDspSampleRate(sr_val),
                );
            }
            *cy += 42;

            self.draw_slider_row(
                cx,
                *cy,
                "Master DSP Preamp Trim",
                &format!("{:+.1} dB", dsp.preamp_db),
                (dsp.preamp_db + 18.0) / 24.0,
                SliderTarget::DspPreampDb,
            );
            *cy += 62;
            let sub_lbl = if dsp.subsonic_hpf_hz <= 1.0 {
                "Off".to_string()
            } else {
                format!("{:.0} Hz", dsp.subsonic_hpf_hz)
            };
            self.draw_slider_row(
                cx,
                *cy,
                "Subsonic Rumble & Membrane Excursion HPF",
                &sub_lbl,
                dsp.subsonic_hpf_hz / 180.0,
                SliderTarget::DspSubsonicHz,
            );
            *cy += 66;
        }

        if show_stage_rebass {
        // 4. Dynamic Bass Engine
        self.draw_section_header(cx, cy, "Dynamic Bass Engine (Warmth Without Muddiness)");
        self.draw_toggle_pill(
            cx,
            *cy,
            "Dynamic Bass Enhancement",
            "Deep sub-bass warmth at low volumes; auto-ducks heavy kick transients to avoid speaker bottoming",
            dsp.dynamic_bass_enabled,
            HitAction::ToggleDspDynBass,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Dynamic Bass Boost Gain",
            &format!("+{:.1} dB", dsp.dynamic_bass_db),
            dsp.dynamic_bass_db / 14.0,
            SliderTarget::DspDynBassDb,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Sub-Bass Shelf Corner Frequency",
            &format!("{:.0} Hz", dsp.dynamic_bass_freq_hz),
            (dsp.dynamic_bass_freq_hz - 28.0) / 112.0,
            SliderTarget::DspDynBassFreq,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Program-Dependent Punch / Ducking Tightness",
            &format!("{:.0}%", dsp.dynamic_bass_punch * 100.0),
            dsp.dynamic_bass_punch,
            SliderTarget::DspDynBassPunch,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Tactile Deep Sub-Bass & Servo Membrane Guard",
            &format!("{:.0}% (Felt Weight + Xmax Safe)", dsp.sub_bass_depth * 100.0),
            dsp.sub_bass_depth,
            SliderTarget::DspSubBassDepth,
        );
        *cy += 66;

        // 5. Clear Treble, Vocal Presence & De-Sibilance
        self.draw_section_header(cx, cy, "Clear Treble, Air Shimmer & Clarity");
        self.draw_toggle_pill(
            cx,
            *cy,
            "Clarity, Clear Treble & Dynamic De-Sibilance",
            "Sculpts boxiness, brings vocals forward, adds airy upper-harmonics, and tames harsh S-peaks",
            dsp.clarity_enabled,
            HitAction::ToggleDspClarity,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Clear Treble Brilliance Shelf",
            &format!("{:+.1} dB", dsp.clear_treble_db),
            (dsp.clear_treble_db + 6.0) / 18.0,
            SliderTarget::DspClearTrebleDb,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Clear Treble Corner Frequency",
            &format!("{:.1} kHz", dsp.treble_freq_hz / 1000.0),
            (dsp.treble_freq_hz - 3800.0) / 10200.0,
            SliderTarget::DspTrebleFreq,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Ultra-High Air Shimmer (13.5 kHz)",
            &format!("{:+.1} dB", dsp.air_shimmer_db),
            (dsp.air_shimmer_db + 4.0) / 14.0,
            SliderTarget::DspAirShimmerDb,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Vocal Presence (2.65 kHz)",
            &format!("{:+.1} dB", dsp.vocal_presence_db),
            (dsp.vocal_presence_db + 6.0) / 14.0,
            SliderTarget::DspVocalPresDb,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Low-Mid Mud Cut (260 Hz)",
            &format!("{:+.1} dB", dsp.warmth_mud_cut_db),
            (dsp.warmth_mud_cut_db + 8.0) / 12.0,
            SliderTarget::DspMudCutDb,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Surgical De-Sibilance Guard (7.2 kHz)",
            &format!("{:.0}%", dsp.de_ess_amount * 100.0),
            dsp.de_ess_amount,
            SliderTarget::DspDeEssAmount,
        );
        *cy += 66;

        // 6. Full-Fidelity 4-Band Normalization, Per-Hz Peak Guard & 200% Power Utilization
        self.draw_section_header(cx, cy, "Smart Normalization & 100–200% Power Utilization");
        self.draw_toggle_pill(
            cx,
            *cy,
            "Full-Harmony 4-Band Spectral Normalization",
            "Lifts recessed vocals & quiet music balanced across all 4 bands without Spotify-style pumping",
            dsp.normalize_enabled,
            HitAction::ToggleDspNormalize,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Full-Harmony Normalize Balance Strength",
            &format!("{:.0}%", dsp.normalize_strength * 100.0),
            dsp.normalize_strength,
            SliderTarget::DspNormalizeStrength,
        );
        *cy += 62;
        self.draw_toggle_pill(
            cx,
            *cy,
            "Per-Hz Selective Peak Guard (Keep Other Frequencies Full)",
            "Only reduces gain on the peaking frequency band (<140, 140-650, 650-3.6k, >3.6k) while harmony stays full",
            dsp.band_peak_guard,
            HitAction::ToggleDspBandPeakGuard,
        );
        *cy += 62;
        let max_safe_pwr = self.snapshot.effective_device_profile().max_safe_power_pct;
        let pwr_lbl = if dsp.membrane_guard && dsp.power_utilization_pct >= max_safe_pwr - 0.5 {
            format!("{:.0}% (Safe Cap)", dsp.power_utilization_pct)
        } else {
            format!("{:.0}% Reserve", dsp.power_utilization_pct)
        };
        self.draw_slider_row(
            cx,
            *cy,
            "Smart Device Power Utilization (Keep Slider Normal -> Utilize up to 200%)",
            &pwr_lbl,
            (dsp.power_utilization_pct - 100.0) / 100.0,
            SliderTarget::DspPowerUtilization,
        );
        *cy += 62;
        self.draw_toggle_pill(
            cx,
            *cy,
            "Speaker Membrane Excursion & Coil Protection",
            "Engages steep subsonic excursion blocking & per-driver safe power ceilings (protects laptop/BT/2.1 cones)",
            dsp.membrane_guard,
            HitAction::ToggleDspMembraneGuard,
        );
        *cy += 62;
        self.draw_toggle_pill(
            cx,
            *cy,
            "Adaptive Program Volume Leveler (Noise-Gated)",
            "Brings quiet scenes/speech up smoothly while ignoring background noise floor",
            dsp.dynamic_volume_enabled,
            HitAction::ToggleDspDynVol,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Dynamic Volume Intensity",
            &format!("{:.0}%", dsp.dynamic_volume_amount * 100.0),
            dsp.dynamic_volume_amount,
            SliderTarget::DspDynVolAmount,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Target Loudness Anchor",
            &format!("{:.1} dBFS", dsp.dynamic_volume_target_lufs),
            (dsp.dynamic_volume_target_lufs + 24.0) / 15.0,
            SliderTarget::DspDynVolTarget,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Maximum Quiet-Passage Gain Boost",
            &format!("+{:.1} dB", dsp.dynamic_volume_max_boost_db),
            dsp.dynamic_volume_max_boost_db / 14.0,
            SliderTarget::DspDynVolMaxBoost,
        );
        *cy += 66;

        // 7. True-Peak Brickwall Limiter & Soundstage
        self.draw_section_header(cx, cy, "5ms Lookahead Brickwall Limiter & Soundstage");
        self.draw_toggle_pill(
            cx,
            *cy,
            "5 ms Lookahead True-Peak Brickwall Limiter",
            "4-point cubic inter-sample peak detection guarantees 0.00% hard DAC clipping on transients",
            dsp.limiter_enabled,
            HitAction::ToggleDspLimiter,
        );
        *cy += 62;
        self.draw_toggle_pill(
            cx,
            *cy,
            "Analog Soft-Knee Saturation Guard Before Limiter",
            "Rounds extreme peaks smoothly inside the final 1.5 dB headroom margin",
            dsp.soft_clip_enabled,
            HitAction::ToggleDspSoftClip,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "True-Peak / SPL Safety Ceiling",
            &format!("{:.1} dBFS{}", dsp.effective_ceiling_db(), match dsp.spl_cap_db {
                75 => " (75dB Safe)",
                85 => " (85dB Travel)",
                _ => "",
            }),
            (dsp.limiter_ceiling_db + 16.0) / 15.9,
            SliderTarget::DspLimiterCeiling,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Limiter Release Time",
            &format!("{:.0} ms", dsp.limiter_release_ms),
            (dsp.limiter_release_ms - 15.0) / 235.0,
            SliderTarget::DspLimiterRelease,
        );
        *cy += 66;

        // 7b. Spatial Surround & Binaural Audio Engine (2.0 / 5.1 / 7.1 • DTS:X • THX • Dolby Atmos)
        self.draw_section_header(cx, cy, "Spatial Surround Audio (5.1 / 7.1 • DTS:X • THX • Dolby Atmos)");
        let ch_cols = 3i32;
        let ch_gap = 8;
        let ch_w = (card_w - ch_gap * (ch_cols - 1)) / ch_cols;
        for (ci, cm) in velox_dsp::SpatialChannelsMode::ALL.iter().enumerate() {
            self.draw_chip_button(
                cx + ci as i32 * (ch_w + ch_gap),
                *cy,
                ch_w,
                34,
                cm.label(),
                dsp.spatial_channels == *cm,
                None,
                HitAction::SetSpatialChannels(cm.channel_count()),
            );
        }
        *cy += 42;
        let sp_cols = 4i32;
        let sp_gap = 8;
        let sp_w = (card_w - sp_gap * (sp_cols - 1)) / sp_cols;
        for (si, sm) in velox_dsp::SpatialMode::ALL.iter().enumerate() {
            self.draw_chip_button(
                cx + si as i32 * (sp_w + sp_gap),
                *cy,
                sp_w,
                34,
                sm.label(),
                dsp.spatial_mode == *sm,
                None,
                HitAction::SetSpatialMode(*sm),
            );
        }
        *cy += 40;
        let ch_note = match dsp.spatial_channels {
            velox_dsp::SpatialChannelsMode::Surround51 => "Virtual 5.1 (6ch) PipeWire sink active -> binaural headphones | ",
            velox_dsp::SpatialChannelsMode::Surround71 => "Virtual 7.1 (8ch) PipeWire sink active -> binaural headphones | ",
            velox_dsp::SpatialChannelsMode::Stereo20 => "",
        };
        let sp_desc = format!("{ch_note}{}", dsp.spatial_mode.description());
        self.painter.draw_text(
            &mut self.rgba_buf,
            w,
            h,
            cx + 4,
            *cy,
            card_w - 8,
            &sp_desc,
            11.0,
            [162, 184, 222, 235],
        );
        *cy += 24;
        self.draw_slider_row(
            cx,
            *cy,
            "Spatial Immersion / Binaural Cue Strength",
            &format!("{:.0}% ({})", dsp.spatial_intensity * 100.0, dsp.spatial_mode.short_label()),
            dsp.spatial_intensity,
            SliderTarget::DspSpatialIntensity,
        );
        *cy += 62;
        let half_qx_w = (card_w - 10) / 2;
        self.draw_chip_button(
            cx,
            *cy,
            half_qx_w,
            34,
            "Logitech PRO X Lightspeed: DTS:X 7.1 + Deep Sub",
            self.config.audio_active_device_profile == "logitech_pro_x_dtsx",
            None,
            HitAction::SelectAcousticDeviceProfile("logitech_pro_x_dtsx".to_string()),
        );
        self.draw_chip_button(
            cx + half_qx_w + 10,
            *cy,
            half_qx_w,
            34,
            "Logitech PRO X: Clean Rebass + Wide Stage",
            self.config.audio_active_device_profile == "logitech_pro_x_rebass",
            None,
            HitAction::SelectAcousticDeviceProfile("logitech_pro_x_rebass".to_string()),
        );
        *cy += 44;
        self.draw_slider_row(
            cx,
            *cy,
            "Holographic 3D Soundstage Width (Mono-Anchored Sub)",
            &format!("{:.2}x", dsp.stereo_width),
            (dsp.stereo_width - 0.5) / 1.7,
            SliderTarget::DspStereoWidth,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Bauer Headphone Crossfeed (300 us HRTF)",
            &format!("{:.0}%", dsp.crossfeed_amount * 100.0),
            dsp.crossfeed_amount,
            SliderTarget::DspCrossfeed,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "Tube Even-Harmonic Warmth (2nd-Order Analog)",
            &format!("{:.0}%", dsp.tube_warmth * 100.0),
            dsp.tube_warmth,
            SliderTarget::DspTubeWarmth,
        );
        *cy += 62;
        self.draw_slider_row(
            cx,
            *cy,
            "L/R Channel Balance",
            &format!("{:+.0}%", dsp.channel_balance * 100.0),
            (dsp.channel_balance + 0.5) / 1.0,
            SliderTarget::DspChannelBalance,
        );
        *cy += 66;
        } // end if show_stage_rebass

        if show_eq {
        // 8. 10-Band Parametric Graphic EQ Matrix (2 columns x 5 rows)
        self.draw_section_header(cx, cy, "10-Band Audiophile Parametric Equalizer");
        let half_eq_w = (card_w - 12) / 2;
        for row in 0..5usize {
            for col in 0..2usize {
                let band = row * 2 + col;
                let bx = cx + col as i32 * (half_eq_w + 12);
                let by = *cy;
                if !self.drawing_content || self.is_y_visible(by, 54) {
                    fill_rounded_rect(&mut self.rgba_buf, w, h, bx, by, half_eq_w, 50, 9, [20, 29, 49, 225]);
                    stroke_rounded_rect(
                        &mut self.rgba_buf,
                        w,
                        h,
                        bx,
                        by,
                        half_eq_w,
                        50,
                        9,
                        1,
                        [72, 92, 132, 95],
                    );
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        bx + 12,
                        by + 8,
                        120,
                        velox_dsp::EQ_BAND_LABELS[band],
                        12.5,
                        [236, 242, 255, 255],
                    );
                    let db = dsp.eq_bands_db[band];
                    let val_s = format!("{db:+.1} dB");
                    let vw = self.painter.measure_text(&val_s, 12.0);
                    self.painter.draw_text(
                        &mut self.rgba_buf,
                        w,
                        h,
                        bx + half_eq_w - vw - 12,
                        by + 8,
                        90,
                        &val_s,
                        12.0,
                        [accent[0], accent[1], accent[2], 255],
                    );
                    self.draw_inline_slider_track(
                        bx + 12,
                        by + 32,
                        half_eq_w - 24,
                        (db + 12.0) / 24.0,
                        SliderTarget::DspEqBand { band },
                    );
                }
            }
            *cy += 56;
        }
        self.draw_chip_button(
            cx,
            *cy,
            190,
            30,
            "Reset 10-Band EQ Flat",
            false,
            None,
            HitAction::ResetDspEqFlat,
        );
        *cy += 44;
        }
    }

    fn draw_app_picker_row<F>(
        &mut self,
        x: i32,
        y: &mut i32,
        card_w: i32,
        candidates: &[&str],
        current: &str,
        make_action: F,
    ) where
        F: Fn(String) -> HitAction,
    {
        let cols = ((card_w + 8) / 136).max(2);
        let cw = (card_w - (cols - 1) * 8) / cols;
        for (i, bin) in candidates.iter().enumerate() {
            let row = (i as i32) / cols;
            let col = (i as i32) % cols;
            let installed = executable_exists(bin);
            let label = if installed {
                (*bin).to_string()
            } else {
                format!("{bin} (n/a)")
            };
            self.draw_chip_button(
                x + col * (cw + 8),
                *y + row * 38,
                cw,
                30,
                &label,
                current == *bin,
                Some(if installed {
                    [52, 211, 153]
                } else {
                    [100, 114, 140]
                }),
                make_action((*bin).to_string()),
            );
        }
        let rows = ((candidates.len() as i32 + cols - 1) / cols).max(1);
        *y += rows * 38 + 8;
    }
}

impl CompositorHandler for SettingsApp {
    fn scale_factor_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        self.scale = new_factor.max(1);
        self.needs_redraw = true;
    }

    fn transform_changed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _new_transform: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _time: u32,
    ) {
        self.frame_pending = false;
        if self.needs_redraw {
            self.render_ui(qh);
        }
    }

    fn surface_enter(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _surface: &wl_surface::WlSurface,
        _output: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for SettingsApp {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.needs_redraw = true;
    }

    fn update_output(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.needs_redraw = true;
    }

    fn output_destroyed(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _output: wl_output::WlOutput,
    ) {
        self.needs_redraw = true;
    }
}

impl ShmHandler for SettingsApp {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl SeatHandler for SettingsApp {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.seat.is_none() {
            self.seat = Some(seat);
        }
    }

    fn new_capability(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer && self.pointer.is_none() {
            if let Ok(ptr) = self.seat_state.get_pointer(qh, &seat) {
                self.pointer = Some(ptr);
                self.seat = Some(seat.clone());
            }
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let kbd = seat.get_keyboard(qh, ());
            self.keyboard = Some(kbd);
        }
    }

    fn remove_capability(
        &mut self,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
        _seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some(ptr) = self.pointer.take() {
                ptr.release();
            }
        }
        if capability == Capability::Keyboard {
            if let Some(kbd) = self.keyboard.take() {
                kbd.release();
            }
        }
    }

    fn remove_seat(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _seat: wl_seat::WlSeat) {}
}

impl PointerHandler for SettingsApp {
    fn pointer_frame(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let w = self.width as i32;
        let h = self.height as i32;

        for event in events {
            let px = event.position.0.round() as i32;
            let py = event.position.1.round() as i32;
            self.pointer_x = px;
            self.pointer_y = py;

            match event.kind {
                PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } => {
                    if let Some((target, rect)) = self.active_drag {
                        self.apply_slider_at(target, rect, px, false);
                    } else {
                        let new_hover = self.hit_regions.iter().rposition(|r| r.rect.contains(px, py));
                        if new_hover != self.hovered_idx {
                            self.hovered_idx = new_hover;
                            self.needs_redraw = true;
                        }
                    }
                }
                PointerEventKind::Leave { .. } => {
                    self.hovered_idx = None;
                    self.needs_redraw = true;
                }
                PointerEventKind::Press {
                    button, ..
                } if button == BTN_RIGHT => {
                    if let Some((_, app_id)) = self
                        .app_row_rects
                        .iter()
                        .rev()
                        .find(|(r, _)| r.contains(px, py))
                        .cloned()
                    {
                        self.select_app_for_edit(&app_id);
                        self.execute_action(HitAction::OpenAppCtxMenu {
                            app_id,
                            x: px,
                            y: py,
                        });
                    } else if self.app_ctx_menu.take().is_some() {
                        self.needs_redraw = true;
                    }
                }
                PointerEventKind::Press {
                    button, serial, ..
                } if button == BTN_LEFT => {
                    if let Some(hit) = self
                        .hit_regions
                        .iter()
                        .rev()
                        .find(|r| r.rect.contains(px, py))
                        .cloned()
                    {
                        if !matches!(hit.action, HitAction::StartCaptureShortcut(_))
                            && self.capturing_shortcut_id.is_some()
                        {
                            self.capturing_shortcut_id = None;
                            self.capturing_pending_super = false;
                            self.needs_redraw = true;
                        }
                        match hit.action {
                            HitAction::SliderTrack { target, rect } => {
                                self.active_drag = Some((target, rect));
                                self.apply_slider_at(target, rect, px, false);
                            }
                            other => self.execute_action(other),
                        }
                    } else if self.capturing_shortcut_id.take().is_some() {
                        self.capturing_pending_super = false;
                        self.needs_redraw = true;
                    } else if self.app_ctx_menu.take().is_some() {
                        self.needs_redraw = true;
                    } else if px >= w - 18 && py >= h - 18 && !self.maximized {
                        if let Some(ref seat) = self.seat {
                            self.window.resize(seat, serial, ResizeEdge::BottomRight);
                        }
                    } else if py < TITLEBAR_H {
                        if let Some(ref seat) = self.seat {
                            self.window.move_(seat, serial);
                        }
                    }
                }
                PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                    if let Some((target, rect)) = self.active_drag.take() {
                        self.apply_slider_at(target, rect, px, true);
                        self.last_slider_quantized = None;
                    } else if self.dirty_config {
                        self.save_config("Slider adjusted");
                    }
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let delta = if vertical.discrete != 0 {
                        vertical.discrete * 36
                    } else {
                        vertical.absolute.round() as i32
                    };
                    let next = (self.scroll_y + delta).clamp(0, self.max_scroll_y);
                    if next != self.scroll_y {
                        self.scroll_y = next;
                        self.needs_redraw = true;
                    }
                }
                _ => {}
            }
        }

        self.present_if_needed(qh);
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for SettingsApp {
    fn event(
        app: &mut Self,
        _proxy: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                if let WEnum::Value(wl_keyboard::KeymapFormat::XkbV1) = format {
                    if let Ok(Some(keymap)) = unsafe {
                        xkb::Keymap::new_from_fd(
                            &app.xkb_context,
                            fd,
                            size as usize,
                            xkb::KEYMAP_FORMAT_TEXT_V1,
                            xkb::KEYMAP_COMPILE_NO_FLAGS,
                        )
                    } {
                        app.xkb_state = Some(xkb::State::new(&keymap));
                    }
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                app.active_text_field = None;
                app.capturing_shortcut_id = None;
                app.capturing_pending_super = false;
                app.needs_redraw = true;
                app.present_if_needed(qh);
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(ref mut xkb_st) = app.xkb_state {
                    xkb_st.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
            }
            wl_keyboard::Event::Key { key, state, .. } => {
                if let Some(shortcut_id) = app.capturing_shortcut_id.clone() {
                    let Some(ref xkb_st) = app.xkb_state else {
                        return;
                    };
                    let keycode = xkb::Keycode::new(key + 8);
                    let sym = xkb_st.key_get_one_sym(keycode);
                    let key_name = xkb::keysym_get_name(sym);
                    let is_super = matches!(key_name.as_str(), "Super_L" | "Super_R");
                    if state == WEnum::Value(wl_keyboard::KeyState::Released) {
                        if is_super && app.capturing_pending_super {
                            app.capturing_pending_super = false;
                            app.capturing_shortcut_id = None;
                            let combo = format_shortcut_combo(false, false, false, false, "Super");
                            app.config.set_custom_shortcut(&shortcut_id, Some(&combo));
                            app.save_config(&format!("Shortcut -> {combo}"));
                            app.present_if_needed(qh);
                        }
                        return;
                    }
                    if state != WEnum::Value(wl_keyboard::KeyState::Pressed) {
                        return;
                    }
                    if sym == xkb::Keysym::Escape {
                        app.capturing_pending_super = false;
                        app.capturing_shortcut_id = None;
                        app.status_note = "Shortcut capture cancelled".to_string();
                        app.needs_redraw = true;
                        app.present_if_needed(qh);
                        return;
                    }
                    let is_modifier_only = matches!(
                        key_name.as_str(),
                        "Shift_L"
                            | "Shift_R"
                            | "Control_L"
                            | "Control_R"
                            | "Alt_L"
                            | "Alt_R"
                            | "Meta_L"
                            | "Meta_R"
                            | "Super_L"
                            | "Super_R"
                            | "Hyper_L"
                            | "Hyper_R"
                            | "ISO_Level3_Shift"
                            | "ISO_Level5_Shift"
                            | "Mode_switch"
                            | "Caps_Lock"
                            | "Shift_Lock"
                            | "Num_Lock"
                    );
                    if is_modifier_only {
                        let ctrl_held =
                            xkb_st.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
                        let alt_held =
                            xkb_st.mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE);
                        let shift_held =
                            xkb_st.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE);
                        app.capturing_pending_super =
                            is_super && !ctrl_held && !alt_held && !shift_held;
                        return;
                    }
                    app.capturing_pending_super = false;
                    let ctrl_active =
                        xkb_st.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
                    let alt_active =
                        xkb_st.mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE);
                    let shift_active =
                        xkb_st.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE);
                    let super_active =
                        xkb_st.mod_name_is_active(xkb::MOD_NAME_LOGO, xkb::STATE_MODS_EFFECTIVE);
                    let combo = format_shortcut_combo(
                        ctrl_active,
                        alt_active,
                        shift_active,
                        super_active,
                        &key_name,
                    );
                    if !combo.is_empty() {
                        app.capturing_shortcut_id = None;
                        app.config.set_custom_shortcut(&shortcut_id, Some(&combo));
                        app.save_config(&format!("Shortcut -> {combo}"));
                    }
                    app.present_if_needed(qh);
                    return;
                }
                if state != WEnum::Value(wl_keyboard::KeyState::Pressed) {
                    return;
                }
                let Some(field) = app.active_text_field else {
                    return;
                };
                let Some(ref xkb_st) = app.xkb_state else {
                    return;
                };
                if xkb_st.mod_name_is_active(xkb::MOD_NAME_LOGO, xkb::STATE_MODS_EFFECTIVE) {
                    return;
                }
                let ctrl_active =
                    xkb_st.mod_name_is_active(xkb::MOD_NAME_CTRL, xkb::STATE_MODS_EFFECTIVE);
                let alt_active =
                    xkb_st.mod_name_is_active(xkb::MOD_NAME_ALT, xkb::STATE_MODS_EFFECTIVE);
                let shift_active =
                    xkb_st.mod_name_is_active(xkb::MOD_NAME_SHIFT, xkb::STATE_MODS_EFFECTIVE);
                let keycode = xkb::Keycode::new(key + 8);
                let sym = xkb_st.key_get_one_sym(keycode);
                if sym == xkb::Keysym::Escape {
                    if field == AppTextField::BtPinInput {
                        if let Some(prompt) = app.snapshot.bt_pairing_prompt.clone() {
                            app.execute_action(HitAction::RespondBtPairing {
                                prompt_id: prompt.id,
                                accepted: false,
                                use_input: false,
                            });
                            app.present_if_needed(qh);
                            return;
                        }
                    }
                    app.active_text_field = None;
                    app.needs_redraw = true;
                    app.present_if_needed(qh);
                    return;
                }
                if sym == xkb::Keysym::Return || sym == xkb::Keysym::KP_Enter {
                    if field == AppTextField::BtPinInput {
                        if let Some(prompt) = app.snapshot.bt_pairing_prompt.clone() {
                            app.execute_action(HitAction::RespondBtPairing {
                                prompt_id: prompt.id,
                                accepted: true,
                                use_input: true,
                            });
                            app.present_if_needed(qh);
                            return;
                        }
                    }
                    app.active_text_field = None;
                    app.needs_redraw = true;
                    app.present_if_needed(qh);
                    return;
                }
                if sym == xkb::Keysym::BackSpace {
                    app.text_field_mut(field).pop();
                    if field == AppTextField::KbLayoutSearch {
                        app.kb_layout_page = 0;
                    } else if field == AppTextField::DspDeviceSearch {
                        app.dsp_device_page = 0;
                    }
                    app.maybe_auto_switch_app_search(field);
                    app.needs_redraw = true;
                    app.present_if_needed(qh);
                    return;
                }
                let mut utf8 = xkb_st.key_get_utf8(keycode);
                let has_non_ascii = utf8.chars().any(|c| !c.is_ascii() && !c.is_control());
                if (ctrl_active || alt_active) && !has_non_ascii {
                    if app.config.kb_layout.trim().eq_ignore_ascii_case("pl") && utf8.len() == 1 {
                        if let Some(base_ch) = utf8.chars().next() {
                            if let Some(pl_ch) =
                                polish_programmer_altgr_char(base_ch, shift_active)
                            {
                                utf8 = pl_ch.to_string();
                            } else {
                                return;
                            }
                        }
                    } else {
                        return;
                    }
                }
                if !utf8.is_empty() && !utf8.chars().any(char::is_control) {
                    app.text_field_mut(field).push_str(&utf8);
                    if field == AppTextField::KbLayoutSearch {
                        app.kb_layout_page = 0;
                    } else if field == AppTextField::DspDeviceSearch {
                        app.dsp_device_page = 0;
                    }
                    app.maybe_auto_switch_app_search(field);
                    app.needs_redraw = true;
                    app.present_if_needed(qh);
                }
            }
            _ => {}
        }
    }
}

impl WindowHandler for SettingsApp {
    fn request_close(&mut self, _conn: &Connection, _qh: &QueueHandle<Self>, _window: &Window) {
        self.loop_signal.stop();
    }

    fn configure(
        &mut self,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
        _window: &Window,
        configure: WindowConfigure,
        _serial: u32,
    ) {
        let new_w = configure.new_size.0.map(|v| v.get()).unwrap_or(self.width).max(760);
        let new_h = configure.new_size.1.map(|v| v.get()).unwrap_or(self.height).max(520);
        let size_changed = new_w != self.width || new_h != self.height;
        let was_configured = self.configured;
        self.width = new_w;
        self.height = new_h;
        self.maximized = configure.is_maximized();
        self.configured = true;
        if size_changed {
            self.scroll_y = self.scroll_y.clamp(0, self.max_scroll_y);
        }
        if size_changed || !was_configured {
            self.needs_redraw = true;
            self.render_ui(qh);
        } else {
            self.present_if_needed(qh);
        }
    }
}

impl ProvidesRegistryState for SettingsApp {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }

    registry_handlers!(OutputState, SeatState);
}

delegate_compositor!(SettingsApp);
delegate_output!(SettingsApp);
delegate_shm!(SettingsApp);
delegate_seat!(SettingsApp);
delegate_pointer!(SettingsApp);
delegate_xdg_shell!(SettingsApp);
delegate_xdg_window!(SettingsApp);
delegate_registry!(SettingsApp);

fn main() {
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("velox-settings: failed to connect to Wayland display: {err}");
            std::process::exit(1);
        }
    };

    let (globals, event_queue) = registry_queue_init(&conn).expect("registry init");
    let qh = event_queue.handle();

    let compositor_state = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let xdg_shell = XdgShell::bind(&globals, &qh).expect("xdg_wm_base");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");

    let width = 980u32;
    let height = 660u32;
    let pool = SlotPool::new((width * height * 4) as usize, &shm).expect("shm SlotPool");

    let surface = compositor_state.create_surface(&qh);
    let window = xdg_shell.create_window(surface, WindowDecorations::None, &qh);
    window.set_title("Velox System Settings");
    window.set_app_id("velox-settings");
    window.set_min_size(Some((760, 520)));
    window.commit();

    let mut event_loop: EventLoop<SettingsApp> =
        EventLoop::try_new().expect("create calloop EventLoop");
    let loop_handle = event_loop.handle();
    let loop_signal = event_loop.get_signal();

    let config = Config::load_or_create();
    let sys_ctrl = SystemController::start_observer_with_config(&config);
    sys_ctrl.send(SysCommand::SetShowSystemProcesses {
        enabled: config.show_system_processes,
    });
    sys_ctrl.send(SysCommand::SetDisabledAudioLists {
        sinks: config.disabled_audio_sinks.clone(),
        sources: config.disabled_audio_sources.clone(),
    });
    let snapshot = sys_ctrl.snapshot();
    let app_store = AppLibraryStore::load_or_default();
    let desktop_apps = scan_desktop_apps_including_hidden();
    let initial_app_id = desktop_apps.first().map(|a| a.id.clone());
    let (notif_history, notif_seen_apps) = load_notification_store();
    let telemetry_mtime_nanos = DisplayTelemetry::modified_nanos();
    let workspace_tel_mtime_nanos = WorkspaceTelemetry::modified_nanos();
    let update_status_mtime_nanos = UpdateStatus::modified_nanos();
    let notif_store_mtime_nanos = notification_store_modified_nanos();
    let config_mtime_nanos = Config::config_modified_nanos();

    let mut app = SettingsApp {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm,
        loop_signal,
        pool,
        window,
        pointer: None,
        keyboard: None,
        seat: None,
        xkb_context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
        xkb_state: None,
        width,
        height,
        scale: 1,
        configured: false,
        maximized: false,
        needs_redraw: true,
        frame_pending: false,
        drawing_content: false,
        pointer_x: 0,
        pointer_y: 0,
        hovered_idx: None,
        active_drag: None,
        last_slider_ipc: Instant::now() - Duration::from_secs(1),
        last_slider_quantized: None,
        scroll_y: 0,
        max_scroll_y: 0,
        active_tab: SettingsTab::Personalize,
        config,
        desktop_apps,
        app_store,
        active_text_field: None,
        kb_search_query: String::new(),
        kb_layout_page: 0,
        dsp_device_query: String::new(),
        dsp_device_brand: "All".to_string(),
        dsp_device_page: 0,
        bt_pin_draft: String::new(),
        last_bt_pairing_prompt_id: 0,
        last_device_restore_seq: 0,
        capturing_shortcut_id: None,
        capturing_pending_super: false,
        audio_subtab: AudioStudioSubTab::AllOverview,
        confirm_revert_profile: false,
        dsp_shm: velox_dsp::ShmMapping::open_or_create_default(),
        live_telem: velox_dsp::DspLiveTelemetry::silent(snapshot.dsp_sample_rate),
        last_shm_active_frames: 0,
        last_shm_frame_at: Instant::now() - Duration::from_secs(5),
        ui_out_peak_l_db: -96.0,
        ui_out_peak_r_db: -96.0,
        ui_band_level_db: [-96.0; 4],
        ui_band_gr_db: [0.0; 4],
        ui_limiter_gr_db: 0.0,
        ui_dyn_bass_db: 0.0,
        ui_power_pct: 100.0,
        ui_membrane_pct: 0.0,
        app_filter_query: String::new(),
        app_filter_category: AppCategory::All,
        selected_app_id: None,
        edit_name: String::new(),
        edit_comment: String::new(),
        edit_exec: String::new(),
        edit_keywords: String::new(),
        edit_custom_cat: String::new(),
        edit_badge_hex: String::new(),
        edit_badge_color: [66, 135, 245],
        edit_category: AppCategory::Other,
        edit_terminal: false,
        edit_hidden: false,
        edit_game_override: None,
        show_new_app_form: false,
        new_app_name: String::new(),
        new_app_comment: String::new(),
        new_app_exec: String::new(),
        new_app_custom_cat: String::new(),
        new_app_keywords: String::new(),
        new_app_category: AppCategory::Other,
        new_app_terminal: false,
        show_new_rule_form: false,
        new_rule_category: String::new(),
        new_rule_keywords: String::new(),
        new_rule_builtin: None,
        notif_history,
        notif_seen_apps,
        display_telemetry: DisplayTelemetry::load(),
        workspace_telemetry: WorkspaceTelemetry::load(),
        update_status: UpdateStatus::load().unwrap_or_default(),
        selected_monitor: None,
        display_modal: None,
        sys_ctrl,
        snapshot,
        painter: UiPainter::new(),
        rgba_buf: Vec::new(),
        hit_regions: Vec::new(),
        app_row_rects: Vec::new(),
        app_ctx_menu: None,
        last_saved_at: None,
        telemetry_mtime_nanos,
        workspace_tel_mtime_nanos,
        update_status_mtime_nanos,
        notif_store_mtime_nanos,
        config_mtime_nanos,
        apps_dir_sig: desktop_dirs_signature(),
        last_apps_dir_check: Instant::now(),
        last_mem_trim_at: Instant::now(),
        status_note: "Live hot-reload active (~/.config/velox-wm/config.toml)".to_string(),
        dirty_config: false,
    };
    let mut cli_app_target: Option<String> = None;
    let mut cli_tab_target: Option<SettingsTab> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--app" {
            cli_app_target = args.next();
        } else if arg == "--tab" {
            if let Some(t) = args.next().and_then(|v| SettingsTab::from_arg(&v)) {
                cli_tab_target = Some(t);
            }
        }
    }
    if let Some(target_id) = cli_app_target.or_else(|| {
        take_settings_cmd().and_then(|c| {
            if let Some(tab_s) = c.strip_prefix("tab:") {
                cli_tab_target = SettingsTab::from_arg(tab_s);
                None
            } else {
                c.strip_prefix("edit-app:").map(str::to_string)
            }
        })
    }) {
        app.active_tab = SettingsTab::AppsStartup;
        app.scroll_y = 520;
        app.select_app_for_edit(&target_id);
        app.status_note = format!("Editing {target_id}");
    } else if let Some(tab) = cli_tab_target {
        app.active_tab = tab;
        app.scroll_y = 0;
        app.status_note = format!("Opened {} Studio", tab.title());
    } else if let Some(ref first_id) = initial_app_id {
        app.select_app_for_edit(first_id);
    }

    WaylandSource::new(conn, event_queue)
        .insert(loop_handle.clone())
        .expect("insert WaylandSource");

    let qh_timer = qh.clone();
    loop_handle
        .insert_source(
            Timer::from_duration(Duration::from_millis(500)),
            move |_, _, state| {
                let mut changed = false;
                if let Some(cmd) = take_settings_cmd() {
                    if let Some(tab_s) = cmd.strip_prefix("tab:") {
                        if let Some(tab) = SettingsTab::from_arg(tab_s) {
                            state.active_tab = tab;
                            state.app_ctx_menu = None;
                            state.scroll_y = 0;
                            state.confirm_revert_profile = false;
                            state.status_note = format!("Opened {} Studio", tab.title());
                            changed = true;
                        }
                    } else if let Some(app_id) = cmd.strip_prefix("edit-app:") {
                        state.app_store = AppLibraryStore::load_or_default();
                        state.desktop_apps = scan_desktop_apps_including_hidden();
                        state.active_tab = SettingsTab::AppsStartup;
                        state.app_ctx_menu = None;
                        state.scroll_y = 520;
                        state.select_app_for_edit(app_id);
                        state.status_note = format!("Editing {app_id}");
                        changed = true;
                    }
                }
                if let Some(next) = state.sys_ctrl.snapshot_if_changed(state.snapshot.version) {
                    let prompt_id = next.bt_pairing_prompt.as_ref().map(|p| p.id).unwrap_or(0);
                    if prompt_id != state.last_bt_pairing_prompt_id {
                        state.last_bt_pairing_prompt_id = prompt_id;
                        state.bt_pin_draft.clear();
                        if let Some(ref p) = next.bt_pairing_prompt {
                            if state.active_tab == SettingsTab::NetworkPower
                                && matches!(
                                    p.kind,
                                    BtPairingPromptKind::EnterPin
                                        | BtPairingPromptKind::EnterPasskey
                                )
                            {
                                state.active_text_field = Some(AppTextField::BtPinInput);
                            }
                        } else if state.active_text_field == Some(AppTextField::BtPinInput) {
                            state.active_text_field = None;
                        }
                    }
                    if next.device_restore_event_seq != state.last_device_restore_seq {
                        state.last_device_restore_seq = next.device_restore_event_seq;
                        if let Some(ref sink) = next.restored_device_sink {
                            state.config.record_recent_output_device(sink);
                        }
                        if let Some(ref st) = next.restored_device_state {
                            state.config.apply_saved_device_audio_state(st);
                            if let Some(v) = st.volume_pct {
                                state.config.saved_volume_pct = Some(v);
                            }
                            if let Some(m) = st.muted {
                                state.config.saved_muted = Some(m);
                            }
                        } else if let Some(ref sink) = next.restored_device_sink {
                            if let Some(prof_id) = next.device_profiles.get(sink).cloned() {
                                state.config.audio_active_device_profile = prof_id;
                            }
                        }
                        for (k, v) in &next.device_states {
                            state.config.audio_device_states.insert(k.clone(), v.clone());
                        }
                        if !next.recent_output_devices.is_empty() {
                            state.config.audio_recent_output_devices =
                                next.recent_output_devices.clone();
                        }
                        if !next.device_switch_banner.is_empty() {
                            state.status_note = next.device_switch_banner.clone();
                        }
                    }
                    state.snapshot = next;
                    changed = true;
                }
                if state.last_apps_dir_check.elapsed() >= Duration::from_secs(2) {
                    state.last_apps_dir_check = Instant::now();
                    let sig = desktop_dirs_signature();
                    if sig != state.apps_dir_sig {
                        state.apps_dir_sig = sig;
                        state.app_store = AppLibraryStore::load_or_default();
                        state.reload_app_library("Auto-refreshed newly installed applications");
                        changed = true;
                    }
                }
                let tel_mtime = DisplayTelemetry::modified_nanos();
                if tel_mtime != state.telemetry_mtime_nanos {
                    state.telemetry_mtime_nanos = tel_mtime;
                    let next_tel = DisplayTelemetry::load();
                    if next_tel != state.display_telemetry {
                        state.display_telemetry = next_tel;
                        changed = true;
                    }
                }
                let ws_tel_mtime = WorkspaceTelemetry::modified_nanos();
                if ws_tel_mtime != state.workspace_tel_mtime_nanos {
                    state.workspace_tel_mtime_nanos = ws_tel_mtime;
                    let next_ws_tel = WorkspaceTelemetry::load();
                    if next_ws_tel != state.workspace_telemetry {
                        state.workspace_telemetry = next_ws_tel;
                        changed = true;
                    }
                }
                let upd_mtime = UpdateStatus::modified_nanos();
                if upd_mtime != state.update_status_mtime_nanos {
                    state.update_status_mtime_nanos = upd_mtime;
                    if let Some(next_upd) = UpdateStatus::load() {
                        if next_upd != state.update_status {
                            state.update_status = next_upd;
                            changed = true;
                        }
                    }
                }
                let notif_mtime = notification_store_modified_nanos();
                if notif_mtime != state.notif_store_mtime_nanos {
                    state.notif_store_mtime_nanos = notif_mtime;
                    let (next_hist, next_seen) = load_notification_store();
                    if next_hist.len() != state.notif_history.len()
                        || next_hist.first() != state.notif_history.first()
                        || next_seen != state.notif_seen_apps
                    {
                        state.notif_history = next_hist;
                        state.notif_seen_apps = next_seen;
                        changed = true;
                    }
                }
                let cfg_mtime = Config::config_modified_nanos();
                if cfg_mtime != state.config_mtime_nanos
                    && state.active_drag.is_none()
                    && !state.dirty_config
                    && state.capturing_shortcut_id.is_none()
                {
                    state.config_mtime_nanos = cfg_mtime;
                    let next_cfg = Config::load_or_create();
                    if next_cfg.saved_brightness_pct != state.config.saved_brightness_pct {
                        if let Some(pct) = next_cfg.saved_brightness_pct {
                            state.sys_ctrl.send(SysCommand::SyncSavedBrightness {
                                pct: pct.clamp(5, 100),
                            });
                            state.snapshot = state.sys_ctrl.snapshot();
                        }
                    }
                    state.config = next_cfg;
                    changed = true;
                }
                let (dsp_redraw, dsp_fast) = if state.active_tab == SettingsTab::Audio {
                    state.poll_live_dsp_telemetry()
                } else {
                    (false, false)
                };
                if dsp_redraw {
                    changed = true;
                }
                if state.last_mem_trim_at.elapsed() >= Duration::from_secs(12) {
                    state.last_mem_trim_at = Instant::now();
                    state.painter.trim_glyph_cache(384);
                    trim_icon_cache(48);
                    trim_process_heaps();
                }
                if changed {
                    state.needs_redraw = true;
                    state.present_if_needed(&qh_timer);
                }
                let next_poll = if state.active_tab == SettingsTab::Audio && dsp_fast {
                    Duration::from_millis(16)
                } else if state.active_tab == SettingsTab::Audio && state.snapshot.dsp_active {
                    Duration::from_millis(110)
                } else {
                    Duration::from_millis(500)
                };
                TimeoutAction::ToDuration(next_poll)
            },
        )
        .expect("insert poll timer");

    event_loop.run(None, &mut app, |_| {}).expect("run settings loop");
}

fn parse_hex_rgb(raw: &str) -> Option<[u8; 3]> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some([r, g, b])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_ratio_clamps_bounds() {
        let r = HitRect::new(100, 10, 200, 20);
        assert_eq!(slider_ratio(50, r), 0.0);
        assert_eq!(slider_ratio(100, r), 0.0);
        assert_eq!(slider_ratio(200, r), 0.5);
        assert_eq!(slider_ratio(400, r), 1.0);
    }

    #[test]
    fn rgba_converts_to_bgra_argb8888() {
        let src = [10u8, 20, 30, 255, 1, 2, 3, 128];
        let mut dst = [0u8; 8];
        rgba_to_argb8888(&src, &mut dst);
        assert_eq!(dst, [30, 20, 10, 255, 3, 2, 1, 128]);
    }

    #[test]
    fn mode_mhz_formats_cleanly() {
        assert_eq!(format_mode_mhz(0), "Auto");
        assert_eq!(format_mode_mhz(144_000), "144 Hz");
        assert_eq!(format_mode_mhz(143_990), "143.99 Hz");
    }

    #[test]
    fn monitor_config_lookup_creates_sensible_defaults() {
        let mut cfg = Config::default();
        let mon = cfg.monitor_cfg_mut("HDMI-A-1");
        mon.width = 2560;
        mon.height = 1440;
        mon.refresh_hz = 120;
        mon.primary = true;
        assert_eq!(mon.scale, 1.0);
        assert_eq!(cfg.monitor_cfg("HDMI-A-1").map(|m| m.refresh_hz), Some(120));
    }

    #[test]
    fn min_window_size_slider_bounds_match_safe_floor() {
        let mut cfg = Config::default();
        assert_eq!(cfg.effective_min_window_size(), (340, 240));
        cfg.min_window_size = (80, 50);
        assert_eq!(cfg.effective_min_window_size(), (120, 90));
        cfg.min_window_size = (480, 360);
        assert_eq!(cfg.effective_min_window_size(), (480, 360));
    }

    #[test]
    fn audiophile_dsp_studio_tab_arg_presets_and_curve_work() {
        assert_eq!(SettingsTab::from_arg("audio"), Some(SettingsTab::Audio));
        assert_eq!(SettingsTab::from_arg("DSP"), Some(SettingsTab::Audio));
        assert_eq!(SettingsTab::from_arg("unknown"), None);

        let mut cfg = Config::default();
        assert_eq!(cfg.max_hardware_volume_pct(), 100);
        cfg.apply_dsp_preset(velox_dsp::DspPreset::CrystalCinema);
        let p = cfg.to_dsp_params();
        assert!(p.enabled);
        assert!(p.limiter_enabled);
        assert!(p.normalize_enabled);
        assert!(p.band_peak_guard);
        assert!(p.membrane_guard);
        assert!(p.magnitude_response_db(10000.0, 48000.0).is_finite());

        // Searchable device profiler covers Logitech Z623 + PRO X Rebass + Philips TAK5500AL + major brands
        let z623 = velox_dsp::search_device_profiles("logitech z623", "All");
        assert!(z623.iter().any(|d| d.id == "logitech_z623"));
        let prox = velox_dsp::search_device_profiles("pro x", "Logitech");
        assert!(prox.iter().any(|d| d.id == "logitech_pro_x_rebass"));
        assert!(prox.iter().any(|d| d.id == "logitech_pro_x_dtsx"));
        let tak = velox_dsp::search_device_profiles("philips tak5500al", "Philips");
        assert!(tak.iter().any(|d| d.id == "philips_tak5500al_safe75"));
        assert!(tak.iter().any(|d| d.id == "philips_tak5500al_travel85"));

        // Spatial 5.1/7.1 + DTS:X/THX/Atmos + deep felt sub persistence across presets & device profiles
        cfg.bind_and_apply_device_profile(Some("usb_prox"), "logitech_pro_x_dtsx");
        assert_eq!(cfg.audio_dsp_spatial_mode, "dtsx");
        assert_eq!(cfg.audio_dsp_spatial_channels, 8);
        assert!(cfg.audio_dsp_sub_bass_depth >= 0.70);
        cfg.audio_dsp_spatial_mode = "atmos".to_string();
        cfg.audio_dsp_spatial_channels = 6;
        cfg.apply_dsp_preset(velox_dsp::DspPreset::CleanRebass);
        assert_eq!(cfg.audio_dsp_spatial_mode, "atmos");
        assert_eq!(cfg.audio_dsp_spatial_channels, 6);

        // 8 selectable DSP presets & wide 2.20x soundstage + profile save/revert persistence
        assert_eq!(velox_dsp::DspPreset::SELECTABLE.len(), 8);
        cfg.apply_dsp_preset(velox_dsp::DspPreset::CleanRebass);
        assert!(cfg.audio_dsp_dynamic_bass_db >= 7.0);
        cfg.bind_and_apply_device_profile(Some("usb_logi"), "logitech_pro_x_rebass");
        cfg.audio_dsp_stereo_width = 2.10;
        cfg.save_active_profile_tuning(Some("usb_logi"), "logitech_pro_x_rebass");
        assert!(cfg.has_saved_profile_override("logitech_pro_x_rebass"));
        cfg.revert_profile_tuning("logitech_pro_x_rebass", true);
        assert!(!cfg.has_saved_profile_override("logitech_pro_x_rebass"));
    }

    #[test]
    fn custom_shortcuts_and_lock_screen_mode_round_trip() {
        let mut cfg = Config::default();
        assert_eq!(cfg.lock_screen_mode, LockScreenMode::LightDm);
        assert!(!SHORTCUT_CATALOG.is_empty());
        assert_eq!(cfg.effective_shortcut("lock_screen").as_deref(), Some("Win+L"));

        let custom = format_shortcut_combo(true, true, false, false, "l");
        assert_eq!(custom, "Ctrl+Alt+L");
        cfg.set_custom_shortcut("lock_screen", Some(&custom));
        assert!(cfg.is_shortcut_customized("lock_screen"));
        assert_eq!(cfg.effective_shortcut("lock_screen").as_deref(), Some("Ctrl+Alt+L"));

        cfg.set_custom_shortcut("lock_screen", None);
        assert!(!cfg.is_shortcut_customized("lock_screen"));
        assert_eq!(cfg.effective_shortcut("lock_screen").as_deref(), Some("Win+L"));
    }
}
