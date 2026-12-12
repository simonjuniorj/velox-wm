use std::time::{Instant, SystemTime, UNIX_EPOCH};

use drm_fourcc::DrmFourcc;
use smithay::{
    backend::renderer::{
        element::{
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            Kind,
        },
        gles::GlesRenderer,
    },
    utils::{Logical, Point, Rectangle, Transform},
};

use crate::{
    apps::{load_app_icon_rgba, AppCategory, DesktopApp},
    config::{
        quick_tile_label, recommend_layout_mode, Config, DisplayTelemetry, LayoutAdvice,
        LayoutMode, MultiMonitorTaskbarMode, PanelPosition, ShelfStyle, TaskbarAppAlignment,
        TaskbarAppTileStyle, TaskbarExpansionMode, VrrMode, WindowTelemetrySummary,
        ACCENT_PRESETS, WALLPAPER_PRESETS,
    },
    font::{fill_circle, fill_rounded_rect, stroke_rounded_rect, UiPainter},
    grabs::SnapZone,
    notifications::{
        format_relative_time, normalize_app_key, unix_now_secs as notif_unix_now,
        NotificationItem, NotificationSnapshot, NotificationUrgency,
        SuggestedActionKind, ORGANIZER_SILENCEABLE_CATEGORIES,
    },
    system_ctrl::SystemSnapshot,
    updates::{zeroize_string, UpdateStatus},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextSubmenu {
    None,
    Apps,
    Layout,
    WindowSnap,
    WindowWorkspace,
    AppCategory,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextTarget {
    Desktop,
    TaskbarWindow(usize),
    TaskbarPanel { tile_id: Option<String> },
    Terminal,
    LibraryApp(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivePopup {
    None,
    StartMenu,
    AudioMixer,
    Brightness,
    NetworkBt,
    Bluetooth,
    MediaPlayer,
    QuickSettings,
    ActiveApps,
    CalendarClock,
    TaskView,
    ControlCenter,
    PowerMenu,
    Notifications,
    AltTab,
    DisplayConfirm,
    ReloadConfirm {
        reason: String,
    },
    UpdateAvailable,
    UnresponsiveApp,
    ContextMenu {
        target: ContextTarget,
        pos: (i32, i32),
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresponsiveAppInfo {
    pub win_id: u64,
    pub title: String,
    pub app_id: String,
    pub pid: Option<u32>,
    pub frozen_secs: u64,
    pub is_fullscreen_game: bool,
    pub output_name: String,
}

#[derive(Debug, Clone)]
pub struct DisplayConfirmState {
    pub pending_hz: u32,
    pub prev_hz: u32,
    pub prev_vrr: VrrMode,
    pub verify_deadline: Option<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    Windows,
    Audio,
    DisplayPower,
    StartupApps,
    SystemKeys,
}

impl SettingsTab {
    pub const ALL: &'static [SettingsTab] = &[
        SettingsTab::Appearance,
        SettingsTab::Windows,
        SettingsTab::Audio,
        SettingsTab::DisplayPower,
        SettingsTab::StartupApps,
        SettingsTab::SystemKeys,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Windows => "Windows & Snap",
            Self::Audio => "Audio & Routing",
            Self::DisplayPower => "Display & Net",
            Self::StartupApps => "Startup & Apps",
            Self::SystemKeys => "Shortcuts & Disk",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SliderTarget {
    MasterSink { name: String },
    MasterSource { name: String },
    Stream { is_input: bool, index: u32 },
    Brightness,
    PanelOpacity,
    CornerRadius,
    GapPx,
    MasterRatio,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BtCodecSwitchPrompt {
    pub mac: String,
    pub device_name: String,
    pub from_codec: String,
    pub from_is_hfp: bool,
    pub target_profile_id: String,
    pub target_codec_label: String,
    pub target_quality_tier: String,
    pub target_is_hfp: bool,
    pub impact_lines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifDrawerTab {
    All,
    Priority,
    Snoozed,
    History,
    Apps,
}

impl NotifDrawerTab {
    pub const ALL: &'static [Self] = &[
        Self::All,
        Self::Priority,
        Self::Snoozed,
        Self::History,
        Self::Apps,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Inbox",
            Self::Priority => "Priority",
            Self::Snoozed => "Snoozed",
            Self::History => "History",
            Self::Apps => "Apps",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiAction {
    ToggleStartMenu,
    ToggleAudioMixer,
    ToggleBrightnessPopup,
    ToggleNetworkPopup,
    ToggleBluetoothPopup,
    ToggleMediaPopup,
    MediaPlayPause,
    MediaNext,
    MediaPrev,
    MediaCyclePlayer,
    ToggleTaskbarEditMode,
    CycleTaskbarAppAlignment,
    ToggleTaskbarExpansionMode,
    ToggleTaskbarAppTileStyle,
    CycleMultiMonitorTaskbarMode,
    ToggleTaskbarPerMonitorWindows,
    ToggleTaskbarSingleTray,
    ToggleTaskbarDynamicWidth,
    ToggleAltTabMonitorScope,
    BeginTaskbarTileDrag(String),
    ToggleQuickSettings,
    ToggleCalendar,
    CalendarStepMonth(i32),
    CalendarResetToday,
    FocusTimerToggle,
    FocusTimerReset(u32),
    ToggleTaskView,
    LaunchSystemSettings,
    ToggleActiveApps,
    ToggleSettings,
    OpenSettingsTab(SettingsTab),
    TogglePowerMenu,
    OpenContextMenu { target: ContextTarget, pos: (i32, i32) },
    ToggleContextSubmenu(ContextSubmenu),
    ClosePopup,
    SwitchWorkspace(usize),
    ExpandWorkspaceSlot,
    CloseWorkspace(usize),
    FocusWindow(usize),
    MinimizeWindow(usize),
    ToggleMaximizeWindow(usize),
    ShowDesktop,
    CloseWindow(usize),
    OpenNewInstanceWindow(usize),
    TerminalCopyPrimary,
    TerminalPasteClipboard,
    TerminalPasteSelection,
    OpenNewTerminalForFocused,
    CloseFocusedTerminal,
    SnapWindow(usize, SnapZone),
    ToggleFloatWindow(usize),
    ToggleAlwaysOnTopWindow(usize),
    ToggleFullscreenWindow(usize),
    MoveWindowNextWs(usize),
    ToggleMaximizeGlobal { ws: usize, idx_in_ws: usize },
    SnapGlobal { ws: usize, idx_in_ws: usize, zone: SnapZone },
    MinimizeGlobal { ws: usize, idx_in_ws: usize },
    CloseGlobal { ws: usize, idx_in_ws: usize },
    MoveNextWsGlobal { ws: usize, idx_in_ws: usize },
    SelectAltTab(usize),
    CycleLayoutMode,
    SetLayoutMode(LayoutMode),
    SelectCategory(AppCategory),
    SelectCustomCategory(String),
    SearchInAllCategories,
    RestorePreviousCategory,
    ClearSearch,
    LaunchApp(usize),
    LaunchQuickTerminal,
    LaunchQuickFiles,
    LaunchQuickBrowser,
    RescanApps,
    SetAccent(String),
    SetWallpaperPreset(String),
    CycleWallpaperPreset,
    ToggleCustomWallpaper,
    TogglePanelPosition,
    ToggleShelfStyle,
    AdjustPanelHeight(i32),
    AdjustBorderWidth(i32),
    ToggleEdgeSnap,
    ToggleWindowsShortcuts,
    ToggleShowSystemProcesses,
    CycleRefreshHz,
    ConfirmDisplayChange,
    KeepDisplayChange,
    CancelRevertDisplayChange,
    CycleVrrMode,
    ToggleVideoBatterySaver,
    ToggleLowLatencyMode,
    CycleIdleRefreshHz,
    ToggleBatterySaverModeset,
    ToggleDimUnfocused,
    CycleDynamicBrightnessMode,
    ToggleVaBurnInGuard,
    ToggleDynamicBacklightSync,
    ToggleFreezeHidden,
    CleanRamCacheNow { deep_kernel: bool },
    MoveWindowNextMonitor,
    ToggleNotifications,
    ToggleDnd,
    SelectNotifTab(NotifDrawerTab),
    ToggleOrganizerExpanded,
    ToggleOrganizerSilenceCategory(String),
    ClearNotificationHistory,
    DismissNotification(u32),
    SnoozeNotification { id: u32, secs: u64 },
    UnsnoozeNotification(u32),
    TogglePriorityConversation(String),
    OpenInlineReply(u32),
    SendNotificationReply { id: u32, text: String },
    RunSuggestedAction { id: u32, kind: SuggestedActionKind, payload: String },
    ToggleAppNotifDisabled(String),
    ToggleAppNotifSilent(String),
    ClearNotifications,
    InvokeNotificationAction { id: u32, key: String },
    ToggleNotifExpanded(u32),
    SelectNotifOption { notif_id: u32, key: String },
    ApplyBluetoothAudioMode { mac: String, name: String, mode: String },
    PromptBluetoothCodecSwitch(BtCodecSwitchPrompt),
    ConfirmBluetoothCodecSwitch,
    CancelBluetoothCodecSwitch,
    RespondBluetoothPairing { prompt_id: u64, accepted: bool, input: Option<String> },
    CheckUpdatesNow,
    UpdateDownloadInstall,
    UpdateDownloadOnly,
    UpdateNotNow,
    AcceptMultitaskSuggestion,
    DismissMultitaskSuggestion,
    KillUnresponsiveApp,
    WaitUnresponsiveApp,
    PromptReloadConfirm(String),
    CancelReloadConfirm,
    SeamlessReloadWm,
    ToggleGamePointerLock,
    ToggleMouseAccel,
    ToggleMouseRawInput,
    ToggleMouseAntiJump,
    ToggleFullscreenTaskbarLock,
    ToggleFocusFollowsMouse,
    ToggleAnimations,
    CycleAnimationSpeed,
    ToggleAutoRouteAudioRoles,
    LaunchAudioStudioSettings,
    ToggleAutoLaunchTerminal,
    CycleTerminalApp,
    CycleBrowserApp,
    CycleFilesApp,
    SaveConfigNow,
    ResetConfig,
    ReloadConfig,
    QuitSession,
    LockScreen,
    SystemSuspend,
    SystemReboot,
    SystemPoweroff,
    ToggleSinkMute(String),
    SetDefaultSink(String),
    ToggleSourceMute(String),
    SetDefaultSource(String),
    ToggleStreamMute { is_input: bool, index: u32 },
    CycleStreamDevice { is_input: bool, index: u32 },
    CycleRoleRouting { is_comms: bool },
    CycleInputRoleRouting { is_comms: bool },
    AdjustBrightness(i32),
    AdjustDefaultVol(i32),
    SetPowerProfile(String),
    ToggleWifi,
    ScanWifi,
    SelectWifiNetwork(String),
    SubmitWifiPassword,
    CancelWifiPassword,
    DisconnectWifi(String),
    ForgetWifi(String),
    ToggleBluetooth,
    ScanBluetooth,
    ConnectBluetooth(String),
    DisconnectBluetooth(String),
    ForgetBluetooth(String),
    OpenBluetoothManager,
    OpenNetworkEditor,
    KillBgProcess { pids: Vec<u32>, force: bool },
    RefreshSystem,
    EditLibraryAppInSettings(usize),
    SetLibraryAppCategory(usize, AppCategory),
    ToggleLibraryAppTerminal(usize),
    CycleLibraryAppGameOverride(usize),
    ToggleLibraryAppHidden(usize),
    ToggleQuickTileCustomize,
    OpenQuickTileCustomizer,
    MoveTaskbarQuickTile(String, isize),
    ToggleTaskbarQuickTileVisible(String),
    MoveQuickPanelTile(String, isize),
    ResetTaskbarQuickTiles,
    ToggleMinimalViewWindow(usize),
    StartSliderDrag {
        target: SliderTarget,
        rect: Rectangle<i32, Logical>,
        min: i32,
        max: i32,
    },
}

#[derive(Debug, Clone)]
pub struct HitRegion {
    pub rect: Rectangle<i32, Logical>,
    pub action: UiAction,
    pub right_action: Option<UiAction>,
    pub scroll_action: Option<(UiAction, UiAction)>,
    pub id: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskWindowInfo {
    pub title: String,
    pub focused: bool,
    pub floating: bool,
    pub always_on_top: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub is_terminal: bool,
    pub minimal_view: bool,
    pub app_id: String,
    pub icon_name: String,
    pub ws_index: usize,
    pub output_name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlobalWindowInfo {
    pub workspace: usize,
    pub index_in_ws: usize,
    pub title: String,
    pub focused: bool,
    pub floating: bool,
    pub always_on_top: bool,
    pub minimized: bool,
    pub maximized: bool,
    pub is_terminal: bool,
    pub minimal_view: bool,
    pub output_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultitaskSuggestion {
    pub primary_id: u64,
    pub companion_id: u64,
    pub primary_title: String,
    pub companion_title: String,
    pub primary_zone: SnapZone,
    pub companion_zone: SnapZone,
    pub primary_rect: Rectangle<i32, Logical>,
    pub companion_rect: Rectangle<i32, Logical>,
    pub primary_is_video: bool,
    pub companion_is_video: bool,
    pub output_name: String,
    pub output_geo: Rectangle<i32, Logical>,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelSpanRole {
    Full,
    AppsOnlyLeft,
    SpanLeft,
    SpanMiddle,
    SpanRight,
}

impl Default for PanelSpanRole {
    fn default() -> Self {
        Self::Full
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct PanelAnchors {
    start: i32,
    taskview: i32,
    media: i32,
    vol: i32,
    bri: i32,
    net: i32,
    bt: i32,
    control: i32,
    active: i32,
    notif: i32,
    clock: i32,
    power: i32,
}

#[derive(Default)]
struct PanelSurfaceCache {
    pixels: Vec<u8>,
    buffer: Option<MemoryRenderBuffer>,
    buf_size: (i32, i32),
    rect: Rectangle<i32, Logical>,
    hits: Vec<HitRegion>,
    tile_slots: Vec<(String, Rectangle<i32, Logical>)>,
    app_tile_slots: Vec<(usize, Rectangle<i32, Logical>)>,
    signature: String,
    visible: bool,
    anchors: PanelAnchors,
    tile_hover_anim: std::collections::BTreeMap<String, f32>,
    app_tile_anim: std::collections::BTreeMap<usize, f32>,
    app_focus_mask: Vec<(usize, bool)>,
    panel_width_cur: f32,
    panel_width_target: f32,
    visual_panel_pos: Option<PanelPosition>,
    shelf_pos_target: Option<PanelPosition>,
    shelf_pos_anim: Option<f32>,
    shelf_fs_anim: Option<f32>,
    shelf_fs_target: bool,
}

struct ActiveSliderDrag {
    target: SliderTarget,
    rect: Rectangle<i32, Logical>,
    min: i32,
    max: i32,
}

pub struct ShellUi {
    painter: UiPainter,
    pub active_popup: ActivePopup,
    pub settings_tab: SettingsTab,
    pub search_query: String,
    pub selected_category: AppCategory,
    pub selected_custom_category: Option<String>,
    pub auto_switched_from_category: Option<(AppCategory, Option<String>)>,
    pub app_scroll: usize,
    pub selected_app_row: usize,
    pub alt_tab_index: usize,
    pub save_feedback_until_epoch: u64,
    pub context_submenu: ContextSubmenu,
    pub customize_quick_tiles: bool,
    pub taskbar_edit_mode: bool,
    pub dragging_taskbar_tile: Option<String>,
    pub dragging_taskbar_hover_idx: Option<usize>,
    pub taskbar_tile_slots: Vec<(String, Rectangle<i32, Logical>)>,
    pub calendar_month_offset: i32,
    pub focus_timer_running: bool,
    pub focus_timer_remaining_secs: u64,
    focus_timer_last_sec: u64,
    pub display_telemetry: DisplayTelemetry,
    pub display_confirm: Option<DisplayConfirmState>,
    hovered_hit_id: Option<usize>,
    hovered_panel_key: Option<String>,
    hovered_anim_key: Option<String>,
    tile_hover_anim: std::collections::BTreeMap<String, f32>,
    hovered_app_ws_idx: Option<usize>,
    app_tile_anim: std::collections::BTreeMap<usize, f32>,
    app_focus_mask: Vec<(usize, bool)>,
    pending_app_drag: Option<(usize, Point<f64, Logical>)>,
    pub dragging_app_ws_idx: Option<usize>,
    dragging_panel_key: Option<String>,
    pub dragging_app_hover_idx: Option<usize>,
    pub app_tile_slots: Vec<(usize, Rectangle<i32, Logical>)>,
    pub dynamic_classic_active: bool,
    pub visible_workspace_count: usize,
    pub has_new_apps_dot: bool,
    pub newly_installed_app_ids: std::collections::HashSet<String>,

    popup_anim: f32,
    active_drag: Option<ActiveSliderDrag>,

    anchor_start: i32,
    anchor_taskview: i32,
    anchor_media: i32,
    anchor_vol: i32,
    anchor_bri: i32,
    anchor_net: i32,
    anchor_bt: i32,
    anchor_control: i32,
    anchor_active: i32,
    anchor_notif: i32,
    anchor_clock: i32,
    anchor_power: i32,
    pub notif_scroll: usize,
    pub notif_tab: NotifDrawerTab,
    pub notif_organizer_expanded: bool,
    pub notif_reply_target: Option<u32>,
    pub notif_reply_draft: String,
    pub expanded_notifs: std::collections::HashSet<u32>,
    pub wifi_scroll: usize,
    pub bt_scroll: usize,
    pub bt_pin_draft: String,
    pub bt_codec_prompt: Option<BtCodecSwitchPrompt>,
    pub reload_report: Option<crate::updates::ReloadPreflightReport>,
    pub unresponsive_app: Option<UnresponsiveAppInfo>,
    pub wifi_password_target: Option<String>,
    pub wifi_password_draft: String,

    panel_pixels: Vec<u8>,
    panel_buffer: Option<MemoryRenderBuffer>,
    panel_buf_size: (i32, i32),
    panel_rect: Rectangle<i32, Logical>,
    panel_hits: Vec<HitRegion>,
    panel_signature: String,
    panel_width_cur: f32,
    panel_width_target: f32,
    visual_panel_pos: Option<PanelPosition>,
    shelf_pos_target: Option<PanelPosition>,
    shelf_pos_anim: Option<f32>,
    shelf_fs_anim: Option<f32>,
    shelf_fs_target: bool,
    fs_scrim_anim: std::collections::BTreeMap<String, f32>,
    fs_scrim_target: std::collections::BTreeMap<String, bool>,
    pub shelf_visible: bool,
    pub panel_idle_dim_alpha: f32,
    extra_panels: std::collections::BTreeMap<String, PanelSurfaceCache>,
    pub active_alt_tab_output_name: String,
    pub last_popup_panel_geo: Option<Rectangle<i32, Logical>>,

    popup_pixels: Vec<u8>,
    popup_buffer: Option<MemoryRenderBuffer>,
    popup_buf_size: (i32, i32),
    popup_rect: Rectangle<i32, Logical>,
    popup_hits: Vec<HitRegion>,
    popup_signature: String,

    toast_pixels: Vec<u8>,
    toast_buffer: Option<MemoryRenderBuffer>,
    toast_buf_size: (i32, i32),
    toast_rect: Rectangle<i32, Logical>,
    toast_hits: Vec<HitRegion>,
    toast_signature: String,

    pub multitask_suggestion: Option<MultitaskSuggestion>,
    pub multitask_card_hovered: bool,
    multitask_pixels: Vec<u8>,
    multitask_buffer: Option<MemoryRenderBuffer>,
    multitask_buf_size: (i32, i32),
    multitask_rect: Rectangle<i32, Logical>,
    multitask_hits: Vec<HitRegion>,
    multitask_signature: String,

    saver_overlay_pixels: Vec<u8>,
    saver_overlay_buffer: Option<MemoryRenderBuffer>,
    saver_overlay_buf_size: (i32, i32),
    saver_overlay_rect: Rectangle<i32, Logical>,
    saver_overlay_signature: String,

    lock_pixels: Vec<u8>,
    lock_buffer: Option<MemoryRenderBuffer>,
    lock_buf_size: (i32, i32),
    lock_signature: String,

    cached_clock_sec: u64,
    cached_clock: (String, String, String),
    cached_uptime: String,
}

fn effective_bt_device_list(sys: &SystemSnapshot) -> Vec<crate::system_ctrl::BluetoothDevice> {
    if !sys.bt_devices.is_empty() {
        sys.bt_devices.clone()
    } else {
        sys.bt_audio_devices
            .iter()
            .map(|a| crate::system_ctrl::BluetoothDevice {
                mac: a.mac.clone(),
                name: a.name.clone(),
                paired: true,
                connected: true,
                has_audio: a.has_audio,
                has_mic: a.has_mic,
                ..Default::default()
            })
            .collect()
    }
}

fn bt_popup_codec_prompt_active(
    prompt: Option<&BtCodecSwitchPrompt>,
    sys: &SystemSnapshot,
) -> bool {
    sys.bluetooth_on
        && prompt.is_some_and(|p| {
            sys.bt_audio_devices
                .iter()
                .any(|a| a.mac.eq_ignore_ascii_case(&p.mac))
        })
}

fn bt_device_card_layout(
    dev: &crate::system_ctrl::BluetoothDevice,
    audio_dev: Option<&crate::system_ctrl::BluetoothAudioDevice>,
) -> (i32, usize) {
    let parts_h = if dev.battery_parts.len() > 1 { 26 } else { 0 };
    let show_audio = dev.connected && audio_dev.is_some_and(|a| a.has_audio || a.has_mic);
    let codec_count = if show_audio {
        audio_dev.map(|a| a.available_codecs.len()).unwrap_or(0)
    } else {
        0
    };
    let codec_rows = if codec_count > 0 {
        ((codec_count + 3) / 4).min(3)
    } else {
        0
    };
    let audio_h = if show_audio {
        32 + if codec_rows > 0 {
            20 + codec_rows as i32 * 26
        } else {
            0
        }
    } else {
        0
    };
    (46 + parts_h + audio_h, codec_rows)
}

fn bt_battery_color(pct: u8, charging: bool) -> [u8; 4] {
    if charging {
        [96, 210, 255, 255]
    } else if pct >= 50 {
        [72, 226, 152, 255]
    } else if pct >= 20 {
        [244, 196, 76, 255]
    } else {
        [244, 92, 108, 255]
    }
}

impl ShellUi {
    pub fn new() -> Self {
        Self {
            painter: UiPainter::new(),
            active_popup: ActivePopup::None,
            settings_tab: SettingsTab::Appearance,
            search_query: String::new(),
            selected_category: AppCategory::All,
            selected_custom_category: None,
            auto_switched_from_category: None,
            app_scroll: 0,
            selected_app_row: 0,
            alt_tab_index: 0,
            save_feedback_until_epoch: 0,
            context_submenu: ContextSubmenu::None,
            customize_quick_tiles: false,
            taskbar_edit_mode: false,
            dragging_taskbar_tile: None,
            dragging_taskbar_hover_idx: None,
            taskbar_tile_slots: Vec::new(),
            calendar_month_offset: 0,
            focus_timer_running: false,
            focus_timer_remaining_secs: 25 * 60,
            focus_timer_last_sec: 0,
            display_telemetry: DisplayTelemetry::default(),
            display_confirm: None,
            hovered_hit_id: None,
            hovered_panel_key: None,
            hovered_anim_key: None,
            tile_hover_anim: std::collections::BTreeMap::new(),
            hovered_app_ws_idx: None,
            app_tile_anim: std::collections::BTreeMap::new(),
            app_focus_mask: Vec::new(),
            pending_app_drag: None,
            dragging_app_ws_idx: None,
            dragging_panel_key: None,
            dragging_app_hover_idx: None,
            app_tile_slots: Vec::new(),
            dynamic_classic_active: false,
            visible_workspace_count: 5,
            has_new_apps_dot: false,
            newly_installed_app_ids: std::collections::HashSet::new(),
            popup_anim: 0.0,
            active_drag: None,
            anchor_start: 54,
            anchor_taskview: 132,
            anchor_media: 910,
            anchor_vol: 980,
            anchor_bri: 1050,
            anchor_net: 1120,
            anchor_bt: 1150,
            anchor_control: 1180,
            anchor_active: 1240,
            anchor_notif: 1295,
            anchor_clock: 1340,
            anchor_power: 1410,
            notif_scroll: 0,
            notif_tab: NotifDrawerTab::All,
            notif_organizer_expanded: false,
            notif_reply_target: None,
            notif_reply_draft: String::new(),
            expanded_notifs: std::collections::HashSet::new(),
            wifi_scroll: 0,
            bt_scroll: 0,
            bt_pin_draft: String::new(),
            bt_codec_prompt: None,
            reload_report: None,
            unresponsive_app: None,
            wifi_password_target: None,
            wifi_password_draft: String::new(),
            panel_pixels: Vec::new(),
            panel_buffer: None,
            panel_buf_size: (0, 0),
            panel_rect: Rectangle::default(),
            panel_hits: Vec::new(),
            panel_signature: String::new(),
            panel_width_cur: 0.0,
            panel_width_target: 0.0,
            visual_panel_pos: None,
            shelf_pos_target: None,
            shelf_pos_anim: None,
            shelf_fs_anim: None,
            shelf_fs_target: true,
            fs_scrim_anim: std::collections::BTreeMap::new(),
            fs_scrim_target: std::collections::BTreeMap::new(),
            shelf_visible: true,
            panel_idle_dim_alpha: 0.0,
            extra_panels: std::collections::BTreeMap::new(),
            active_alt_tab_output_name: String::new(),
            last_popup_panel_geo: None,
            popup_pixels: Vec::new(),
            popup_buffer: None,
            popup_buf_size: (0, 0),
            popup_rect: Rectangle::default(),
            popup_hits: Vec::new(),
            popup_signature: String::new(),
            toast_pixels: Vec::new(),
            toast_buffer: None,
            toast_buf_size: (0, 0),
            toast_rect: Rectangle::default(),
            toast_hits: Vec::new(),
            toast_signature: String::new(),
            multitask_suggestion: None,
            multitask_card_hovered: false,
            multitask_pixels: Vec::new(),
            multitask_buffer: None,
            multitask_buf_size: (0, 0),
            multitask_rect: Rectangle::default(),
            multitask_hits: Vec::new(),
            multitask_signature: String::new(),
            saver_overlay_pixels: Vec::new(),
            saver_overlay_buffer: None,
            saver_overlay_buf_size: (0, 0),
            saver_overlay_rect: Rectangle::default(),
            saver_overlay_signature: String::new(),
            lock_pixels: Vec::new(),
            lock_buffer: None,
            lock_buf_size: (0, 0),
            lock_signature: String::new(),
            cached_clock_sec: 0,
            cached_clock: ("00:00".to_string(), "Day".to_string(), "00:00:00".to_string()),
            cached_uptime: "0m".to_string(),
        }
    }

    pub fn notify_saved(&mut self) {
        self.save_feedback_until_epoch = unix_secs_now() + 3;
    }

    pub fn mark_apps_updated(&mut self, new_ids: &[String]) {
        for id in new_ids {
            self.newly_installed_app_ids.insert(id.clone());
        }
        if !new_ids.is_empty() && self.active_popup != ActivePopup::StartMenu {
            self.has_new_apps_dot = true;
        }
    }

    pub fn is_popup_open(&self) -> bool {
        self.active_popup != ActivePopup::None
    }

    pub fn is_alt_tab_open(&self) -> bool {
        self.active_popup == ActivePopup::AltTab
    }

    pub fn is_animating(&self) -> bool {
        let shelf_transitioning = |vis_pos: Option<PanelPosition>,
                                   pos_tgt: Option<PanelPosition>,
                                   pos_anim: Option<f32>,
                                   fs_anim: Option<f32>,
                                   fs_tgt: bool| {
            let pos_busy = pos_anim.is_some_and(|a| a < 0.998)
                || matches!((vis_pos, pos_tgt), (Some(v), Some(t)) if v != t);
            let fs_busy = fs_anim.is_some_and(|a| {
                (a - if fs_tgt { 1.0 } else { 0.0 }).abs() > 0.002
            });
            pos_busy || fs_busy
        };
        let extra_animating = self.extra_panels.values().any(|ep| {
            let panel_busy = shelf_transitioning(
                ep.visual_panel_pos,
                ep.shelf_pos_target,
                ep.shelf_pos_anim,
                ep.shelf_fs_anim,
                ep.shelf_fs_target,
            );
            panel_busy
                || (ep.visible
                    && (ep.tile_hover_anim.values().any(|&v| v > 0.002 && v < 0.998)
                        || ep.app_tile_anim.values().any(|&v| v > 0.002 && v < 0.998)
                        || (ep.panel_width_target > 1.0
                            && (ep.panel_width_cur - ep.panel_width_target).abs() > 0.6)))
        });
        let primary_shelf_busy = shelf_transitioning(
            self.visual_panel_pos,
            self.shelf_pos_target,
            self.shelf_pos_anim,
            self.shelf_fs_anim,
            self.shelf_fs_target,
        );
        let scrim_busy = self.fs_scrim_anim.iter().any(|(k, &v)| {
            let tgt = if self.fs_scrim_target.get(k).copied().unwrap_or(false) {
                1.0
            } else {
                0.0
            };
            (v - tgt).abs() > 0.002
        });
        (self.active_popup != ActivePopup::None && self.popup_anim < 0.999)
            || self
                .tile_hover_anim
                .values()
                .any(|&v| v > 0.002 && v < 0.998)
            || self
                .app_tile_anim
                .values()
                .any(|&v| v > 0.002 && v < 0.998)
            || (self.panel_width_target > 1.0
                && (self.panel_width_cur - self.panel_width_target).abs() > 0.6)
            || primary_shelf_busy
            || scrim_busy
            || extra_animating
    }

    fn ws_anim_key(ws: usize) -> Option<&'static str> {
        match ws {
            0 => Some("ws_0"),
            1 => Some("ws_1"),
            2 => Some("ws_2"),
            3 => Some("ws_3"),
            4 => Some("ws_4"),
            5 => Some("ws_5"),
            6 => Some("ws_6"),
            7 => Some("ws_7"),
            8 => Some("ws_8"),
            _ => None,
        }
    }

    fn action_anim_key(action: &UiAction) -> Option<&'static str> {
        match action {
            UiAction::SwitchWorkspace(ws) | UiAction::CloseWorkspace(ws) => Self::ws_anim_key(*ws),
            UiAction::ToggleAudioMixer => Some("vol"),
            UiAction::ToggleBrightnessPopup => Some("bright"),
            UiAction::ToggleNetworkPopup => Some("wifi"),
            UiAction::ToggleBluetoothPopup => Some("bluetooth"),
            UiAction::ToggleQuickSettings => Some("control"),
            UiAction::ToggleMediaPopup => Some("media"),
            UiAction::ToggleActiveApps => Some("bg_processes"),
            UiAction::ToggleNotifications => Some("notif"),
            UiAction::CycleLayoutMode => Some("float"),
            UiAction::TogglePowerMenu => Some("power"),
            UiAction::BeginTaskbarTileDrag(id) => match id.as_str() {
                "vol" => Some("vol"),
                "bright" => Some("bright"),
                "wifi" => Some("wifi"),
                "bluetooth" => Some("bluetooth"),
                "control" => Some("control"),
                "media" => Some("media"),
                "bg_processes" => Some("bg_processes"),
                "notif" => Some("notif"),
                "float" => Some("float"),
                _ => None,
            },
            _ => None,
        }
    }

    fn step_panel_tile_animations(
        panel_hovered_anim_key: Option<&str>,
        panel_hovered_app_ws_idx: Option<usize>,
        panel_dragging_app_ws_idx: Option<usize>,
        active_on_this_panel: bool,
        active_popup: &ActivePopup,
        app_focus_mask: &[(usize, bool)],
        tile_hover_anim: &mut std::collections::BTreeMap<String, f32>,
        app_tile_anim: &mut std::collections::BTreeMap<usize, f32>,
        panel_width_cur: &mut f32,
        panel_width_target: f32,
        dt_secs: f32,
        config: &Config,
    ) {
        const KEYS: &[&str] = &[
            "notif",
            "bg_processes",
            "control",
            "bluetooth",
            "wifi",
            "bright",
            "vol",
            "media",
            "float",
            "power",
        ];
        let dyn_expand = config.taskbar_expansion_mode == TaskbarExpansionMode::DynamicInline;
        let active_key: Option<&'static str> = if !active_on_this_panel {
            None
        } else {
            match active_popup {
                ActivePopup::Notifications if dyn_expand => Some("notif"),
                ActivePopup::ActiveApps if dyn_expand => Some("bg_processes"),
                ActivePopup::QuickSettings | ActivePopup::ControlCenter if dyn_expand => Some("control"),
                ActivePopup::Bluetooth if dyn_expand => Some("bluetooth"),
                ActivePopup::NetworkBt if dyn_expand => Some("wifi"),
                ActivePopup::Brightness if dyn_expand => Some("bright"),
                ActivePopup::AudioMixer if dyn_expand => Some("vol"),
                ActivePopup::MediaPlayer if dyn_expand => Some("media"),
                _ => None,
            }
        };
        let speed_factor = (0.28 / config.animation_speed.clamp(0.10, 0.65)).clamp(0.45, 2.2);
        let step = if config.animations_enabled {
            (dt_secs * 15.0 * speed_factor).clamp(0.05, 0.50)
        } else {
            1.0
        };
        const WS_KEYS: &[&str] = &[
            "ws_0", "ws_1", "ws_2", "ws_3", "ws_4", "ws_5", "ws_6", "ws_7", "ws_8",
        ];
        let initial_ws = config.effective_initial_visible_workspaces();
        for &k in KEYS {
            let target = if panel_hovered_anim_key == Some(k) || active_key == Some(k) {
                1.0f32
            } else {
                0.0f32
            };
            let entry = tile_hover_anim.entry(k.to_string()).or_insert(0.0);
            if (*entry - target).abs() <= 0.015 || !config.animations_enabled {
                *entry = target;
            } else {
                *entry = (*entry + (target - *entry) * step).clamp(0.0, 1.0);
            }
        }
        for (ws_idx, &k) in WS_KEYS.iter().enumerate() {
            let target = if ws_idx >= initial_ws && panel_hovered_anim_key == Some(k) {
                1.0f32
            } else {
                0.0f32
            };
            let entry = tile_hover_anim.entry(k.to_string()).or_insert(0.0);
            if (*entry - target).abs() <= 0.015 || !config.animations_enabled {
                *entry = target;
            } else {
                *entry = (*entry + (target - *entry) * step).clamp(0.0, 1.0);
            }
        }

        let compact_apps = config.taskbar_app_tile_style == TaskbarAppTileStyle::CompactSmart;
        let mut app_keys: Vec<usize> = app_focus_mask.iter().map(|(i, _)| *i).collect();
        for &k in app_tile_anim.keys() {
            if !app_keys.contains(&k) {
                app_keys.push(k);
            }
        }
        if let Some(h) = panel_hovered_app_ws_idx {
            if !app_keys.contains(&h) {
                app_keys.push(h);
            }
        }
        if let Some(d) = panel_dragging_app_ws_idx {
            if !app_keys.contains(&d) {
                app_keys.push(d);
            }
        }
        for k in app_keys {
            let is_focused = app_focus_mask
                .iter()
                .find(|(idx, _)| *idx == k)
                .is_some_and(|(_, f)| *f);
            let target = if !compact_apps
                || is_focused
                || panel_hovered_app_ws_idx == Some(k)
                || panel_dragging_app_ws_idx == Some(k)
            {
                1.0f32
            } else {
                0.0f32
            };
            let entry = app_tile_anim
                .entry(k)
                .or_insert(if is_focused { 1.0 } else { 0.0 });
            if (*entry - target).abs() <= 0.015 || !config.animations_enabled {
                *entry = target;
            } else {
                *entry = (*entry + (target - *entry) * step).clamp(0.0, 1.0);
            }
        }
        app_tile_anim
            .retain(|k, v| *v > 0.002 || app_focus_mask.iter().any(|(idx, _)| idx == k));
        if panel_width_target > 1.0 {
            if *panel_width_cur <= 1.0
                || (*panel_width_cur - panel_width_target).abs() <= 0.6
                || !config.animations_enabled
            {
                *panel_width_cur = panel_width_target;
            } else {
                *panel_width_cur += (panel_width_target - *panel_width_cur) * step;
            }
        }
    }

    #[cfg(test)]
    fn popup_owner_panel_key(&self) -> Option<&str> {
        if self.active_popup == ActivePopup::None {
            return None;
        }
        if let Some(panel_geo) = self.last_popup_panel_geo {
            if let Some((k, _)) = self
                .extra_panels
                .iter()
                .find(|(_, ep)| ep.visible && panel_geo.contains(ep.rect.loc))
            {
                return Some(k.as_str());
            }
        }
        Some("")
    }

    fn step_panel_tile_animations_for_key(
        &mut self,
        panel_key: &str,
        active_on_this_panel: bool,
        dt_secs: f32,
        config: &Config,
    ) {
        let this_hovered = self.hovered_panel_key.as_deref() == Some(panel_key);
        let h_anim = if this_hovered {
            self.hovered_anim_key.as_deref()
        } else {
            None
        };
        let h_app = if this_hovered {
            self.hovered_app_ws_idx
        } else {
            None
        };
        let d_app = if self.dragging_panel_key.as_deref() == Some(panel_key) {
            self.dragging_app_ws_idx
        } else {
            None
        };
        Self::step_panel_tile_animations(
            h_anim,
            h_app,
            d_app,
            active_on_this_panel,
            &self.active_popup,
            &self.app_focus_mask,
            &mut self.tile_hover_anim,
            &mut self.app_tile_anim,
            &mut self.panel_width_cur,
            self.panel_width_target,
            dt_secs,
            config,
        );
    }

    #[cfg(test)]
    fn step_tile_animations(&mut self, dt_secs: f32, config: &Config) {
        let owner = self.popup_owner_panel_key().map(str::to_string);
        self.step_panel_tile_animations_for_key(
            "",
            owner.as_deref() == Some(""),
            dt_secs,
            config,
        );
        let extra_keys: Vec<String> = self
            .extra_panels
            .iter()
            .filter(|(_, ep)| ep.visible)
            .map(|(k, _)| k.clone())
            .collect();
        for key in extra_keys {
            if let Some(mut cache) = self.extra_panels.remove(&key) {
                self.swap_extra_panel_fields(&mut cache);
                self.step_panel_tile_animations_for_key(
                    &key,
                    owner.as_deref() == Some(key.as_str()),
                    dt_secs,
                    config,
                );
                self.swap_extra_panel_fields(&mut cache);
                self.extra_panels.insert(key, cache);
            }
        }
    }

    fn compact_animated_tile_width(
        painter: &mut UiPainter,
        tile_hover_anim: &std::collections::BTreeMap<String, f32>,
        tile_id: &str,
        icon: &str,
        detail: &str,
    ) -> (i32, i32, f32) {
        let icon_w = (painter.measure_text(icon, 13.5) + 16).clamp(32, 38);
        let anim_t = tile_hover_anim.get(tile_id).copied().unwrap_or(0.0);
        let u = 1.0 - anim_t.clamp(0.0, 1.0);
        let eased = 1.0 - u * u * u;
        let detail_w = if detail.is_empty() {
            0
        } else {
            painter.measure_text(detail, 11.5).clamp(18, 128)
        };
        let target_w = if detail_w > 0 {
            icon_w + detail_w + 8
        } else {
            icon_w
        };
        let tile_w = icon_w + (((target_w - icon_w) as f32) * eased).round() as i32;
        (icon_w, tile_w, eased)
    }

    fn draw_compact_animated_tile(
        painter: &mut UiPainter,
        tile_hover_anim: &std::collections::BTreeMap<String, f32>,
        buf: &mut [u8],
        pw: i32,
        ph: i32,
        right_x: &mut i32,
        cursor_x: i32,
        btn_y: i32,
        btn_h: i32,
        tile_id: &str,
        icon: &str,
        detail: &str,
        bg: [u8; 4],
        fg_icon: [u8; 4],
        fg_detail: [u8; 4],
        underline_ratio: Option<(f32, [u8; 4])>,
        badge_dot: Option<[u8; 4]>,
    ) -> Option<(i32, i32)> {
        let (icon_w, tile_w, eased) =
            Self::compact_animated_tile_width(painter, tile_hover_anim, tile_id, icon, detail);
        if *right_x - tile_w <= cursor_x + 38 {
            return None;
        }
        *right_x -= tile_w;
        let tx = *right_x;
        fill_rounded_rect(buf, pw, ph, tx, btn_y, tile_w, btn_h, 10, bg);

        if let Some((ratio, bar_col)) = underline_ratio {
            let track_w = (tile_w - 14).max(8);
            fill_rounded_rect(
                buf,
                pw,
                ph,
                tx + 7,
                btn_y + btn_h - 4,
                track_w,
                2,
                1,
                [40, 50, 74, 180],
            );
            let fill_w = ((track_w as f32) * ratio.clamp(0.0, 1.0)).round() as i32;
            if fill_w > 0 {
                fill_rounded_rect(buf, pw, ph, tx + 7, btn_y + btn_h - 4, fill_w, 2, 1, bar_col);
            }
        }

        let icon_glyph_w = painter.measure_text(icon, 13.5).max(12);
        let rest_icon_x = tx + ((icon_w - icon_glyph_w) / 2).max(4);
        let icon_x = if eased < 0.05 {
            tx + ((tile_w - icon_glyph_w) / 2).max(4)
        } else {
            rest_icon_x
        };
        painter.draw_text_monochrome(
            buf,
            pw,
            ph,
            icon_x,
            btn_y + (btn_h - 14) / 2,
            icon_glyph_w + 6,
            icon,
            13.5,
            fg_icon,
        );

        if eased > 0.14 && !detail.is_empty() {
            let fade = ((eased - 0.14) / 0.86).clamp(0.0, 1.0);
            let alpha = ((fg_detail[3] as f32) * fade).round().clamp(0.0, 255.0) as u8;
            let text_x = tx + icon_w - 2;
            let max_tw = (tx + tile_w - 7 - text_x).max(0);
            if max_tw > 6 && alpha > 12 {
                painter.draw_text_monochrome(
                    buf,
                    pw,
                    ph,
                    text_x,
                    btn_y + (btn_h - 12) / 2,
                    max_tw,
                    detail,
                    11.5,
                    [fg_detail[0], fg_detail[1], fg_detail[2], alpha],
                );
            }
        }

        if let Some(dot) = badge_dot {
            fill_circle(buf, pw, ph, tx + tile_w - 7, btn_y + 7, 3, dot);
        }
        Some((tx, tile_w))
    }

    pub fn is_dragging_slider(&self) -> bool {
        self.active_drag.is_some()
    }

    pub fn close_popup(&mut self) {
        let was_start = self.active_popup == ActivePopup::StartMenu;
        self.active_popup = ActivePopup::None;
        self.context_submenu = ContextSubmenu::None;
        self.customize_quick_tiles = false;
        self.active_drag = None;
        self.hovered_hit_id = None;
        self.hovered_panel_key = None;
        self.popup_anim = 0.0;
        if was_start {
            self.newly_installed_app_ids.clear();
        }
        self.wifi_password_target = None;
        zeroize_string(&mut self.wifi_password_draft);
        zeroize_string(&mut self.bt_pin_draft);
        self.bt_codec_prompt = None;
        self.release_popup_buffers();
    }

    pub fn release_popup_buffers(&mut self) {
        self.popup_pixels.clear();
        self.popup_pixels.shrink_to(0);
        self.popup_buffer = None;
        self.popup_buf_size = (0, 0);
        self.popup_signature.clear();
        self.popup_hits.clear();
    }

    pub fn release_lock_buffers(&mut self) {
        self.lock_pixels.clear();
        self.lock_pixels.shrink_to(0);
        self.lock_buffer = None;
        self.lock_buf_size = (0, 0);
        self.lock_signature.clear();
    }

    pub fn retain_extra_panel_outputs(&mut self, active_output_names: &[String]) {
        self.extra_panels
            .retain(|name, _| active_output_names.iter().any(|n| n == name));
        self.fs_scrim_anim
            .retain(|name, _| active_output_names.iter().any(|n| n == name));
        self.fs_scrim_target
            .retain(|name, _| active_output_names.iter().any(|n| n == name));
    }

    pub fn open_popup(&mut self, popup: ActivePopup) {
        if self.active_popup == popup && !matches!(popup, ActivePopup::ContextMenu { .. }) {
            self.close_popup();
        } else {
            let was_start = self.active_popup == ActivePopup::StartMenu;
            self.active_popup = popup.clone();
            self.context_submenu = ContextSubmenu::None;
            if !matches!(popup, ActivePopup::QuickSettings) {
                self.customize_quick_tiles = false;
            }
            self.active_drag = None;
            self.hovered_hit_id = None;
            self.hovered_panel_key = None;
            self.popup_anim = if matches!(popup, ActivePopup::AltTab | ActivePopup::TaskView) {
                0.70
            } else {
                0.10
            };
            if matches!(popup, ActivePopup::StartMenu) {
                self.has_new_apps_dot = false;
                self.search_query.clear();
                self.app_scroll = 0;
                self.selected_app_row = 0;
            } else if was_start {
                self.newly_installed_app_ids.clear();
            }
            if matches!(popup, ActivePopup::CalendarClock) {
                self.calendar_month_offset = 0;
            }
            if matches!(popup, ActivePopup::NetworkBt) {
                self.wifi_scroll = 0;
                self.wifi_password_target = None;
                zeroize_string(&mut self.wifi_password_draft);
            } else {
                self.wifi_password_target = None;
                zeroize_string(&mut self.wifi_password_draft);
            }
            if matches!(popup, ActivePopup::Bluetooth) {
                self.bt_scroll = 0;
                self.bt_codec_prompt = None;
            } else {
                zeroize_string(&mut self.bt_pin_draft);
                self.bt_codec_prompt = None;
            }
        }
    }

    pub fn open_context_menu(&mut self, target: ContextTarget, pos: (i32, i32)) {
        self.open_popup(ActivePopup::ContextMenu { target, pos });
    }

    pub fn toggle_context_submenu(&mut self, sub: ContextSubmenu) {
        self.context_submenu = if self.context_submenu == sub {
            ContextSubmenu::None
        } else {
            sub
        };
    }

    pub fn toggle_focus_timer(&mut self) {
        self.focus_timer_running = !self.focus_timer_running;
        self.focus_timer_last_sec = unix_secs_now();
    }

    pub fn reset_focus_timer(&mut self, mins: u32) {
        self.focus_timer_running = false;
        self.focus_timer_remaining_secs = (mins as u64).max(1) * 60;
        self.focus_timer_last_sec = unix_secs_now();
    }

    pub fn prompt_display_confirm(&mut self, pending_hz: u32, prev_hz: u32, prev_vrr: VrrMode) {
        self.display_confirm = Some(DisplayConfirmState {
            pending_hz,
            prev_hz,
            prev_vrr,
            verify_deadline: None,
        });
        self.active_popup = ActivePopup::DisplayConfirm;
        self.popup_anim = 0.85;
        self.hovered_hit_id = None;
    }

    pub fn confirm_and_apply_display_immediately(&mut self) -> Option<u32> {
        let state = self.display_confirm.take()?;
        self.close_popup();
        Some(state.pending_hz)
    }

    pub fn trim_caches(&mut self) {
        self.painter.trim_glyph_cache(512);
        if self.active_popup == ActivePopup::None {
            self.release_popup_buffers();
        }
        if self.toast_buffer.is_none() {
            self.toast_pixels.clear();
            self.toast_pixels.shrink_to(0);
            self.toast_signature.clear();
        }
        if self.saver_overlay_buffer.is_none() {
            self.saver_overlay_pixels.clear();
            self.saver_overlay_pixels.shrink_to(0);
            self.saver_overlay_signature.clear();
        }
        self.tile_hover_anim.retain(|_, v| *v > 0.001);
        self.app_tile_anim.retain(|_, v| *v > 0.001);
    }

    pub fn keep_display_confirm(&mut self) {
        self.display_confirm = None;
        self.close_popup();
    }

    pub fn revert_display_confirm(&mut self) -> Option<(u32, VrrMode)> {
        let state = self.display_confirm.take()?;
        let had_applied = state.verify_deadline.is_some();
        self.close_popup();
        if had_applied {
            Some((state.prev_hz, state.prev_vrr))
        } else {
            None
        }
    }

    pub fn tick_display_confirm_expired(&mut self) -> Option<(u32, VrrMode)> {
        let expired = self
            .display_confirm
            .as_ref()
            .and_then(|d| d.verify_deadline)
            .map(|dl| Instant::now() >= dl)
            .unwrap_or(false);
        if expired {
            return self.revert_display_confirm();
        }
        None
    }

    pub fn step_alt_tab(&mut self, total_windows: usize, forward: bool) {
        if total_windows == 0 {
            return;
        }
        if self.active_popup != ActivePopup::AltTab {
            self.active_popup = ActivePopup::AltTab;
            self.popup_anim = 0.7;
            self.alt_tab_index = if total_windows > 1 { 1 } else { 0 };
        } else if forward {
            self.alt_tab_index = (self.alt_tab_index + 1) % total_windows;
        } else {
            self.alt_tab_index = (self.alt_tab_index + total_windows - 1) % total_windows;
        }
    }

    pub fn toggle_start_menu(&mut self) {
        self.open_popup(ActivePopup::StartMenu);
    }

    pub fn toggle_audio_mixer(&mut self) {
        self.open_popup(ActivePopup::AudioMixer);
    }

    pub fn toggle_brightness_popup(&mut self) {
        self.open_popup(ActivePopup::Brightness);
    }

    pub fn toggle_network_popup(&mut self) {
        self.open_popup(ActivePopup::NetworkBt);
    }

    pub fn toggle_bluetooth_popup(&mut self) {
        self.open_popup(ActivePopup::Bluetooth);
    }

    pub fn toggle_media_popup(&mut self) {
        self.open_popup(ActivePopup::MediaPlayer);
    }

    pub fn begin_taskbar_tile_drag(&mut self, tile_id: String) {
        let idx = self
            .taskbar_tile_slots
            .iter()
            .position(|(id, _)| id == &tile_id);
        self.dragging_taskbar_tile = Some(tile_id);
        self.dragging_taskbar_hover_idx = idx;
    }

    pub fn is_dragging_taskbar_tile(&self) -> bool {
        self.dragging_taskbar_tile.is_some()
    }

    pub fn update_taskbar_tile_drag(&mut self, pos: Point<f64, Logical>) -> bool {
        let Some(_) = self.dragging_taskbar_tile else {
            return false;
        };
        if self.taskbar_tile_slots.is_empty() {
            return false;
        }
        let px = pos.x.round() as i32;
        let mut best_idx = 0usize;
        let mut best_dist = i32::MAX;
        for (idx, (_, rect)) in self.taskbar_tile_slots.iter().enumerate() {
            let center_x = rect.loc.x + rect.size.w / 2;
            let dist = (px - center_x).abs();
            if dist < best_dist {
                best_dist = dist;
                best_idx = idx;
            }
        }
        if self.dragging_taskbar_hover_idx != Some(best_idx) {
            self.dragging_taskbar_hover_idx = Some(best_idx);
            true
        } else {
            false
        }
    }

    pub fn end_taskbar_tile_drag(&mut self) -> Option<(String, usize)> {
        let tile = self.dragging_taskbar_tile.take()?;
        let target_idx = self.dragging_taskbar_hover_idx.take()?;
        let target_tile_id = self
            .taskbar_tile_slots
            .get(target_idx)
            .map(|(id, _)| id.clone());
        let _ = target_tile_id;
        Some((tile, target_idx))
    }

    pub fn begin_app_tile_press(&mut self, ws_idx: usize, pos: Point<f64, Logical>) {
        self.pending_app_drag = Some((ws_idx, pos));
        self.dragging_app_ws_idx = None;
        self.dragging_app_hover_idx = None;
        let p = pos.to_i32_round();
        let owner_key = if self.shelf_visible && self.panel_rect.contains(p) {
            Some(String::new())
        } else {
            self.extra_panels
                .iter()
                .find(|(_, ep)| ep.visible && ep.rect.contains(p))
                .map(|(k, _)| k.clone())
        };
        self.dragging_panel_key = owner_key.or_else(|| self.hovered_panel_key.clone());
    }

    pub fn is_handling_app_tile_press_or_drag(&self) -> bool {
        self.pending_app_drag.is_some() || self.dragging_app_ws_idx.is_some()
    }

    pub fn set_dragging_app_ws_idx(&mut self, ws_idx: usize) {
        self.dragging_app_ws_idx = Some(ws_idx);
        self.dragging_app_hover_idx = Some(ws_idx);
    }

    pub fn update_app_tile_drag(&mut self, pos: Point<f64, Logical>) -> Option<(usize, usize)> {
        if let Some((ws_idx, start_pos)) = self.pending_app_drag {
            let dx = pos.x - start_pos.x;
            let dy = pos.y - start_pos.y;
            if dx * dx + dy * dy < 36.0 {
                return None;
            }
            self.pending_app_drag = None;
            self.dragging_app_ws_idx = Some(ws_idx);
            self.dragging_app_hover_idx = Some(ws_idx);
        }
        let drag_ws_idx = self.dragging_app_ws_idx?;
        let px = pos.x.round() as i32;
        let matching_extra = self
            .extra_panels
            .values()
            .find(|ep| {
                ep.visible && px >= ep.rect.loc.x && px < ep.rect.loc.x + ep.rect.size.w
            })
            .map(|ep| ep.app_tile_slots.as_slice());
        let slots: &[(usize, Rectangle<i32, Logical>)] = if self.shelf_visible
            && px >= self.panel_rect.loc.x
            && px < self.panel_rect.loc.x + self.panel_rect.size.w
        {
            &self.app_tile_slots
        } else if let Some(extra) = matching_extra {
            extra
        } else {
            &self.app_tile_slots
        };
        if slots.is_empty() {
            return None;
        }
        for &(slot_ws, rect) in slots {
            if slot_ws == drag_ws_idx {
                continue;
            }
            if px >= rect.loc.x && px < rect.loc.x + rect.size.w {
                let center_x = rect.loc.x + rect.size.w / 2;
                let can_swap = (slot_ws > drag_ws_idx && px > center_x)
                    || (slot_ws < drag_ws_idx && px < center_x);
                if can_swap {
                    self.dragging_app_hover_idx = Some(slot_ws);
                    return Some((drag_ws_idx, slot_ws));
                }
            }
        }
        if let Some(&(first_ws, first_rect)) = slots.first() {
            if first_ws < drag_ws_idx && px < first_rect.loc.x {
                self.dragging_app_hover_idx = Some(first_ws);
                return Some((drag_ws_idx, first_ws));
            }
        }
        if let Some(&(last_ws, last_rect)) = slots.last() {
            if last_ws > drag_ws_idx && px >= last_rect.loc.x + last_rect.size.w {
                self.dragging_app_hover_idx = Some(last_ws);
                return Some((drag_ws_idx, last_ws));
            }
        }
        None
    }

    pub fn finish_app_tile_press_or_drag(&mut self) -> Option<usize> {
        if let Some((ws_idx, _)) = self.pending_app_drag.take() {
            self.dragging_panel_key = None;
            return Some(ws_idx);
        }
        self.dragging_app_ws_idx = None;
        self.dragging_app_hover_idx = None;
        self.dragging_panel_key = None;
        None
    }

    pub fn clear_extra_panels(&mut self) {
        self.extra_panels.clear();
    }

    pub fn hide_extra_panel_for_geo(&mut self, output_geo: Rectangle<i32, Logical>) {
        let panel_key = format!("{}@{}", output_geo.loc.x, output_geo.loc.y);
        if let Some(cache) = self.extra_panels.get_mut(&panel_key) {
            cache.visible = false;
            cache.hits.clear();
            cache.app_tile_slots.clear();
        }
    }

    pub fn clear_workspace_hover_state(&mut self) {
        self.tile_hover_anim.retain(|k, _| !k.starts_with("ws_"));
        for ep in self.extra_panels.values_mut() {
            ep.tile_hover_anim.retain(|k, _| !k.starts_with("ws_"));
        }
        if self
            .hovered_anim_key
            .as_deref()
            .is_some_and(|k| k.starts_with("ws_"))
        {
            self.hovered_anim_key = None;
            self.hovered_hit_id = None;
        }
    }

    /// Returns the workspace index `0..9` if `pos` is currently over a taskbar or Task View workspace pill.
    pub fn workspace_pill_at(&self, pos: Point<f64, Logical>) -> Option<usize> {
        let p = pos.to_i32_round();
        if self.shelf_visible {
            for hit in &self.panel_hits {
                if let UiAction::SwitchWorkspace(ws) | UiAction::CloseWorkspace(ws) = hit.action {
                    if hit.rect.contains(p) {
                        return Some(ws);
                    }
                }
            }
        }
        for ep in self.extra_panels.values().filter(|ep| ep.visible) {
            for hit in &ep.hits {
                if let UiAction::SwitchWorkspace(ws) | UiAction::CloseWorkspace(ws) = hit.action {
                    if hit.rect.contains(p) {
                        return Some(ws);
                    }
                }
            }
        }
        if self.active_popup == ActivePopup::TaskView {
            for hit in &self.popup_hits {
                if let UiAction::SwitchWorkspace(ws) | UiAction::CloseWorkspace(ws) = hit.action {
                    if hit.rect.contains(p) {
                        return Some(ws);
                    }
                }
            }
        }
        None
    }

    pub fn toggle_quick_settings(&mut self) {
        self.open_popup(ActivePopup::QuickSettings);
    }

    pub fn toggle_calendar(&mut self) {
        self.open_popup(ActivePopup::CalendarClock);
    }

    pub fn toggle_task_view(&mut self) {
        self.open_popup(ActivePopup::TaskView);
    }

    pub fn toggle_active_apps(&mut self) {
        self.open_popup(ActivePopup::ActiveApps);
    }

    pub fn toggle_settings(&mut self) {
        self.open_popup(ActivePopup::ControlCenter);
    }

    pub fn toggle_power_menu(&mut self) {
        self.open_popup(ActivePopup::PowerMenu);
    }

    pub fn toggle_notifications(&mut self) {
        self.notif_scroll = 0;
        self.open_popup(ActivePopup::Notifications);
    }

    pub fn prompt_reload_confirm(&mut self, reason: impl Into<String>) {
        self.active_popup = ActivePopup::ReloadConfirm {
            reason: reason.into(),
        };
        self.popup_anim = 0.85;
        self.hovered_hit_id = None;
        self.popup_signature.clear();
    }

    fn toast_eligible(
        n: &NotificationItem,
        notifs: &NotificationSnapshot,
        config: &Config,
        now: u64,
    ) -> bool {
        let not_expired = n.expire_at_epoch == 0 || now <= n.expire_at_epoch;
        if !not_expired || n.read {
            return n.is_update_notice && not_expired;
        }
        if config.notifications_dnd {
            return n.is_update_notice
                || n.urgency == NotificationUrgency::Critical
                || n.is_priority;
        }
        if notifs.cooldown_active && config.notification_cooldown_enabled {
            return n.is_priority
                || n.is_update_notice
                || n.urgency == NotificationUrgency::Critical;
        }
        !n.is_silent || n.is_priority || n.is_update_notice
    }

    pub fn should_expire_toast(
        &self,
        notifs: &NotificationSnapshot,
        config: &Config,
    ) -> bool {
        if self.toast_buffer.is_none() {
            return false;
        }
        let now = notif_unix_now();
        !notifs.items.iter().any(|n| Self::toast_eligible(n, notifs, config, now))
    }

    pub fn panel_hit_at_panel_geo(&self, pos: Point<f64, Logical>) -> Option<Rectangle<i32, Logical>> {
        let p = pos.to_i32_round();
        if self.shelf_visible && self.panel_rect.contains(p) {
            return Some(self.panel_rect);
        }
        for ep in self.extra_panels.values().filter(|ep| ep.visible) {
            if ep.rect.contains(p) {
                return Some(ep.rect);
            }
        }
        None
    }

    pub fn captures_pointer(&self, pos: Point<f64, Logical>) -> bool {
        if self.active_drag.is_some()
            || self.dragging_taskbar_tile.is_some()
            || self.pending_app_drag.is_some()
            || self.dragging_app_ws_idx.is_some()
        {
            return true;
        }
        let p = pos.to_i32_round();
        if (self.shelf_visible && self.panel_rect.contains(p))
            || self.extra_panels.values().any(|ep| ep.visible && ep.rect.contains(p))
        {
            return true;
        }
        if self.active_popup != ActivePopup::None && self.popup_rect.contains(p) {
            return true;
        }
        if self.toast_buffer.is_some() && self.toast_rect.contains(p) {
            return true;
        }
        if self.multitask_buffer.is_some() && self.multitask_rect.contains(p) {
            return true;
        }
        false
    }

    pub fn begin_slider_drag(
        &mut self,
        target: SliderTarget,
        rect: Rectangle<i32, Logical>,
        min: i32,
        max: i32,
    ) {
        self.active_drag = Some(ActiveSliderDrag {
            target,
            rect,
            min,
            max,
        });
    }

    pub fn end_slider_drag(&mut self) {
        self.active_drag = None;
    }

    pub fn update_slider_drag(&self, pos: Point<f64, Logical>) -> Option<(SliderTarget, i32)> {
        let drag = self.active_drag.as_ref()?;
        let w = drag.rect.size.w.max(1) as f64;
        let t = ((pos.x - drag.rect.loc.x as f64) / w).clamp(0.0, 1.0);
        let val = (drag.min as f64 + t * (drag.max - drag.min) as f64).round() as i32;
        Some((drag.target.clone(), val.clamp(drag.min, drag.max)))
    }

    pub fn update_hover(&mut self, pos: Point<f64, Logical>) -> bool {
        let p = pos.to_i32_round();
        let next_mt_hover = self.multitask_buffer.is_some() && self.multitask_rect.contains(p);
        let mt_box_changed = next_mt_hover != self.multitask_card_hovered;
        self.multitask_card_hovered = next_mt_hover;
        let mut hit_panel_key: Option<String> = None;
        let mut hit: Option<&HitRegion> = self
            .popup_hits
            .iter()
            .chain(self.toast_hits.iter())
            .chain(self.multitask_hits.iter())
            .find(|h| h.rect.contains(p));
        if hit.is_none() && self.shelf_visible {
            if let Some(h) = self.panel_hits.iter().find(|h| h.rect.contains(p)) {
                hit = Some(h);
                hit_panel_key = Some(String::new());
            }
        }
        if hit.is_none() {
            for (k, ep) in self.extra_panels.iter().filter(|(_, ep)| ep.visible) {
                if let Some(h) = ep.hits.iter().find(|h| h.rect.contains(p)) {
                    hit = Some(h);
                    hit_panel_key = Some(k.clone());
                    break;
                }
            }
        }
        let new_hover = hit.map(|h| h.id);
        let new_anim_key = hit
            .and_then(|h| Self::action_anim_key(&h.action))
            .map(str::to_string);
        let new_app_hover = hit.and_then(|h| match h.action {
            UiAction::FocusWindow(ws_idx) | UiAction::CloseWindow(ws_idx) => Some(ws_idx),
            _ => None,
        });
        let key_changed = new_anim_key != self.hovered_anim_key;
        let app_changed = new_app_hover != self.hovered_app_ws_idx;
        let panel_changed = hit_panel_key != self.hovered_panel_key;
        self.hovered_anim_key = new_anim_key;
        self.hovered_app_ws_idx = new_app_hover;
        self.hovered_panel_key = hit_panel_key;
        if new_hover != self.hovered_hit_id
            || key_changed
            || app_changed
            || panel_changed
            || mt_box_changed
        {
            self.hovered_hit_id = new_hover;
            true
        } else {
            false
        }
    }

    fn resolve_panel_hit_action(hit: &HitRegion, p: Point<i32, Logical>, right_click: bool) -> Option<UiAction> {
        if right_click {
            hit.right_action
                .clone()
                .or_else(|| {
                    Some(UiAction::OpenContextMenu {
                        target: ContextTarget::TaskbarPanel { tile_id: None },
                        pos: (p.x, p.y),
                    })
                })
                .map(|act| match act {
                    UiAction::OpenContextMenu { target, pos } if pos == (0, 0) => {
                        UiAction::OpenContextMenu {
                            target,
                            pos: (p.x, p.y),
                        }
                    }
                    other => other,
                })
        } else {
            Some(hit.action.clone())
        }
    }

    pub fn click_at(&self, pos: Point<f64, Logical>, right_click: bool) -> Option<UiAction> {
        let p = pos.to_i32_round();
        if self.multitask_buffer.is_some() && self.multitask_rect.contains(p) {
            if right_click {
                return Some(UiAction::DismissMultitaskSuggestion);
            }
            if let Some(hit) = self.multitask_hits.iter().rev().find(|h| h.rect.contains(p)) {
                return Some(hit.action.clone());
            }
        }
        if self.toast_buffer.is_some() && self.toast_rect.contains(p) {
            if let Some(hit) = self.toast_hits.iter().rev().find(|h| h.rect.contains(p)) {
                return Some(hit.action.clone());
            }
        }
        if self.active_popup != ActivePopup::None {
            if let Some(hit) = self.popup_hits.iter().rev().find(|h| h.rect.contains(p)) {
                return if right_click {
                    hit.right_action.clone().map(|act| match act {
                        UiAction::OpenContextMenu { target, pos } if pos == (0, 0) => {
                            UiAction::OpenContextMenu {
                                target,
                                pos: (p.x, p.y),
                            }
                        }
                        other => other,
                    })
                } else {
                    Some(hit.action.clone())
                };
            }
        }
        if self.shelf_visible {
            if let Some(hit) = self.panel_hits.iter().rev().find(|h| h.rect.contains(p)) {
                return Self::resolve_panel_hit_action(hit, p, right_click);
            }
            if right_click && self.panel_rect.contains(p) {
                return Some(UiAction::OpenContextMenu {
                    target: ContextTarget::TaskbarPanel { tile_id: None },
                    pos: (p.x, p.y),
                });
            }
        }
        for ep in self.extra_panels.values().filter(|ep| ep.visible) {
            if let Some(hit) = ep.hits.iter().rev().find(|h| h.rect.contains(p)) {
                return Self::resolve_panel_hit_action(hit, p, right_click);
            }
            if right_click && ep.rect.contains(p) {
                return Some(UiAction::OpenContextMenu {
                    target: ContextTarget::TaskbarPanel { tile_id: None },
                    pos: (p.x, p.y),
                });
            }
        }
        if self.active_popup != ActivePopup::None && !self.popup_rect.contains(p) {
            return Some(UiAction::ClosePopup);
        }
        None
    }

    pub fn scroll_at(
        &mut self,
        pos: Point<f64, Logical>,
        delta_y: f64,
        total_filtered: usize,
    ) -> Option<UiAction> {
        let p = pos.to_i32_round();
        if delta_y == 0.0 {
            return None;
        }
        if self.shelf_visible {
            for hit in self.panel_hits.iter().rev() {
                if hit.rect.contains(p) {
                    if let Some((ref up_act, ref down_act)) = hit.scroll_action {
                        return Some(if delta_y < 0.0 {
                            up_act.clone()
                        } else {
                            down_act.clone()
                        });
                    }
                }
            }
        }
        for ep in self.extra_panels.values().filter(|ep| ep.visible) {
            for hit in ep.hits.iter().rev() {
                if hit.rect.contains(p) {
                    if let Some((ref up_act, ref down_act)) = hit.scroll_action {
                        return Some(if delta_y < 0.0 {
                            up_act.clone()
                        } else {
                            down_act.clone()
                        });
                    }
                }
            }
        }
        if self.active_popup == ActivePopup::StartMenu && self.popup_rect.contains(p) {
            let visible_rows = 8usize;
            let max_scroll = total_filtered.saturating_sub(visible_rows);
            if delta_y > 0.0 {
                self.app_scroll = (self.app_scroll + 1).min(max_scroll);
            } else if delta_y < 0.0 {
                self.app_scroll = self.app_scroll.saturating_sub(1);
            }
            return Some(UiAction::RefreshSystem);
        }
        if self.active_popup == ActivePopup::Notifications && self.popup_rect.contains(p) {
            if delta_y > 0.0 {
                self.notif_scroll = self.notif_scroll.saturating_add(1).min(32);
            } else if delta_y < 0.0 {
                self.notif_scroll = self.notif_scroll.saturating_sub(1);
            }
            return Some(UiAction::RefreshSystem);
        }
        if self.active_popup == ActivePopup::NetworkBt && self.popup_rect.contains(p) {
            if delta_y > 0.0 {
                self.wifi_scroll = self.wifi_scroll.saturating_add(1).min(32);
            } else if delta_y < 0.0 {
                self.wifi_scroll = self.wifi_scroll.saturating_sub(1);
            }
            return Some(UiAction::RefreshSystem);
        }
        if self.active_popup == ActivePopup::Bluetooth && self.popup_rect.contains(p) {
            if delta_y > 0.0 {
                self.bt_scroll = self.bt_scroll.saturating_add(1).min(32);
            } else if delta_y < 0.0 {
                self.bt_scroll = self.bt_scroll.saturating_sub(1);
            }
            return Some(UiAction::RefreshSystem);
        }
        None
    }

    fn app_matches_query(app: &DesktopApp, q: &str) -> bool {
        if q.is_empty() {
            return true;
        }
        app.name.to_ascii_lowercase().contains(q)
            || app.comment.to_ascii_lowercase().contains(q)
            || app.effective_category_label().to_ascii_lowercase().contains(q)
            || app.keywords.iter().any(|k| k.to_ascii_lowercase().contains(q))
            || app.exec_args.iter().any(|a| a.to_ascii_lowercase().contains(q))
    }

    pub fn filtered_app_indices(&self, apps: &[DesktopApp]) -> Vec<usize> {
        let q = self.search_query.trim().to_ascii_lowercase();
        apps.iter()
            .enumerate()
            .filter(|(_, app)| {
                if app.hidden {
                    return false;
                }
                let cat_ok = if let Some(ref custom) = self.selected_custom_category {
                    app.custom_category
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case(custom))
                } else {
                    self.selected_category == AppCategory::All
                        || app.category == self.selected_category
                };
                if !cat_ok {
                    return false;
                }
                Self::app_matches_query(app, &q)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn filtered_app_indices_all(&self, apps: &[DesktopApp]) -> Vec<usize> {
        let q = self.search_query.trim().to_ascii_lowercase();
        apps.iter()
            .enumerate()
            .filter(|(_, app)| !app.hidden && Self::app_matches_query(app, &q))
            .map(|(i, _)| i)
            .collect()
    }

    /// Automatically widens a filtered category search to `All` when zero results remain inside the category
    /// and matches exist globally.
    pub fn apply_search_smart_switch(&mut self, apps: &[DesktopApp]) -> bool {
        if self.search_query.trim().is_empty() {
            return false;
        }
        if self.selected_category == AppCategory::All && self.selected_custom_category.is_none() {
            return false;
        }
        if !self.filtered_app_indices(apps).is_empty() {
            return false;
        }
        if self.filtered_app_indices_all(apps).is_empty() {
            return false;
        }
        let prev_custom = self.selected_custom_category.take();
        self.auto_switched_from_category = Some((self.selected_category, prev_custom));
        self.selected_category = AppCategory::All;
        self.app_scroll = 0;
        self.selected_app_row = 0;
        true
    }

    #[allow(dead_code)]
    #[allow(clippy::too_many_arguments)]
    pub fn render_elements(
        &mut self,
        renderer: &mut GlesRenderer,
        current_output_geo: Rectangle<i32, Logical>,
        panel_output_geo: Rectangle<i32, Logical>,
        popup_output_geo: Rectangle<i32, Logical>,
        is_primary_ui: bool,
        scale: f64,
        dt_secs: f32,
        config: &Config,
        active_ws: usize,
        ws_counts: &[usize; 9],
        tasks: &[TaskWindowInfo],
        global_windows: &[GlobalWindowInfo],
        apps: &[DesktopApp],
        sys: &SystemSnapshot,
        notifs: &NotificationSnapshot,
        updates: &UpdateStatus,
        show_shelf: bool,
        allow_toasts: bool,
    ) -> Vec<MemoryRenderBufferRenderElement<GlesRenderer>> {
        self.render_elements_with_role(
            renderer,
            current_output_geo,
            panel_output_geo,
            popup_output_geo,
            is_primary_ui,
            PanelSpanRole::Full,
            None,
            scale,
            dt_secs,
            config,
            active_ws,
            ws_counts,
            tasks,
            global_windows,
            apps,
            sys,
            notifs,
            updates,
            show_shelf,
            allow_toasts,
        )
    }

    fn swap_extra_panel_fields(&mut self, cache: &mut PanelSurfaceCache) {
        std::mem::swap(&mut self.panel_pixels, &mut cache.pixels);
        std::mem::swap(&mut self.panel_buffer, &mut cache.buffer);
        std::mem::swap(&mut self.panel_buf_size, &mut cache.buf_size);
        std::mem::swap(&mut self.panel_rect, &mut cache.rect);
        std::mem::swap(&mut self.panel_hits, &mut cache.hits);
        std::mem::swap(&mut self.taskbar_tile_slots, &mut cache.tile_slots);
        std::mem::swap(&mut self.app_tile_slots, &mut cache.app_tile_slots);
        std::mem::swap(&mut self.panel_signature, &mut cache.signature);
        std::mem::swap(&mut self.panel_width_cur, &mut cache.panel_width_cur);
        std::mem::swap(&mut self.panel_width_target, &mut cache.panel_width_target);
        std::mem::swap(&mut self.visual_panel_pos, &mut cache.visual_panel_pos);
        std::mem::swap(&mut self.shelf_pos_target, &mut cache.shelf_pos_target);
        std::mem::swap(&mut self.shelf_pos_anim, &mut cache.shelf_pos_anim);
        std::mem::swap(&mut self.shelf_fs_anim, &mut cache.shelf_fs_anim);
        std::mem::swap(&mut self.shelf_fs_target, &mut cache.shelf_fs_target);
        std::mem::swap(&mut self.tile_hover_anim, &mut cache.tile_hover_anim);
        std::mem::swap(&mut self.app_tile_anim, &mut cache.app_tile_anim);
        std::mem::swap(&mut self.app_focus_mask, &mut cache.app_focus_mask);
        std::mem::swap(&mut self.anchor_start, &mut cache.anchors.start);
        std::mem::swap(&mut self.anchor_taskview, &mut cache.anchors.taskview);
        std::mem::swap(&mut self.anchor_media, &mut cache.anchors.media);
        std::mem::swap(&mut self.anchor_vol, &mut cache.anchors.vol);
        std::mem::swap(&mut self.anchor_bri, &mut cache.anchors.bri);
        std::mem::swap(&mut self.anchor_net, &mut cache.anchors.net);
        std::mem::swap(&mut self.anchor_bt, &mut cache.anchors.bt);
        std::mem::swap(&mut self.anchor_control, &mut cache.anchors.control);
        std::mem::swap(&mut self.anchor_active, &mut cache.anchors.active);
        std::mem::swap(&mut self.anchor_notif, &mut cache.anchors.notif);
        std::mem::swap(&mut self.anchor_clock, &mut cache.anchors.clock);
        std::mem::swap(&mut self.anchor_power, &mut cache.anchors.power);
    }

    fn ease_out_cubic(t: f32) -> f32 {
        let u = 1.0 - t.clamp(0.0, 1.0);
        1.0 - u * u * u
    }

    pub fn step_fullscreen_scrim(
        &mut self,
        output_name: &str,
        has_fullscreen: bool,
        dt_secs: f32,
        config: &Config,
    ) -> f32 {
        let key = output_name.to_string();
        let target = if has_fullscreen { 1.0f32 } else { 0.0f32 };
        self.fs_scrim_target.insert(key.clone(), has_fullscreen);
        let speed_factor = (0.28 / config.animation_speed.clamp(0.10, 0.65)).clamp(0.45, 2.2);
        let entry = self.fs_scrim_anim.entry(key).or_insert(target);
        if !config.animations_enabled {
            *entry = target;
        } else if *entry < target {
            *entry = (*entry + (dt_secs / 0.22) * speed_factor).min(1.0);
        } else if *entry > target {
            *entry = (*entry - (dt_secs / 0.18) * speed_factor).max(0.0);
        }
        Self::ease_out_cubic(*entry)
    }

    pub fn fullscreen_scrim_alpha(&self, output_name: &str) -> f32 {
        self.fs_scrim_anim
            .get(output_name)
            .copied()
            .map(Self::ease_out_cubic)
            .unwrap_or(0.0)
    }

    fn step_current_shelf_transitions(
        &mut self,
        show_shelf: bool,
        dt_secs: f32,
        config: &Config,
    ) -> (PanelPosition, i32, f32) {
        let speed_factor = (0.28 / config.animation_speed.clamp(0.10, 0.65)).clamp(0.45, 2.2);
        let target_pos = config.panel_position;
        self.shelf_pos_target = Some(target_pos);
        if !config.animations_enabled || self.visual_panel_pos.is_none() || self.shelf_pos_anim.is_none() {
            self.visual_panel_pos = Some(target_pos);
            self.shelf_pos_anim = Some(1.0);
        } else {
            let cur_pos = self.visual_panel_pos.unwrap();
            let anim = self.shelf_pos_anim.as_mut().unwrap();
            if cur_pos != target_pos {
                *anim = (*anim - (dt_secs / 0.14) * speed_factor).max(0.0);
                if *anim <= 0.001 {
                    self.visual_panel_pos = Some(target_pos);
                    *anim = 0.0;
                }
            } else if *anim < 1.0 {
                *anim = (*anim + (dt_secs / 0.17) * speed_factor).min(1.0);
            }
        }

        self.shelf_fs_target = show_shelf;
        let fs_target = if show_shelf { 1.0f32 } else { 0.0f32 };
        if !config.animations_enabled || self.shelf_fs_anim.is_none() {
            self.shelf_fs_anim = Some(fs_target);
        } else if let Some(cur) = self.shelf_fs_anim.as_mut() {
            if *cur < fs_target {
                *cur = (*cur + (dt_secs / 0.18) * speed_factor).min(1.0);
            } else if *cur > fs_target {
                *cur = (*cur - (dt_secs / 0.16) * speed_factor).max(0.0);
            }
        }

        let pos_t = self.shelf_pos_anim.unwrap_or(1.0);
        let fs_t = self.shelf_fs_anim.unwrap_or(fs_target);
        let vis_t = Self::ease_out_cubic(pos_t.min(fs_t));
        let render_pos = self.visual_panel_pos.unwrap_or(target_pos);
        let ph = config.panel_height.clamp(34, 56);
        let v_margin = if config.shelf_style == ShelfStyle::Floating
            && !(config.dynamic_classic_on_expand && self.dynamic_classic_active)
        {
            8
        } else {
            0
        };
        let travel = (ph + v_margin + 14) as f32;
        let slide = ((1.0 - vis_t) * travel).round() as i32;
        let y_offset = match render_pos {
            PanelPosition::Top => -slide,
            PanelPosition::Bottom => slide,
        };
        (render_pos, y_offset, vis_t)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_elements_with_role(
        &mut self,
        renderer: &mut GlesRenderer,
        current_output_geo: Rectangle<i32, Logical>,
        panel_output_geo: Rectangle<i32, Logical>,
        popup_output_geo: Rectangle<i32, Logical>,
        is_primary_ui: bool,
        panel_role: PanelSpanRole,
        panel_output_filter: Option<&str>,
        scale: f64,
        dt_secs: f32,
        config: &Config,
        active_ws: usize,
        ws_counts: &[usize; 9],
        tasks: &[TaskWindowInfo],
        global_windows: &[GlobalWindowInfo],
        apps: &[DesktopApp],
        sys: &SystemSnapshot,
        notifs: &NotificationSnapshot,
        updates: &UpdateStatus,
        show_shelf: bool,
        allow_toasts: bool,
    ) -> Vec<MemoryRenderBufferRenderElement<GlesRenderer>> {
        let mut out = Vec::new();
        if current_output_geo.size.w <= 0 || current_output_geo.size.h <= 0 {
            return out;
        }

        if self.active_popup != ActivePopup::None && self.popup_anim < 1.0 {
            if config.animations_enabled {
                let speed = (dt_secs * 16.0).clamp(0.10, 0.65);
                self.popup_anim = (self.popup_anim + (1.0 - self.popup_anim) * speed).min(1.0);
                if 1.0 - self.popup_anim < 0.01 {
                    self.popup_anim = 1.0;
                }
            } else {
                self.popup_anim = 1.0;
            }
        }
        let compute_focus_mask = |list: &[TaskWindowInfo]| -> Vec<(usize, bool)> {
            let all_zero = list.len() > 1 && list.iter().all(|x| x.ws_index == 0);
            list.iter()
                .enumerate()
                .map(|(idx, t)| {
                    let target_idx = if all_zero { idx } else { t.ws_index };
                    (target_idx, t.focused)
                })
                .collect()
        };

        let now_sec = unix_secs_now();
        if now_sec != self.cached_clock_sec {
            self.cached_clock_sec = now_sec;
            self.cached_clock = current_local_clock(now_sec);
            self.cached_uptime = read_system_uptime();
            if self.focus_timer_running {
                if self.focus_timer_last_sec > 0 && now_sec > self.focus_timer_last_sec {
                    let elapsed = now_sec - self.focus_timer_last_sec;
                    self.focus_timer_remaining_secs =
                        self.focus_timer_remaining_secs.saturating_sub(elapsed);
                    if self.focus_timer_remaining_secs == 0 {
                        self.focus_timer_running = false;
                    }
                }
                self.focus_timer_last_sec = now_sec;
            }
        }
        let clock_str = self.cached_clock.0.clone();
        let date_str = self.cached_clock.1.clone();
        let clock_full_str = self.cached_clock.2.clone();

        let panel_tasks_buf: Vec<TaskWindowInfo>;
        let panel_tasks: &[TaskWindowInfo] = if let Some(out_name) = panel_output_filter {
            panel_tasks_buf = tasks
                .iter()
                .filter(|t| t.output_name.is_empty() || t.output_name == out_name)
                .cloned()
                .collect();
            &panel_tasks_buf
        } else {
            tasks
        };

        let (panel_offset_y, panel_alpha) = if is_primary_ui {
            self.shelf_visible = show_shelf;
            self.app_focus_mask = compute_focus_mask(panel_tasks);
            let active_on_this_panel = self.active_popup != ActivePopup::None
                && panel_output_geo.loc == current_output_geo.loc;
            self.step_panel_tile_animations_for_key("", active_on_this_panel, dt_secs, config);
            let (_, offset_y, vis_alpha) =
                self.step_current_shelf_transitions(show_shelf, dt_secs, config);
            if show_shelf {
                self.ensure_panel_inner(
                    current_output_geo,
                    "",
                    panel_role,
                    1,
                    config,
                    active_ws,
                    ws_counts,
                    panel_tasks,
                    global_windows.len(),
                    sys,
                    notifs,
                    updates,
                    &clock_str,
                    &date_str,
                );
            } else {
                self.panel_hits.clear();
            }

            self.ensure_toast(panel_output_geo, config, notifs, updates, allow_toasts);
            self.ensure_saver_overlay(panel_output_geo, config, allow_toasts);
            (offset_y, vis_alpha)
        } else {
            let panel_key = format!("{}@{}", current_output_geo.loc.x, current_output_geo.loc.y);
            let mut cache = self.extra_panels.remove(&panel_key).unwrap_or_default();
            let hit_base = 20000usize
                + ((current_output_geo.loc.x.unsigned_abs() as usize / 200) + 1) * 1000
                + (current_output_geo.loc.y.unsigned_abs() as usize / 200) * 100;
            self.swap_extra_panel_fields(&mut cache);
            self.app_focus_mask = compute_focus_mask(panel_tasks);
            let active_on_this_panel = self.active_popup != ActivePopup::None
                && panel_output_geo.loc == current_output_geo.loc;
            self.step_panel_tile_animations_for_key(
                &panel_key,
                active_on_this_panel,
                dt_secs,
                config,
            );
            let (_, offset_y, vis_alpha) =
                self.step_current_shelf_transitions(show_shelf, dt_secs, config);
            if show_shelf {
                self.ensure_panel_inner(
                    current_output_geo,
                    &panel_key,
                    panel_role,
                    hit_base,
                    config,
                    active_ws,
                    ws_counts,
                    panel_tasks,
                    global_windows.len(),
                    sys,
                    notifs,
                    updates,
                    &clock_str,
                    &date_str,
                );
                cache.visible = true;
            } else {
                self.panel_hits.clear();
                cache.visible = false;
            }
            self.swap_extra_panel_fields(&mut cache);
            self.extra_panels.insert(panel_key, cache);
            (offset_y, vis_alpha)
        };

        self.ensure_popup(
            panel_output_geo,
            popup_output_geo,
            config,
            ws_counts,
            tasks,
            global_windows,
            apps,
            sys,
            notifs,
            updates,
            &clock_full_str,
        );
        self.ensure_multitask_bar(current_output_geo, config);

        let mut push_rel_elem = |out: &mut Vec<MemoryRenderBufferRenderElement<GlesRenderer>>,
                             buf: &MemoryRenderBuffer,
                             glob_x: i32,
                             glob_y: i32,
                             alpha: Option<f32>| {
            let rel_x = glob_x - current_output_geo.loc.x;
            let rel_y = glob_y - current_output_geo.loc.y;
            let pos = Point::<f64, Logical>::from((rel_x as f64, rel_y as f64))
                .to_physical_precise_round::<f64, i32>(scale);
            if let Ok(elem) = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                (pos.x as f64, pos.y as f64),
                buf,
                alpha,
                None,
                None,
                Kind::Unspecified,
            ) {
                out.push(elem);
            }
        };

        if self.active_popup != ActivePopup::None && current_output_geo.overlaps(self.popup_rect) {
            if let Some(ref buf) = self.popup_buffer {
                let slide_offset = match self.active_popup {
                    ActivePopup::AltTab | ActivePopup::TaskView | ActivePopup::ContextMenu { .. } => 0,
                    _ => ((1.0 - self.popup_anim) * 14.0).round() as i32,
                };
                let y_anim = match config.panel_position {
                    PanelPosition::Top => self.popup_rect.loc.y - slide_offset,
                    PanelPosition::Bottom => self.popup_rect.loc.y + slide_offset,
                };
                push_rel_elem(
                    &mut out,
                    buf,
                    self.popup_rect.loc.x,
                    y_anim,
                    Some(self.popup_anim),
                );
            }
        }

        if self.active_popup == ActivePopup::None && current_output_geo.overlaps(self.multitask_rect)
        {
            if let Some(ref buf) = self.multitask_buffer {
                push_rel_elem(
                    &mut out,
                    buf,
                    self.multitask_rect.loc.x,
                    self.multitask_rect.loc.y,
                    None,
                );
            }
        }

        if is_primary_ui && allow_toasts {
            if let Some(ref buf) = self.toast_buffer {
                push_rel_elem(&mut out, buf, self.toast_rect.loc.x, self.toast_rect.loc.y, None);
            }
            if config.show_refresh_overlay {
                if let Some(ref buf) = self.saver_overlay_buffer {
                    push_rel_elem(
                        &mut out,
                        buf,
                        self.saver_overlay_rect.loc.x,
                        self.saver_overlay_rect.loc.y,
                        None,
                    );
                }
            }
        }

        if panel_alpha > 0.005 {
            if is_primary_ui {
                if let Some(ref buf) = self.panel_buffer {
                    push_rel_elem(
                        &mut out,
                        buf,
                        self.panel_rect.loc.x,
                        self.panel_rect.loc.y + panel_offset_y,
                        Some(panel_alpha),
                    );
                }
            } else {
                let panel_key = format!("{}@{}", current_output_geo.loc.x, current_output_geo.loc.y);
                if let Some(cache) = self.extra_panels.get(&panel_key) {
                    if let Some(ref buf) = cache.buffer {
                        push_rel_elem(
                            &mut out,
                            buf,
                            cache.rect.loc.x,
                            cache.rect.loc.y + panel_offset_y,
                            Some(panel_alpha),
                        );
                    }
                }
            }
        }

        out
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    fn ensure_panel(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        config: &Config,
        active_ws: usize,
        ws_counts: &[usize; 9],
        tasks: &[TaskWindowInfo],
        total_windows: usize,
        sys: &SystemSnapshot,
        notifs: &NotificationSnapshot,
        updates: &UpdateStatus,
        clock_str: &str,
        date_str: &str,
    ) {
        self.ensure_panel_inner(
            output_geo,
            "",
            PanelSpanRole::Full,
            1,
            config,
            active_ws,
            ws_counts,
            tasks,
            total_windows,
            sys,
            notifs,
            updates,
            clock_str,
            date_str,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn fit_compact_tile_widths(
        raw_widths: &[i32],
        min_w: i32,
        avail_w: i32,
        gap: i32,
        protected_idx: Option<usize>,
    ) -> Vec<i32> {
        if raw_widths.is_empty() {
            return Vec::new();
        }
        let n = raw_widths.len() as i32;
        let gaps = (raw_widths.len().saturating_sub(1) as i32) * gap;
        let body_budget = (avail_w - gaps).max(n * 18);
        let floor_w = ((avail_w - gaps) / n.max(1)).clamp(18, min_w.max(18));
        let mut widths: Vec<i32> = raw_widths.iter().map(|&w| w.max(floor_w)).collect();
        let total: i32 = widths.iter().sum();
        if total <= body_budget {
            return widths;
        }
        let mut rem_excess = total - body_budget;
        let non_prot_pool: i32 = widths
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != protected_idx)
            .map(|(_, &w)| (w - floor_w).max(0))
            .sum();
        if non_prot_pool > 0 {
            let take = rem_excess.min(non_prot_pool);
            let mut took = 0i32;
            for (i, w) in widths.iter_mut().enumerate() {
                if Some(i) == protected_idx {
                    continue;
                }
                let extra = (*w - floor_w).max(0);
                if extra > 0 {
                    let s = ((extra as i64 * take as i64) / non_prot_pool as i64) as i32;
                    let s = s.min(extra);
                    *w -= s;
                    took += s;
                }
            }
            let mut left = take - took;
            while left > 0 {
                let mut best: Option<usize> = None;
                let mut best_extra = 0;
                for (i, &w) in widths.iter().enumerate() {
                    if Some(i) == protected_idx {
                        continue;
                    }
                    let extra = (w - floor_w).max(0);
                    if extra > best_extra {
                        best_extra = extra;
                        best = Some(i);
                    }
                }
                let Some(idx) = best else {
                    break;
                };
                widths[idx] -= 1;
                left -= 1;
            }
            rem_excess -= take;
        }
        if rem_excess > 0 {
            if let Some(p) = protected_idx {
                if let Some(w) = widths.get_mut(p) {
                    let extra = (*w - floor_w).max(0);
                    let s = extra.min(rem_excess);
                    *w -= s;
                }
            }
        }
        widths
    }

    fn measure_panel_desired_width(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        panel_role: PanelSpanRole,
        config: &Config,
        active_ws: usize,
        ws_counts: &[usize; 9],
        tasks: &[TaskWindowInfo],
        total_windows: usize,
        sys: &SystemSnapshot,
        notifs: &NotificationSnapshot,
        updates: &UpdateStatus,
        clock_str: &str,
        date_str: &str,
    ) -> (i32, i32) {
        let draw_left = matches!(
            panel_role,
            PanelSpanRole::Full | PanelSpanRole::SpanLeft | PanelSpanRole::AppsOnlyLeft
        );
        let draw_right = matches!(panel_role, PanelSpanRole::Full | PanelSpanRole::SpanRight);
        let max_pw = (output_geo.size.w - 28).max(200);

        let mut left_w = 10;
        if draw_left {
            // Apps pill (88 + 6) + View pill (54 + 8)
            left_w += 88 + 6 + 54 + 8;
            let highest_occupied = (0..9)
                .rev()
                .find(|&ws| ws_counts[ws] > 0 || ws == active_ws)
                .unwrap_or(0);
            let initial_ws = config.effective_initial_visible_workspaces();
            let shown_ws = self
                .visible_workspace_count
                .max(initial_ws)
                .max(highest_occupied + 1)
                .clamp(1, 9);
            let ws_w = 22;
            left_w += (shown_ws as i32) * (ws_w + 3);
            if shown_ws > initial_ws {
                left_w += 18;
            }
            if shown_ws < 9 {
                left_w += ws_w + 3;
            }
            left_w += 10;
        }

        let mut right_w = 10;
        if draw_right {
            right_w += Self::compact_animated_tile_width(
                &mut self.painter,
                &self.tile_hover_anim,
                "power",
                "\u{23FB}\u{FE0E}",
                "",
            )
            .1
                + 6;
            let clock_label = format!("{clock_str}  {date_str}");
            let clock_w = (self.painter.measure_text(&clock_label, 12.5) + 20).max(118);
            right_w += clock_w + 6;
            if self.taskbar_edit_mode {
                let lock_w = (self.painter.measure_text("🔓 Edit Mode (Lock)", 11.0) + 18)
                    .clamp(112, 152);
                right_w += lock_w + 6;
            }
            for tile_id in config.effective_taskbar_tiles().iter().rev() {
                match tile_id.as_str() {
                    "notif" => {
                        let has_update =
                            updates.local_update_ready || updates.github_latest_tag.is_some();
                        let notif_icon = if config.notifications_dnd {
                            "\u{1F515}\u{FE0E}"
                        } else {
                            "\u{1F514}\u{FE0E}"
                        };
                        let notif_detail = if has_update && notifs.status_bar_unread_count > 0 {
                            format!("Upd {}", notifs.status_bar_unread_count)
                        } else if has_update {
                            "Upd Ready".to_string()
                        } else if config.notifications_dnd {
                            "DND On".to_string()
                        } else if notifs.cooldown_active && notifs.cooldown_received_count > 0 {
                            format!("Cool +{}", notifs.cooldown_received_count)
                        } else if notifs.cooldown_active {
                            format!("Cool {}s", notifs.cooldown_remaining_secs)
                        } else if notifs.status_bar_unread_count > 0 {
                            format!("{} Unread", notifs.status_bar_unread_count)
                        } else if !notifs.items.is_empty()
                            && !config.hide_silent_notifications_in_status_bar
                        {
                            format!("{} Notif", notifs.items.len())
                        } else {
                            "Notif".to_string()
                        };
                        right_w += Self::compact_animated_tile_width(
                            &mut self.painter,
                            &self.tile_hover_anim,
                            "notif",
                            notif_icon,
                            &notif_detail,
                        )
                        .1
                            + 6;
                    }
                    "bg_processes" => {
                        let active_detail = if total_windows > 0 {
                            format!("{} Win · {} Bg", total_windows, sys.bg_apps.len())
                        } else {
                            format!("{} Active", sys.bg_apps.len())
                        };
                        right_w += Self::compact_animated_tile_width(
                            &mut self.painter,
                            &self.tile_hover_anim,
                            "bg_processes",
                            "\u{1F4BB}\u{FE0E}",
                            &active_detail,
                        )
                        .1
                            + 6;
                    }
                    "control" => {
                        right_w += Self::compact_animated_tile_width(
                            &mut self.painter,
                            &self.tile_hover_anim,
                            "control",
                            "\u{2699}\u{FE0E}",
                            "Settings",
                        )
                        .1
                            + 6;
                    }
                    "bluetooth" => {
                        let bt_connected =
                            sys.bluetooth_on && !sys.bluetooth_connected_device.is_empty();
                        let bt_icon = if bt_connected || sys.bluetooth_on {
                            "\u{1F3A7}\u{FE0E}"
                        } else {
                            "\u{1F517}\u{FE0E}"
                        };
                        let bt_detail = if bt_connected {
                            sys.bluetooth_connected_device.chars().take(18).collect()
                        } else if sys.bluetooth_on {
                            "BT On".to_string()
                        } else {
                            "BT Off".to_string()
                        };
                        right_w += Self::compact_animated_tile_width(
                            &mut self.painter,
                            &self.tile_hover_anim,
                            "bluetooth",
                            bt_icon,
                            &bt_detail,
                        )
                        .1
                            + 6;
                    }
                    "wifi" => {
                        let net_connected = sys.wifi_enabled
                            && !sys.network_label.eq_ignore_ascii_case("Offline")
                            && !sys.network_label.eq_ignore_ascii_case("Net Off");
                        let net_icon = if net_connected {
                            "\u{1F4F6}\u{FE0E}"
                        } else if sys.wifi_enabled {
                            "\u{1F4E1}\u{FE0E}"
                        } else {
                            "\u{1F6AB}\u{FE0E}"
                        };
                        let net_detail = if net_connected {
                            sys.network_label.chars().take(18).collect()
                        } else if sys.wifi_enabled {
                            "Wi-Fi".to_string()
                        } else {
                            "Offline".to_string()
                        };
                        right_w += Self::compact_animated_tile_width(
                            &mut self.painter,
                            &self.tile_hover_anim,
                            "wifi",
                            net_icon,
                            &net_detail,
                        )
                        .1
                            + 6;
                    }
                    "bright" => {
                        let bri_detail = format!("{}%", sys.brightness_pct);
                        right_w += Self::compact_animated_tile_width(
                            &mut self.painter,
                            &self.tile_hover_anim,
                            "bright",
                            "\u{2600}\u{FE0E}",
                            &bri_detail,
                        )
                        .1
                            + 6;
                    }
                    "vol" => {
                        let (vol_pct, vol_muted) = sys.default_output_vol();
                        let vol_icon = if vol_muted {
                            "\u{1F507}\u{FE0E}"
                        } else if vol_pct < 35 {
                            "\u{1F509}\u{FE0E}"
                        } else {
                            "\u{1F50A}\u{FE0E}"
                        };
                        let vol_detail = if vol_muted {
                            format!("Mute {}%", vol_pct)
                        } else {
                            format!("{}%", vol_pct)
                        };
                        right_w += Self::compact_animated_tile_width(
                            &mut self.painter,
                            &self.tile_hover_anim,
                            "vol",
                            vol_icon,
                            &vol_detail,
                        )
                        .1
                            + 6;
                    }
                    "media" => {
                        let media_active = self.active_popup == ActivePopup::MediaPlayer;
                        let player =
                            sys.playing_media_player().or_else(|| sys.current_media_player());
                        let show_media = match player {
                            Some(p) => {
                                (p.is_playing() && !is_media_player_window_visible(p, tasks))
                                    || self.taskbar_edit_mode
                                    || media_active
                            }
                            None => self.taskbar_edit_mode || media_active,
                        };
                        if show_media {
                            let media_icon = if let Some(p) = player {
                                if p.is_playing() {
                                    "\u{25B6}\u{FE0E}"
                                } else {
                                    "\u{23F8}\u{FE0E}"
                                }
                            } else {
                                "\u{1F3B5}\u{FE0E}"
                            };
                            let media_detail: String = if let Some(p) = player {
                                let track_raw = if !p.title.trim().is_empty() {
                                    p.title.trim()
                                } else {
                                    p.identity.trim()
                                };
                                track_raw.chars().take(18).collect()
                            } else {
                                "Media".to_string()
                            };
                            right_w += Self::compact_animated_tile_width(
                                &mut self.painter,
                                &self.tile_hover_anim,
                                "media",
                                media_icon,
                                &media_detail,
                            )
                            .1
                                + 6;
                        }
                    }
                    "float" => {
                        let mode_label = config.layout_mode.short_label();
                        right_w += Self::compact_animated_tile_width(
                            &mut self.painter,
                            &self.tile_hover_anim,
                            "float",
                            "\u{229E}\u{FE0E}",
                            mode_label,
                        )
                        .1
                            + 6;
                    }
                    _ => {}
                }
            }
            right_w += 4;
            if config.taskbar_app_alignment == TaskbarAppAlignment::Right && !tasks.is_empty() {
                right_w += 10;
            }
        }

        let apps_w = if tasks.is_empty() {
            0
        } else if config.taskbar_app_tile_style == TaskbarAppTileStyle::CompactSmart {
            let compact_base_w = 38i32;
            let smart_expanded_w = 156i32;
            let focused_n = tasks.iter().filter(|t| t.focused).count() as i32;
            let unfocused_n = (tasks.len() as i32) - focused_n;
            let hover_headroom = if unfocused_n > 0 {
                smart_expanded_w - compact_base_w
            } else {
                0
            };
            let sum = focused_n * smart_expanded_w + unfocused_n * compact_base_w + hover_headroom;
            sum + (tasks.len().saturating_sub(1) as i32) * 8 + 12
        } else {
            let per_app_w = (tasks.len() as i32) * 164 + (tasks.len().saturating_sub(1) as i32) * 8;
            per_app_w + 12
        };

        let middle_gap = if draw_left && draw_right { 52 } else { 14 };
        let min_fit_pw = (left_w + middle_gap + right_w).clamp(220.min(max_pw), max_pw);
        let target_pw = if config.taskbar_app_alignment == TaskbarAppAlignment::Center
            && !tasks.is_empty()
        {
            let sym_side = (left_w + 18).max(right_w + 18);
            (sym_side * 2 + apps_w).clamp(min_fit_pw, max_pw)
        } else {
            (left_w + middle_gap + apps_w + right_w).clamp(min_fit_pw, max_pw)
        };
        (target_pw, min_fit_pw)
    }

    #[allow(clippy::too_many_arguments)]
    fn ensure_panel_inner(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        panel_key: &str,
        panel_role: PanelSpanRole,
        hit_base: usize,
        config: &Config,
        active_ws: usize,
        ws_counts: &[usize; 9],
        tasks: &[TaskWindowInfo],
        total_windows: usize,
        sys: &SystemSnapshot,
        notifs: &NotificationSnapshot,
        updates: &UpdateStatus,
        clock_str: &str,
        date_str: &str,
    ) {
        let ph = config.panel_height.clamp(34, 56);
        let dynamic_classic = config.dynamic_classic_on_expand && self.dynamic_classic_active;
        let floating = config.shelf_style == ShelfStyle::Floating && !dynamic_classic;
        let draw_left = matches!(
            panel_role,
            PanelSpanRole::Full | PanelSpanRole::SpanLeft | PanelSpanRole::AppsOnlyLeft
        );
        let draw_right = matches!(panel_role, PanelSpanRole::Full | PanelSpanRole::SpanRight);
        let spanned = matches!(
            panel_role,
            PanelSpanRole::SpanLeft | PanelSpanRole::SpanMiddle | PanelSpanRole::SpanRight
        );
        let left_margin = if floating && !spanned { 14 } else { 0 };
        let right_margin = if floating && !spanned { 14 } else { 0 };
        let v_margin = if floating { 8 } else { 0 };
        let full_pw = (output_geo.size.w - left_margin - right_margin).max(200);
        let pw = if floating && !spanned && config.taskbar_dynamic_width {
            let (target_pw, min_fit_pw) = self.measure_panel_desired_width(
                output_geo,
                panel_role,
                config,
                active_ws,
                ws_counts,
                tasks,
                total_windows,
                sys,
                notifs,
                updates,
                clock_str,
                date_str,
            );
            self.panel_width_target = target_pw as f32;
            if self.panel_width_cur <= 1.0 || !config.animations_enabled {
                self.panel_width_cur = target_pw as f32;
            } else if self.panel_width_cur < min_fit_pw as f32 {
                self.panel_width_cur = min_fit_pw as f32;
            }
            (self.panel_width_cur.round() as i32).clamp(min_fit_pw, full_pw)
        } else {
            self.panel_width_target = full_pw as f32;
            self.panel_width_cur = full_pw as f32;
            full_pw
        };
        let render_pos = self.visual_panel_pos.unwrap_or(config.panel_position);
        let py = output_geo.loc.y
            + match render_pos {
                PanelPosition::Top => v_margin,
                PanelPosition::Bottom => (output_geo.size.h - ph - v_margin).max(0),
            };
        let px = if floating && !spanned && config.taskbar_dynamic_width {
            output_geo.loc.x + ((output_geo.size.w - pw) / 2).max(14)
        } else {
            output_geo.loc.x + left_margin
        };
        self.panel_rect = Rectangle::new((px, py).into(), (pw, ph).into());

        let this_panel_hovered = self.hovered_panel_key.as_deref() == Some(panel_key);
        let panel_hovered_anim_key = if this_panel_hovered {
            self.hovered_anim_key.as_deref()
        } else {
            None
        };
        let panel_hovered_app_ws_idx = if this_panel_hovered {
            self.hovered_app_ws_idx
        } else {
            None
        };
        let panel_dragging_app_ws_idx = if self.dragging_panel_key.as_deref() == Some(panel_key) {
            self.dragging_app_ws_idx
        } else {
            None
        };

        let anim_sig: String = self
            .tile_hover_anim
            .iter()
            .filter(|(_, v)| **v > 0.001)
            .map(|(k, v)| format!("{k}:{}", (*v * 64.0).round() as i32))
            .chain(
                self.app_tile_anim
                    .iter()
                    .filter(|(_, v)| **v > 0.001)
                    .map(|(k, v)| format!("a{k}:{}", (*v * 118.0).round() as i32)),
            )
            .collect::<Vec<_>>()
            .join(",");
        let panel_hovered_hit = if this_panel_hovered {
            self.hovered_hit_id.unwrap_or(usize::MAX)
        } else {
            usize::MAX
        };
        let dim_q = ((self.panel_idle_dim_alpha.clamp(0.0, 0.72) * 20.0).round() as u8).min(14);
        let sig = [
            format!("{pw}x{ph}@{px},{py}:{:?}:{:?}:{hit_base}:{:?}:{dynamic_classic}:{}:{}:{:?}:{dim_q}", render_pos, panel_role, config.shelf_style, config.panel_opacity, config.corner_radius, config.accent_theme),
            format!("{active_ws}:{:?}:{:?}:{total_windows}:{:?}:{clock_str}:{date_str}:{}", ws_counts, tasks, self.active_popup, config.layout_mode.short_label()),
            format!("{}:{}:{}:{}:{}:{}:{:?}", sys.version, panel_hovered_hit, notifs.version, config.notifications_dnd, config.hide_silent_notifications_in_status_bar, updates.local_update_ready, updates.github_latest_tag),
            format!("{}:{}:{}:{}:{}:{:?}", config.taskbar_quick_tiles.join(","), config.hidden_quick_tiles.join(","), self.visible_workspace_count, config.initial_visible_workspaces, panel_hovered_anim_key.unwrap_or(""), panel_hovered_app_ws_idx),
            format!("{}:{}:{:?}:{:?}:{:?}:{:?}:{}:{:?}:{:?}:{:?}:{anim_sig}", self.has_new_apps_dot, config.minimal_view_enabled, config.taskbar_app_alignment, config.taskbar_expansion_mode, config.taskbar_app_tile_style, config.multi_monitor_taskbar, config.taskbar_dynamic_width, (self.taskbar_edit_mode, &self.dragging_taskbar_tile, panel_dragging_app_ws_idx), self.dragging_taskbar_hover_idx, self.dragging_app_hover_idx),
        ]
        .join("|");
        if sig == self.panel_signature && self.panel_buffer.is_some() {
            return;
        }
        self.panel_signature = sig;
        self.panel_hits.clear();
        self.taskbar_tile_slots.clear();
        self.app_tile_slots.clear();

        let needed = (pw * ph * 4) as usize;
        if self.panel_pixels.len() != needed {
            self.panel_pixels.resize(needed, 0);
        } else {
            self.panel_pixels.fill(0);
        }
        let buf = &mut self.panel_pixels;
        let accent = config.accent_rgb();
        let bg_a = if dynamic_classic {
            255
        } else {
            config.panel_opacity.clamp(120, 250)
        };
        let radius = if floating && !spanned {
            config.corner_radius.clamp(6, 18)
        } else {
            0
        };

        fill_rounded_rect(buf, pw, ph, 0, 0, pw, ph, radius, [11, 15, 28, bg_a]);
        if floating && !spanned {
            stroke_rounded_rect(buf, pw, ph, 0, 0, pw, ph, radius, 1, [82, 108, 160, 125]);
        } else {
            let border_y = match render_pos {
                PanelPosition::Top => ph - 1,
                PanelPosition::Bottom => 0,
            };
            fill_rounded_rect(buf, pw, ph, 0, border_y, pw, 1, 0, [74, 96, 142, 115]);
        }

        let mut next_id = hit_base;
        let btn_h = ph - 10;
        let btn_y = 5;
        let mut cursor_x = 10;
        let mut ws_end_x = 10;

        if draw_left {

        // 1. ChromeOS-style Launcher Circle/Pill Button
        let start_w = 88;
        let start_active = self.active_popup == ActivePopup::StartMenu;
        let start_hover = self.hovered_hit_id == Some(next_id);
        let start_bg = if start_active {
            [accent[0], accent[1], accent[2], 240]
        } else if start_hover {
            [accent[0], accent[1], accent[2], 160]
        } else {
            [28, 36, 58, 225]
        };
        fill_rounded_rect(buf, pw, ph, cursor_x, btn_y, start_w, btn_h, 14, start_bg);
        let cy = btn_y + btn_h / 2;
        fill_circle(buf, pw, ph, cursor_x + 17, cy, 8, [235, 242, 255, 55]);
        fill_circle(buf, pw, ph, cursor_x + 17, cy, 4, [248, 250, 255, 250]);
        self.painter.draw_text(
            buf,
            pw,
            ph,
            cursor_x + 30,
            btn_y + (btn_h - 14) / 2,
            52,
            "Apps",
            13.5,
            [245, 248, 255, 255],
        );
        if self.has_new_apps_dot {
            let dot_x = cursor_x + start_w - 13;
            fill_circle(buf, pw, ph, dot_x, cy, 5, [255, 255, 255, 195]);
            fill_circle(buf, pw, ph, dot_x, cy, 4, [accent[0], accent[1], accent[2], 255]);
        }
        self.anchor_start = px + cursor_x + start_w / 2;
        self.panel_hits.push(HitRegion {
            rect: Rectangle::new((px + cursor_x, py + btn_y).into(), (start_w, btn_h).into()),
            action: UiAction::ToggleStartMenu,
            right_action: Some(UiAction::OpenContextMenu {
                target: ContextTarget::Desktop,
                pos: (px + cursor_x, py + btn_y),
            }),
            scroll_action: None,
            id: next_id,
        });
        next_id += 1;
        cursor_x += start_w + 6;

        // 1b. Multitasking Overview ("View") Button
        let tv_w = 54;
        let tv_active = self.active_popup == ActivePopup::TaskView;
        let tv_hover = self.hovered_hit_id == Some(next_id);
        let tv_bg = if tv_active {
            [accent[0], accent[1], accent[2], 235]
        } else if tv_hover {
            [48, 60, 92, 225]
        } else {
            [24, 31, 50, 220]
        };
        fill_rounded_rect(buf, pw, ph, cursor_x, btn_y, tv_w, btn_h, 11, tv_bg);
        let tv_tx = cursor_x + (tv_w - self.painter.measure_text("View", 11.5)) / 2;
        self.painter.draw_text(
            buf,
            pw,
            ph,
            tv_tx,
            btn_y + (btn_h - 12) / 2,
            tv_w - 6,
            "View",
            11.5,
            [236, 242, 255, 255],
        );
        self.anchor_taskview = px + cursor_x + tv_w / 2;
        self.panel_hits.push(HitRegion {
            rect: Rectangle::new((px + cursor_x, py + btn_y).into(), (tv_w, btn_h).into()),
            action: UiAction::ToggleTaskView,
            right_action: Some(UiAction::ShowDesktop),
            scroll_action: None,
            id: next_id,
        });
        next_id += 1;
        cursor_x += tv_w + 8;

        // 2. Dynamic Workspace Pills (initial 5/6 + occupied + '+' expander up to 9, with hover 'x' on extra views)
        let ws_w = 22;
        let initial_ws = config.effective_initial_visible_workspaces();
        let highest_occupied = (0..9)
            .rev()
            .find(|&ws| ws_counts[ws] > 0 || ws == active_ws)
            .unwrap_or(0);
        let shown_ws = self
            .visible_workspace_count
            .max(initial_ws)
            .max(highest_occupied + 1)
            .clamp(1, 9);
        for ws in 0..shown_ws {
            let switch_id = next_id;
            let close_id = next_id + 1;
            let is_active = ws == active_ws;
            let has_windows = ws_counts[ws] > 0;
            let closeable = ws >= initial_ws && shown_ws > 1;
            let close_anim_t = if closeable {
                Self::ws_anim_key(ws)
                    .and_then(|k| self.tile_hover_anim.get(k).copied())
                    .unwrap_or(0.0)
            } else {
                0.0
            };
            let u = close_anim_t.clamp(0.0, 1.0);
            let eased = u * u * (3.0 - 2.0 * u);
            let extra_w = (18.0 * eased).round() as i32;
            let pill_w = ws_w + extra_w;
            let hovered = self.hovered_hit_id == Some(switch_id)
                || self.hovered_hit_id == Some(close_id)
                || (closeable && close_anim_t > 0.05);
            let bg = if is_active {
                [accent[0], accent[1], accent[2], 230]
            } else if hovered {
                [48, 60, 92, 225]
            } else if has_windows {
                [26, 34, 54, 215]
            } else {
                [18, 23, 38, 145]
            };
            fill_rounded_rect(buf, pw, ph, cursor_x, btn_y + 2, pill_w, btn_h - 4, 8, bg);
            if has_windows && !is_active {
                fill_circle(
                    buf,
                    pw,
                    ph,
                    cursor_x + ws_w / 2,
                    btn_y + btn_h - 4,
                    2,
                    [accent[0], accent[1], accent[2], 245],
                );
            }
            let txt_col = if is_active || has_windows {
                [242, 246, 255, 255]
            } else {
                [128, 142, 174, 210]
            };
            self.painter.draw_text(
                buf,
                pw,
                ph,
                cursor_x + 7,
                btn_y + (btn_h - 12) / 2,
                14,
                &(ws + 1).to_string(),
                12.0,
                txt_col,
            );
            let show_close_btn = closeable && extra_w >= 11;
            let switch_hit_w = if show_close_btn { pill_w - 17 } else { pill_w };
            self.panel_hits.push(HitRegion {
                rect: Rectangle::new((px + cursor_x, py + btn_y).into(), (switch_hit_w, btn_h).into()),
                action: UiAction::SwitchWorkspace(ws),
                right_action: None,
                scroll_action: None,
                id: switch_id,
            });
            if show_close_btn {
                let cx_x = cursor_x + pill_w - 17;
                let close_hover = self.hovered_hit_id == Some(close_id);
                let close_bg = if close_hover {
                    [208, 66, 86, 240]
                } else {
                    [72, 86, 122, 195]
                };
                fill_rounded_rect(buf, pw, ph, cx_x, btn_y + 5, 14, btn_h - 10, 5, close_bg);
                self.painter.draw_text_monochrome(
                    buf,
                    pw,
                    ph,
                    cx_x + 3,
                    btn_y + (btn_h - 11) / 2,
                    11,
                    "x",
                    10.5,
                    [250, 252, 255, 255],
                );
                self.panel_hits.push(HitRegion {
                    rect: Rectangle::new((px + cx_x, py + btn_y).into(), (17, btn_h).into()),
                    action: UiAction::CloseWorkspace(ws),
                    right_action: None,
                    scroll_action: None,
                    id: close_id,
                });
            }
            next_id += 2;
            cursor_x += pill_w + 3;
        }
        if shown_ws < 9 {
            let plus_hover = self.hovered_hit_id == Some(next_id);
            let plus_bg = if plus_hover {
                [accent[0], accent[1], accent[2], 210]
            } else {
                [24, 32, 52, 200]
            };
            fill_rounded_rect(buf, pw, ph, cursor_x, btn_y + 2, ws_w, btn_h - 4, 8, plus_bg);
            self.painter.draw_text_monochrome(
                buf,
                pw,
                ph,
                cursor_x + 7,
                btn_y + (btn_h - 13) / 2,
                14,
                "+",
                12.5,
                [232, 240, 255, 255],
            );
            self.panel_hits.push(HitRegion {
                rect: Rectangle::new((px + cursor_x, py + btn_y).into(), (ws_w, btn_h).into()),
                action: UiAction::ExpandWorkspaceSlot,
                right_action: None,
                scroll_action: None,
                id: next_id,
            });
            next_id += 1;
            cursor_x += ws_w + 3;
        }
            ws_end_x = cursor_x + 4;
            cursor_x += 10;
        }

        // 3. Right ChromeOS Status Tray (right-to-left)
        let mut right_x = pw - 10;
        if draw_right {

        // Power Emoji-Only Icon Pill (⏻︎) with smooth hover glow/expand
        let pwr_active = self.active_popup == ActivePopup::PowerMenu;
        let pwr_hover = self.hovered_hit_id == Some(next_id);
        let pwr_bg = if pwr_active {
            [215, 68, 86, 235]
        } else if pwr_hover {
            [180, 58, 76, 205]
        } else {
            [32, 38, 56, 215]
        };
        if let Some((pwr_x, pwr_w)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
            buf,
            pw,
            ph,
            &mut right_x,
            cursor_x,
            btn_y,
            btn_h,
            "power",
            "\u{23FB}\u{FE0E}",
            "",
            pwr_bg,
            [248, 242, 248, 255],
            [248, 242, 248, 255],
            None,
            None,
        ) {
            self.anchor_power = px + pwr_x + pwr_w / 2;
            self.panel_hits.push(HitRegion {
                rect: Rectangle::new((px + pwr_x, py + btn_y).into(), (pwr_w, btn_h).into()),
                action: UiAction::TogglePowerMenu,
                right_action: None,
                scroll_action: None,
                id: next_id,
            });
            next_id += 1;
            right_x -= 6;
        }

        // Clock & Date Pill (Clickable -> opens Calendar & Clock popover anchored right at pill!)
        let clock_label = format!("{clock_str}  {date_str}");
        let clock_w = (self.painter.measure_text(&clock_label, 12.5) + 20).max(118);
        right_x -= clock_w;
        let clock_active = self.active_popup == ActivePopup::CalendarClock;
        let clock_hover = self.hovered_hit_id == Some(next_id);
        let clock_bg = if clock_active {
            [accent[0], accent[1], accent[2], 235]
        } else if clock_hover {
            [48, 60, 92, 225]
        } else {
            [24, 31, 50, 220]
        };
        fill_rounded_rect(buf, pw, ph, right_x, btn_y, clock_w, btn_h, 10, clock_bg);
        self.painter.draw_text(
            buf,
            pw,
            ph,
            right_x + 10,
            btn_y + (btn_h - 13) / 2,
            clock_w - 14,
            &clock_label,
            12.5,
            [236, 242, 255, 255],
        );
        self.anchor_clock = px + right_x + clock_w / 2;
        self.panel_hits.push(HitRegion {
            rect: Rectangle::new((px + right_x, py + btn_y).into(), (clock_w, btn_h).into()),
            action: UiAction::ToggleCalendar,
            right_action: Some(UiAction::ShowDesktop),
            scroll_action: None,
            id: next_id,
        });
        next_id += 1;
        right_x -= 6;

        // Default anchors when any customizable pill is hidden by user configuration
        let fallback_anchor = px + right_x;
        self.anchor_notif = fallback_anchor;
        self.anchor_active = fallback_anchor;
        self.anchor_control = fallback_anchor;
        self.anchor_bt = fallback_anchor;
        self.anchor_net = fallback_anchor;
        self.anchor_bri = fallback_anchor;
        self.anchor_vol = fallback_anchor;
        self.anchor_media = fallback_anchor;

        if self.taskbar_edit_mode {
            let lock_lbl = "🔓 Edit Mode (Lock)";
            let lock_w = (self.painter.measure_text(lock_lbl, 11.0) + 18).clamp(112, 152);
            if right_x - lock_w > cursor_x + 48 {
                right_x -= lock_w;
                fill_rounded_rect(buf, pw, ph, right_x, btn_y, lock_w, btn_h, 10, [212, 142, 36, 235]);
                let ltx = right_x + (lock_w - self.painter.measure_text(lock_lbl, 11.0)) / 2;
                self.painter.draw_text(
                    buf,
                    pw,
                    ph,
                    ltx,
                    btn_y + (btn_h - 12) / 2,
                    lock_w - 8,
                    lock_lbl,
                    11.0,
                    [250, 252, 255, 255],
                );
                self.panel_hits.push(HitRegion {
                    rect: Rectangle::new((px + right_x, py + btn_y).into(), (lock_w, btn_h).into()),
                    action: UiAction::ToggleTaskbarEditMode,
                    right_action: Some(UiAction::ToggleTaskbarEditMode),
                    scroll_action: None,
                    id: next_id,
                });
                next_id += 1;
                right_x -= 6;
            }
        }

        // Customizable right-side Quick Access pills rendered right-to-left so config array order
        // matches left-to-right visual order on the panel. All tiles start as compact monochrome
        // icons to maximize bar space and smoothly expand on hover / active state.
        let ordered_tiles = config.effective_taskbar_tiles();
        let mut rev_slots: Vec<(String, Rectangle<i32, Logical>)> = Vec::new();
        for tile_id in ordered_tiles.iter().rev() {
            let prev_right_x = right_x;
            match tile_id.as_str() {
                "notif" => {
                    let has_update = updates.local_update_ready || updates.github_latest_tag.is_some();
                    let notif_active = self.active_popup == ActivePopup::Notifications;
                    let notif_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("notif");
                    let notif_icon = if config.notifications_dnd {
                        "\u{1F515}\u{FE0E}"
                    } else {
                        "\u{1F514}\u{FE0E}"
                    };
                    let notif_detail = if has_update && notifs.status_bar_unread_count > 0 {
                        format!("Upd {}", notifs.status_bar_unread_count)
                    } else if has_update {
                        "Upd Ready".to_string()
                    } else if config.notifications_dnd {
                        "DND On".to_string()
                    } else if notifs.cooldown_active && notifs.cooldown_received_count > 0 {
                        format!("Cool +{}", notifs.cooldown_received_count)
                    } else if notifs.cooldown_active {
                        format!("Cool {}s", notifs.cooldown_remaining_secs)
                    } else if notifs.status_bar_unread_count > 0 {
                        format!("{} Unread", notifs.status_bar_unread_count)
                    } else if !notifs.items.is_empty() && !config.hide_silent_notifications_in_status_bar {
                        format!("{} Notif", notifs.items.len())
                    } else {
                        "Notif".to_string()
                    };
                    let notif_bg = if notif_active {
                        [accent[0], accent[1], accent[2], 235]
                    } else if has_update {
                        [38, 96, 82, 230]
                    } else if notifs.cooldown_active {
                        [74, 58, 104, 230]
                    } else if notif_hover {
                        [48, 60, 92, 225]
                    } else if notifs.status_bar_unread_count > 0 && !config.notifications_dnd {
                        [34, 48, 82, 230]
                    } else {
                        [24, 31, 50, 220]
                    };
                    let dot_col = if has_update {
                        Some([72, 226, 152, 255])
                    } else if config.notifications_dnd {
                        None
                    } else if notifs.cooldown_active {
                        Some([245, 184, 72, 255])
                    } else if notifs.status_bar_unread_count > 0 {
                        Some([accent[0], accent[1], accent[2], 255])
                    } else {
                        None
                    };
                    let icon_col = if config.notifications_dnd {
                        [156, 168, 198, 220]
                    } else {
                        [232, 240, 255, 255]
                    };
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "notif",
                        notif_icon,
                        &notif_detail,
                        notif_bg,
                        icon_col,
                        [228, 236, 254, 255],
                        None,
                        dot_col,
                    ) {
                        self.anchor_notif = px + tx + tw / 2;
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("notif".to_string())
                            } else {
                                UiAction::ToggleNotifications
                            },
                            right_action: Some(UiAction::OpenContextMenu {
                                target: ContextTarget::TaskbarPanel {
                                    tile_id: Some("notif".to_string()),
                                },
                                pos: (px + tx, py),
                            }),
                            scroll_action: None,
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                "bg_processes" => {
                    let bg_count = sys.bg_apps.len();
                    let act_active = self.active_popup == ActivePopup::ActiveApps;
                    let act_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("bg_processes");
                    let active_detail = if total_windows > 0 {
                        format!("{} Win · {} Bg", total_windows, bg_count)
                    } else {
                        format!("{} Active", bg_count)
                    };
                    let act_bg = if act_active {
                        [accent[0], accent[1], accent[2], 235]
                    } else if act_hover {
                        [48, 60, 92, 225]
                    } else {
                        [24, 31, 50, 220]
                    };
                    let dot = if total_windows > 0 || bg_count > 0 {
                        Some([56, 204, 142, 255])
                    } else {
                        None
                    };
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "bg_processes",
                        "\u{1F4BB}\u{FE0E}",
                        &active_detail,
                        act_bg,
                        [228, 236, 254, 255],
                        [228, 236, 254, 255],
                        None,
                        dot,
                    ) {
                        self.anchor_active = px + tx + tw / 2;
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("bg_processes".to_string())
                            } else {
                                UiAction::ToggleActiveApps
                            },
                            right_action: Some(UiAction::OpenContextMenu {
                                target: ContextTarget::TaskbarPanel {
                                    tile_id: Some("bg_processes".to_string()),
                                },
                                pos: (px + tx, py),
                            }),
                            scroll_action: None,
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                "control" => {
                    let set_active = matches!(
                        self.active_popup,
                        ActivePopup::QuickSettings | ActivePopup::ControlCenter
                    );
                    let set_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("control");
                    let set_bg = if set_active {
                        [accent[0], accent[1], accent[2], 235]
                    } else if set_hover {
                        [48, 60, 92, 225]
                    } else {
                        [28, 36, 56, 220]
                    };
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "control",
                        "\u{2699}\u{FE0E}",
                        "Settings",
                        set_bg,
                        [240, 244, 255, 255],
                        [232, 240, 255, 255],
                        None,
                        None,
                    ) {
                        self.anchor_control = px + tx + tw / 2;
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("control".to_string())
                            } else {
                                UiAction::ToggleQuickSettings
                            },
                            right_action: Some(UiAction::OpenContextMenu {
                                target: ContextTarget::TaskbarPanel {
                                    tile_id: Some("control".to_string()),
                                },
                                pos: (px + tx, py),
                            }),
                            scroll_action: None,
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                "bluetooth" => {
                    let bt_active = self.active_popup == ActivePopup::Bluetooth;
                    let bt_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("bluetooth");
                    let bt_connected = sys.bluetooth_on && !sys.bluetooth_connected_device.is_empty();
                    let bt_icon = if bt_connected || sys.bluetooth_on {
                        "\u{1F3A7}\u{FE0E}"
                    } else {
                        "\u{1F517}\u{FE0E}"
                    };
                    let bt_detail = if bt_connected {
                        sys.bluetooth_connected_device.chars().take(18).collect()
                    } else if sys.bluetooth_on {
                        "BT On".to_string()
                    } else {
                        "BT Off".to_string()
                    };
                    let bt_bg = if bt_active {
                        [accent[0], accent[1], accent[2], 235]
                    } else if bt_hover {
                        [48, 60, 92, 225]
                    } else {
                        [24, 31, 50, 215]
                    };
                    let bt_fg = if sys.bluetooth_on {
                        [228, 238, 255, 255]
                    } else {
                        [150, 164, 196, 200]
                    };
                    let bt_dot = if bt_connected {
                        Some([72, 226, 152, 255])
                    } else if sys.bluetooth_on {
                        Some([96, 168, 255, 255])
                    } else {
                        None
                    };
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "bluetooth",
                        bt_icon,
                        &bt_detail,
                        bt_bg,
                        bt_fg,
                        bt_fg,
                        None,
                        bt_dot,
                    ) {
                        self.anchor_bt = px + tx + tw / 2;
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("bluetooth".to_string())
                            } else {
                                UiAction::ToggleBluetoothPopup
                            },
                            right_action: if self.taskbar_edit_mode {
                                Some(UiAction::OpenContextMenu {
                                    target: ContextTarget::TaskbarPanel {
                                        tile_id: Some("bluetooth".to_string()),
                                    },
                                    pos: (px + tx, py),
                                })
                            } else {
                                Some(UiAction::ToggleBluetooth)
                            },
                            scroll_action: None,
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                "wifi" => {
                    let net_active = self.active_popup == ActivePopup::NetworkBt;
                    let net_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("wifi");
                    let net_connected = sys.wifi_enabled
                        && !sys.network_label.eq_ignore_ascii_case("Offline")
                        && !sys.network_label.eq_ignore_ascii_case("Net Off");
                    let net_icon = if net_connected {
                        "\u{1F4F6}\u{FE0E}"
                    } else if sys.wifi_enabled {
                        "\u{1F4E1}\u{FE0E}"
                    } else {
                        "\u{1F6AB}\u{FE0E}"
                    };
                    let net_detail = if net_connected {
                        sys.network_label.chars().take(18).collect()
                    } else if sys.wifi_enabled {
                        "Wi-Fi".to_string()
                    } else {
                        "Offline".to_string()
                    };
                    let net_bg = if net_active {
                        [accent[0], accent[1], accent[2], 235]
                    } else if net_hover {
                        [48, 60, 92, 225]
                    } else {
                        [24, 31, 50, 215]
                    };
                    let net_fg = if net_connected || sys.wifi_enabled {
                        [222, 232, 250, 255]
                    } else {
                        [150, 164, 196, 200]
                    };
                    let net_dot = if net_connected {
                        Some([72, 226, 152, 255])
                    } else {
                        None
                    };
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "wifi",
                        net_icon,
                        &net_detail,
                        net_bg,
                        net_fg,
                        net_fg,
                        None,
                        net_dot,
                    ) {
                        self.anchor_net = px + tx + tw / 2;
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("wifi".to_string())
                            } else {
                                UiAction::ToggleNetworkPopup
                            },
                            right_action: Some(UiAction::OpenContextMenu {
                                target: ContextTarget::TaskbarPanel {
                                    tile_id: Some("wifi".to_string()),
                                },
                                pos: (px + tx, py),
                            }),
                            scroll_action: None,
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                "bright" => {
                    let bri_active = self.active_popup == ActivePopup::Brightness;
                    let bri_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("bright");
                    let bri_detail = format!("{}%", sys.brightness_pct);
                    let bri_bg = if bri_active {
                        [accent[0], accent[1], accent[2], 235]
                    } else if bri_hover {
                        [48, 60, 92, 225]
                    } else {
                        [24, 31, 50, 215]
                    };
                    let bri_ratio = ((sys.brightness_pct.min(100) as f32) / 100.0, [242, 208, 112, 255]);
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "bright",
                        "\u{2600}\u{FE0E}",
                        &bri_detail,
                        bri_bg,
                        [242, 220, 152, 255],
                        [242, 220, 152, 255],
                        Some(bri_ratio),
                        None,
                    ) {
                        self.anchor_bri = px + tx + tw / 2;
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("bright".to_string())
                            } else {
                                UiAction::ToggleBrightnessPopup
                            },
                            right_action: Some(UiAction::OpenContextMenu {
                                target: ContextTarget::TaskbarPanel {
                                    tile_id: Some("bright".to_string()),
                                },
                                pos: (px + tx, py),
                            }),
                            scroll_action: Some((
                                UiAction::AdjustBrightness(5),
                                UiAction::AdjustBrightness(-5),
                            )),
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                "vol" => {
                    let (vol_pct, vol_muted) = sys.default_output_vol();
                    let vol_active = self.active_popup == ActivePopup::AudioMixer;
                    let vol_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("vol");
                    let vol_icon = if vol_muted {
                        "\u{1F507}\u{FE0E}"
                    } else if vol_pct < 35 {
                        "\u{1F509}\u{FE0E}"
                    } else {
                        "\u{1F50A}\u{FE0E}"
                    };
                    let vol_detail = if vol_muted {
                        format!("Mute {}%", vol_pct)
                    } else {
                        format!("{}%", vol_pct)
                    };
                    let vol_bg = if vol_active {
                        [accent[0], accent[1], accent[2], 235]
                    } else if vol_hover {
                        [48, 60, 92, 225]
                    } else if vol_muted {
                        [92, 42, 56, 210]
                    } else {
                        [26, 35, 58, 220]
                    };
                    let bar = if vol_muted {
                        Some((0.0, [accent[0], accent[1], accent[2], 120]))
                    } else {
                        Some(((vol_pct.min(100) as f32) / 100.0, [accent[0], accent[1], accent[2], 255]))
                    };
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "vol",
                        vol_icon,
                        &vol_detail,
                        vol_bg,
                        [236, 242, 255, 255],
                        [236, 242, 255, 255],
                        bar,
                        None,
                    ) {
                        self.anchor_vol = px + tx + tw / 2;
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("vol".to_string())
                            } else {
                                UiAction::ToggleAudioMixer
                            },
                            right_action: Some(UiAction::OpenContextMenu {
                                target: ContextTarget::TaskbarPanel {
                                    tile_id: Some("vol".to_string()),
                                },
                                pos: (px + tx, py),
                            }),
                            scroll_action: Some((
                                UiAction::AdjustDefaultVol(5),
                                UiAction::AdjustDefaultVol(-5),
                            )),
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                "media" => {
                    let media_active = self.active_popup == ActivePopup::MediaPlayer;
                    let player = sys.playing_media_player().or_else(|| sys.current_media_player());
                    let show_media = match player {
                        Some(p) => {
                            (p.is_playing() && !is_media_player_window_visible(p, tasks))
                                || self.taskbar_edit_mode
                                || media_active
                        }
                        None => self.taskbar_edit_mode || media_active,
                    };
                    if !show_media {
                        continue;
                    }
                    let media_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("media");
                    let is_playing = player.is_some_and(|p| p.is_playing());
                    let media_icon = if let Some(p) = player {
                        if p.is_playing() {
                            "\u{25B6}\u{FE0E}"
                        } else {
                            "\u{23F8}\u{FE0E}"
                        }
                    } else {
                        "\u{1F3B5}\u{FE0E}"
                    };
                    let media_detail = if let Some(p) = player {
                        let track_raw = if !p.title.trim().is_empty() {
                            p.title.trim()
                        } else {
                            p.identity.trim()
                        };
                        track_raw.chars().take(18).collect()
                    } else {
                        "Media".to_string()
                    };
                    let media_bg = if media_active {
                        [accent[0], accent[1], accent[2], 235]
                    } else if media_hover {
                        [48, 60, 92, 225]
                    } else if is_playing {
                        [34, 48, 78, 228]
                    } else {
                        [24, 31, 50, 215]
                    };
                    let media_dot = if is_playing {
                        Some([accent[0], accent[1], accent[2], 255])
                    } else {
                        None
                    };
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "media",
                        media_icon,
                        &media_detail,
                        media_bg,
                        [236, 242, 255, 255],
                        [236, 242, 255, 255],
                        None,
                        media_dot,
                    ) {
                        self.anchor_media = px + tx + tw / 2;
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("media".to_string())
                            } else {
                                UiAction::ToggleMediaPopup
                            },
                            right_action: Some(UiAction::OpenContextMenu {
                                target: ContextTarget::TaskbarPanel {
                                    tile_id: Some("media".to_string()),
                                },
                                pos: (px + tx, py),
                            }),
                            scroll_action: None,
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                "float" => {
                    let mode_label = config.layout_mode.short_label();
                    let mode_hover = self.hovered_hit_id == Some(next_id)
                        || panel_hovered_anim_key == Some("float");
                    let mode_bg = if mode_hover {
                        [accent[0], accent[1], accent[2], 185]
                    } else {
                        [28, 36, 56, 215]
                    };
                    if let Some((tx, tw)) = Self::draw_compact_animated_tile(&mut self.painter, &self.tile_hover_anim, 
                        buf,
                        pw,
                        ph,
                        &mut right_x,
                        cursor_x,
                        btn_y,
                        btn_h,
                        "float",
                        "\u{229E}\u{FE0E}",
                        mode_label,
                        mode_bg,
                        [232, 240, 255, 255],
                        [232, 240, 255, 255],
                        None,
                        None,
                    ) {
                        let slot_rect = Rectangle::new((px + tx, py + btn_y).into(), (tw, btn_h).into());
                        self.panel_hits.push(HitRegion {
                            rect: slot_rect,
                            action: if self.taskbar_edit_mode {
                                UiAction::BeginTaskbarTileDrag("float".to_string())
                            } else {
                                UiAction::CycleLayoutMode
                            },
                            right_action: Some(UiAction::OpenContextMenu {
                                target: ContextTarget::TaskbarPanel {
                                    tile_id: Some("float".to_string()),
                                },
                                pos: (px + tx, py),
                            }),
                            scroll_action: None,
                            id: next_id,
                        });
                        next_id += 1;
                        right_x -= 6;
                    }
                }
                _ => {}
            }
            if right_x < prev_right_x {
                let tile_x = right_x + 6;
                let tile_w = prev_right_x - tile_x;
                let global_slot = Rectangle::new((px + tile_x, py + btn_y).into(), (tile_w, btn_h).into());
                if self.taskbar_edit_mode {
                    let is_dragged = self.dragging_taskbar_tile.as_deref() == Some(tile_id.as_str());
                    stroke_rounded_rect(
                        buf,
                        pw,
                        ph,
                        tile_x,
                        btn_y,
                        tile_w,
                        btn_h,
                        10,
                        1,
                        if is_dragged {
                            [255, 210, 84, 255]
                        } else {
                            [245, 184, 72, 185]
                        },
                    );
                }
                rev_slots.push((tile_id.clone(), global_slot));
            }
        }
        rev_slots.reverse();
        if self.taskbar_edit_mode {
            if let Some(hover_idx) = self.dragging_taskbar_hover_idx {
                if let Some((_, slot_rect)) = rev_slots.get(hover_idx) {
                    let local_x = slot_rect.loc.x - px;
                    stroke_rounded_rect(
                        buf,
                        pw,
                        ph,
                        local_x,
                        btn_y,
                        slot_rect.size.w,
                        btn_h,
                        10,
                        2,
                        [72, 236, 168, 255],
                    );
                }
            }
        }
        self.taskbar_tile_slots = rev_slots;
        right_x -= 4;
        } else {
            right_x = pw - 8;
        }

        // 4. Configurable App Shelf (Left / Center / Right alignment + '|' border separators + real app icons)
        if config.taskbar_app_alignment == TaskbarAppAlignment::Left && draw_left {
            fill_rounded_rect(
                buf,
                pw,
                ph,
                ws_end_x,
                btn_y + 5,
                2,
                (btn_h - 10).max(12),
                1,
                [112, 140, 192, 165],
            );
        }
        let app_right_edge = if config.taskbar_app_alignment == TaskbarAppAlignment::Right
            && !tasks.is_empty()
            && right_x - cursor_x > 84
        {
            fill_rounded_rect(
                buf,
                pw,
                ph,
                right_x - 3,
                btn_y + 5,
                2,
                (btn_h - 10).max(12),
                1,
                [112, 140, 192, 165],
            );
            right_x - 10
        } else {
            right_x
        };
        let avail_w = (app_right_edge - cursor_x).max(0);
        if !tasks.is_empty() && avail_w > 40 {
            let all_zero_ws = tasks.len() > 1 && tasks.iter().all(|t| t.ws_index == 0);
            let compact_mode = config.taskbar_app_tile_style == TaskbarAppTileStyle::CompactSmart;
            let gap = if compact_mode
                && (tasks.len() as i32 * 38 + (tasks.len().saturating_sub(1) as i32) * 8) > avail_w
            {
                4
            } else {
                8
            };
            let expanded_uniform_w =
                ((avail_w - (tasks.len() as i32 - 1) * gap) / tasks.len() as i32).clamp(84, 190);
            let compact_base_w = 38i32;
            let smart_expanded_w =
                (avail_w / (tasks.len().clamp(1, 4) as i32)).clamp(118, 174);

            let mut protected_idx: Option<usize> = None;
            let mut tile_widths: Vec<i32> = tasks
                .iter()
                .enumerate()
                .map(|(idx, task)| {
                    if !compact_mode {
                        return expanded_uniform_w;
                    }
                    let target_idx = if all_zero_ws { idx } else { task.ws_index };
                    if panel_hovered_app_ws_idx == Some(target_idx)
                        || panel_dragging_app_ws_idx == Some(target_idx)
                    {
                        protected_idx = Some(idx);
                    }
                    let default_t = if task.focused
                        || panel_hovered_app_ws_idx == Some(target_idx)
                        || panel_dragging_app_ws_idx == Some(target_idx)
                    {
                        1.0
                    } else {
                        0.0
                    };
                    let anim_t = if config.animations_enabled {
                        self.app_tile_anim
                            .get(&target_idx)
                            .copied()
                            .unwrap_or(default_t)
                    } else {
                        default_t
                    };
                    // Symmetric S-curve preserves smoothstep(t) + smoothstep(1 - t) == 1.0
                    // so focus/hover handoffs never bulge or compress neighbors mid-flight.
                    let t = anim_t.clamp(0.0, 1.0);
                    let eased = t * t * (3.0 - 2.0 * t);
                    compact_base_w
                        + (((smart_expanded_w - compact_base_w) as f32) * eased).round() as i32
                })
                .collect();

            if !compact_mode {
                let shown_count =
                    ((avail_w + gap) / (expanded_uniform_w + gap)).clamp(1, tasks.len() as i32);
                tile_widths.truncate(shown_count as usize);
            } else {
                tile_widths = Self::fit_compact_tile_widths(
                    &tile_widths,
                    compact_base_w,
                    avail_w,
                    gap,
                    protected_idx,
                );
            }

            let shown_len = tile_widths.len();
            let total_shelf_w: i32 =
                tile_widths.iter().sum::<i32>() + (shown_len.saturating_sub(1) as i32) * gap;
            let display_mid_x = (output_geo.loc.x + output_geo.size.w / 2) - px;
            let mut sx = match config.taskbar_app_alignment {
                TaskbarAppAlignment::Left => cursor_x,
                TaskbarAppAlignment::Center => {
                    let ideal_sx = display_mid_x - (total_shelf_w / 2);
                    let max_sx = (app_right_edge - total_shelf_w).max(cursor_x);
                    ideal_sx.clamp(cursor_x, max_sx)
                }
                TaskbarAppAlignment::Right => (app_right_edge - total_shelf_w).max(cursor_x),
            };

            for (idx, (task, each_w)) in tasks.iter().zip(tile_widths.into_iter()).enumerate() {
                if sx + each_w > app_right_edge + 2 {
                    break;
                }
                let focus_id = next_id;
                let close_id = next_id + 1;
                let target_idx = if all_zero_ws { idx } else { task.ws_index };
                let hovered = self.hovered_hit_id == Some(focus_id)
                    || self.hovered_hit_id == Some(close_id)
                    || panel_hovered_app_ws_idx == Some(target_idx);
                let is_dragged = panel_dragging_app_ws_idx == Some(target_idx);
                let bg = if is_dragged {
                    [58, 78, 124, 250]
                } else if task.focused {
                    [42, 54, 86, 245]
                } else if hovered {
                    [34, 44, 72, 230]
                } else if task.minimized {
                    [16, 20, 34, 165]
                } else {
                    [22, 28, 46, 200]
                };
                fill_rounded_rect(buf, pw, ph, sx, btn_y, each_w, btn_h, 11, bg);
                if is_dragged {
                    stroke_rounded_rect(
                        buf,
                        pw,
                        ph,
                        sx,
                        btn_y,
                        each_w,
                        btn_h,
                        11,
                        2,
                        [72, 236, 168, 255],
                    );
                }

                // ChromeOS-style glowing dot/pill indicator under active window
                if task.focused {
                    let pill_w = if each_w <= 46 { 14 } else { 28 };
                    fill_rounded_rect(
                        buf,
                        pw,
                        ph,
                        sx + each_w / 2 - pill_w / 2,
                        btn_y + btn_h - 3,
                        pill_w,
                        3,
                        1,
                        [accent[0], accent[1], accent[2], 255],
                    );
                } else if task.minimized {
                    fill_circle(
                        buf,
                        pw,
                        ph,
                        sx + each_w / 2,
                        btn_y + btn_h - 3,
                        2,
                        [95, 110, 140, 160],
                    );
                } else {
                    fill_circle(
                        buf,
                        pw,
                        ph,
                        sx + each_w / 2,
                        btn_y + btn_h - 3,
                        2,
                        [150, 168, 204, 210],
                    );
                }

                // App icon: load real XDG/Desktop icon when available, falling back to `>_` / initial badge.
                let badge_r = (btn_h - 10).clamp(16, 22);
                let icon_x = sx + if each_w <= 46 {
                    ((each_w - badge_r) / 2).max(2)
                } else {
                    6
                };
                let icon_y = btn_y + (btn_h - badge_r) / 2;
                if let Some(icon_rgba) =
                    load_app_icon_rgba(&task.icon_name, &task.app_id, badge_r as u32)
                {
                    fill_rounded_rect(
                        buf,
                        pw,
                        ph,
                        icon_x,
                        icon_y,
                        badge_r,
                        badge_r,
                        6,
                        [24, 32, 52, 175],
                    );
                    blit_rgba_icon(
                        buf,
                        pw,
                        ph,
                        icon_x,
                        icon_y,
                        badge_r,
                        badge_r,
                        &icon_rgba,
                    );
                } else {
                    let badge_txt = if task.is_terminal {
                        ">_".to_string()
                    } else {
                        task.title
                            .chars()
                            .next()
                            .unwrap_or('W')
                            .to_uppercase()
                            .to_string()
                    };
                    let badge_font = if task.is_terminal { 10.5 } else { 11.5 };
                    let badge_col = if task.focused {
                        [accent[0], accent[1], accent[2], 240]
                    } else if task.is_terminal {
                        [32, 92, 108, 230]
                    } else {
                        [52, 66, 98, 220]
                    };
                    fill_rounded_rect(
                        buf,
                        pw,
                        ph,
                        icon_x,
                        icon_y,
                        badge_r,
                        badge_r,
                        6,
                        badge_col,
                    );
                    let itx = icon_x
                        + ((badge_r - self.painter.measure_text(&badge_txt, badge_font)) / 2).max(1);
                    self.painter.draw_text(
                        buf,
                        pw,
                        ph,
                        itx,
                        btn_y + (btn_h - 12) / 2,
                        badge_r,
                        &badge_txt,
                        badge_font,
                        [248, 250, 255, 255],
                    );
                }
                if task.always_on_top {
                    fill_circle(
                        buf,
                        pw,
                        ph,
                        icon_x + badge_r - 2,
                        btn_y + (btn_h - badge_r) / 2 + 2,
                        3,
                        [245, 198, 72, 255],
                    );
                }

                let show_title = each_w >= 76;
                let show_close = each_w >= 112;
                let slot_rect = Rectangle::new((px + sx, py + btn_y).into(), (each_w, btn_h).into());
                self.app_tile_slots.push((target_idx, slot_rect));

                if show_title {
                    let suffix = if task.minimized {
                        " ·Min"
                    } else if task.minimal_view {
                        " ·Card"
                    } else if task.always_on_top {
                        " ·Top"
                    } else if task.maximized {
                        " ·Max"
                    } else if task.floating {
                        " ·F"
                    } else {
                        ""
                    };
                    let title = if suffix.is_empty() {
                        task.title.clone()
                    } else {
                        format!("{}{}", task.title, suffix)
                    };
                    let title_max_w = if show_close {
                        each_w - badge_r - 32
                    } else {
                        each_w - badge_r - 16
                    };
                    if title_max_w > 14 {
                        self.painter.draw_text(
                            buf,
                            pw,
                            ph,
                            sx + badge_r + 12,
                            btn_y + (btn_h - 12) / 2,
                            title_max_w,
                            &title,
                            12.5,
                            if task.focused {
                                [248, 250, 255, 255]
                            } else if task.minimized {
                                [142, 156, 186, 200]
                            } else {
                                [192, 206, 234, 240]
                            },
                        );
                    }
                }

                let focus_hit_w = if show_close { each_w - 20 } else { each_w };
                self.panel_hits.push(HitRegion {
                    rect: Rectangle::new((px + sx, py + btn_y).into(), (focus_hit_w, btn_h).into()),
                    action: UiAction::FocusWindow(target_idx),
                    right_action: Some(UiAction::OpenContextMenu {
                        target: ContextTarget::TaskbarWindow(target_idx),
                        pos: (px + sx, py),
                    }),
                    scroll_action: None,
                    id: focus_id,
                });

                if show_close {
                    let close_hover = self.hovered_hit_id == Some(close_id);
                    let cx_btn = sx + each_w - 20;
                    if close_hover || task.focused {
                        if close_hover {
                            fill_rounded_rect(
                                buf,
                                pw,
                                ph,
                                cx_btn,
                                btn_y + 5,
                                16,
                                btn_h - 10,
                                5,
                                [200, 62, 82, 235],
                            );
                        }
                        self.painter.draw_text(
                            buf,
                            pw,
                            ph,
                            cx_btn + 4,
                            btn_y + (btn_h - 11) / 2,
                            12,
                            "x",
                            11.0,
                            if close_hover {
                                [255, 255, 255, 255]
                            } else {
                                [150, 165, 195, 210]
                            },
                        );
                    }
                    self.panel_hits.push(HitRegion {
                        rect: Rectangle::new((px + cx_btn, py + btn_y).into(), (20, btn_h).into()),
                        action: UiAction::CloseWindow(target_idx),
                        right_action: None,
                        scroll_action: None,
                        id: close_id,
                    });
                }

                // Keep a constant hit-ID stride per slot so expanding past `show_close`
                // never shifts downstream app or tray hit IDs mid-hover animation.
                next_id += 2;
                sx += each_w + gap;
            }
        }

        let mut panel_bytes = std::mem::take(&mut self.panel_pixels);
        if dim_q > 0 {
            let keep = (1.0 - (dim_q as f32 * 0.05)).clamp(0.28, 1.0);
            for px_rgba in panel_bytes.chunks_exact_mut(4) {
                if px_rgba[3] > 0 {
                    px_rgba[0] = ((px_rgba[0] as f32) * keep).round().clamp(0.0, 255.0) as u8;
                    px_rgba[1] = ((px_rgba[1] as f32) * keep).round().clamp(0.0, 255.0) as u8;
                    px_rgba[2] = ((px_rgba[2] as f32) * keep).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        update_memory_buffer(&mut self.panel_buffer, &mut self.panel_buf_size, (pw, ph), &panel_bytes);
        self.panel_pixels = panel_bytes;
    }

    #[allow(clippy::too_many_arguments)]
    fn ensure_popup(
        &mut self,
        panel_geo: Rectangle<i32, Logical>,
        popup_geo: Rectangle<i32, Logical>,
        config: &Config,
        ws_counts: &[usize; 9],
        tasks: &[TaskWindowInfo],
        global_windows: &[GlobalWindowInfo],
        apps: &[DesktopApp],
        sys: &SystemSnapshot,
        notifs: &NotificationSnapshot,
        updates: &UpdateStatus,
        clock_full_str: &str,
    ) {
        if self.active_popup == ActivePopup::None {
            self.popup_hits.clear();
            self.popup_signature.clear();
            return;
        }

        let ph = config.panel_height.clamp(34, 56);
        let edge_pad = if config.shelf_style == ShelfStyle::Floating {
            16
        } else {
            10
        };
        let shelf_y = |h: i32| -> i32 {
            panel_geo.loc.y
                + match config.panel_position {
                    PanelPosition::Top => ph + edge_pad,
                    PanelPosition::Bottom => (panel_geo.size.h - ph - h - edge_pad).max(10),
                }
        };
        let anchored_x = |center: i32, w: i32| -> i32 {
            let min_x = panel_geo.loc.x + 12;
            let max_x = (panel_geo.loc.x + panel_geo.size.w - w - 12).max(min_x);
            (center - w / 2).clamp(min_x, max_x)
        };
        let center_in_popup = |w: i32, h: i32| -> (i32, i32) {
            (
                popup_geo.loc.x + ((popup_geo.size.w - w) / 2).max(12),
                popup_geo.loc.y + ((popup_geo.size.h - h) / 2).max(12),
            )
        };

        let anchors = self
            .extra_panels
            .values()
            .find(|ep| ep.visible && panel_geo.contains(ep.rect.loc))
            .map(|ep| ep.anchors)
            .unwrap_or(PanelAnchors {
                start: self.anchor_start,
                taskview: self.anchor_taskview,
                media: self.anchor_media,
                vol: self.anchor_vol,
                bri: self.anchor_bri,
                net: self.anchor_net,
                bt: self.anchor_bt,
                control: self.anchor_control,
                active: self.anchor_active,
                notif: self.anchor_notif,
                clock: self.anchor_clock,
                power: self.anchor_power,
            });

        let (pw, p_height, px, py) = match &self.active_popup {
            ActivePopup::None => return,
            ActivePopup::StartMenu => {
                let w = 680.min(panel_geo.size.w - 24).max(360);
                let h = 592.min(panel_geo.size.h - ph - 32).max(320);
                (w, h, anchored_x(anchors.start, w), shelf_y(h))
            }
            ActivePopup::AudioMixer => {
                let w = 520.min(panel_geo.size.w - 24).max(360);
                let h = 528.min(panel_geo.size.h - ph - 32).max(360);
                (w, h, anchored_x(anchors.vol, w), shelf_y(h))
            }
            ActivePopup::Brightness => {
                let w = 344.min(panel_geo.size.w - 24).max(272);
                let h = 276;
                (w, h, anchored_x(anchors.bri, w), shelf_y(h))
            }
            ActivePopup::NetworkBt => {
                let w = 392.min(panel_geo.size.w - 24).max(320);
                let has_connected = sys.wifi_enabled
                    && !sys.network_label.eq_ignore_ascii_case("Offline")
                    && !sys.network_label.eq_ignore_ascii_case("Net Off");
                let visible_nets = sys
                    .wifi_networks
                    .iter()
                    .filter(|n| !n.in_use)
                    .count()
                    .clamp(1, 5) as i32;
                let base_h = 188
                    + if has_connected { 66 } else { 0 }
                    + if self.wifi_password_target.is_some() { 94 } else { 0 }
                    + if !sys.wifi_status_msg.is_empty() { 26 } else { 0 }
                    + if sys.wifi_enabled { visible_nets * 52 } else { 54 };
                let h = base_h.min(panel_geo.size.h - ph - 32).max(260);
                (w, h, anchored_x(anchors.net, w), shelf_y(h))
            }
            ActivePopup::Bluetooth => {
                let w = 456.min(panel_geo.size.w - 24).max(340);
                let devices = effective_bt_device_list(sys);
                let status_h = if !sys.bt_status_msg.is_empty() { 26 } else { 0 };
                let prompt_h = match sys.bt_pairing_prompt.as_ref().map(|p| &p.kind) {
                    Some(crate::system_ctrl::BtPairingPromptKind::ConfirmPasskey(_)) => 76,
                    Some(_) => 94,
                    None => 0,
                };
                let codec_prompt_h = if bt_popup_codec_prompt_active(self.bt_codec_prompt.as_ref(), sys) {
                    142
                } else {
                    0
                };
                let list_h = if !sys.bluetooth_on || devices.is_empty() {
                    52
                } else {
                    let mut total = 0i32;
                    for dev in devices.iter().skip(self.bt_scroll).take(4) {
                        let audio_dev = sys
                            .bt_audio_devices
                            .iter()
                            .find(|a| a.mac.eq_ignore_ascii_case(&dev.mac));
                        let (row_h, _) = bt_device_card_layout(dev, audio_dev);
                        total += row_h + 6;
                    }
                    total.max(52)
                };
                let h = (168 + status_h + prompt_h + codec_prompt_h + list_h)
                    .min(panel_geo.size.h - ph - 32)
                    .max(256);
                (w, h, anchored_x(anchors.bt, w), shelf_y(h))
            }
            ActivePopup::MediaPlayer => {
                let w = 368.min(panel_geo.size.w - 24).max(296);
                let h = 258;
                (w, h, anchored_x(anchors.media, w), shelf_y(h))
            }
            ActivePopup::QuickSettings => {
                let w = 420.min(panel_geo.size.w - 24).max(320);
                let show_bt_strip = !self.customize_quick_tiles
                    && (sys.bluetooth_on
                        || !sys.bt_devices.is_empty()
                        || !sys.bt_status_msg.is_empty());
                let base_h = if self.customize_quick_tiles {
                    710
                } else if show_bt_strip {
                    596
                } else {
                    550
                };
                let h = base_h.min(panel_geo.size.h - ph - 32).max(380);
                (w, h, anchored_x(anchors.control, w), shelf_y(h))
            }
            ActivePopup::ActiveApps => {
                let w = 472.min(panel_geo.size.w - 24).max(340);
                let h = 532.min(panel_geo.size.h - ph - 32).max(320);
                (w, h, anchored_x(anchors.active, w), shelf_y(h))
            }
            ActivePopup::CalendarClock => {
                let w = 352.min(panel_geo.size.w - 24).max(300);
                let h = 446.min(panel_geo.size.h - ph - 32).max(360);
                (w, h, anchored_x(anchors.clock, w), shelf_y(h))
            }
            ActivePopup::TaskView => {
                let w = 900.min(popup_geo.size.w - 40).max(460);
                let h = 626.min(popup_geo.size.h - ph - 40).max(380);
                let (cx, cy) = center_in_popup(w, h);
                (w, h, cx, cy)
            }
            ActivePopup::ControlCenter => {
                let w = 740.min(panel_geo.size.w - 24).max(480);
                let h = 720.min(panel_geo.size.h - ph - 32).max(380);
                (w, h, anchored_x(anchors.control, w), shelf_y(h))
            }
            ActivePopup::PowerMenu => {
                let w = 236;
                let h = 268;
                (w, h, anchored_x(anchors.power, w), shelf_y(h))
            }
            ActivePopup::Notifications => {
                let w = 456.min(panel_geo.size.w - 24).max(340);
                let h = 610.min(panel_geo.size.h - ph - 32).max(360);
                (w, h, anchored_x(anchors.notif, w), shelf_y(h))
            }
            ActivePopup::AltTab => {
                let w = 540.min(popup_geo.size.w - 40).max(320);
                let rows = global_windows.len().clamp(1, 7) as i32;
                let h = (76 + rows * 52).min(popup_geo.size.h - 80);
                let (cx, cy) = center_in_popup(w, h);
                (w, h, cx, cy)
            }
            ActivePopup::DisplayConfirm => {
                let w = 460.min(popup_geo.size.w - 32).max(320);
                let h = 196;
                let (cx, cy) = center_in_popup(w, h);
                (w, h, cx, cy)
            }
            ActivePopup::ReloadConfirm { .. } => {
                let w = 600.min(popup_geo.size.w - 32).max(360);
                let rep = self.reload_report.as_ref();
                let extra_rows = rep
                    .map(|r| {
                        r.unsaved_warnings.len().min(3)
                            + usize::from(!r.running_games.is_empty())
                            + usize::from(!r.all_checks_ok)
                    })
                    .unwrap_or(0) as i32;
                let h = (268 + extra_rows * 30).min(popup_geo.size.h - 40);
                let (cx, cy) = center_in_popup(w, h);
                (w, h, cx, cy)
            }
            ActivePopup::UpdateAvailable => {
                let w = 620.min(popup_geo.size.w - 32).max(380);
                let h = 424.min(popup_geo.size.h - 40).max(320);
                let (cx, cy) = center_in_popup(w, h);
                (w, h, cx, cy)
            }
            ActivePopup::UnresponsiveApp => {
                let w = 480.min(popup_geo.size.w - 32).max(340);
                let h = 232;
                let (cx, cy) = center_in_popup(w, h);
                (w, h, cx, cy)
            }
            ActivePopup::ContextMenu { target, pos } => {
                let w = match target {
                    ContextTarget::TaskbarPanel { .. } => 316,
                    _ => 276,
                };
                let h = match target {
                    ContextTarget::Desktop => match self.context_submenu {
                        ContextSubmenu::Apps => 420,
                        ContextSubmenu::Layout => 596,
                        _ => 326,
                    },
                    ContextTarget::TaskbarWindow(_) => match self.context_submenu {
                        ContextSubmenu::WindowSnap => 624,
                        ContextSubmenu::WindowWorkspace => 468,
                        _ => 370,
                    },
                    ContextTarget::TaskbarPanel { tile_id } => {
                        if tile_id.as_deref() == Some("float") {
                            628
                        } else if tile_id.as_deref() == Some("bluetooth") {
                            464
                        } else if tile_id.is_some() {
                            432
                        } else {
                            400
                        }
                    }
                    ContextTarget::Terminal => 178,
                    ContextTarget::LibraryApp(_) => match self.context_submenu {
                        ContextSubmenu::AppCategory => 472,
                        _ => 264,
                    },
                };
                let target_geo = if matches!(
                    target,
                    ContextTarget::TaskbarWindow(_) | ContextTarget::TaskbarPanel { .. }
                ) {
                    panel_geo
                } else {
                    popup_geo
                };
                let min_x = target_geo.loc.x + 10;
                let max_x = (target_geo.loc.x + target_geo.size.w - w - 10).max(min_x);
                let x = pos.0.clamp(min_x, max_x);
                let y = match target {
                    ContextTarget::Desktop | ContextTarget::Terminal | ContextTarget::LibraryApp(_) => {
                        let min_y = target_geo.loc.y + 10;
                        let bottom_pad = if target_geo == panel_geo
                            && config.panel_position == PanelPosition::Bottom
                        {
                            ph + 16
                        } else {
                            16
                        };
                        let max_y = (target_geo.loc.y + target_geo.size.h - h - bottom_pad).max(min_y);
                        pos.1.clamp(min_y, max_y)
                    }
                    ContextTarget::TaskbarWindow(_) | ContextTarget::TaskbarPanel { .. } => shelf_y(h),
                };
                (w, h, x, y)
            }
        };

        self.popup_rect = Rectangle::new((px, py).into(), (pw, p_height).into());

        let saved_banner = unix_secs_now() <= self.save_feedback_until_epoch;
        let clock_sig = if self.active_popup == ActivePopup::CalendarClock {
            clock_full_str
        } else {
            ""
        };
        let display_sig = self
            .display_telemetry
            .outputs
            .first()
            .map(|o| {
                format!(
                    "{}-{}-{}-{}",
                    o.current_hz, o.vrr_enabled, o.battery_saver_state, o.active_pacing_hz
                )
            })
            .unwrap_or_default();
        let confirm_sig = self
            .display_confirm
            .as_ref()
            .map(|c| {
                let rem = c
                    .verify_deadline
                    .map(|dl| dl.saturating_duration_since(Instant::now()).as_secs())
                    .unwrap_or(99);
                format!("{}:{}:{}", c.pending_hz, c.verify_deadline.is_some(), rem)
            })
            .unwrap_or_default();
        let cat_sig = format!(
            "{}:{}",
            self.selected_custom_category.as_deref().unwrap_or(""),
            self.auto_switched_from_category
                .as_ref()
                .map(|(c, cu)| format!("{c:?}:{cu:?}"))
                .unwrap_or_default()
        );
        let tiles_sig = format!(
            "{}:{}:{}:{}",
            self.customize_quick_tiles,
            config.taskbar_quick_tiles.join(","),
            config.hidden_quick_tiles.join(","),
            config.quick_panel_tiles.join(","),
        );
        let sig = format!(
            "{:?}:{:?}:{:?}:{}x{}@{},{}:{}:{:?}:{}:{}:{}:{}:{}:{}:{:?}:{:?}:{}:{}:{}:{}:{}:{}:{}:{}:{:?}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            self.active_popup,
            self.settings_tab,
            self.context_submenu,
            pw,
            p_height,
            px,
            py,
            self.search_query,
            self.selected_category,
            cat_sig,
            self.app_scroll,
            self.selected_app_row,
            self.newly_installed_app_ids.len(),
            self.alt_tab_index,
            apps.len(),
            tasks,
            global_windows,
            sys.version,
            self.hovered_hit_id.unwrap_or(usize::MAX),
            config.accent_theme,
            config.wallpaper_preset,
            config.use_custom_wallpaper,
            config.panel_position.label(),
            config.shelf_style.label(),
            config.panel_opacity,
            config.layout_mode,
            saved_banner,
            self.calendar_month_offset,
            self.focus_timer_running,
            self.focus_timer_remaining_secs,
            clock_sig,
            display_sig,
            confirm_sig,
            tiles_sig,
            format!(
                "{}-{}-{}-{}-{}-{}-{}-{}-{}-{:?}-{}-{}-{}-{}-{}-{}-{}-{}:{}:{}:{}:{}:{}:{}:{}:{}-{}-{}-{}-{}",
                config.gap_px,
                (config.master_ratio * 100.0).round() as i32,
                config.border_width,
                config.corner_radius,
                config.edge_snap,
                config.windows_shortcuts,
                config.show_system_processes,
                config.output_refresh_hz,
                config.auto_route_audio_roles,
                config.vrr_mode,
                config.video_battery_saver,
                config.low_latency_mode,
                config.mouse_accel_enabled,
                config.mouse_raw_input,
                config.mouse_anti_jump,
                config.idle_refresh_hz,
                config.dim_unfocused_windows,
                config.freeze_hidden_windows,
                config.confirm_before_display_apply,
                config.auto_clean_ram_cache,
                sys.memory.used_pct,
                sys.memory.cleanups_done,
                notifs.version,
                self.notif_scroll,
                self.notif_tab as u8,
                self.notif_organizer_expanded,
                format_args!(
                    "{:?}-{}-{}-{}-{:?}-{}-{}-{}-{}-{}-{}-{}",
                    self.notif_reply_target,
                    self.notif_reply_draft,
                    config.notifications_dnd,
                    self.wifi_scroll,
                    self.wifi_password_target,
                    self.wifi_password_draft.len(),
                    sys.wifi_scanning,
                    sys.wifi_status_msg,
                    self.bt_scroll,
                    sys.bt_scanning,
                    sys.bt_status_msg,
                    format!(
                        "{}|{}|{}|{}|{}|{:?}",
                        sys.bt_devices.len(),
                        self.bt_pin_draft,
                        sys.bt_devices
                            .iter()
                            .map(|d| format!(
                                "{}:{}:{}:{:?}:{:?}:{}:{}",
                                d.mac,
                                d.connected as u8,
                                d.paired as u8,
                                d.rssi,
                                d.battery_pct,
                                d.battery_status,
                                d.battery_parts
                                    .iter()
                                    .map(|p| format!("{}={}:{}", p.label, p.pct, p.charging as u8))
                                    .collect::<Vec<_>>()
                                    .join("+")
                            ))
                            .collect::<Vec<_>>()
                            .join(","),
                        sys.bt_audio_devices
                            .iter()
                            .map(|a| format!(
                                "{}:{}:{}:{}:{}:{}",
                                a.mac,
                                a.active_mode,
                                a.active_profile,
                                a.active_codec_label,
                                a.available_codecs.len(),
                                a.is_headset_hfp_active()
                            ))
                            .collect::<Vec<_>>()
                            .join(","),
                        sys.bt_pairing_prompt
                            .as_ref()
                            .map(|p| format!("{}:{}:{:?}", p.id, p.mac, p.kind))
                            .unwrap_or_default(),
                        self.bt_codec_prompt
                            .as_ref()
                            .map(|p| (&p.mac, &p.target_profile_id))
                    )
                ),
                format_args!(
                    "{}-{}-{}-{}-{}-{}-{}:{}:{}:{}:{}",
                    config.allow_notification_snooze,
                    config.hide_silent_notifications_in_status_bar,
                    config.notification_cooldown_enabled,
                    config.notification_organizer_enabled,
                    config.notification_summaries_enabled,
                    config.notification_history_enabled,
                    config.organized_silenced_categories.join(","),
                    config.priority_conversations.join(","),
                    config.disabled_notification_apps.join(","),
                    config.silent_notification_apps.join(","),
                    updates.local_update_ready,
                ),
                updates.checking,
                format!(
                    "{}|{}|{}|{:?}|{:?}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{:?}|{}",
                    updates.github_latest_tag.as_deref().unwrap_or(""),
                    updates.github_latest_known_tag.as_deref().unwrap_or(""),
                    config.audio_prevent_clipping,
                    self.reload_report
                        .as_ref()
                        .map(|r| (r.generated_at_epoch, r.all_checks_ok, r.unsaved_warnings.len(), r.running_games.len())),
                    self.unresponsive_app.clone(),
                    updates.downloading,
                    updates.download_verified,
                    updates.install_in_progress,
                    updates.install_error.as_deref().unwrap_or(""),
                    updates.github_release_notes,
                    updates.last_check_note,
                    sys.default_sink,
                    sys.default_source,
                    sys.dsp_target_sink.as_deref().unwrap_or(""),
                    config.lock_screen_mode,
                    format!(
                        "{};{};{};{}",
                        sys.sinks.iter().map(|s| format!("{}:{}:{}", s.name, s.volume_pct, s.muted as u8)).collect::<Vec<_>>().join(","),
                        sys.sources.iter().map(|s| format!("{}:{}:{}", s.name, s.volume_pct, s.muted as u8)).collect::<Vec<_>>().join(","),
                        sys.sink_inputs.len(),
                        sys.source_outputs.len(),
                    ),
                )
            )
        );
        if sig == self.popup_signature && self.popup_buffer.is_some() {
            return;
        }
        self.popup_signature = sig;
        self.popup_hits.clear();

        let needed = (pw * p_height * 4) as usize;
        if self.popup_pixels.len() != needed {
            self.popup_pixels.resize(needed, 0);
        } else {
            self.popup_pixels.fill(0);
        }

        let mut buf = std::mem::take(&mut self.popup_pixels);
        fill_rounded_rect(&mut buf, pw, p_height, 0, 0, pw, p_height, 14, [12, 16, 30, 245]);
        stroke_rounded_rect(&mut buf, pw, p_height, 0, 0, pw, p_height, 14, 1, [82, 108, 160, 148]);

        match self.active_popup.clone() {
            ActivePopup::None => {}
            ActivePopup::StartMenu => self.draw_start_menu(&mut buf, pw, p_height, px, py, config, apps),
            ActivePopup::AudioMixer => self.draw_audio_mixer(&mut buf, pw, p_height, px, py, config, sys),
            ActivePopup::Brightness => self.draw_brightness_popup(&mut buf, pw, p_height, px, py, config, sys),
            ActivePopup::NetworkBt => self.draw_network_bt_popup(&mut buf, pw, p_height, px, py, config, sys),
            ActivePopup::Bluetooth => self.draw_bluetooth_popup(&mut buf, pw, p_height, px, py, config, sys),
            ActivePopup::MediaPlayer => self.draw_media_player_popup(&mut buf, pw, p_height, px, py, config, sys),
            ActivePopup::QuickSettings => self.draw_quick_settings(&mut buf, pw, p_height, px, py, config, sys),
            ActivePopup::ActiveApps => {
                self.draw_active_apps(&mut buf, pw, p_height, px, py, config, tasks, sys)
            }
            ActivePopup::CalendarClock => {
                self.draw_calendar_clock(&mut buf, pw, p_height, px, py, config, clock_full_str)
            }
            ActivePopup::TaskView => {
                self.draw_task_view(&mut buf, pw, p_height, px, py, config, ws_counts, tasks, global_windows)
            }
            ActivePopup::ControlCenter => {
                self.draw_control_center(&mut buf, pw, p_height, px, py, config, sys, saved_banner)
            }
            ActivePopup::PowerMenu => self.draw_power_menu(&mut buf, pw, p_height, px, py, config),
            ActivePopup::Notifications => {
                self.draw_notifications_drawer(&mut buf, pw, p_height, px, py, config, apps, notifs, updates)
            }
            ActivePopup::AltTab => {
                self.draw_alt_tab(&mut buf, pw, p_height, px, py, config, global_windows)
            }
            ActivePopup::DisplayConfirm => {
                self.draw_display_confirm(&mut buf, pw, p_height, px, py, config)
            }
            ActivePopup::ReloadConfirm { ref reason } => {
                self.draw_reload_confirm(&mut buf, pw, p_height, px, py, config, reason)
            }
            ActivePopup::UpdateAvailable => {
                self.draw_update_available(&mut buf, pw, p_height, px, py, config, updates)
            }
            ActivePopup::UnresponsiveApp => {
                self.draw_unresponsive_app(&mut buf, pw, p_height, px, py, config)
            }
            ActivePopup::ContextMenu { target, .. } => {
                self.draw_context_menu(&mut buf, pw, p_height, px, py, config, apps, tasks, &target)
            }
        }

        update_memory_buffer(&mut self.popup_buffer, &mut self.popup_buf_size, (pw, p_height), &buf);
        self.popup_pixels = buf;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_active_apps(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        tasks: &[TaskWindowInfo],
        sys: &SystemSnapshot,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 6000usize;
        let mut y = 14;

        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            260,
            "Active Windows & Background Apps",
            15.0,
            [244, 247, 255, 255],
        );
        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 32;

        // Open windows on current workspace
        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            240,
            &format!("Open Windows ({})", tasks.len()),
            12.0,
            [176, 192, 224, 255],
        );
        y += 20;
        for (idx, t) in tasks.iter().take(4).enumerate() {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 30, 7, [22, 29, 48, 220]);
            self.painter
                .draw_text(buf, w, h, 24, y + 8, w - 224, &t.title, 12.0, [240, 245, 255, 255]);

            let ex_lbl = if t.maximized { "Shrink" } else { "Expand" };
            let ex_x = w - 208;
            let ex_hover = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                ex_x,
                y + 4,
                50,
                22,
                5,
                if ex_hover { [accent[0], accent[1], accent[2], 230] } else { [32, 42, 68, 220] },
            );
            self.painter
                .draw_text(buf, w, h, ex_x + 6, y + 9, 42, ex_lbl, 10.0, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + ex_x, oy + y + 4).into(), (50, 22).into()),
                action: UiAction::ToggleMaximizeWindow(idx),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;

            let mx = w - 154;
            let m_lbl = if t.minimized { "Show" } else { "Min" };
            let m_hover = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                mx,
                y + 4,
                38,
                22,
                5,
                if m_hover { [accent[0], accent[1], accent[2], 230] } else { [32, 42, 68, 220] },
            );
            self.painter
                .draw_text(buf, w, h, mx + 6, y + 9, 30, m_lbl, 10.0, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + mx, oy + y + 4).into(), (38, 22).into()),
                action: UiAction::MinimizeWindow(idx),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;

            let fx = w - 112;
            let f_hover = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                fx,
                y + 4,
                44,
                22,
                5,
                if f_hover { [accent[0], accent[1], accent[2], 230] } else { [32, 42, 68, 220] },
            );
            self.painter
                .draw_text(buf, w, h, fx + 6, y + 9, 36, "Focus", 10.0, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + fx, oy + y + 4).into(), (44, 22).into()),
                action: UiAction::FocusWindow(idx),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;

            let cx = w - 64;
            let c_hover = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                cx,
                y + 4,
                44,
                22,
                5,
                if c_hover { [200, 62, 82, 235] } else { [78, 40, 56, 215] },
            );
            self.painter
                .draw_text(buf, w, h, cx + 6, y + 9, 34, "Close", 10.0, [246, 242, 246, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + cx, oy + y + 4).into(), (44, 22).into()),
                action: UiAction::CloseWindow(idx),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            y += 34;
        }

        y += 6;
        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            245,
            "User Background Apps (1-Click Closes)",
            11.5,
            [176, 192, 224, 255],
        );
        let sys_hover = self.hovered_hit_id == Some(hit_id);
        let sys_lbl = if config.show_system_processes {
            "Sys: ON"
        } else {
            "Sys: OFF"
        };
        fill_rounded_rect(
            buf,
            w,
            h,
            w - 94,
            y - 2,
            78,
            20,
            6,
            if config.show_system_processes {
                [accent[0], accent[1], accent[2], 225]
            } else if sys_hover {
                [48, 60, 92, 225]
            } else {
                [28, 36, 56, 220]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            w - 82,
            y + 2,
            60,
            sys_lbl,
            10.5,
            [236, 242, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + w - 94, oy + y - 2).into(), (78, 20).into()),
            action: UiAction::ToggleShowSystemProcesses,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;
        y += 22;

        let max_rows = ((h - y - 42) / 34).max(1) as usize;
        if sys.bg_apps.is_empty() {
            self.painter.draw_text(
                buf,
                w,
                h,
                22,
                y + 6,
                w - 44,
                "No standalone user background apps detected.",
                11.5,
                [146, 162, 194, 220],
            );
        }
        for proc_info in sys.bg_apps.iter().take(max_rows) {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 30, 7, [20, 26, 44, 210]);
            let label = if proc_info.pids.len() > 1 {
                format!("{}  ({}p · {} MB)", proc_info.name, proc_info.pids.len(), proc_info.rss_mb)
            } else {
                format!("{}  ({} MB)", proc_info.name, proc_info.rss_mb)
            };
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 8,
                w - 130,
                &label,
                12.0,
                [230, 238, 254, 255],
            );

            let kx = w - 92;
            let k_hover = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                kx,
                y + 4,
                70,
                22,
                5,
                if k_hover { [210, 64, 84, 240] } else { [96, 44, 58, 220] },
            );
            self.painter.draw_text(
                buf,
                w,
                h,
                kx + 12,
                y + 9,
                54,
                "Turn Off",
                10.5,
                [248, 244, 248, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + kx, oy + y + 4).into(), (70, 22).into()),
                action: UiAction::KillBgProcess {
                    pids: proc_info.pids.clone(),
                    force: false,
                },
                right_action: Some(UiAction::KillBgProcess {
                    pids: proc_info.pids.clone(),
                    force: true,
                }),
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            y += 34;
        }

        let r_hover = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            w - 104,
            h - 36,
            88,
            24,
            6,
            if r_hover { [accent[0], accent[1], accent[2], 225] } else { [30, 38, 60, 220] },
        );
        self.painter
            .draw_text(buf, w, h, w - 84, h - 30, 64, "Refresh", 11.5, [242, 246, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + w - 104, oy + h - 36).into(), (88, 24).into()),
            action: UiAction::RefreshSystem,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_alt_tab(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        global_windows: &[GlobalWindowInfo],
    ) {
        let accent = config.accent_rgb();
        let mut y = 16;
        self.painter.draw_text(
            buf,
            w,
            h,
            20,
            y,
            w - 210,
            "Switch Window (Alt+Tab / Click)",
            14.5,
            [244, 247, 255, 255],
        );
        let scope_lbl = if config.alt_tab_current_monitor_only {
            if self.active_alt_tab_output_name.is_empty() {
                "Monitor Only".to_string()
            } else {
                format!("Mon: {}", self.active_alt_tab_output_name)
            }
        } else {
            "All Monitors".to_string()
        };
        let scope_w = (self.painter.measure_text(&scope_lbl, 11.0) + 18).clamp(96, 170);
        let scope_x = w - scope_w - 16;
        let scope_hov = self.hovered_hit_id == Some(7099);
        fill_rounded_rect(
            buf,
            w,
            h,
            scope_x,
            y - 2,
            scope_w,
            24,
            7,
            if config.alt_tab_current_monitor_only {
                [accent[0], accent[1], accent[2], if scope_hov { 245 } else { 210 }]
            } else if scope_hov {
                [48, 60, 92, 230]
            } else {
                [28, 36, 58, 220]
            },
        );
        let stx = scope_x + (scope_w - self.painter.measure_text(&scope_lbl, 11.0)) / 2;
        self.painter
            .draw_text(buf, w, h, stx, y + 4, scope_w - 8, &scope_lbl, 11.0, [244, 248, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + scope_x, oy + y - 2).into(), (scope_w, 24).into()),
            action: UiAction::ToggleAltTabMonitorScope,
            right_action: None,
            scroll_action: None,
            id: 7099,
        });
        y += 34;

        if global_windows.is_empty() {
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 10,
                w - 48,
                "No open windows.",
                13.0,
                [150, 165, 196, 230],
            );
            return;
        }

        let sel = self.alt_tab_index.min(global_windows.len() - 1);
        for (idx, gw) in global_windows.iter().take(7).enumerate() {
            let selected = idx == sel;
            let hit_id = 7000 + idx;
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if selected {
                [accent[0], accent[1], accent[2], 145]
            } else if hovered {
                [38, 48, 76, 225]
            } else {
                [20, 26, 44, 200]
            };
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 44, 9, bg);
            if selected {
                stroke_rounded_rect(
                    buf,
                    w,
                    h,
                    14,
                    y,
                    w - 28,
                    44,
                    9,
                    2,
                    [accent[0], accent[1], accent[2], 255],
                );
            }

            let ws_tag = format!("WS {}", gw.workspace + 1);
            fill_rounded_rect(buf, w, h, 24, y + 11, 44, 22, 6, [28, 36, 58, 235]);
            self.painter
                .draw_text(buf, w, h, 31, y + 16, 36, &ws_tag, 11.0, [214, 226, 252, 255]);

            self.painter.draw_text(
                buf,
                w,
                h,
                78,
                y + 14,
                w - 190,
                &gw.title,
                13.5,
                [246, 249, 255, 255],
            );

            let status = if gw.focused {
                "Active"
            } else if gw.floating {
                "Floating"
            } else {
                "Tiled"
            };
            self.painter.draw_text(
                buf,
                w,
                h,
                w - 86,
                y + 15,
                64,
                status,
                11.5,
                if gw.focused {
                    [110, 235, 175, 255]
                } else {
                    [170, 186, 218, 230]
                },
            );

            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + 14, oy + y).into(), (w - 28, 44).into()),
                action: UiAction::SelectAltTab(idx),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            y += 50;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_context_menu(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        apps: &[DesktopApp],
        tasks: &[TaskWindowInfo],
        target: &ContextTarget,
    ) {
        let accent = config.accent_rgb();
        let mut items: Vec<(String, UiAction, bool)> = Vec::new();
        match target {
            ContextTarget::Desktop => {
                items.push(("Open Terminal".into(), UiAction::LaunchQuickTerminal, false));
                items.push(("Open File Manager".into(), UiAction::LaunchQuickFiles, false));
                items.push(("Open Web Browser".into(), UiAction::LaunchQuickBrowser, false));
                let apps_exp = self.context_submenu == ContextSubmenu::Apps;
                items.push((
                    if apps_exp { "v Launch & Views" } else { "> Launch & Views" }.into(),
                    UiAction::ToggleContextSubmenu(ContextSubmenu::Apps),
                    apps_exp,
                ));
                if apps_exp {
                    items.push(("   · Applications Menu".into(), UiAction::ToggleStartMenu, false));
                    items.push(("   · Task View (Win+Tab)".into(), UiAction::ToggleTaskView, false));
                    items.push(("   · Show Desktop (Win+D)".into(), UiAction::ShowDesktop, false));
                }
                let lay_exp = self.context_submenu == ContextSubmenu::Layout;
                items.push((
                    if lay_exp { "v Layout & Visuals" } else { "> Layout & Visuals" }.into(),
                    UiAction::ToggleContextSubmenu(ContextSubmenu::Layout),
                    lay_exp,
                ));
                if lay_exp {
                    let advice = advice_for_tasks(tasks, 1920, config.layout_mode);
                    items.push((
                        format!("   ★ Best Now: {}", advice.recommended_mode.label()),
                        UiAction::SetLayoutMode(advice.recommended_mode),
                        config.layout_mode == advice.recommended_mode,
                    ));
                    for mode in LayoutMode::ALL {
                        items.push((
                            format!("   · {}", mode.label()),
                            UiAction::SetLayoutMode(mode),
                            config.layout_mode == mode,
                        ));
                    }
                    items.push(("   · Next Wallpaper".into(), UiAction::CycleWallpaperPreset, false));
                    items.push(("   · Toggle Edge Snap".into(), UiAction::ToggleEdgeSnap, false));
                    items.push(("   · Audio Mixer".into(), UiAction::ToggleAudioMixer, false));
                }
                items.push(("Customize Taskbar Tiles".into(), UiAction::OpenQuickTileCustomizer, false));
                items.push(("System Settings App".into(), UiAction::LaunchSystemSettings, false));
                items.push(("Active & Background Apps".into(), UiAction::ToggleActiveApps, false));
                items.push(("Exit to LightDM".into(), UiAction::QuitSession, false));
            }
            ContextTarget::TaskbarWindow(idx) => {
                let info = tasks.get(*idx);
                let expand_lbl = if info.is_some_and(|t| t.maximized) {
                    "Shrink / Restore Window"
                } else {
                    "Expand / Maximize Window"
                };
                let min_lbl = if info.is_some_and(|t| t.minimized) {
                    "Restore Window"
                } else {
                    "Minimize Window"
                };
                let min_card_active = info.is_some_and(|t| t.minimal_view);
                items.push(("Focus / Raise Window".into(), UiAction::FocusWindow(*idx), false));
                let is_pinned = info.is_some_and(|t| t.always_on_top);
                items.push((
                    if is_pinned {
                        "Unpin from Top"
                    } else {
                        "Pin on Top (Keep Above)"
                    }
                    .into(),
                    UiAction::ToggleAlwaysOnTopWindow(*idx),
                    is_pinned,
                ));
                items.push(("Open Another Window".into(), UiAction::OpenNewInstanceWindow(*idx), false));
                items.push((
                    if min_card_active {
                        "Expand from Minimal Card"
                    } else {
                        "Minimal Card View"
                    }
                    .into(),
                    UiAction::ToggleMinimalViewWindow(*idx),
                    min_card_active,
                ));
                items.push((expand_lbl.into(), UiAction::ToggleMaximizeWindow(*idx), false));
                items.push((min_lbl.into(), UiAction::MinimizeWindow(*idx), false));
                let snap_exp = self.context_submenu == ContextSubmenu::WindowSnap;
                items.push((
                    if snap_exp { "v Snap & Mode" } else { "> Snap & Mode" }.into(),
                    UiAction::ToggleContextSubmenu(ContextSubmenu::WindowSnap),
                    snap_exp,
                ));
                if snap_exp {
                    items.push(("   · Snap Left Half".into(), UiAction::SnapWindow(*idx, SnapZone::LeftHalf), false));
                    items.push(("   · Snap Right Half".into(), UiAction::SnapWindow(*idx, SnapZone::RightHalf), false));
                    items.push(("   · Snap Top Half".into(), UiAction::SnapWindow(*idx, SnapZone::TopHalf), false));
                    items.push(("   · Snap Bottom Half".into(), UiAction::SnapWindow(*idx, SnapZone::BottomHalf), false));
                    items.push(("   · Snap Top-Left Quarter".into(), UiAction::SnapWindow(*idx, SnapZone::TopLeft), false));
                    items.push(("   · Snap Top-Right Quarter".into(), UiAction::SnapWindow(*idx, SnapZone::TopRight), false));
                    items.push(("   · Snap Bottom-Left Quarter".into(), UiAction::SnapWindow(*idx, SnapZone::BottomLeft), false));
                    items.push(("   · Snap Bottom-Right Quarter".into(), UiAction::SnapWindow(*idx, SnapZone::BottomRight), false));
                    items.push(("   · Toggle Floating".into(), UiAction::ToggleFloatWindow(*idx), false));
                    items.push(("   · Toggle Fullscreen".into(), UiAction::ToggleFullscreenWindow(*idx), false));
                }
                let ws_exp = self.context_submenu == ContextSubmenu::WindowWorkspace;
                items.push((
                    if ws_exp { "v Move Workspace" } else { "> Move Workspace" }.into(),
                    UiAction::ToggleContextSubmenu(ContextSubmenu::WindowWorkspace),
                    ws_exp,
                ));
                if ws_exp {
                    items.push(("   · Send to Next WS".into(), UiAction::MoveWindowNextWs(*idx), false));
                    items.push(("   · Move to Next Monitor".into(), UiAction::MoveWindowNextMonitor, false));
                    items.push(("   · Task View Cards".into(), UiAction::ToggleTaskView, false));
                }
                items.push(("Send to Next Workspace".into(), UiAction::MoveWindowNextWs(*idx), false));
                items.push(("Close Window".into(), UiAction::CloseWindow(*idx), false));
            }
            ContextTarget::TaskbarPanel { tile_id } => {
                items.push((
                    if self.taskbar_edit_mode {
                        "🔒 Lock Taskbar (Finish Drag & Drop)".into()
                    } else {
                        "🔓 Unlock Taskbar / Edit Mode (Drag & Drop)".into()
                    },
                    UiAction::ToggleTaskbarEditMode,
                    self.taskbar_edit_mode,
                ));
                if let Some(id) = tile_id {
                    if id == "float" {
                        let advice = advice_for_tasks(tasks, 1920, config.layout_mode);
                        items.push((
                            format!("★ Best Now: {}", advice.recommended_mode.label()),
                            UiAction::SetLayoutMode(advice.recommended_mode),
                            config.layout_mode == advice.recommended_mode,
                        ));
                        for mode in LayoutMode::ALL {
                            items.push((
                                format!("· {}", mode.label()),
                                UiAction::SetLayoutMode(mode),
                                config.layout_mode == mode,
                            ));
                        }
                    } else if id == "bluetooth" {
                        items.push((
                            "📶 Quick Toggle Bluetooth ON / OFF".into(),
                            UiAction::ToggleBluetooth,
                            false,
                        ));
                    }
                    let lbl = quick_tile_label(id);
                    items.push((
                        format!("👁 Hide Tile: {lbl}"),
                        UiAction::ToggleTaskbarQuickTileVisible(id.clone()),
                        false,
                    ));
                }
                items.push((
                    format!(
                        "⇄ App Alignment: {}",
                        config.taskbar_app_alignment.short_label()
                    ),
                    UiAction::CycleTaskbarAppAlignment,
                    false,
                ));
                items.push((
                    format!(
                        "✨ Tile Expansion: {}",
                        match config.taskbar_expansion_mode {
                            TaskbarExpansionMode::DynamicInline => "Dynamic Inline",
                            TaskbarExpansionMode::AnchoredPopover => "Compact Popover",
                        }
                    ),
                    UiAction::ToggleTaskbarExpansionMode,
                    config.taskbar_expansion_mode == TaskbarExpansionMode::DynamicInline,
                ));
                items.push((
                    format!(
                        "▣ App Tiles: {}",
                        match config.taskbar_app_tile_style {
                            TaskbarAppTileStyle::Expanded => "Expanded Pills",
                            TaskbarAppTileStyle::CompactSmart => "Compact Icons (Smart)",
                        }
                    ),
                    UiAction::ToggleTaskbarAppTileStyle,
                    config.taskbar_app_tile_style == TaskbarAppTileStyle::CompactSmart,
                ));
                items.push((
                    format!(
                        "🖥 Multi-Monitor Bar: {}",
                        match config.multi_monitor_taskbar {
                            MultiMonitorTaskbarMode::PrimaryOnly => "Primary",
                            MultiMonitorTaskbarMode::IndependentAll => "Same on All",
                            MultiMonitorTaskbarMode::SpannedAcross => "Spanned Across",
                        }
                    ),
                    UiAction::CycleMultiMonitorTaskbarMode,
                    config.multi_monitor_taskbar != MultiMonitorTaskbarMode::PrimaryOnly,
                ));
                items.push((
                    if config.taskbar_per_monitor_windows {
                        "☑ Per-Monitor App Filter".into()
                    } else {
                        "☐ Per-Monitor App Filter".into()
                    },
                    UiAction::ToggleTaskbarPerMonitorWindows,
                    config.taskbar_per_monitor_windows,
                ));
                items.push((
                    if config.taskbar_single_tray {
                        "☑ Tray Only on Rightmost Monitor".into()
                    } else {
                        "☐ Tray Only on Rightmost Monitor".into()
                    },
                    UiAction::ToggleTaskbarSingleTray,
                    config.taskbar_single_tray,
                ));
                items.push((
                    if config.taskbar_dynamic_width {
                        "☑ Dynamic Width (Match Windows)".into()
                    } else {
                        "☐ Dynamic Width (Match Windows)".into()
                    },
                    UiAction::ToggleTaskbarDynamicWidth,
                    config.taskbar_dynamic_width,
                ));
                items.push((
                    "🧩 Customize & Show Hidden Tiles...".into(),
                    UiAction::OpenQuickTileCustomizer,
                    false,
                ));
                items.push((
                    "🔄 Reset Taskbar Tiles to Default".into(),
                    UiAction::ResetTaskbarQuickTiles,
                    false,
                ));
                items.push((
                    "⚙ System Settings...".into(),
                    UiAction::LaunchSystemSettings,
                    false,
                ));
            }
            ContextTarget::Terminal => {
                items.push(("Copy Selected Text".into(), UiAction::TerminalCopyPrimary, false));
                items.push(("Paste Clipboard".into(), UiAction::TerminalPasteClipboard, false));
                items.push(("Paste Selection (Middle)".into(), UiAction::TerminalPasteSelection, false));
                items.push(("Open Another Window".into(), UiAction::OpenNewTerminalForFocused, false));
                items.push(("Close Terminal".into(), UiAction::CloseFocusedTerminal, false));
            }
            ContextTarget::LibraryApp(app_idx) => {
                let app = apps.get(*app_idx);
                items.push((
                    app.map(|a| format!("Launch {}", a.name))
                        .unwrap_or_else(|| "Launch App".to_string()),
                    UiAction::LaunchApp(*app_idx),
                    false,
                ));
                items.push((
                    "Edit Values in Settings...".into(),
                    UiAction::EditLibraryAppInSettings(*app_idx),
                    true,
                ));
                let cat_exp = self.context_submenu == ContextSubmenu::AppCategory;
                let cur_cat = app
                    .map(|a| a.effective_category_label().to_string())
                    .unwrap_or_else(|| "Other".to_string());
                items.push((
                    if cat_exp {
                        format!("v Category ({cur_cat})")
                    } else {
                        format!("> Category ({cur_cat})")
                    },
                    UiAction::ToggleContextSubmenu(ContextSubmenu::AppCategory),
                    cat_exp,
                ));
                if cat_exp {
                    for &cat in AppCategory::ASSIGNABLE.iter() {
                        let is_cur = app.is_some_and(|a| a.category == cat);
                        items.push((
                            format!("   · {}", cat.label()),
                            UiAction::SetLibraryAppCategory(*app_idx, cat),
                            is_cur,
                        ));
                    }
                }
                let is_term = app.is_some_and(|a| a.is_terminal_app());
                items.push((
                    if is_term {
                        "Run in Terminal: ON"
                    } else {
                        "Run in Terminal: OFF"
                    }
                    .into(),
                    UiAction::ToggleLibraryAppTerminal(*app_idx),
                    is_term,
                ));
                let game_lbl = match app.and_then(|a| a.is_game_override) {
                    None => "Game Detect: Auto",
                    Some(true) => "Game Detect: Force ON",
                    Some(false) => "Game Detect: Force OFF",
                };
                items.push((
                    game_lbl.into(),
                    UiAction::CycleLibraryAppGameOverride(*app_idx),
                    app.and_then(|a| a.is_game_override).is_some(),
                ));
                let is_hidden = app.is_some_and(|a| a.hidden);
                items.push((
                    if is_hidden {
                        "Unhide in App Library"
                    } else {
                        "Hide from App Library"
                    }
                    .into(),
                    UiAction::ToggleLibraryAppHidden(*app_idx),
                    is_hidden,
                ));
            }
        }

        let mut y = 10;
        for (i, (label, act, highlighted)) in items.into_iter().enumerate() {
            if y + 28 > h - 6 {
                break;
            }
            let hit_id = 8000 + i;
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if hovered {
                [accent[0], accent[1], accent[2], 225]
            } else if highlighted {
                [36, 48, 80, 225]
            } else {
                [22, 28, 46, 200]
            };
            fill_rounded_rect(buf, w, h, 10, y, w - 20, 27, 7, bg);
            self.painter.draw_text(
                buf,
                w,
                h,
                20,
                y + 7,
                w - 36,
                &label,
                12.0,
                [242, 246, 255, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + 10, oy + y).into(), (w - 20, 27).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            y += 32;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_brightness_popup(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        sys: &SystemSnapshot,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9100usize;
        let mut y = 14;
        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            220,
            "Display Brightness",
            15.0,
            [244, 247, 255, 255],
        );
        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 34;

        fill_rounded_rect(buf, w, h, 14, y, w - 28, 74, 10, [20, 26, 44, 220]);
        let bri_lbl = format!("Brightness {}%", sys.brightness_pct);
        self.painter
            .draw_text(buf, w, h, 24, y + 9, 140, &bri_lbl, 13.0, [242, 220, 152, 255]);
        let dyn_telem = if config.dynamic_brightness_mode.is_active() {
            format!(
                "APL {}% · Save ~{}%",
                self.display_telemetry.dynamic_scene_apl_pct,
                self.display_telemetry.dynamic_power_saved_pct
            )
        } else {
            format!("Stage: {}", self.display_telemetry.idle_dim_stage_label)
        };
        let dw = self.painter.measure_text(&dyn_telem, 10.5);
        self.painter.draw_text(
            buf,
            w,
            h,
            (w - 24 - dw).max(160),
            y + 11,
            150,
            &dyn_telem,
            10.5,
            [140, 212, 184, 240],
        );
        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            24,
            y + 34,
            w - 48,
            sys.brightness_pct as i32,
            5,
            100,
            [245, 188, 66],
            SliderTarget::Brightness,
            &mut hit_id,
        );
        y += 82;

        let mut bx = 14;
        let preset_w = (w - 28 - 18) / 4;
        for pct in [25, 50, 75, 100] {
            let active = (sys.brightness_pct as i32 - pct).abs() <= 3;
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                y,
                preset_w,
                28,
                7,
                if active {
                    [accent[0], accent[1], accent[2], 225]
                } else if hovered {
                    [44, 56, 86, 225]
                } else {
                    [26, 34, 54, 215]
                },
            );
            let txt = format!("{pct}%");
            let tx = bx + (preset_w - self.painter.measure_text(&txt, 11.5)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 7, preset_w, &txt, 11.5, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + y).into(), (preset_w, 28).into()),
                action: UiAction::AdjustBrightness(pct - sys.brightness_pct as i32),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            bx += preset_w + 6;
        }
        y += 36;

        let half_w = (w - 34) / 2;
        let dyn_tiles = [
            (
                config.dynamic_brightness_mode.short_label(),
                config.dynamic_brightness_mode.is_active(),
                UiAction::CycleDynamicBrightnessMode,
            ),
            (
                if config.va_burnin_guard {
                    "VA Guard: ON"
                } else {
                    "VA Guard: OFF"
                },
                config.va_burnin_guard,
                UiAction::ToggleVaBurnInGuard,
            ),
        ];
        for (i, (lbl, on, act)) in dyn_tiles.into_iter().enumerate() {
            let tx_x = 14 + i as i32 * (half_w + 6);
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                tx_x,
                y,
                half_w,
                28,
                7,
                if on {
                    [accent[0], accent[1], accent[2], if hovered { 235 } else { 195 }]
                } else if hovered {
                    [44, 56, 86, 225]
                } else {
                    [26, 34, 54, 215]
                },
            );
            let tw = self.painter.measure_text(lbl, 11.0);
            self.painter.draw_text(
                buf,
                w,
                h,
                tx_x + (half_w - tw) / 2,
                y + 8,
                half_w - 8,
                lbl,
                11.0,
                [242, 246, 255, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + tx_x, oy + y).into(), (half_w, 28).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 36;

        let hovered = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            14,
            y,
            w - 28,
            32,
            8,
            if hovered { [accent[0], accent[1], accent[2], 235] } else { [28, 38, 64, 220] },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            26,
            y + 9,
            w - 52,
            "Open Full System Settings App",
            12.0,
            [244, 247, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + 14, oy + y).into(), (w - 28, 32).into()),
            action: UiAction::LaunchSystemSettings,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
    }

    fn draw_wifi_signal_bars(
        buf: &mut [u8],
        w: i32,
        h: i32,
        x: i32,
        base_y: i32,
        signal: u8,
        active_col: [u8; 4],
    ) {
        let level = if signal >= 82 {
            4
        } else if signal >= 58 {
            3
        } else if signal >= 34 {
            2
        } else {
            1
        };
        for bar in 0..4 {
            let bh = 4 + bar * 3;
            let bx = x + bar * 4;
            let by = base_y - bh;
            let col = if (bar + 1) <= level {
                active_col
            } else {
                [82, 96, 128, 120]
            };
            fill_rounded_rect(buf, w, h, bx, by, 3, bh, 1, col);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_network_bt_popup(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        sys: &SystemSnapshot,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9200usize;
        let mut y = 14;

        self.painter.draw_text_monochrome(
            buf,
            w,
            h,
            18,
            y + 1,
            20,
            "\u{1F4F6}\u{FE0E}",
            14.0,
            if sys.wifi_enabled {
                [accent[0], accent[1], accent[2], 255]
            } else {
                [142, 156, 186, 220]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            40,
            y,
            200,
            "Wi-Fi & Internet",
            15.5,
            [244, 247, 255, 255],
        );

        let scan_lbl = if sys.wifi_scanning {
            "Scanning..."
        } else {
            "Scan"
        };
        let scan_w = if sys.wifi_scanning { 84 } else { 58 };
        let scan_x = w - 42 - scan_w - 8;
        let scan_hov = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            scan_x,
            y - 2,
            scan_w,
            24,
            7,
            if scan_hov {
                [accent[0], accent[1], accent[2], 215]
            } else {
                [28, 36, 58, 225]
            },
        );
        let stx = scan_x + (scan_w - self.painter.measure_text(scan_lbl, 11.5)) / 2;
        self.painter.draw_text(
            buf,
            w,
            h,
            stx,
            y + 4,
            scan_w - 6,
            scan_lbl,
            11.5,
            [236, 244, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + scan_x, oy + y - 2).into(), (scan_w, 24).into()),
            action: UiAction::ScanWifi,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;

        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 34;

        // 1. ChromeOS-style Master Wi-Fi Toggle Row
        let is_connected = sys.wifi_enabled
            && !sys.network_label.eq_ignore_ascii_case("Offline")
            && !sys.network_label.eq_ignore_ascii_case("Net Off");
        fill_rounded_rect(buf, w, h, 14, y, w - 28, 48, 11, [20, 26, 44, 225]);
        self.painter.draw_text(
            buf,
            w,
            h,
            26,
            y + 8,
            w - 116,
            "Wi-Fi",
            13.5,
            [244, 247, 255, 255],
        );
        let sub_status = if !sys.wifi_enabled {
            "Turned off"
        } else if is_connected {
            sys.network_label.as_str()
        } else if sys.wifi_scanning {
            "Scanning nearby networks..."
        } else {
            "Disconnected · Select a network"
        };
        self.painter.draw_text(
            buf,
            w,
            h,
            26,
            y + 27,
            w - 116,
            sub_status,
            11.0,
            if is_connected {
                [108, 232, 178, 245]
            } else {
                [150, 166, 200, 225]
            },
        );
        let sw_x = w - 74;
        let sw_y = y + 12;
        let sw_hov = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            sw_x,
            sw_y,
            48,
            24,
            12,
            if sys.wifi_enabled {
                [accent[0], accent[1], accent[2], if sw_hov { 255 } else { 228 }]
            } else if sw_hov {
                [66, 78, 108, 235]
            } else {
                [46, 54, 78, 225]
            },
        );
        let thumb_x = if sys.wifi_enabled { sw_x + 26 } else { sw_x + 4 };
        fill_circle(buf, w, h, thumb_x + 9, sw_y + 12, 8, [248, 250, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + sw_x, oy + sw_y).into(), (48, 24).into()),
            action: UiAction::ToggleWifi,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;
        y += 56;

        if !sys.wifi_status_msg.is_empty() {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 22, 6, [44, 34, 52, 225]);
            self.painter.draw_text(
                buf,
                w,
                h,
                22,
                y + 5,
                w - 44,
                &sys.wifi_status_msg,
                10.5,
                [248, 186, 152, 255],
            );
            y += 26;
        }

        // 2. Active Connected Network Hero Card
        let active_net = sys.wifi_networks.iter().find(|n| n.in_use);
        if is_connected {
            let active_ssid = active_net
                .map(|n| n.ssid.as_str())
                .unwrap_or(sys.network_label.as_str());
            let active_sig = active_net.map(|n| n.signal).unwrap_or(82);
            let active_sec = active_net.map(|n| n.security.as_str()).unwrap_or("Connected");
            fill_rounded_rect(
                buf,
                w,
                h,
                14,
                y,
                w - 28,
                58,
                11,
                [accent[0] / 3 + 12, accent[1] / 3 + 16, accent[2] / 3 + 28, 232],
            );
            stroke_rounded_rect(
                buf,
                w,
                h,
                14,
                y,
                w - 28,
                58,
                11,
                1,
                [accent[0], accent[1], accent[2], 175],
            );
            Self::draw_wifi_signal_bars(buf, w, h, 24, y + 36, active_sig, [118, 238, 182, 255]);
            self.painter.draw_text(
                buf,
                w,
                h,
                48,
                y + 11,
                w - 178,
                active_ssid,
                13.5,
                [248, 251, 255, 255],
            );
            let detail = format!("Connected · {active_sig}% · {active_sec}");
            self.painter.draw_text(
                buf,
                w,
                h,
                48,
                y + 31,
                w - 178,
                &detail,
                11.0,
                [170, 224, 202, 240],
            );
            let dis_x = w - 102;
            let dis_hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                dis_x,
                y + 16,
                78,
                26,
                7,
                if dis_hov { [186, 68, 86, 235] } else { [36, 44, 68, 225] },
            );
            let dtx = dis_x + (78 - self.painter.measure_text("Disconnect", 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, dtx, y + 23, 72, "Disconnect", 11.0, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + dis_x, oy + y + 16).into(), (78, 26).into()),
                action: UiAction::DisconnectWifi(active_ssid.to_string()),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            y += 66;
        }

        // 3. Inline Password Prompt (for connecting to a protected non-saved network)
        if let Some(ref target_ssid) = self.wifi_password_target.clone() {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 86, 11, [24, 34, 58, 240]);
            stroke_rounded_rect(
                buf,
                w,
                h,
                14,
                y,
                w - 28,
                86,
                11,
                1,
                [accent[0], accent[1], accent[2], 210],
            );
            let title = format!("Password for {target_ssid}");
            self.painter
                .draw_text(buf, w, h, 24, y + 8, w - 48, &title, 12.0, [242, 247, 255, 255]);

            fill_rounded_rect(buf, w, h, 24, y + 28, w - 48, 24, 6, [12, 16, 30, 240]);
            if self.wifi_password_draft.is_empty() {
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    32,
                    y + 34,
                    w - 64,
                    "Type passphrase & press Enter...",
                    11.0,
                    [132, 148, 180, 220],
                );
            } else {
                let dots: String = "•".repeat(self.wifi_password_draft.chars().count().min(28));
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    32,
                    y + 34,
                    w - 64,
                    &dots,
                    12.0,
                    [246, 250, 255, 255],
                );
            }

            let con_hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                w - 102,
                y + 57,
                78,
                22,
                6,
                if con_hov {
                    [accent[0], accent[1], accent[2], 250]
                } else {
                    [accent[0], accent[1], accent[2], 215]
                },
            );
            let ctx = (w - 102) + (78 - self.painter.measure_text("Connect", 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, ctx, y + 62, 70, "Connect", 11.0, [250, 252, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + w - 102, oy + y + 57).into(), (78, 22).into()),
                action: UiAction::SubmitWifiPassword,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;

            let can_hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                w - 178,
                y + 57,
                68,
                22,
                6,
                if can_hov { [58, 70, 102, 235] } else { [34, 42, 64, 220] },
            );
            let catx = (w - 178) + (68 - self.painter.measure_text("Cancel", 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, catx, y + 62, 60, "Cancel", 11.0, [226, 234, 252, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + w - 178, oy + y + 57).into(), (68, 22).into()),
                action: UiAction::CancelWifiPassword,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            y += 94;
        }

        // 4. Available Wi-Fi Networks List
        let footer_h = 44;
        let available: Vec<&crate::system_ctrl::WifiNetwork> = sys
            .wifi_networks
            .iter()
            .filter(|n| !n.in_use)
            .collect();
        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            w - 36,
            &format!("Available Networks ({})", available.len()),
            11.5,
            [162, 178, 212, 235],
        );
        y += 20;

        let list_h = (h - y - footer_h - 8).max(48);
        let row_h = 50;
        let visible_rows = (list_h / row_h).max(1) as usize;
        let max_scroll = available.len().saturating_sub(visible_rows);
        if self.wifi_scroll > max_scroll {
            self.wifi_scroll = max_scroll;
        }

        if !sys.wifi_enabled {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 44, 9, [18, 24, 40, 190]);
            self.painter.draw_text(
                buf,
                w,
                h,
                26,
                y + 15,
                w - 52,
                "Enable Wi-Fi above to view nearby networks",
                12.0,
                [150, 165, 198, 225],
            );
        } else if available.is_empty() {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 44, 9, [18, 24, 40, 190]);
            self.painter.draw_text(
                buf,
                w,
                h,
                26,
                y + 15,
                w - 52,
                if sys.wifi_scanning {
                    "Searching for nearby Wi-Fi networks..."
                } else {
                    "No other Wi-Fi networks found (click Scan)"
                },
                12.0,
                [158, 174, 206, 225],
            );
        } else {
            for (vis_idx, net) in available
                .iter()
                .skip(self.wifi_scroll)
                .take(visible_rows)
                .enumerate()
            {
                let ry = y + (vis_idx as i32) * row_h;
                let row_hov = self.hovered_hit_id == Some(hit_id);
                let row_bg = if row_hov {
                    [accent[0] / 3 + 22, accent[1] / 3 + 28, accent[2] / 3 + 46, 235]
                } else {
                    [20, 26, 44, 210]
                };
                fill_rounded_rect(buf, w, h, 14, ry, w - 28, 44, 9, row_bg);

                Self::draw_wifi_signal_bars(
                    buf,
                    w,
                    h,
                    24,
                    ry + 28,
                    net.signal,
                    [222, 234, 255, 255],
                );
                let is_open = net.security.eq_ignore_ascii_case("Open") || net.security.is_empty();
                let title_str = if !is_open {
                    format!("🔒︎ {}", net.ssid)
                } else {
                    net.ssid.clone()
                };
                let right_pad = if net.saved { 126 } else { 96 };
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    48,
                    ry + 7,
                    w - 48 - right_pad,
                    &title_str,
                    12.5,
                    [242, 246, 255, 255],
                );
                let sub = if net.saved {
                    format!("Saved · {}% · {}", net.signal, net.security)
                } else {
                    format!("{}% · {}", net.signal, net.security)
                };
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    48,
                    ry + 24,
                    w - 48 - right_pad,
                    &sub,
                    10.5,
                    if net.saved {
                        [134, 206, 244, 235]
                    } else {
                        [148, 162, 196, 225]
                    },
                );

                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + 14, oy + ry).into(), (w - 28 - if net.saved { 34 } else { 0 }, 44).into()),
                    action: UiAction::SelectWifiNetwork(net.ssid.clone()),
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;

                if net.saved {
                    let fx = w - 46;
                    let f_hov = self.hovered_hit_id == Some(hit_id);
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        fx,
                        ry + 10,
                        24,
                        24,
                        6,
                        if f_hov { [186, 68, 86, 230] } else { [34, 42, 66, 215] },
                    );
                    self.painter
                        .draw_text(buf, w, h, fx + 7, ry + 15, 16, "✕", 11.0, [224, 232, 248, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + fx, oy + ry + 10).into(), (24, 24).into()),
                        action: UiAction::ForgetWifi(net.ssid.clone()),
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                }
            }
        }

        // 5. ChromeOS Footer Strip (Bluetooth, nm-connection-editor, Velox Settings)
        let fy = h - footer_h;
        fill_rounded_rect(buf, w, h, 14, fy, w - 28, 1, 0, [68, 88, 132, 110]);
        let btn_w = (w - 40) / 3;
        let bt_lbl = if sys.bluetooth_on { "BT: ON" } else { "Bluetooth" };
        for (i, (label, act)) in [
            (bt_lbl, UiAction::ToggleBluetoothPopup),
            ("Advanced", UiAction::OpenNetworkEditor),
            ("Settings", UiAction::LaunchSystemSettings),
        ]
        .into_iter()
        .enumerate()
        {
            let bx = 14 + i as i32 * (btn_w + 6);
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                fy + 8,
                btn_w,
                28,
                8,
                if hovered { [accent[0], accent[1], accent[2], 225] } else { [26, 34, 56, 220] },
            );
            let tx = bx + (btn_w - self.painter.measure_text(label, 11.5)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, fy + 16, btn_w - 6, label, 11.5, [236, 242, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + fy + 8).into(), (btn_w, 28).into()),
                right_action: matches!(act, UiAction::ToggleBluetoothPopup)
                    .then_some(UiAction::ToggleBluetooth),
                action: act,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_bluetooth_popup(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        sys: &SystemSnapshot,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9240usize;
        let mut y = 14;
        self.painter.draw_text_monochrome(
            buf,
            w,
            h,
            18,
            y + 1,
            20,
            if sys.bluetooth_on && !sys.bluetooth_connected_device.is_empty() {
                "\u{1F3A7}\u{FE0E}"
            } else {
                "\u{1F517}\u{FE0E}"
            },
            14.0,
            if sys.bluetooth_on {
                [accent[0], accent[1], accent[2], 255]
            } else {
                [142, 156, 186, 220]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            40,
            y,
            100,
            "Bluetooth",
            15.5,
            [244, 247, 255, 255],
        );
        let conn_count = sys.bt_devices.iter().filter(|d| d.connected).count();
        let (hdr_badge_txt, hdr_badge_bg, hdr_badge_fg) = if sys.bt_scanning {
            ("Scanning".to_string(), [38, 66, 114, 230], [156, 208, 255, 255])
        } else if !sys.bluetooth_on {
            ("Off".to_string(), [36, 42, 62, 220], [156, 168, 198, 225])
        } else if conn_count > 0 {
            (
                format!("{conn_count} Active"),
                [22, 68, 56, 235],
                [108, 238, 182, 255],
            )
        } else {
            ("Ready".to_string(), [28, 46, 78, 225], [142, 194, 255, 245])
        };
        let badge_w = (self.painter.measure_text(&hdr_badge_txt, 10.0) + 14).clamp(42, 86);
        let badge_x = 124;
        fill_rounded_rect(buf, w, h, badge_x, y, badge_w, 20, 10, hdr_badge_bg);
        let btx = badge_x + (badge_w - self.painter.measure_text(&hdr_badge_txt, 10.0)) / 2;
        self.painter.draw_text(
            buf,
            w,
            h,
            btx,
            y + 5,
            badge_w - 6,
            &hdr_badge_txt,
            10.0,
            hdr_badge_fg,
        );

        let scan_lbl = if sys.bt_scanning { "Scanning..." } else { "Scan" };
        let scan_w = if sys.bt_scanning { 84 } else { 58 };
        let scan_x = w - 42 - scan_w - 8;
        let ref_x = scan_x - 32;
        let ref_hov = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            ref_x,
            y - 2,
            26,
            24,
            7,
            if ref_hov {
                [accent[0], accent[1], accent[2], 215]
            } else {
                [28, 36, 58, 225]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            ref_x + 7,
            y + 3,
            16,
            "↻",
            12.0,
            [236, 244, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + ref_x, oy + y - 2).into(), (26, 24).into()),
            action: UiAction::RefreshSystem,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;

        let scan_hov = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            scan_x,
            y - 2,
            scan_w,
            24,
            7,
            if scan_hov {
                [accent[0], accent[1], accent[2], 215]
            } else {
                [28, 36, 58, 225]
            },
        );
        let stx = scan_x + (scan_w - self.painter.measure_text(scan_lbl, 11.5)) / 2;
        self.painter.draw_text(
            buf,
            w,
            h,
            stx,
            y + 4,
            scan_w - 6,
            scan_lbl,
            11.5,
            [236, 244, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + scan_x, oy + y - 2).into(), (scan_w, 24).into()),
            action: UiAction::ScanBluetooth,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;

        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 34;

        // 1. Master Bluetooth Power Row
        let bt_connected = sys.bluetooth_on && !sys.bluetooth_connected_device.is_empty();
        fill_rounded_rect(buf, w, h, 14, y, w - 28, 48, 11, [20, 26, 44, 225]);
        self.painter.draw_text(
            buf,
            w,
            h,
            26,
            y + 8,
            w - 116,
            "Bluetooth Radio",
            13.5,
            [244, 247, 255, 255],
        );
        let status_lbl = if !sys.bluetooth_on {
            "Turned off · Click ON to enable".to_string()
        } else if bt_connected {
            format!("Connected · {}", sys.bluetooth_connected_device)
        } else if sys.bt_scanning {
            "Scanning nearby Bluetooth devices...".to_string()
        } else {
            "Ready · Select a device below".to_string()
        };
        self.painter.draw_text(
            buf,
            w,
            h,
            26,
            y + 27,
            w - 116,
            &status_lbl,
            11.0,
            if bt_connected {
                [108, 232, 178, 245]
            } else if sys.bluetooth_on {
                [150, 190, 248, 235]
            } else {
                [150, 166, 200, 225]
            },
        );
        let bx = w - 74;
        let hovered = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            bx,
            y + 12,
            52,
            24,
            12,
            if sys.bluetooth_on {
                [accent[0], accent[1], accent[2], if hovered { 250 } else { 225 }]
            } else if hovered {
                [50, 62, 92, 225]
            } else {
                [34, 42, 64, 220]
            },
        );
        let state_txt = if sys.bluetooth_on { "ON" } else { "OFF" };
        let tx = bx + (52 - self.painter.measure_text(state_txt, 11.0)) / 2;
        self.painter
            .draw_text(buf, w, h, tx, y + 18, 44, state_txt, 11.0, [246, 248, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + bx, oy + y + 12).into(), (52, 24).into()),
            action: UiAction::ToggleBluetooth,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;
        y += 56;

        if !sys.bt_status_msg.is_empty() {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 22, 6, [38, 48, 76, 225]);
            self.painter.draw_text(
                buf,
                w,
                h,
                22,
                y + 5,
                w - 44,
                &sys.bt_status_msg,
                10.5,
                [244, 212, 134, 245],
            );
            y += 26;
        }

        // 1.5. Interactive Bluetooth PIN / Passkey / Confirmation Prompt
        if let Some(ref prompt) = sys.bt_pairing_prompt.clone() {
            match &prompt.kind {
                crate::system_ctrl::BtPairingPromptKind::ConfirmPasskey(passkey) => {
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 70, 11, [24, 36, 62, 242]);
                    stroke_rounded_rect(
                        buf,
                        w,
                        h,
                        14,
                        y,
                        w - 28,
                        70,
                        11,
                        1,
                        [accent[0], accent[1], accent[2], 220],
                    );
                    let hdr = format!("Confirm Pairing · {}", prompt.device_name);
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        24,
                        y + 7,
                        w - 48,
                        &hdr,
                        11.5,
                        [242, 247, 255, 255],
                    );
                    let code_line = format!("PIN / Passkey: {passkey}");
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        24,
                        y + 25,
                        w - 48,
                        &code_line,
                        13.0,
                        [114, 238, 184, 255],
                    );

                    let dec_x = w - 168;
                    let dec_hov = self.hovered_hit_id == Some(hit_id);
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        dec_x,
                        y + 44,
                        64,
                        20,
                        6,
                        if dec_hov { [186, 68, 86, 240] } else { [42, 50, 74, 230] },
                    );
                    let dtx = dec_x + (64 - self.painter.measure_text("Decline", 10.0)) / 2;
                    self.painter
                        .draw_text(buf, w, h, dtx, y + 48, 56, "Decline", 10.0, [244, 247, 255, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + dec_x, oy + y + 44).into(), (64, 20).into()),
                        action: UiAction::RespondBluetoothPairing {
                            prompt_id: prompt.id,
                            accepted: false,
                            input: None,
                        },
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;

                    let acc_x = w - 98;
                    let acc_hov = self.hovered_hit_id == Some(hit_id);
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        acc_x,
                        y + 44,
                        74,
                        20,
                        6,
                        if acc_hov {
                            [accent[0], accent[1], accent[2], 250]
                        } else {
                            [accent[0], accent[1], accent[2], 220]
                        },
                    );
                    let atx = acc_x + (74 - self.painter.measure_text("Confirm", 10.0)) / 2;
                    self.painter
                        .draw_text(buf, w, h, atx, y + 48, 66, "Confirm", 10.0, [250, 252, 255, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + acc_x, oy + y + 44).into(), (74, 20).into()),
                        action: UiAction::RespondBluetoothPairing {
                            prompt_id: prompt.id,
                            accepted: true,
                            input: None,
                        },
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                    y += 76;
                }
                crate::system_ctrl::BtPairingPromptKind::EnterPin
                | crate::system_ctrl::BtPairingPromptKind::EnterPasskey => {
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 88, 11, [24, 36, 62, 242]);
                    stroke_rounded_rect(
                        buf,
                        w,
                        h,
                        14,
                        y,
                        w - 28,
                        88,
                        11,
                        1,
                        [accent[0], accent[1], accent[2], 220],
                    );
                    let kind_lbl = if matches!(
                        prompt.kind,
                        crate::system_ctrl::BtPairingPromptKind::EnterPin
                    ) {
                        "Enter PIN"
                    } else {
                        "Enter Passkey"
                    };
                    let hdr = format!("{kind_lbl} · {}", prompt.device_name);
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        24,
                        y + 8,
                        w - 48,
                        &hdr,
                        11.5,
                        [242, 247, 255, 255],
                    );

                    fill_rounded_rect(buf, w, h, 24, y + 28, w - 48, 24, 6, [12, 16, 30, 240]);
                    if self.bt_pin_draft.is_empty() {
                        self.painter.draw_text(
                            buf,
                            w,
                            h,
                            32,
                            y + 34,
                            w - 64,
                            "Type PIN / passkey & press Enter...",
                            10.5,
                            [132, 148, 180, 220],
                        );
                    } else {
                        self.painter.draw_text(
                            buf,
                            w,
                            h,
                            32,
                            y + 34,
                            w - 64,
                            &self.bt_pin_draft,
                            12.0,
                            [246, 250, 255, 255],
                        );
                    }

                    for (qi, quick_pin) in ["0000", "1234"].into_iter().enumerate() {
                        let qx = 24 + qi as i32 * 52;
                        let q_hov = self.hovered_hit_id == Some(hit_id);
                        fill_rounded_rect(
                            buf,
                            w,
                            h,
                            qx,
                            y + 58,
                            46,
                            22,
                            6,
                            if q_hov { [48, 62, 96, 235] } else { [32, 42, 68, 225] },
                        );
                        let qtx = qx + (46 - self.painter.measure_text(quick_pin, 10.0)) / 2;
                        self.painter.draw_text(
                            buf,
                            w,
                            h,
                            qtx,
                            y + 63,
                            40,
                            quick_pin,
                            10.0,
                            [230, 240, 255, 255],
                        );
                        self.popup_hits.push(HitRegion {
                            rect: Rectangle::new((ox + qx, oy + y + 58).into(), (46, 22).into()),
                            action: UiAction::RespondBluetoothPairing {
                                prompt_id: prompt.id,
                                accepted: true,
                                input: Some(quick_pin.to_string()),
                            },
                            right_action: None,
                            scroll_action: None,
                            id: hit_id,
                        });
                        hit_id += 1;
                    }

                    let can_x = w - 160;
                    let can_hov = self.hovered_hit_id == Some(hit_id);
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        can_x,
                        y + 58,
                        60,
                        22,
                        6,
                        if can_hov { [186, 68, 86, 240] } else { [40, 48, 72, 230] },
                    );
                    let ctx_cancel = can_x + (60 - self.painter.measure_text("Cancel", 10.0)) / 2;
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        ctx_cancel,
                        y + 63,
                        54,
                        "Cancel",
                        10.0,
                        [244, 247, 255, 255],
                    );
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + can_x, oy + y + 58).into(), (60, 22).into()),
                        action: UiAction::RespondBluetoothPairing {
                            prompt_id: prompt.id,
                            accepted: false,
                            input: None,
                        },
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;

                    let sub_x = w - 94;
                    let sub_hov = self.hovered_hit_id == Some(hit_id);
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        sub_x,
                        y + 58,
                        70,
                        22,
                        6,
                        if sub_hov {
                            [accent[0], accent[1], accent[2], 250]
                        } else {
                            [accent[0], accent[1], accent[2], 220]
                        },
                    );
                    let stx_pair = sub_x + (70 - self.painter.measure_text("Pair", 10.5)) / 2;
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        stx_pair,
                        y + 63,
                        62,
                        "Pair",
                        10.5,
                        [250, 252, 255, 255],
                    );
                    let typed_pin = (!self.bt_pin_draft.trim().is_empty())
                        .then(|| self.bt_pin_draft.trim().to_string());
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + sub_x, oy + y + 58).into(), (70, 22).into()),
                        action: UiAction::RespondBluetoothPairing {
                            prompt_id: prompt.id,
                            accepted: true,
                            input: typed_pin,
                        },
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                    y += 94;
                }
            }
        }

        // 1.75. Interactive Codec Switch Impact Confirmation Prompt
        if bt_popup_codec_prompt_active(self.bt_codec_prompt.as_ref(), sys) {
            if let Some(ref prompt) = self.bt_codec_prompt.clone() {
                fill_rounded_rect(buf, w, h, 14, y, w - 28, 134, 11, [20, 32, 58, 246]);
                stroke_rounded_rect(
                    buf,
                    w,
                    h,
                    14,
                    y,
                    w - 28,
                    134,
                    11,
                    1,
                    [accent[0], accent[1], accent[2], 230],
                );
                let title_txt = format!(
                    "Switch {} codec: {} -> {}?",
                    prompt.device_name, prompt.from_codec, prompt.target_codec_label
                );
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    24,
                    y + 8,
                    w - 48,
                    &title_txt,
                    12.0,
                    [244, 248, 255, 255],
                );
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    24,
                    y + 25,
                    w - 48,
                    &format!("What happens next ({}):", prompt.target_quality_tier),
                    10.5,
                    [126, 206, 255, 245],
                );
                for (li, line) in prompt.impact_lines.iter().take(3).enumerate() {
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        26,
                        y + 42 + li as i32 * 16,
                        w - 52,
                        &format!("• {line}"),
                        10.0,
                        [214, 226, 248, 240],
                    );
                }

                let cancel_x = w - 216;
                let cancel_hov = self.hovered_hit_id == Some(hit_id);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    cancel_x,
                    y + 99,
                    72,
                    24,
                    7,
                    if cancel_hov { [62, 74, 104, 240] } else { [38, 48, 72, 228] },
                );
                let ctx_can = cancel_x + (72 - self.painter.measure_text("Cancel", 10.5)) / 2;
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    ctx_can,
                    y + 105,
                    64,
                    "Cancel",
                    10.5,
                    [236, 242, 255, 255],
                );
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + cancel_x, oy + y + 99).into(), (72, 24).into()),
                    action: UiAction::CancelBluetoothCodecSwitch,
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;

                let conf_x = w - 136;
                let conf_hov = self.hovered_hit_id == Some(hit_id);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    conf_x,
                    y + 99,
                    114,
                    24,
                    7,
                    if conf_hov {
                        [accent[0], accent[1], accent[2], 252]
                    } else {
                        [accent[0], accent[1], accent[2], 222]
                    },
                );
                let conf_lbl = "Continue & Switch";
                let ctx_conf = conf_x + (114 - self.painter.measure_text(conf_lbl, 10.5)) / 2;
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    ctx_conf,
                    y + 105,
                    106,
                    conf_lbl,
                    10.5,
                    [250, 252, 255, 255],
                );
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + conf_x, oy + y + 99).into(), (114, 24).into()),
                    action: UiAction::ConfirmBluetoothCodecSwitch,
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;
                y += 142;
            }
        }

        // 2. Scrollable Paired & Available Devices
        let footer_h = 44;
        let devices = effective_bt_device_list(sys);

        let dev_hdr = if devices.len() > 3 {
            format!(
                "Devices ({})  ·  Scroll to view all ({}/{})",
                devices.len(),
                (self.bt_scroll + 1).min(devices.len()),
                devices.len()
            )
        } else {
            format!("Devices ({})", devices.len())
        };
        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            w - 36,
            &dev_hdr,
            11.5,
            [162, 178, 212, 235],
        );
        y += 20;

        let list_bottom = h - footer_h - 6;
        if !sys.bluetooth_on {
            if y + 44 <= list_bottom {
                fill_rounded_rect(buf, w, h, 14, y, w - 28, 44, 9, [18, 24, 40, 190]);
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    26,
                    y + 15,
                    w - 52,
                    "Turn Bluetooth ON (or right-click taskbar tile) to connect",
                    11.5,
                    [150, 165, 198, 225],
                );
            }
        } else if devices.is_empty() {
            if y + 44 <= list_bottom {
                fill_rounded_rect(buf, w, h, 14, y, w - 28, 44, 9, [18, 24, 40, 190]);
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    26,
                    y + 15,
                    w - 52,
                    if sys.bt_scanning {
                        "Scanning for Bluetooth devices..."
                    } else {
                        "No paired or nearby devices yet (click Scan)"
                    },
                    11.5,
                    [158, 174, 206, 225],
                );
            }
        } else {
            let max_scroll = devices.len().saturating_sub(1);
            if self.bt_scroll > max_scroll {
                self.bt_scroll = max_scroll;
            }
            for dev in devices.iter().skip(self.bt_scroll) {
                let audio_dev = sys
                    .bt_audio_devices
                    .iter()
                    .find(|a| a.mac.eq_ignore_ascii_case(&dev.mac));
                let show_audio_modes = dev.connected
                    && audio_dev.is_some_and(|a| a.has_audio || a.has_mic);
                let (row_h, _) = bt_device_card_layout(dev, audio_dev);
                if y + row_h > list_bottom {
                    break;
                }

                let row_bg = if dev.connected {
                    [20, 32, 56, 236]
                } else {
                    [20, 26, 44, 215]
                };
                fill_rounded_rect(buf, w, h, 14, y, w - 28, row_h, 10, row_bg);
                if dev.connected {
                    stroke_rounded_rect(
                        buf,
                        w,
                        h,
                        14,
                        y,
                        w - 28,
                        row_h,
                        10,
                        1,
                        [72, 226, 152, 165],
                    );
                }

                let btn_w = if dev.connected { 78 } else { 68 };
                let forget_w = if dev.paired && !dev.connected { 24 } else { 0 };
                let bat_w = if dev.battery_pct.is_some() { 58 } else { 0 };
                let right_reserved = btn_w
                    + forget_w
                    + if forget_w > 0 { 6 } else { 0 }
                    + bat_w
                    + if bat_w > 0 { 8 } else { 0 }
                    + 26;
                let dev_glyph = if dev.has_audio {
                    "\u{1F3A7}\u{FE0E}"
                } else {
                    "\u{1F517}\u{FE0E}"
                };
                self.painter.draw_text_monochrome(
                    buf,
                    w,
                    h,
                    22,
                    y + 9,
                    16,
                    dev_glyph,
                    11.5,
                    if dev.connected {
                        [114, 232, 182, 245]
                    } else {
                        [162, 182, 218, 220]
                    },
                );
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    40,
                    y + 8,
                    (w - 40 - right_reserved).max(80),
                    &dev.name,
                    12.5,
                    [242, 246, 255, 255],
                );
                let rssi_lbl = match dev.rssi {
                    Some(r) if r >= -55 => Some(format!("Closest {r} dBm")),
                    Some(r) if r >= -68 => Some(format!("Near {r} dBm")),
                    Some(r) if r >= -80 => Some(format!("Fair {r} dBm")),
                    Some(r) => Some(format!("Weak {r} dBm")),
                    None => None,
                };
                let codec_tag = audio_dev
                    .map(|a| a.active_codec_label.as_str())
                    .filter(|s| !s.is_empty());
                let bat_note = if !dev.battery_status.is_empty() {
                    Some(dev.battery_status.as_str())
                } else {
                    None
                };
                let sub = if dev.connected {
                    let mut parts = Vec::new();
                    if audio_dev.is_some_and(|a| a.is_headset_hfp_active()) {
                        parts.push("Mic+Audio".to_string());
                    } else if audio_dev.is_some_and(|a| a.has_audio) {
                        parts.push("HD Stereo".to_string());
                    } else {
                        parts.push("Connected".to_string());
                    }
                    if let Some(c) = codec_tag {
                        parts.push(c.to_string());
                    }
                    if let Some(bn) = bat_note {
                        parts.push(bn.to_string());
                    }
                    if let Some(ref rl) = rssi_lbl {
                        parts.push(rl.clone());
                    }
                    parts.join(" · ")
                } else if dev.paired {
                    match (&rssi_lbl, dev.battery_pct) {
                        (Some(rl), Some(bp)) => format!("Paired · {bp}% · {rl}"),
                        (Some(rl), None) => format!("Paired · {rl}"),
                        (None, Some(bp)) => format!("Paired · Battery {bp}%"),
                        (None, None) => "Paired · Ready to connect".to_string(),
                    }
                } else if let Some(ref rl) = rssi_lbl {
                    format!("Nearby · {rl}")
                } else {
                    "Available · Pair & Connect".to_string()
                };
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    40,
                    y + 25,
                    (w - 40 - right_reserved).max(80),
                    &sub,
                    10.5,
                    if dev.connected {
                        [112, 232, 178, 240]
                    } else if dev.paired {
                        [142, 198, 244, 230]
                    } else {
                        [150, 164, 196, 215]
                    },
                );

                let abx = w - 22 - forget_w - if forget_w > 0 { 6 } else { 0 } - btn_w;
                if let Some(pct) = dev.battery_pct {
                    let bat_x = abx - 8 - bat_w;
                    let charging = dev.battery_status.eq_ignore_ascii_case("charging")
                        || dev.battery_parts.iter().any(|p| p.charging);
                    let bat_col = bt_battery_color(pct, charging);
                    fill_rounded_rect(buf, w, h, bat_x, y + 10, bat_w, 24, 6, [15, 22, 38, 235]);
                    stroke_rounded_rect(
                        buf,
                        w,
                        h,
                        bat_x,
                        y + 10,
                        bat_w,
                        24,
                        6,
                        1,
                        [bat_col[0], bat_col[1], bat_col[2], 165],
                    );
                    let fill_w = (((bat_w - 8) as f32) * (pct.min(100) as f32 / 100.0))
                        .round()
                        .clamp(3.0, (bat_w - 8) as f32) as i32;
                    fill_rounded_rect(buf, w, h, bat_x + 4, y + 29, fill_w, 3, 1, bat_col);
                    let blbl = if charging {
                        format!("⚡{pct}%")
                    } else {
                        format!("{pct}%")
                    };
                    let btx = bat_x + (bat_w - self.painter.measure_text(&blbl, 10.0)) / 2;
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        btx,
                        y + 14,
                        bat_w - 6,
                        &blbl,
                        10.0,
                        bat_col,
                    );
                }

                let a_hov = self.hovered_hit_id == Some(hit_id);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    abx,
                    y + 10,
                    btn_w,
                    24,
                    6,
                    if dev.connected {
                        if a_hov { [186, 68, 86, 235] } else { [36, 44, 68, 225] }
                    } else if a_hov {
                        [accent[0], accent[1], accent[2], 245]
                    } else {
                        [accent[0], accent[1], accent[2], 200]
                    },
                );
                let albl = if dev.connected { "Disconnect" } else { "Connect" };
                let atx = abx + (btn_w - self.painter.measure_text(albl, 10.5)) / 2;
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    atx,
                    y + 16,
                    btn_w - 6,
                    albl,
                    10.5,
                    [246, 249, 255, 255],
                );
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + abx, oy + y + 10).into(), (btn_w, 24).into()),
                    action: if dev.connected {
                        UiAction::DisconnectBluetooth(dev.mac.clone())
                    } else {
                        UiAction::ConnectBluetooth(dev.mac.clone())
                    },
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;

                if forget_w > 0 {
                    let fx = w - 22 - forget_w;
                    let f_hov = self.hovered_hit_id == Some(hit_id);
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        fx,
                        y + 10,
                        forget_w,
                        24,
                        6,
                        if f_hov { [186, 68, 86, 230] } else { [34, 42, 66, 215] },
                    );
                    self.painter
                        .draw_text(buf, w, h, fx + 7, y + 15, 16, "✕", 11.0, [224, 232, 248, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + fx, oy + y + 10).into(), (forget_w, 24).into()),
                        action: UiAction::ForgetBluetooth(dev.mac.clone()),
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                }

                let mut cy_inner = y + 44;
                if dev.battery_parts.len() > 1 {
                    let bar_w = w - 44;
                    fill_rounded_rect(buf, w, h, 22, cy_inner, bar_w, 22, 6, [14, 20, 36, 225]);
                    let count = dev.battery_parts.len().min(4) as i32;
                    let part_w = (bar_w - 8) / count.max(1);
                    for (pi, part) in dev.battery_parts.iter().take(4).enumerate() {
                        let px_part = 26 + pi as i32 * part_w;
                        let pcol = bt_battery_color(part.pct, part.charging);
                        let charge_sym = if part.charging { "⚡" } else { "" };
                        let p_txt = format!("{} {}{}%", part.label, charge_sym, part.pct);
                        self.painter.draw_text(
                            buf,
                            w,
                            h,
                            px_part + 4,
                            cy_inner + 4,
                            part_w - 8,
                            &p_txt,
                            9.5,
                            pcol,
                        );
                        let pfill = (((part_w - 10) as f32) * (part.pct.min(100) as f32 / 100.0))
                            .round()
                            .clamp(2.0, (part_w - 10).max(2) as f32) as i32;
                        fill_rounded_rect(buf, w, h, px_part + 4, cy_inner + 18, pfill, 2, 1, pcol);
                    }
                    cy_inner += 26;
                }

                if show_audio_modes {
                    if let Some(bt) = audio_dev {
                        let mac_us = bt.mac.replace(':', "_").to_ascii_lowercase();
                        let bt_pref = sys
                            .bt_preferred_modes
                            .get(&format!("bluez_output.{mac_us}"))
                            .or_else(|| sys.bt_preferred_modes.get(&bt.mac.to_ascii_lowercase()))
                            .map(String::as_str)
                            .unwrap_or("auto");
                        let modes: [(&str, &str, bool); 4] = [
                            ("Auto", "auto", bt.has_audio && bt.has_mic),
                            ("Mic+Audio", "mic_audio", bt.has_audio && bt.has_mic),
                            ("HD Stereo", "audio_only", bt.has_audio),
                            ("Mic Only", "mic_only", bt.has_mic),
                        ];
                        let mw = (w - 56) / 4;
                        for (mi, (lbl, mode_key, avail)) in modes.into_iter().enumerate() {
                            let mx = 22 + mi as i32 * (mw + 4);
                            let active = if mode_key == "auto" {
                                bt_pref == "auto"
                            } else {
                                bt.active_mode == mode_key
                            };
                            let bg = if !avail {
                                [20, 26, 40, 140]
                            } else if active {
                                [accent[0], accent[1], accent[2], 235]
                            } else if self.hovered_hit_id == Some(hit_id) {
                                [44, 58, 92, 230]
                            } else {
                                [28, 38, 62, 220]
                            };
                            fill_rounded_rect(buf, w, h, mx, cy_inner, mw, 24, 6, bg);
                            let check = if active { "✓\u{FE0E} " } else { "" };
                            let full_lbl = format!("{check}{lbl}");
                            self.painter.draw_text(
                                buf,
                                w,
                                h,
                                mx + 5,
                                cy_inner + 6,
                                mw - 8,
                                &full_lbl,
                                9.5,
                                if avail {
                                    [242, 246, 255, 255]
                                } else {
                                    [122, 132, 158, 175]
                                },
                            );
                            if avail {
                                self.popup_hits.push(HitRegion {
                                    rect: Rectangle::new((ox + mx, oy + cy_inner).into(), (mw, 24).into()),
                                    action: UiAction::ApplyBluetoothAudioMode {
                                        mac: bt.mac.clone(),
                                        name: bt.name.clone(),
                                        mode: mode_key.to_string(),
                                    },
                                    right_action: None,
                                    scroll_action: None,
                                    id: hit_id,
                                });
                            }
                            hit_id += 1;
                        }
                        cy_inner += 32;

                        if !bt.available_codecs.is_empty() {
                            let cur_codec_display = if bt.active_codec_label.is_empty() {
                                "Auto".to_string()
                            } else {
                                bt.active_codec_label.clone()
                            };
                            let active_tier = bt
                                .available_codecs
                                .iter()
                                .find(|c| c.active)
                                .map(|c| c.quality_tier.as_str())
                                .unwrap_or("Click any codec below to preview & switch");
                            self.painter.draw_text(
                                buf,
                                w,
                                h,
                                24,
                                cy_inner + 2,
                                w - 48,
                                &format!("Codec: {cur_codec_display} · {active_tier}"),
                                9.5,
                                [154, 184, 226, 235],
                            );
                            cy_inner += 18;

                            let cur_is_hfp = bt.is_headset_hfp_active();
                            let cols = 4i32;
                            let cw = (w - 56) / cols;
                            for (ci, codec) in bt.available_codecs.iter().take(12).enumerate() {
                                let row = ci as i32 / cols;
                                let col = ci as i32 % cols;
                                let cx_chip = 22 + col * (cw + 4);
                                let cy_chip = cy_inner + row * 26;
                                let is_pending = self.bt_codec_prompt.as_ref().is_some_and(|p| {
                                    p.mac.eq_ignore_ascii_case(&bt.mac)
                                        && p.target_profile_id == codec.profile_id
                                });
                                let bg = if codec.active {
                                    [38, 128, 96, 235]
                                } else if is_pending {
                                    [188, 128, 36, 235]
                                } else if self.hovered_hit_id == Some(hit_id) {
                                    [52, 68, 108, 232]
                                } else {
                                    [24, 34, 56, 220]
                                };
                                fill_rounded_rect(buf, w, h, cx_chip, cy_chip, cw, 22, 6, bg);
                                let prefix = if codec.active {
                                    "✓\u{FE0E} "
                                } else if is_pending {
                                    "⏳ "
                                } else {
                                    ""
                                };
                                let chip_lbl = format!("{prefix}{}", codec.label);
                                self.painter.draw_text(
                                    buf,
                                    w,
                                    h,
                                    cx_chip + 5,
                                    cy_chip + 5,
                                    cw - 8,
                                    &chip_lbl,
                                    9.5,
                                    [242, 246, 255, 255],
                                );
                                if !codec.active {
                                    let impact_lines =
                                        crate::system_ctrl::describe_bt_codec_switch_impact(
                                            &cur_codec_display,
                                            cur_is_hfp,
                                            codec,
                                        );
                                    self.popup_hits.push(HitRegion {
                                        rect: Rectangle::new(
                                            (ox + cx_chip, oy + cy_chip).into(),
                                            (cw, 22).into(),
                                        ),
                                        action: UiAction::PromptBluetoothCodecSwitch(
                                            BtCodecSwitchPrompt {
                                                mac: bt.mac.clone(),
                                                device_name: bt.name.clone(),
                                                from_codec: cur_codec_display.clone(),
                                                from_is_hfp: cur_is_hfp,
                                                target_profile_id: codec.profile_id.clone(),
                                                target_codec_label: codec.label.clone(),
                                                target_quality_tier: codec.quality_tier.clone(),
                                                target_is_hfp: codec.is_hfp,
                                                impact_lines,
                                            },
                                        ),
                                        right_action: None,
                                        scroll_action: None,
                                        id: hit_id,
                                    });
                                }
                                hit_id += 1;
                            }
                        }
                    }
                }
                y += row_h + 6;
            }
        }

        // 3. Footer Strip (Blueman Manager & Full System Settings)
        let fy = h - footer_h;
        fill_rounded_rect(buf, w, h, 14, fy, w - 28, 1, 0, [68, 88, 132, 110]);
        let btn_w = (w - 36) / 2;
        for (i, (label, act)) in [
            ("Blueman Manager", UiAction::OpenBluetoothManager),
            ("System Settings", UiAction::LaunchSystemSettings),
        ]
        .into_iter()
        .enumerate()
        {
            let bbx = 14 + i as i32 * (btn_w + 8);
            let f_hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bbx,
                fy + 8,
                btn_w,
                28,
                7,
                if f_hov { [46, 58, 90, 235] } else { [24, 32, 52, 220] },
            );
            let ftx = bbx + (btn_w - self.painter.measure_text(label, 11.0)) / 2;
            self.painter.draw_text(
                buf,
                w,
                h,
                ftx,
                fy + 16,
                btn_w - 8,
                label,
                11.0,
                [234, 240, 255, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bbx, oy + fy + 8).into(), (btn_w, 28).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_media_player_popup(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        sys: &SystemSnapshot,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9260usize;
        let mut y = 14;
        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            210,
            "🎵 Media Player",
            15.0,
            [244, 247, 255, 255],
        );
        if sys.media_players.len() > 1 {
            let src_lbl = format!(
                "Source ({}/{})",
                sys.active_media_player + 1,
                sys.media_players.len()
            );
            let sw = 98;
            let sx = w - sw - 46;
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                sx,
                y - 2,
                sw,
                24,
                7,
                if hovered {
                    [accent[0], accent[1], accent[2], 230]
                } else {
                    [28, 38, 64, 225]
                },
            );
            let stx = sx + (sw - self.painter.measure_text(&src_lbl, 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, stx, y + 4, sw - 6, &src_lbl, 11.0, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + sx, oy + y - 2).into(), (sw, 24).into()),
                action: UiAction::MediaCyclePlayer,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 34;

        fill_rounded_rect(buf, w, h, 14, y, w - 28, 64, 10, [20, 26, 44, 228]);
        if let Some(player) = sys.current_media_player() {
            let title = if !player.title.trim().is_empty() {
                player.title.trim()
            } else {
                &player.identity
            };
            let sub = if !player.artist.trim().is_empty() {
                format!("{}  •  {} ({})", player.artist.trim(), player.identity, player.playback_status)
            } else {
                format!("{}  •  {}", player.identity, player.playback_status)
            };
            self.painter
                .draw_text(buf, w, h, 24, y + 12, w - 48, title, 13.5, [242, 247, 255, 255]);
            self.painter
                .draw_text(buf, w, h, 24, y + 36, w - 48, &sub, 11.5, [158, 178, 214, 238]);
        } else {
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 14,
                w - 48,
                "No active MPRIS2 media player",
                13.0,
                [214, 226, 248, 240],
            );
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 36,
                w - 48,
                "Open Spotify, a browser, VLC, or mpv",
                11.0,
                [142, 160, 194, 225],
            );
        }
        y += 74;

        // Transport Controls: Previous | Play/Pause | Next
        let b3 = (w - 28 - 16) / 3;
        let is_playing = sys.current_media_player().is_some_and(|p| p.is_playing());
        let controls = [
            ("⏮ Previous", false, UiAction::MediaPrev),
            (
                if is_playing { "⏸ Pause" } else { "▶️ Play" },
                true,
                UiAction::MediaPlayPause,
            ),
            ("Next ⏭", false, UiAction::MediaNext),
        ];
        for (i, (lbl, primary, act)) in controls.into_iter().enumerate() {
            let bx = 14 + (i as i32) * (b3 + 8);
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                y,
                b3,
                34,
                8,
                if primary {
                    [accent[0], accent[1], accent[2], if hovered { 248 } else { 220 }]
                } else if hovered {
                    [46, 58, 90, 230]
                } else {
                    [26, 34, 56, 220]
                },
            );
            let tx = bx + (b3 - self.painter.measure_text(lbl, 12.0)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 10, b3 - 8, lbl, 12.0, [246, 249, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + y).into(), (b3, 34).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 46;

        let (vol_pct, vol_muted) = sys.default_output_vol();
        let vol_lbl = if vol_muted {
            format!("Output Volume: {vol_pct}% (Muted)")
        } else {
            format!("Output Volume: {vol_pct}%")
        };
        fill_rounded_rect(buf, w, h, 14, y, w - 28, 56, 9, [20, 26, 44, 220]);
        self.painter
            .draw_text(buf, w, h, 24, y + 8, w - 48, &vol_lbl, 11.5, [218, 230, 252, 245]);
        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            24,
            y + 28,
            w - 48,
            vol_pct as i32,
            0,
            100,
            accent,
            SliderTarget::MasterSink {
                name: "@DEFAULT_SINK@".to_string(),
            },
            &mut hit_id,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_quick_settings(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        sys: &SystemSnapshot,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9300usize;
        let mut y = 14;
        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            200,
            "Quick Settings",
            15.5,
            [244, 247, 255, 255],
        );
        let cust_hovered = self.hovered_hit_id == Some(hit_id);
        let cust_x = w - 152;
        fill_rounded_rect(
            buf,
            w,
            h,
            cust_x,
            y - 2,
            108,
            24,
            7,
            if self.customize_quick_tiles {
                [accent[0], accent[1], accent[2], 235]
            } else if cust_hovered {
                [48, 60, 92, 225]
            } else {
                [26, 35, 58, 220]
            },
        );
        let cust_lbl = if self.customize_quick_tiles {
            "Done Tiles"
        } else {
            "Customize Tiles"
        };
        let clx = cust_x + (108 - self.painter.measure_text(cust_lbl, 11.0)) / 2;
        self.painter.draw_text(
            buf,
            w,
            h,
            clx,
            y + 4,
            102,
            cust_lbl,
            11.0,
            [242, 246, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + cust_x, oy + y - 2).into(), (108, 24).into()),
            action: UiAction::ToggleQuickTileCustomize,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;
        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 36;

        let panel_keys = config.effective_quick_panel_tiles();
        let tiles: Vec<(String, String, bool, UiAction)> = panel_keys
            .iter()
            .take(4)
            .filter_map(|k| match k.as_str() {
                "wifi" => Some((
                    k.clone(),
                    format!("Wi-Fi: {}", sys.network_label.chars().take(10).collect::<String>()),
                    sys.wifi_enabled,
                    UiAction::ToggleWifi,
                )),
                "bluetooth" => Some((
                    k.clone(),
                    if sys.bluetooth_on { "Bluetooth: ON".into() } else { "Bluetooth: OFF".into() },
                    sys.bluetooth_on,
                    UiAction::ToggleBluetooth,
                )),
                "layout" => Some((
                    k.clone(),
                    format!("Layout: {}", config.layout_mode.short_label()),
                    true,
                    UiAction::CycleLayoutMode,
                )),
                "edge_snap" => Some((
                    k.clone(),
                    if config.edge_snap { "Edge Snap: ON".into() } else { "Edge Snap: OFF".into() },
                    config.edge_snap,
                    UiAction::ToggleEdgeSnap,
                )),
                "dim_inactive" => Some((
                    k.clone(),
                    if config.dim_unfocused_windows { "Dim Inactive: ON".into() } else { "Dim Inactive: OFF".into() },
                    config.dim_unfocused_windows,
                    UiAction::ToggleDimUnfocused,
                )),
                "video_saver" => Some((
                    k.clone(),
                    if config.video_battery_saver { "Vid Saver: ON".into() } else { "Vid Saver: OFF".into() },
                    config.video_battery_saver,
                    UiAction::ToggleVideoBatterySaver,
                )),
                "low_latency" => Some((
                    k.clone(),
                    if config.low_latency_mode { "Low Lat: ON".into() } else { "Low Lat: OFF".into() },
                    config.low_latency_mode,
                    UiAction::ToggleLowLatencyMode,
                )),
                _ => None,
            })
            .collect();
        let tile_w = (w - 34) / 2;
        for (i, (key, label, on, act)) in tiles.into_iter().enumerate() {
            let col = (i % 2) as i32;
            let row = (i / 2) as i32;
            let tx = 14 + col * (tile_w + 6);
            let ty = y + row * 46;
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if on {
                [accent[0], accent[1], accent[2], if hovered { 235 } else { 190 }]
            } else if hovered {
                [44, 56, 86, 225]
            } else {
                [24, 31, 50, 220]
            };
            fill_rounded_rect(buf, w, h, tx, ty, tile_w, 38, 9, bg);
            self.painter.draw_text(
                buf,
                w,
                h,
                tx + 12,
                ty + 12,
                tile_w - 20,
                &label,
                12.0,
                [245, 248, 255, 255],
            );
            let move_delta = if i == 0 { 1 } else { -1 };
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + tx, oy + ty).into(), (tile_w, 38).into()),
                action: act,
                right_action: Some(UiAction::MoveQuickPanelTile(key, move_delta)),
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 98;

        let show_bt_strip = !self.customize_quick_tiles
            && (sys.bluetooth_on || !sys.bt_devices.is_empty() || !sys.bt_status_msg.is_empty());
        if show_bt_strip {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 56, 9, [18, 24, 42, 220]);
            let hdr_txt = if sys.bt_pairing_prompt.is_some() {
                "Bluetooth Pairing Prompt · Open All"
            } else if !sys.bt_status_msg.is_empty() {
                sys.bt_status_msg.as_str()
            } else if !sys.bluetooth_connected_device.is_empty() {
                "Bluetooth Devices (Connected)"
            } else {
                "Bluetooth Devices"
            };
            self.painter.draw_text(
                buf,
                w,
                h,
                22,
                y + 6,
                w - 166,
                hdr_txt,
                10.5,
                if sys.bt_pairing_prompt.is_some() || !sys.bt_status_msg.is_empty() {
                    [244, 212, 134, 245]
                } else {
                    [172, 194, 232, 240]
                },
            );

            let scan_lbl = if sys.bt_scanning { "Scanning..." } else { "Scan" };
            let scan_w = if sys.bt_scanning { 68 } else { 44 };
            let all_w = 54;
            let all_x = w - 22 - all_w;
            let scan_x = all_x - 6 - scan_w;
            let scan_hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                scan_x,
                y + 4,
                scan_w,
                18,
                5,
                if scan_hov { [accent[0], accent[1], accent[2], 220] } else { [30, 40, 64, 220] },
            );
            let stx = scan_x + (scan_w - self.painter.measure_text(scan_lbl, 9.5)) / 2;
            self.painter
                .draw_text(buf, w, h, stx, y + 7, scan_w - 4, scan_lbl, 9.5, [238, 244, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + scan_x, oy + y + 4).into(), (scan_w, 18).into()),
                action: UiAction::ScanBluetooth,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;

            let all_hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                all_x,
                y + 4,
                all_w,
                18,
                5,
                if all_hov { [accent[0], accent[1], accent[2], 220] } else { [30, 40, 64, 220] },
            );
            let atx = all_x + (all_w - self.painter.measure_text("All ▸", 9.5)) / 2;
            self.painter
                .draw_text(buf, w, h, atx, y + 7, all_w - 4, "All ▸", 9.5, [238, 244, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + all_x, oy + y + 4).into(), (all_w, 18).into()),
                action: UiAction::ToggleBluetoothPopup,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;

            let bt_devs = &sys.bt_devices;
            if bt_devs.is_empty() {
                let empty_hov = self.hovered_hit_id == Some(hit_id);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    22,
                    y + 26,
                    w - 44,
                    24,
                    6,
                    if empty_hov { [38, 50, 78, 225] } else { [24, 32, 52, 215] },
                );
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    30,
                    y + 32,
                    w - 60,
                    if sys.bt_scanning {
                        "Searching for nearby Bluetooth devices..."
                    } else {
                        "No Bluetooth devices cached — click Scan"
                    },
                    10.5,
                    [172, 190, 222, 235],
                );
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + 22, oy + y + 26).into(), (w - 44, 24).into()),
                    action: UiAction::ScanBluetooth,
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;
            } else {
                let shown = bt_devs.len().min(3);
                let chip_w = (w - 44 - (shown as i32 - 1) * 6) / shown as i32;
                for (di, dev) in bt_devs.iter().take(3).enumerate() {
                    let dx = 22 + di as i32 * (chip_w + 6);
                    let d_hov = self.hovered_hit_id == Some(hit_id);
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        dx,
                        y + 26,
                        chip_w,
                        24,
                        6,
                        if dev.connected {
                            [accent[0], accent[1], accent[2], if d_hov { 240 } else { 205 }]
                        } else if d_hov {
                            [42, 54, 84, 230]
                        } else {
                            [26, 35, 58, 220]
                        },
                    );
                    if dev.connected {
                        fill_circle(buf, w, h, dx + 10, y + 38, 3, [76, 238, 162, 255]);
                    }
                    let text_x = if dev.connected { dx + 18 } else { dx + 8 };
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        text_x,
                        y + 32,
                        chip_w - if dev.connected { 22 } else { 14 },
                        &dev.name,
                        10.5,
                        [242, 247, 255, 255],
                    );
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + dx, oy + y + 26).into(), (chip_w, 24).into()),
                        action: if dev.connected {
                            UiAction::DisconnectBluetooth(dev.mac.clone())
                        } else {
                            UiAction::ConnectBluetooth(dev.mac.clone())
                        },
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                }
            }
            y += 62;
        }

        // Power Profile Pills
        let prof_w = (w - 40) / 3;
        for (i, (prof, lbl)) in [
            ("power-saver", "Power Saver"),
            ("balanced", "Balanced"),
            ("performance", "Performance"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = sys.power_profile == prof;
            let px_i = 14 + i as i32 * (prof_w + 6);
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                px_i,
                y,
                prof_w,
                28,
                7,
                if active {
                    [accent[0], accent[1], accent[2], 230]
                } else if hovered {
                    [44, 56, 86, 225]
                } else {
                    [22, 29, 48, 215]
                },
            );
            let tx = px_i + (prof_w - self.painter.measure_text(lbl, 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 8, prof_w - 6, lbl, 11.0, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + px_i, oy + y).into(), (prof_w, 28).into()),
                action: UiAction::SetPowerProfile(prof.to_string()),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 40;

        let (vol, muted) = sys.default_output_vol();
        fill_rounded_rect(buf, w, h, 14, y, w - 28, 92, 10, [20, 26, 44, 215]);
        self.painter.draw_text(
            buf,
            w,
            h,
            24,
            y + 8,
            w - 48,
            &format!("Volume {}%{}", vol, if muted { " (Muted)" } else { "" }),
            11.5,
            [225, 235, 252, 255],
        );
        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            24,
            y + 24,
            w - 48,
            vol as i32,
            0,
            config.max_hardware_volume_pct() as i32,
            accent,
            SliderTarget::MasterSink {
                name: "@DEFAULT_SINK@".to_string(),
            },
            &mut hit_id,
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            24,
            y + 50,
            w - 48,
            &format!("Brightness {}%", sys.brightness_pct),
            11.5,
            [242, 222, 154, 255],
        );
        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            24,
            y + 66,
            w - 48,
            sys.brightness_pct as i32,
            5,
            100,
            [245, 188, 66],
            SliderTarget::Brightness,
            &mut hit_id,
        );
        y += 104;

        // VRR, Video Battery Saver & Monitor Refresh Rate Quick Row
        let cur_hz = self
            .display_telemetry
            .outputs
            .first()
            .map(|o| o.current_hz)
            .unwrap_or(config.output_refresh_hz);
        let disp_badge = self
            .display_telemetry
            .outputs
            .first()
            .map(|o| o.battery_saver_state.clone())
            .unwrap_or_else(|| format!("{cur_hz}Hz"));
        let disp_hdr = if config.dynamic_brightness_mode.is_active() {
            format!(
                "Display: {disp_badge} · OLED Save ~{}%",
                self.display_telemetry.dynamic_power_saved_pct
            )
        } else {
            format!("Display & Battery: {disp_badge}")
        };
        self.painter.draw_text(
            buf,
            w,
            h,
            16,
            y,
            w - 32,
            &disp_hdr,
            11.0,
            [170, 212, 198, 240],
        );
        y += 18;
        let q3 = (w - 40) / 3;
        let disp_tiles = [
            (
                config.vrr_mode.short_label().to_string(),
                config.vrr_mode != VrrMode::Off,
                UiAction::CycleVrrMode,
            ),
            (
                if config.video_battery_saver {
                    "Vid Saver ON".to_string()
                } else {
                    "Vid Saver OFF".to_string()
                },
                config.video_battery_saver,
                UiAction::ToggleVideoBatterySaver,
            ),
            (
                format!("Hz: {}", if config.output_refresh_hz == 0 { cur_hz } else { config.output_refresh_hz }),
                true,
                UiAction::CycleRefreshHz,
            ),
        ];
        for (i, (lbl, on, act)) in disp_tiles.into_iter().enumerate() {
            let bx = 14 + i as i32 * (q3 + 6);
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                y,
                q3,
                28,
                7,
                if on {
                    [accent[0], accent[1], accent[2], if hovered { 235 } else { 195 }]
                } else if hovered {
                    [44, 56, 86, 225]
                } else {
                    [24, 31, 50, 220]
                },
            );
            let tx = bx + (q3 - self.painter.measure_text(&lbl, 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 8, q3 - 6, &lbl, 11.0, [244, 248, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + y).into(), (q3, 28).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 34;

        let oled_row = [
            (
                config.dynamic_brightness_mode.short_label(),
                config.dynamic_brightness_mode.is_active(),
                UiAction::CycleDynamicBrightnessMode,
            ),
            (
                if config.va_burnin_guard {
                    "VA Guard: ON"
                } else {
                    "VA Guard: OFF"
                },
                config.va_burnin_guard,
                UiAction::ToggleVaBurnInGuard,
            ),
            (
                if config.dynamic_power_backlight_sync {
                    "Auto BL: ON"
                } else {
                    "Auto BL: OFF"
                },
                config.dynamic_power_backlight_sync,
                UiAction::ToggleDynamicBacklightSync,
            ),
        ];
        for (i, (lbl, on, act)) in oled_row.into_iter().enumerate() {
            let bx = 14 + i as i32 * (q3 + 6);
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                y,
                q3,
                28,
                7,
                if on {
                    [accent[0], accent[1], accent[2], if hovered { 235 } else { 195 }]
                } else if hovered {
                    [44, 56, 86, 225]
                } else {
                    [24, 31, 50, 220]
                },
            );
            let tx = bx + (q3 - self.painter.measure_text(lbl, 10.5)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 8, q3 - 6, lbl, 10.5, [244, 248, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + y).into(), (q3, 28).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 34;

        let u3 = (w - 40) / 3;
        let util_tiles = [
            (
                if config.low_latency_mode {
                    "Low Lat: ON".to_string()
                } else {
                    "Low Lat: OFF".to_string()
                },
                config.low_latency_mode,
                UiAction::ToggleLowLatencyMode,
            ),
            (
                if !config.mouse_accel_enabled {
                    "Mouse: Flat 1:1".to_string()
                } else {
                    "Mouse: Adapt".to_string()
                },
                !config.mouse_accel_enabled,
                UiAction::ToggleMouseAccel,
            ),
            (
                format!("Trim RAM ({}%)", sys.memory.used_pct),
                false,
                UiAction::CleanRamCacheNow { deep_kernel: false },
            ),
        ];
        for (i, (lbl, on, act)) in util_tiles.into_iter().enumerate() {
            let ux = 14 + i as i32 * (u3 + 6);
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                ux,
                y,
                u3,
                28,
                7,
                if on {
                    [accent[0], accent[1], accent[2], if hovered { 235 } else { 195 }]
                } else if hovered {
                    [44, 56, 86, 225]
                } else {
                    [24, 31, 50, 220]
                },
            );
            let tx = ux + (u3 - self.painter.measure_text(&lbl, 10.5)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 8, u3 - 6, &lbl, 10.5, [240, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + ux, oy + y).into(), (u3, 28).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 36;

        let hovered_app = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            14,
            y,
            w - 134,
            34,
            8,
            if hovered_app {
                [accent[0], accent[1], accent[2], 240]
            } else {
                [accent[0], accent[1], accent[2], 195]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            24,
            y + 10,
            w - 150,
            "Open Full System Settings App",
            12.0,
            [248, 250, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + 14, oy + y).into(), (w - 134, 34).into()),
            action: UiAction::LaunchSystemSettings,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;

        let hovered_cc = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            w - 114,
            y,
            100,
            34,
            8,
            if hovered_cc { [44, 56, 86, 225] } else { [26, 34, 54, 220] },
        );
        let qtx = w - 114 + (100 - self.painter.measure_text("Quick Panel", 11.5)) / 2;
        self.painter.draw_text(
            buf,
            w,
            h,
            qtx,
            y + 10,
            92,
            "Quick Panel",
            11.5,
            [230, 238, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + w - 114, oy + y).into(), (100, 34).into()),
            action: UiAction::ToggleSettings,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;
        y += 42;

        if self.customize_quick_tiles {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, h - y - 12, 10, [16, 22, 38, 225]);
            stroke_rounded_rect(
                buf,
                w,
                h,
                14,
                y,
                w - 28,
                h - y - 12,
                10,
                1,
                [accent[0], accent[1], accent[2], 140],
            );
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 8,
                w - 130,
                "Taskbar Quick Access Tile Order",
                11.5,
                [214, 228, 252, 255],
            );
            let rst_x = w - 88;
            fill_rounded_rect(buf, w, h, rst_x, y + 5, 64, 20, 6, [36, 48, 76, 220]);
            self.painter
                .draw_text(buf, w, h, rst_x + 15, y + 9, 44, "Reset", 10.5, [228, 238, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + rst_x, oy + y + 5).into(), (64, 20).into()),
                action: UiAction::ResetTaskbarQuickTiles,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            let mut ry = y + 30;
            for (tile, visible) in config.all_taskbar_tiles_ordered() {
                if ry + 26 > h - 14 {
                    break;
                }
                let hidden = !visible;
                let label = crate::config::quick_tile_label(&tile);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    22,
                    ry,
                    w - 44,
                    24,
                    6,
                    if hidden { [20, 26, 42, 160] } else { [26, 36, 58, 215] },
                );
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    30,
                    ry + 6,
                    w - 170,
                    label,
                    11.0,
                    if hidden { [136, 148, 174, 210] } else { [238, 244, 255, 255] },
                );

                // [<] Move Left button
                let lx = w - 134;
                fill_rounded_rect(buf, w, h, lx, ry + 2, 24, 20, 5, [34, 46, 72, 220]);
                self.painter
                    .draw_text(buf, w, h, lx + 8, ry + 6, 14, "<", 11.0, [224, 236, 255, 255]);
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + lx, oy + ry + 2).into(), (24, 20).into()),
                    action: UiAction::MoveTaskbarQuickTile(tile.clone(), -1),
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;

                // [>] Move Right button
                let rx = w - 106;
                fill_rounded_rect(buf, w, h, rx, ry + 2, 24, 20, 5, [34, 46, 72, 220]);
                self.painter
                    .draw_text(buf, w, h, rx + 8, ry + 6, 14, ">", 11.0, [224, 236, 255, 255]);
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + rx, oy + ry + 2).into(), (24, 20).into()),
                    action: UiAction::MoveTaskbarQuickTile(tile.clone(), 1),
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;

                // [On/Off] Visibility toggle
                let vx = w - 78;
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    vx,
                    ry + 2,
                    50,
                    20,
                    5,
                    if hidden { [64, 40, 52, 220] } else { [accent[0], accent[1], accent[2], 215] },
                );
                let vlbl = if hidden { "Hidden" } else { "Shown" };
                self.painter
                    .draw_text(buf, w, h, vx + 8, ry + 6, 40, vlbl, 10.5, [244, 248, 255, 255]);
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + vx, oy + ry + 2).into(), (50, 20).into()),
                    action: UiAction::ToggleTaskbarQuickTileVisible(tile),
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;
                ry += 28;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_calendar_clock(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        clock_full_str: &str,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9400usize;
        let mut y = 14;

        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            220,
            "Clock & Calendar",
            15.0,
            [244, 247, 255, 255],
        );
        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 32;

        let (today_y, today_m, today_d) = current_local_ymd(self.cached_clock_sec);
        let full_date = format_full_date(today_y, today_m, today_d);

        // Digital Clock & Uptime Hero Card
        fill_rounded_rect(buf, w, h, 14, y, w - 28, 86, 11, [20, 27, 46, 230]);
        stroke_rounded_rect(buf, w, h, 14, y, w - 28, 86, 11, 1, [accent[0], accent[1], accent[2], 125]);
        self.painter.draw_text(
            buf,
            w,
            h,
            26,
            y + 12,
            220,
            clock_full_str,
            28.0,
            [246, 249, 255, 255],
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            26,
            y + 46,
            w - 52,
            &full_date,
            12.5,
            [accent[0], accent[1], accent[2], 255],
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            26,
            y + 64,
            w - 52,
            &format!("Uptime: {}", self.cached_uptime),
            11.0,
            [168, 182, 214, 230],
        );
        y += 96;

        // Calendar Month Header
        let (view_y, view_m) = add_months(today_y, today_m, self.calendar_month_offset);
        let m_title = format!("{} {}", month_name(view_m), view_y);
        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y + 5,
            170,
            &m_title,
            14.0,
            [240, 245, 255, 255],
        );

        let nav_btns = [
            ("<", UiAction::CalendarStepMonth(-1), w - 122, 26),
            ("Today", UiAction::CalendarResetToday, w - 90, 50),
            (">", UiAction::CalendarStepMonth(1), w - 34, 26),
        ];
        for (lbl, act, bx, bw) in nav_btns {
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                y,
                bw,
                24,
                6,
                if hovered { [accent[0], accent[1], accent[2], 225] } else { [28, 36, 58, 220] },
            );
            let tx = bx + (bw - self.painter.measure_text(lbl, 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 6, bw, lbl, 11.0, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + y).into(), (bw, 24).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 32;

        // Calendar Day Headers & 6x7 Grid
        let cell_w = (w - 28) / 7;
        for (i, wd) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].into_iter().enumerate() {
            let cx = 14 + i as i32 * cell_w + (cell_w - self.painter.measure_text(wd, 11.0)) / 2;
            let col = if i >= 5 {
                [172, 184, 214, 215]
            } else {
                [136, 152, 186, 220]
            };
            self.painter.draw_text(buf, w, h, cx, y, cell_w, wd, 11.0, col);
        }
        y += 20;

        let first_wd = weekday_mon0(view_y, view_m, 1) as i32;
        let dim = days_in_month(view_y, view_m) as i32;
        for row in 0..6 {
            for col in 0..7 {
                let slot = row * 7 + col;
                let day = slot - first_wd + 1;
                if day < 1 || day > dim {
                    continue;
                }
                let cx = 14 + col * cell_w;
                let cy = y + row * 28;
                let is_today = view_y == today_y && view_m == today_m && day as u32 == today_d;
                if is_today {
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        cx + 3,
                        cy + 1,
                        cell_w - 6,
                        24,
                        7,
                        [accent[0], accent[1], accent[2], 240],
                    );
                } else if col >= 5 {
                    fill_rounded_rect(buf, w, h, cx + 3, cy + 1, cell_w - 6, 24, 7, [20, 26, 44, 150]);
                }
                let day_s = day.to_string();
                let dtx = cx + (cell_w - self.painter.measure_text(&day_s, 12.0)) / 2;
                let text_col = if is_today {
                    [252, 254, 255, 255]
                } else if col >= 5 {
                    [182, 198, 232, 235]
                } else {
                    [232, 238, 252, 250]
                };
                self.painter
                    .draw_text(buf, w, h, dtx, cy + 6, cell_w, &day_s, 12.0, text_col);
            }
        }
        y += 6 * 28 + 10;

        // Built-in Focus / Pomodoro Timer Bar
        fill_rounded_rect(buf, w, h, 14, y, w - 28, 44, 10, [20, 27, 46, 220]);
        let mins = self.focus_timer_remaining_secs / 60;
        let secs = self.focus_timer_remaining_secs % 60;
        let timer_lbl = format!("Focus {:02}:{:02}", mins, secs);
        self.painter.draw_text(
            buf,
            w,
            h,
            24,
            y + 14,
            116,
            &timer_lbl,
            13.0,
            if self.focus_timer_running {
                [88, 226, 158, 255]
            } else {
                [230, 238, 254, 255]
            },
        );
        let tbtns = [
            (
                if self.focus_timer_running { "Pause" } else { "Start" },
                UiAction::FocusTimerToggle,
                w - 178,
                56,
            ),
            ("25m", UiAction::FocusTimerReset(25), w - 116, 46),
            ("5m", UiAction::FocusTimerReset(5), w - 64, 42),
        ];
        for (lbl, act, bx, bw) in tbtns {
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                y + 9,
                bw,
                26,
                7,
                if hovered { [accent[0], accent[1], accent[2], 230] } else { [32, 42, 68, 220] },
            );
            let tx = bx + (bw - self.painter.measure_text(lbl, 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 16, bw, lbl, 11.0, [244, 247, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + y + 9).into(), (bw, 26).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_task_view(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        ws_counts: &[usize; 9],
        tasks: &[TaskWindowInfo],
        global_windows: &[GlobalWindowInfo],
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9600usize;
        let mut y = 16;

        self.painter.draw_text(
            buf,
            w,
            h,
            20,
            y,
            340,
            "Multitasking & Virtual Desktops (Win+Tab)",
            16.0,
            [244, 247, 255, 255],
        );

        let top_btns = [
            ("Show Desktop", UiAction::ShowDesktop, w - 280, 108),
            (
                config.layout_mode.label(),
                UiAction::CycleLayoutMode,
                w - 166,
                114,
            ),
        ];
        for (lbl, act, bx, bw) in top_btns {
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                y - 2,
                bw,
                26,
                7,
                if hovered { [accent[0], accent[1], accent[2], 230] } else { [30, 40, 66, 220] },
            );
            let tx = bx + (bw - self.painter.measure_text(lbl, 11.5)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 4, bw - 8, lbl, 11.5, [242, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + y - 2).into(), (bw, 26).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 38;

        // Virtual Desktop Bar (1..9)
        let desk_w = ((w - 40) - 8 * 6) / 9;
        for ws in 0..9 {
            let dx = 20 + ws as i32 * (desk_w + 6);
            let count = ws_counts[ws];
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if count > 0 {
                [28, 38, 64, 230]
            } else if hovered {
                [42, 54, 86, 220]
            } else {
                [18, 24, 40, 200]
            };
            fill_rounded_rect(buf, w, h, dx, y, desk_w, 34, 8, bg);
            if count > 0 {
                stroke_rounded_rect(
                    buf,
                    w,
                    h,
                    dx,
                    y,
                    desk_w,
                    34,
                    8,
                    1,
                    [accent[0], accent[1], accent[2], 180],
                );
            }
            let lbl = if count > 0 {
                format!("Desktop {} ({})", ws + 1, count)
            } else {
                format!("Desktop {}", ws + 1)
            };
            let tx = dx + (desk_w - self.painter.measure_text(&lbl, 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 10, desk_w - 6, &lbl, 11.0, [236, 242, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + dx, oy + y).into(), (desk_w, 34).into()),
                action: UiAction::SwitchWorkspace(ws),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 44;

        // Live Multitasking Mode Advisor + 6-Mode Selector Strip
        let advice = advice_for_tasks(tasks, self.popup_rect.size.w.max(1920), config.layout_mode);
        fill_rounded_rect(buf, w, h, 20, y, w - 40, 46, 9, [20, 29, 50, 230]);
        stroke_rounded_rect(
            buf,
            w,
            h,
            20,
            y,
            w - 40,
            46,
            9,
            1,
            [accent[0], accent[1], accent[2], 140],
        );
        let adv_head = format!(
            "Mode Advisor ({}) -> Best: {}  ·  Alt: {}",
            advice.summary,
            advice.recommended_mode.label(),
            advice.alternate_mode.short_label(),
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            32,
            y + 7,
            w - 196,
            &adv_head,
            11.5,
            [118, 236, 178, 255],
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            32,
            y + 25,
            w - 196,
            &advice.reason,
            10.5,
            [184, 200, 230, 235],
        );
        let apply_x = w - 152;
        let apply_hov = self.hovered_hit_id == Some(hit_id);
        let already_best = config.layout_mode == advice.recommended_mode;
        fill_rounded_rect(
            buf,
            w,
            h,
            apply_x,
            y + 9,
            122,
            28,
            7,
            if already_best {
                [46, 152, 108, 225]
            } else if apply_hov {
                [accent[0], accent[1], accent[2], 245]
            } else {
                [accent[0], accent[1], accent[2], 205]
            },
        );
        let apply_lbl = if already_best {
            "Active Mode"
        } else {
            "Apply Best"
        };
        let atx = apply_x + (122 - self.painter.measure_text(apply_lbl, 11.0)) / 2;
        self.painter
            .draw_text(buf, w, h, atx, y + 16, 116, apply_lbl, 11.0, [246, 249, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + apply_x, oy + y + 9).into(), (122, 28).into()),
            action: UiAction::SetLayoutMode(advice.recommended_mode),
            right_action: Some(UiAction::SetLayoutMode(advice.alternate_mode)),
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;
        y += 52;

        let mode_w = ((w - 40) - 5 * 6) / 6;
        for (mi, mode) in LayoutMode::ALL.into_iter().enumerate() {
            let mx = 20 + mi as i32 * (mode_w + 6);
            let active = config.layout_mode == mode;
            let is_rec = advice.recommended_mode == mode;
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                mx,
                y,
                mode_w,
                26,
                7,
                if active {
                    [accent[0], accent[1], accent[2], 235]
                } else if hovered {
                    [44, 56, 86, 225]
                } else {
                    [22, 30, 49, 215]
                },
            );
            if is_rec && !active {
                stroke_rounded_rect(buf, w, h, mx, y, mode_w, 26, 7, 1, [72, 226, 152, 200]);
            }
            let lbl = if is_rec {
                format!("★ {}", mode.label())
            } else {
                mode.label().to_string()
            };
            let mtx = mx + ((mode_w - self.painter.measure_text(&lbl, 10.5)) / 2).max(2);
            self.painter.draw_text(
                buf,
                w,
                h,
                mtx,
                y + 7,
                mode_w - 6,
                &lbl,
                10.5,
                [240, 245, 255, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + mx, oy + y).into(), (mode_w, 26).into()),
                action: UiAction::SetLayoutMode(mode),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 34;

        if global_windows.is_empty() {
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 18,
                w - 48,
                "No open windows. Launch apps from the Apps menu or press Super+Return for Terminal.",
                13.5,
                [162, 178, 210, 230],
            );
            return;
        }

        // Responsive 2-column window cards with instant focus, expand/shrink, snap, minimize, move & close
        let card_w = (w - 52) / 2;
        let card_h = 96;
        for (idx, gw) in global_windows.iter().take(8).enumerate() {
            let col = (idx % 2) as i32;
            let row = (idx / 2) as i32;
            let cx = 20 + col * (card_w + 12);
            let cy = y + row * (card_h + 10);
            if cy + card_h > h - 14 {
                break;
            }
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if gw.focused {
                [30, 42, 72, 240]
            } else if hovered {
                [26, 36, 60, 235]
            } else {
                [18, 24, 42, 225]
            };
            fill_rounded_rect(buf, w, h, cx, cy, card_w, card_h, 11, bg);
            if gw.focused {
                stroke_rounded_rect(
                    buf,
                    w,
                    h,
                    cx,
                    cy,
                    card_w,
                    card_h,
                    11,
                    2,
                    [accent[0], accent[1], accent[2], 240],
                );
            }

            let ws_tag = format!("WS {}", gw.workspace + 1);
            fill_rounded_rect(buf, w, h, cx + 12, cy + 12, 46, 20, 6, [accent[0], accent[1], accent[2], 210]);
            self.painter
                .draw_text(buf, w, h, cx + 18, cy + 16, 40, &ws_tag, 10.5, [248, 250, 255, 255]);

            let state_str = if gw.minimized {
                "Minimized"
            } else if gw.maximized {
                "Expanded"
            } else if gw.focused {
                "Active"
            } else if gw.floating {
                "Floating"
            } else {
                "Tiled"
            };
            self.painter.draw_text(
                buf,
                w,
                h,
                cx + 66,
                cy + 15,
                card_w - 110,
                state_str,
                11.0,
                [172, 188, 222, 235],
            );

            self.painter.draw_text(
                buf,
                w,
                h,
                cx + 12,
                cy + 40,
                card_w - 24,
                &gw.title,
                13.5,
                [246, 249, 255, 255],
            );

            // Card click background focuses/unminimizes window
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + cx, oy + cy).into(), (card_w, 60).into()),
                action: UiAction::SelectAltTab(idx),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;

            // Card Action Strip
            let act_y = cy + 64;
            let actions = [
                (
                    if gw.maximized { "Shrink" } else { "Expand" },
                    UiAction::ToggleMaximizeGlobal {
                        ws: gw.workspace,
                        idx_in_ws: gw.index_in_ws,
                    },
                    60,
                    [34, 46, 74, 225],
                ),
                (
                    "< Half",
                    UiAction::SnapGlobal {
                        ws: gw.workspace,
                        idx_in_ws: gw.index_in_ws,
                        zone: SnapZone::LeftHalf,
                    },
                    52,
                    [30, 40, 66, 225],
                ),
                (
                    "Half >",
                    UiAction::SnapGlobal {
                        ws: gw.workspace,
                        idx_in_ws: gw.index_in_ws,
                        zone: SnapZone::RightHalf,
                    },
                    52,
                    [30, 40, 66, 225],
                ),
                (
                    if gw.minimized { "Show" } else { "Min" },
                    UiAction::MinimizeGlobal {
                        ws: gw.workspace,
                        idx_in_ws: gw.index_in_ws,
                    },
                    44,
                    [30, 40, 66, 225],
                ),
                (
                    "->WS",
                    UiAction::MoveNextWsGlobal {
                        ws: gw.workspace,
                        idx_in_ws: gw.index_in_ws,
                    },
                    48,
                    [30, 40, 66, 225],
                ),
                (
                    "Close",
                    UiAction::CloseGlobal {
                        ws: gw.workspace,
                        idx_in_ws: gw.index_in_ws,
                    },
                    50,
                    [92, 42, 58, 225],
                ),
            ];
            let mut ax = cx + 12;
            for (lbl, act, bw, base_col) in actions {
                if ax + bw > cx + card_w - 8 {
                    break;
                }
                let bhov = self.hovered_hit_id == Some(hit_id);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    ax,
                    act_y,
                    bw,
                    22,
                    6,
                    if bhov { [accent[0], accent[1], accent[2], 235] } else { base_col },
                );
                let tx = ax + (bw - self.painter.measure_text(lbl, 10.5)) / 2;
                self.painter
                    .draw_text(buf, w, h, tx, act_y + 5, bw - 4, lbl, 10.5, [242, 246, 255, 255]);
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + ax, oy + act_y).into(), (bw, 22).into()),
                    action: act,
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;
                ax += bw + 6;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slider(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        x: i32,
        y: i32,
        sw: i32,
        val: i32,
        min: i32,
        max: i32,
        accent: [u8; 3],
        target: SliderTarget,
        hit_id: &mut usize,
    ) {
        let track_h = 8;
        let track_y = y + 9;
        let span = (max - min).max(1) as f32;
        let t = ((val - min) as f32 / span).clamp(0.0, 1.0);
        let fill_w = (sw as f32 * t).round() as i32;

        fill_rounded_rect(buf, w, h, x, track_y, sw, track_h, 4, [30, 38, 60, 235]);
        if fill_w > 0 {
            fill_rounded_rect(
                buf,
                w,
                h,
                x,
                track_y,
                fill_w.max(6).min(sw),
                track_h,
                4,
                [accent[0], accent[1], accent[2], 245],
            );
        }
        let max_k = (sw - 4).max(4);
        let knob_x = x + fill_w.clamp(4, max_k);
        let hovered = self.hovered_hit_id == Some(*hit_id);
        fill_circle(
            buf,
            w,
            h,
            knob_x,
            track_y + track_h / 2,
            if hovered { 8 } else { 7 },
            [244, 248, 255, 255],
        );

        let hit_rect = Rectangle::new((ox + x, oy + y).into(), (sw, 26).into());
        self.popup_hits.push(HitRegion {
            rect: hit_rect,
            action: UiAction::StartSliderDrag {
                target,
                rect: hit_rect,
                min,
                max,
            },
            right_action: None,
            scroll_action: None,
            id: *hit_id,
        });
        *hit_id += 1;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_audio_mixer(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        sys: &SystemSnapshot,
    ) {
        let accent = config.accent_rgb();
        let max_vol_pct = config.max_hardware_volume_pct() as i32;
        let dsp = config.to_dsp_params();
        let mut hit_id = 4000usize;
        let mut y = 14;

        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            240,
            "Audio Mixer",
            14.5,
            [244, 247, 255, 255],
        );

        let studio_w = 136;
        let studio_x = w - 36 - studio_w;
        let studio_hover = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            studio_x,
            y - 1,
            studio_w,
            22,
            6,
            if studio_hover {
                [accent[0], accent[1], accent[2], 235]
            } else {
                [34, 44, 72, 225]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            studio_x + 10,
            y + 4,
            studio_w - 16,
            "Audio & EQ Settings",
            10.2,
            [240, 246, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + studio_x, oy + y - 1).into(), (studio_w, 22).into()),
            action: UiAction::LaunchAudioStudioSettings,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;

        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 30;

        // Master Output Card
        fill_rounded_rect(buf, w, h, 14, y, w - 28, 92, 10, [20, 26, 44, 215]);
        let (out_vol, out_muted) = sys.default_output_vol();
        let active_hw_name = sys.hardware_output_sink().map(|s| s.name.clone());
        let active_prof = sys.effective_device_profile();
        let spl_badge = match dsp.spl_cap_db {
            75 => " • 75dB Safe",
            85 => " • 85dB Travel",
            _ => "",
        };
        let out_title = format!(
            "Dest Vol  {}%{}  •  {}{}",
            out_vol,
            if out_muted { " (Muted)" } else { "" },
            active_prof.short_name,
            spl_badge
        );
        self.painter
            .draw_text(buf, w, h, 26, y + 8, 240, &out_title, 12.5, [238, 244, 255, 255]);

        let mute_hovered = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            w - 92,
            y + 6,
            64,
            22,
            6,
            if out_muted {
                [195, 62, 82, 235]
            } else if mute_hovered {
                [48, 60, 92, 230]
            } else {
                [32, 42, 68, 220]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            w - 76,
            y + 11,
            48,
            if out_muted { "Unmute" } else { "Mute" },
            11.0,
            [242, 246, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + w - 92, oy + y + 6).into(), (64, 22).into()),
            action: UiAction::ToggleSinkMute("@DEFAULT_SINK@".to_string()),
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;

        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            26,
            y + 30,
            w - 52,
            out_vol as i32,
            0,
            max_vol_pct,
            accent,
            SliderTarget::MasterSink {
                name: "@DEFAULT_SINK@".to_string(),
            },
            &mut hit_id,
        );

        let mut dx = 26;
        for sink in sys.visible_sinks().take(4) {
            let short: String = sink.description.chars().take(16).collect();
            let bw = (self.painter.measure_text(&short, 10.5) + 16).min(132);
            if dx + bw > w - 22 {
                break;
            }
            let hovered = self.hovered_hit_id == Some(hit_id);
            let is_selected = active_hw_name.as_deref() == Some(sink.name.as_str()) || sink.is_default;
            let bg = if is_selected {
                [accent[0], accent[1], accent[2], 225]
            } else if hovered {
                [48, 60, 92, 225]
            } else {
                [28, 36, 56, 210]
            };
            fill_rounded_rect(buf, w, h, dx, y + 62, bw, 22, 6, bg);
            self.painter.draw_text(
                buf,
                w,
                h,
                dx + 8,
                y + 67,
                bw - 12,
                &short,
                10.5,
                [238, 244, 255, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + dx, oy + y + 62).into(), (bw, 22).into()),
                action: UiAction::SetDefaultSink(sink.name.clone()),
                right_action: Some(UiAction::ToggleSinkMute(sink.name.clone())),
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            dx += bw + 6;
        }
        y += 98;

        // Master Input Card
        fill_rounded_rect(buf, w, h, 14, y, w - 28, 92, 10, [20, 26, 44, 215]);
        let (in_vol, in_muted) = sys.default_input_vol();
        let in_title = format!(
            "Microphone Input  {}%{}",
            in_vol,
            if in_muted { " (Muted)" } else { "" }
        );
        self.painter
            .draw_text(buf, w, h, 26, y + 8, 240, &in_title, 12.5, [238, 244, 255, 255]);

        let im_hover = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            w - 92,
            y + 6,
            64,
            22,
            6,
            if in_muted {
                [195, 62, 82, 235]
            } else if im_hover {
                [48, 60, 92, 230]
            } else {
                [32, 42, 68, 220]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            w - 76,
            y + 11,
            48,
            if in_muted { "Unmute" } else { "Mute" },
            11.0,
            [242, 246, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + w - 92, oy + y + 6).into(), (64, 22).into()),
            action: UiAction::ToggleSourceMute("@DEFAULT_SOURCE@".to_string()),
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;

        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            26,
            y + 30,
            w - 52,
            in_vol as i32,
            0,
            max_vol_pct,
            [147, 94, 247],
            SliderTarget::MasterSource {
                name: "@DEFAULT_SOURCE@".to_string(),
            },
            &mut hit_id,
        );

        let mut sx = 26;
        for src in sys.visible_sources().take(4) {
            let short: String = src.description.chars().take(16).collect();
            let bw = (self.painter.measure_text(&short, 10.5) + 16).min(132);
            if sx + bw > w - 22 {
                break;
            }
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if src.is_default {
                [147, 94, 247, 225]
            } else if hovered {
                [48, 60, 92, 225]
            } else {
                [28, 36, 56, 210]
            };
            fill_rounded_rect(buf, w, h, sx, y + 62, bw, 22, 6, bg);
            self.painter.draw_text(
                buf,
                w,
                h,
                sx + 8,
                y + 67,
                bw - 12,
                &short,
                10.5,
                [238, 244, 255, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + sx, oy + y + 62).into(), (bw, 22).into()),
                action: UiAction::SetDefaultSource(src.name.clone()),
                right_action: Some(UiAction::ToggleSourceMute(src.name.clone())),
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            sx += bw + 6;
        }
        y += 98;

        // Role Routing Row (rendered when popup height fits streams cleanly)
        if h - y > 175 {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 68, 9, [20, 26, 44, 200]);
            let comms_label = sys
                .comms_sink
                .as_deref()
                .and_then(|n| sys.visible_sinks().find(|s| s.name == n))
                .map(|s| s.description.chars().take(12).collect::<String>())
                .unwrap_or_else(|| "Default".to_string());
            let media_label = sys
                .media_sink
                .as_deref()
                .and_then(|n| sys.visible_sinks().find(|s| s.name == n))
                .map(|s| s.description.chars().take(12).collect::<String>())
                .unwrap_or_else(|| "Default".to_string());
            let comms_mic_lbl = sys
                .comms_source
                .as_deref()
                .and_then(|n| sys.visible_sources().find(|s| s.name == n))
                .map(|s| s.description.chars().take(12).collect::<String>())
                .unwrap_or_else(|| "Default".to_string());
            let media_mic_lbl = sys
                .media_source
                .as_deref()
                .and_then(|n| sys.visible_sources().find(|s| s.name == n))
                .map(|s| s.description.chars().take(12).collect::<String>())
                .unwrap_or_else(|| "Default".to_string());

            let half_w = (w - 48) / 2;
            for (idx, (prefix, val, is_comms, is_input)) in [
                ("Comms:", comms_label, true, false),
                ("Play:", media_label, false, false),
                ("CommsMic:", comms_mic_lbl, true, true),
                ("PlayMic:", media_mic_lbl, false, true),
            ]
            .into_iter()
            .enumerate()
            {
                let row = (idx / 2) as i32;
                let col = (idx % 2) as i32;
                let bx = 22 + col * (half_w + 8);
                let by = y + 7 + row * 29;
                let hovered = self.hovered_hit_id == Some(hit_id);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    bx,
                    by,
                    half_w,
                    24,
                    7,
                    if hovered {
                        [accent[0], accent[1], accent[2], 195]
                    } else {
                        [30, 38, 60, 225]
                    },
                );
                let txt = format!("{prefix} {val}");
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    bx + 10,
                    by + 6,
                    half_w - 16,
                    &txt,
                    10.5,
                    [238, 244, 255, 255],
                );
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + bx, oy + by).into(), (half_w, 24).into()),
                    action: if is_input {
                        UiAction::CycleInputRoleRouting { is_comms }
                    } else {
                        UiAction::CycleRoleRouting { is_comms }
                    },
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;
            }
            y += 74;
        }

        self.painter.draw_text(
            buf,
            w,
            h,
            18,
            y,
            320,
            "Active App Streams (Click device to route)",
            12.0,
            [185, 200, 232, 255],
        );
        y += 20;

        let bottom_reserve = 52;
        let max_streams = ((h - y - bottom_reserve) / 52).max(1) as usize;
        if sys.sink_inputs.is_empty() && sys.source_outputs.is_empty() {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 42, 9, [18, 24, 42, 180]);
            self.painter.draw_text(
                buf,
                w,
                h,
                26,
                y + 14,
                w - 52,
                "No active audio streams (play audio or join Discord call).",
                11.0,
                [146, 160, 192, 225],
            );
        } else {
            let mut rendered = 0usize;
            for st in &sys.sink_inputs {
                if rendered >= max_streams {
                    break;
                }
                let dev_desc = sys
                    .sinks
                    .iter()
                    .find(|s| s.index == st.device_index)
                    .map(|s| s.description.chars().take(14).collect::<String>())
                    .unwrap_or_else(|| "Output".to_string());
                self.draw_stream_row(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    &mut y,
                    &mut hit_id,
                    st,
                    false,
                    &dev_desc,
                    accent,
                    max_vol_pct,
                );
                rendered += 1;
            }
            for st in &sys.source_outputs {
                if rendered >= max_streams {
                    break;
                }
                let dev_desc = sys
                    .sources
                    .iter()
                    .find(|s| s.index == st.device_index)
                    .map(|s| s.description.chars().take(14).collect::<String>())
                    .unwrap_or_else(|| "Mic".to_string());
                self.draw_stream_row(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    &mut y,
                    &mut hit_id,
                    st,
                    true,
                    &dev_desc,
                    [147, 94, 247],
                    max_vol_pct,
                );
                rendered += 1;
            }
        }

        let by = h - 46;
        fill_rounded_rect(buf, w, h, 14, by, w - 28, 36, 9, [20, 26, 44, 215]);
        let bri_lbl = format!("Brightness {}%", sys.brightness_pct);
        self.painter
            .draw_text(buf, w, h, 24, by + 11, 110, &bri_lbl, 12.0, [242, 222, 154, 255]);
        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            138,
            by + 5,
            w - 166,
            sys.brightness_pct as i32,
            5,
            100,
            [245, 188, 66],
            SliderTarget::Brightness,
            &mut hit_id,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_stream_row(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        y: &mut i32,
        hit_id: &mut usize,
        st: &crate::system_ctrl::AudioStream,
        is_input: bool,
        dev_desc: &str,
        accent: [u8; 3],
        max_vol_pct: i32,
    ) {
        fill_rounded_rect(buf, w, h, 14, *y, w - 28, 50, 8, [18, 24, 42, 200]);

        let role_tag = if is_input {
            "Mic"
        } else if st.is_comms {
            "Comms"
        } else {
            "Play"
        };
        let tag_col = if is_input {
            [147, 94, 247, 220]
        } else if st.is_comms {
            [36, 186, 132, 220]
        } else {
            [accent[0], accent[1], accent[2], 210]
        };
        fill_rounded_rect(buf, w, h, 22, *y + 6, 46, 18, 5, tag_col);
        self.painter
            .draw_text(buf, w, h, 28, *y + 9, 40, role_tag, 10.5, [248, 250, 255, 255]);

        let title = format!("{}  {}%", st.app_name, st.volume_pct);
        self.painter
            .draw_text(buf, w, h, 76, *y + 7, w - 250, &title, 12.0, [240, 245, 255, 255]);

        let route_w = 112;
        let rx = w - route_w - 64;
        let r_hover = self.hovered_hit_id == Some(*hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            rx,
            *y + 5,
            route_w,
            20,
            5,
            if r_hover {
                [accent[0], accent[1], accent[2], 220]
            } else {
                [30, 38, 60, 220]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            rx + 6,
            *y + 9,
            route_w - 10,
            dev_desc,
            10.5,
            [232, 240, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + rx, oy + *y + 5).into(), (route_w, 20).into()),
            action: UiAction::CycleStreamDevice {
                is_input,
                index: st.index,
            },
            right_action: None,
            scroll_action: None,
            id: *hit_id,
        });
        *hit_id += 1;

        let mx = w - 58;
        let m_hover = self.hovered_hit_id == Some(*hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            mx,
            *y + 5,
            36,
            20,
            5,
            if st.muted {
                [195, 62, 82, 235]
            } else if m_hover {
                [48, 60, 92, 225]
            } else {
                [30, 38, 60, 220]
            },
        );
        self.painter
            .draw_text(buf, w, h, mx + 6, *y + 9, 28, "Mute", 10.5, [240, 245, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + mx, oy + *y + 5).into(), (36, 20).into()),
            action: UiAction::ToggleStreamMute {
                is_input,
                index: st.index,
            },
            right_action: None,
            scroll_action: None,
            id: *hit_id,
        });
        *hit_id += 1;

        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            22,
            *y + 24,
            w - 44,
            st.volume_pct as i32,
            0,
            max_vol_pct,
            accent,
            SliderTarget::Stream {
                is_input,
                index: st.index,
            },
            hit_id,
        );

        *y += 56;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_control_center(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        sys: &SystemSnapshot,
        saved_banner: bool,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 5000usize;

        let side_w = 164;
        fill_rounded_rect(buf, w, h, 8, 8, side_w - 8, h - 16, 10, [16, 22, 38, 225]);
        self.painter.draw_text(
            buf,
            w,
            h,
            22,
            20,
            side_w - 28,
            "Velox Settings",
            15.5,
            [244, 247, 255, 255],
        );

        let mut ty = 58;
        for &tab in SettingsTab::ALL {
            let active = self.settings_tab == tab;
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if active {
                [accent[0], accent[1], accent[2], 228]
            } else if hovered {
                [38, 48, 76, 225]
            } else {
                [24, 30, 50, 190]
            };
            fill_rounded_rect(buf, w, h, 16, ty, side_w - 24, 34, 8, bg);
            self.painter.draw_text(
                buf,
                w,
                h,
                26,
                ty + 10,
                side_w - 40,
                tab.label(),
                12.5,
                if active { [250, 252, 255, 255] } else { [196, 208, 236, 245] },
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + 16, oy + ty).into(), (side_w - 24, 34).into()),
                action: UiAction::OpenSettingsTab(tab),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            ty += 42;
        }

        let cx = side_w + 16;
        let cw = w - cx - 16;
        let mut y = 20;

        self.painter.draw_text(
            buf,
            w,
            h,
            cx,
            y,
            cw - 50,
            self.settings_tab.label(),
            16.5,
            [244, 247, 255, 255],
        );
        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);
        y += 38;

        match self.settings_tab {
            SettingsTab::Appearance => {
                self.painter
                    .draw_text(buf, w, h, cx, y, cw, "Accent Theme", 12.5, [205, 218, 244, 255]);
                y += 20;
                let mut sx = cx;
                for &(name, rgb) in ACCENT_PRESETS {
                    let active = config.accent_theme.eq_ignore_ascii_case(name);
                    let hovered = self.hovered_hit_id == Some(hit_id);
                    fill_rounded_rect(buf, w, h, sx, y, 48, 26, 7, [rgb[0], rgb[1], rgb[2], 238]);
                    if active || hovered {
                        stroke_rounded_rect(
                            buf,
                            w,
                            h,
                            sx - 2,
                            y - 2,
                            52,
                            30,
                            8,
                            2,
                            [248, 250, 255, if active { 255 } else { 170 }],
                        );
                    }
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + sx, oy + y).into(), (48, 26).into()),
                        action: UiAction::SetAccent(name.to_string()),
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                    sx += 56;
                }
                y += 40;

                self.painter
                    .draw_text(buf, w, h, cx, y, cw, "Wallpaper Theme", 12.5, [205, 218, 244, 255]);
                y += 20;
                let mut wx = cx;
                for &preset in WALLPAPER_PRESETS {
                    let active = (!config.use_custom_wallpaper
                        || config.resolve_wallpaper_path().is_none())
                        && config.wallpaper_preset.eq_ignore_ascii_case(preset);
                    let hovered = self.hovered_hit_id == Some(hit_id);
                    let bw = 72;
                    let bg = if active {
                        [accent[0], accent[1], accent[2], 232]
                    } else if hovered {
                        [48, 60, 92, 225]
                    } else {
                        [26, 34, 54, 215]
                    };
                    fill_rounded_rect(buf, w, h, wx, y, bw, 26, 7, bg);
                    let tx = wx + (bw - self.painter.measure_text(preset, 11.5)) / 2;
                    self.painter
                        .draw_text(buf, w, h, tx, y + 6, bw, preset, 11.5, [242, 246, 255, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + wx, oy + y).into(), (bw, 26).into()),
                        action: UiAction::SetWallpaperPreset(preset.to_string()),
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                    wx += bw + 6;
                }
                y += 38;

                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Custom Wallpaper (~/.config/velox-wm/wallpaper.*)",
                    config.use_custom_wallpaper,
                    accent,
                    UiAction::ToggleCustomWallpaper,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Shelf Design Style",
                    config.shelf_style.label(),
                    accent,
                    UiAction::ToggleShelfStyle,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Shelf Position",
                    config.panel_position.label(),
                    accent,
                    UiAction::TogglePanelPosition,
                );
                self.draw_cc_stepper(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Shelf Height",
                    &format!("{} px", config.panel_height),
                    accent,
                    UiAction::AdjustPanelHeight(-2),
                    UiAction::AdjustPanelHeight(2),
                );
                self.draw_cc_slider(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!("Shelf Opacity ({}%)", (config.panel_opacity as i32 * 100) / 255),
                    config.panel_opacity as i32,
                    120,
                    250,
                    accent,
                    SliderTarget::PanelOpacity,
                );
                self.draw_cc_slider(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!("Shelf Corner Radius ({} px)", config.corner_radius),
                    config.corner_radius,
                    0,
                    18,
                    accent,
                    SliderTarget::CornerRadius,
                );
            }
            SettingsTab::Windows => {
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Tiling Layout Mode",
                    config.layout_mode.label(),
                    accent,
                    UiAction::CycleLayoutMode,
                );
                self.draw_cc_slider(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!("Window Gaps ({} px)", config.gap_px),
                    config.gap_px,
                    0,
                    32,
                    accent,
                    SliderTarget::GapPx,
                );
                self.draw_cc_slider(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!("Master Split Ratio ({}%)", (config.master_ratio * 100.0).round() as i32),
                    (config.master_ratio * 100.0).round() as i32,
                    40,
                    75,
                    accent,
                    SliderTarget::MasterRatio,
                );
                self.draw_cc_stepper(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Active Window Border",
                    &format!("{} px", config.border_width),
                    accent,
                    UiAction::AdjustBorderWidth(-1),
                    UiAction::AdjustBorderWidth(1),
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Drag Edge Snapping (Halves / Quarters / Max)",
                    config.edge_snap,
                    accent,
                    UiAction::ToggleEdgeSnap,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Focus Follows Mouse (Hover Without Raising)",
                    config.focus_follows_mouse,
                    accent,
                    UiAction::ToggleFocusFollowsMouse,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Smooth Animations",
                    config.animations_enabled,
                    accent,
                    UiAction::ToggleAnimations,
                );
                let speed_label = if config.animation_speed >= 0.34 {
                    "Fast"
                } else if config.animation_speed >= 0.20 {
                    "Smooth"
                } else {
                    "Relaxed"
                };
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Animation Feel",
                    speed_label,
                    accent,
                    UiAction::CycleAnimationSpeed,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Lock Focused Game Cursor (Prevent Monitor Escape)",
                    config.game_pointer_lock,
                    accent,
                    UiAction::ToggleGamePointerLock,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Lock Taskbar During Fullscreen Games",
                    config.lock_fullscreen_taskbar,
                    accent,
                    UiAction::ToggleFullscreenTaskbarLock,
                );
            }
            SettingsTab::Audio => {
                let max_vol_pct = config.max_hardware_volume_pct() as i32;
                let (ov, om) = sys.default_output_vol();
                let active_hw_name = sys.hardware_output_sink().map(|s| s.name.clone());
                self.draw_cc_slider(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!("Master Output ({}%{})", ov, if om { " Muted" } else { "" }),
                    ov as i32,
                    0,
                    max_vol_pct,
                    accent,
                    SliderTarget::MasterSink {
                        name: "@DEFAULT_SINK@".to_string(),
                    },
                );
                for sink in sys.visible_sinks().take(3) {
                    let lbl = format!(
                        "Out: {} ({}%)",
                        sink.description.chars().take(30).collect::<String>(),
                        sink.volume_pct
                    );
                    let is_active =
                        active_hw_name.as_deref() == Some(sink.name.as_str()) || sink.is_default;
                    self.draw_cc_toggle(
                        buf,
                        w,
                        h,
                        ox,
                        oy,
                        cx,
                        cw,
                        &mut y,
                        &mut hit_id,
                        &lbl,
                        is_active,
                        accent,
                        UiAction::SetDefaultSink(sink.name.clone()),
                    );
                }

                let (iv, im) = sys.default_input_vol();
                self.draw_cc_slider(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!("Mic Input ({}%{})", iv, if im { " Muted" } else { "" }),
                    iv as i32,
                    0,
                    max_vol_pct,
                    [147, 94, 247],
                    SliderTarget::MasterSource {
                        name: "@DEFAULT_SOURCE@".to_string(),
                    },
                );
                for src in sys.visible_sources().take(2) {
                    let lbl = format!(
                        "Mic: {} ({}%)",
                        src.description.chars().take(30).collect::<String>(),
                        src.volume_pct
                    );
                    self.draw_cc_toggle(
                        buf,
                        w,
                        h,
                        ox,
                        oy,
                        cx,
                        cw,
                        &mut y,
                        &mut hit_id,
                        &lbl,
                        src.is_default,
                        [147, 94, 247],
                        UiAction::SetDefaultSource(src.name.clone()),
                    );
                }

                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Audiophile EQ, Bass, Treble & Safety (Settings Only)",
                    "Open Audio Studio ->",
                    accent,
                    UiAction::LaunchAudioStudioSettings,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Auto-Route Comms & Media Apps on Launch",
                    config.auto_route_audio_roles,
                    accent,
                    UiAction::ToggleAutoRouteAudioRoles,
                );
                let comms_name = sys
                    .comms_sink
                    .as_deref()
                    .and_then(|n| sys.visible_sinks().find(|s| s.name == n))
                    .map(|s| s.description.chars().take(14).collect::<String>())
                    .unwrap_or_else(|| "Default".to_string());
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Communications Device (Discord/Voice)",
                    &comms_name,
                    accent,
                    UiAction::CycleRoleRouting { is_comms: true },
                );
                let media_name = sys
                    .media_sink
                    .as_deref()
                    .and_then(|n| sys.visible_sinks().find(|s| s.name == n))
                    .map(|s| s.description.chars().take(14).collect::<String>())
                    .unwrap_or_else(|| "Default".to_string());
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Playback / Media Device (Browser/Music)",
                    &media_name,
                    accent,
                    UiAction::CycleRoleRouting { is_comms: false },
                );
            }
            SettingsTab::DisplayPower => {
                self.draw_cc_slider(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!("Display Brightness ({}%)", sys.brightness_pct),
                    sys.brightness_pct as i32,
                    5,
                    100,
                    [245, 188, 66],
                    SliderTarget::Brightness,
                );
                self.painter
                    .draw_text(buf, w, h, cx, y, cw, "Power Profile", 12.5, [205, 218, 244, 255]);
                y += 22;
                let mut px_btn = cx;
                for prof in ["performance", "balanced", "power-saver"] {
                    let active = sys.power_profile == prof;
                    let hovered = self.hovered_hit_id == Some(hit_id);
                    let bw = 112;
                    let bg = if active {
                        [accent[0], accent[1], accent[2], 232]
                    } else if hovered {
                        [48, 60, 92, 225]
                    } else {
                        [26, 34, 54, 215]
                    };
                    fill_rounded_rect(buf, w, h, px_btn, y, bw, 28, 7, bg);
                    let tx = px_btn + (bw - self.painter.measure_text(prof, 12.0)) / 2;
                    self.painter
                        .draw_text(buf, w, h, tx, y + 7, bw, prof, 12.0, [242, 246, 255, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + px_btn, oy + y).into(), (bw, 28).into()),
                        action: UiAction::SetPowerProfile(prof.to_string()),
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                    px_btn += bw + 10;
                }
                y += 42;

                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!(
                        "OLED Dynamic Brightness (Save ~{}% · APL {}%)",
                        self.display_telemetry.dynamic_power_saved_pct,
                        self.display_telemetry.dynamic_scene_apl_pct
                    ),
                    config.dynamic_brightness_mode.label(),
                    accent,
                    UiAction::CycleDynamicBrightnessMode,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "VA Anti-Burnout Guard (3-Stage Dim + Pixel Shift)",
                    config.va_burnin_guard,
                    accent,
                    UiAction::ToggleVaBurnInGuard,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Auto Backlight Power Sync (Sysfs / DDC)",
                    config.dynamic_power_backlight_sync,
                    accent,
                    UiAction::ToggleDynamicBacklightSync,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    &format!("Wi-Fi Radio ({})", sys.network_label),
                    sys.wifi_enabled,
                    [56, 204, 142],
                    UiAction::ToggleWifi,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Bluetooth Radio",
                    sys.bluetooth_on,
                    accent,
                    UiAction::ToggleBluetooth,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Bluetooth Manager",
                    "Blueman",
                    accent,
                    UiAction::OpenBluetoothManager,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Network Connections",
                    "Editor",
                    accent,
                    UiAction::OpenNetworkEditor,
                );
            }
            SettingsTab::StartupApps => {
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Default Terminal App",
                    &config.terminal_cmd,
                    accent,
                    UiAction::CycleTerminalApp,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Default Web Browser",
                    &config.browser_cmd,
                    accent,
                    UiAction::CycleBrowserApp,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Default File Manager",
                    &config.files_cmd,
                    accent,
                    UiAction::CycleFilesApp,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Auto-Launch Terminal on Login",
                    config.auto_launch_terminal_on_login,
                    accent,
                    UiAction::ToggleAutoLaunchTerminal,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Desktop Applications Index",
                    "Rescan",
                    accent,
                    UiAction::RescanApps,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Running Background Processes",
                    "Manage",
                    accent,
                    UiAction::ToggleActiveApps,
                );
            }
            SettingsTab::SystemKeys => {
                let shortcuts = [
                    ("Win Tap / Win+S / Space", "Start Launcher & Search"),
                    ("Alt+Tab / Win+Tab", "Window Switcher / Task View"),
                    ("Win+Up / Win+Down", "Expand Max / Shrink or Minimize"),
                    ("Win+Left / Win+Right", "Snap Left / Right Half (or Shrink)"),
                    ("Win+D / Win+E / Win+I", "Show Desktop / Files / Settings App"),
                    ("Ctrl+Win+Left / Right", "Switch Virtual Desktop"),
                    ("Win+A / V / N / U", "Quick / Audio / Calendar / Notifs"),
                    ("Ctrl+Win+Shift+R", "Seamless Reload Updated WM"),
                    ("Alt+F4 / Win+T / Shift+Esc", "Close / Pin on Top / Bg Apps"),
                ];
                for (k, desc) in shortcuts {
                    self.painter
                        .draw_text(buf, w, h, cx, y, 215, k, 11.0, [accent[0], accent[1], accent[2], 255]);
                    self.painter
                        .draw_text(buf, w, h, cx + 220, y, cw - 220, desc, 11.0, [214, 224, 248, 255]);
                    y += 22;
                }
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Windows-Style Shortcuts (Win+Arrows/D/E/I/Tab, Alt+F4)",
                    config.windows_shortcuts,
                    accent,
                    UiAction::ToggleWindowsShortcuts,
                );
                let primary_out = self
                    .display_telemetry
                    .outputs
                    .iter()
                    .find(|o| o.primary)
                    .or_else(|| self.display_telemetry.outputs.first());
                let hz_lbl = if config.output_refresh_hz == 0 {
                    primary_out
                        .map(|o| format!("Auto ({} Hz)", o.current_hz))
                        .unwrap_or_else(|| "Auto Max".to_string())
                } else {
                    format!("{} Hz", config.output_refresh_hz)
                };
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Monitor Refresh Rate (Confirm Prompt)",
                    &hz_lbl,
                    accent,
                    UiAction::CycleRefreshHz,
                );
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Variable Refresh Rate (VRR)",
                    config.vrr_mode.label(),
                    accent,
                    UiAction::CycleVrrMode,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Video & Idle Battery Saver (30Hz video / 10-24Hz idle)",
                    config.video_battery_saver,
                    accent,
                    UiAction::ToggleVideoBatterySaver,
                );
                let idle_lbl = if config.idle_refresh_hz == 0 {
                    "Off".to_string()
                } else {
                    format!("{} Hz", config.idle_refresh_hz)
                };
                self.draw_cc_choice(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Idle Downclock Refresh Target",
                    &idle_lbl,
                    accent,
                    UiAction::CycleIdleRefreshHz,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Non-VRR Hardware Modeset Saver",
                    config.battery_saver_modeset,
                    accent,
                    UiAction::ToggleBatterySaverModeset,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Low Latency Mode (Direct Scanout, Unthrottled Refresh)",
                    config.low_latency_mode,
                    accent,
                    UiAction::ToggleLowLatencyMode,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Disable Mouse Acceleration (1:1 Flat Curve)",
                    !config.mouse_accel_enabled,
                    accent,
                    UiAction::ToggleMouseAccel,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Direct Raw Mouse Sensor Input (delta_unaccel)",
                    config.mouse_raw_input,
                    accent,
                    UiAction::ToggleMouseRawInput,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Anti-Jump Mouse Spike Protection",
                    config.mouse_anti_jump,
                    accent,
                    UiAction::ToggleMouseAntiJump,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Dim Unfocused Windows (Keeps Active Bright)",
                    config.dim_unfocused_windows,
                    accent,
                    UiAction::ToggleDimUnfocused,
                );
                self.draw_cc_toggle(
                    buf,
                    w,
                    h,
                    ox,
                    oy,
                    cx,
                    cw,
                    &mut y,
                    &mut hit_id,
                    "Freeze Off-Screen Window Views (~1Hz App Keepalive)",
                    config.freeze_hidden_windows,
                    accent,
                    UiAction::ToggleFreezeHidden,
                );
                y += 6;
                let btns = [
                    ("Full Settings App", UiAction::LaunchSystemSettings, 134, [accent[0], accent[1], accent[2], 235]),
                    ("Trim RAM", UiAction::CleanRamCacheNow { deep_kernel: false }, 84, [38, 92, 82, 225]),
                    ("Save", UiAction::SaveConfigNow, 56, [40, 56, 92, 225]),
                    ("Reload", UiAction::ReloadConfig, 64, [32, 42, 68, 225]),
                    ("Reset", UiAction::ResetConfig, 58, [88, 46, 62, 225]),
                    ("Exit", UiAction::QuitSession, 52, [156, 46, 66, 230]),
                ];
                let mut bx = cx;
                for (label, act, bw, base_col) in btns {
                    if bx + bw > w - 12 {
                        break;
                    }
                    let hovered = self.hovered_hit_id == Some(hit_id);
                    let bg = if hovered {
                        [accent[0], accent[1], accent[2], 245]
                    } else {
                        base_col
                    };
                    fill_rounded_rect(buf, w, h, bx, y, bw, 30, 7, bg);
                    let tx = bx + (bw - self.painter.measure_text(label, 12.0)) / 2;
                    self.painter
                        .draw_text(buf, w, h, tx, y + 8, bw, label, 12.0, [244, 247, 255, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + bx, oy + y).into(), (bw, 30).into()),
                        action: act,
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                    bx += bw + 8;
                }
            }
        }

        // Persistent Disk Status Bar at Bottom
        let status_y = h - 34;
        fill_rounded_rect(buf, w, h, cx, status_y - 4, cw, 1, 0, [62, 80, 120, 100]);
        let msg = if saved_banner {
            "Saved preferences to ~/.config/velox-wm/config.toml"
        } else {
            "Preferences auto-save to ~/.config/velox-wm/config.toml"
        };
        self.painter.draw_text(
            buf,
            w,
            h,
            cx,
            status_y + 4,
            cw - 110,
            msg,
            11.0,
            if saved_banner {
                [88, 226, 158, 255]
            } else {
                [142, 156, 188, 220]
            },
        );
        let s_hover = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            w - 114,
            status_y,
            96,
            24,
            6,
            if s_hover {
                [accent[0], accent[1], accent[2], 240]
            } else {
                [32, 44, 72, 225]
            },
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            w - 102,
            status_y + 5,
            80,
            "Save Prefs",
            11.5,
            [244, 247, 255, 255],
        );
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + w - 114, oy + status_y).into(), (96, 24).into()),
            action: UiAction::SaveConfigNow,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
    }

    fn draw_display_confirm(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9800usize;
        let Some(confirm) = self.display_confirm.clone() else {
            return;
        };

        let pending_txt = if confirm.pending_hz == 0 {
            "Auto Max Native".to_string()
        } else {
            format!("{} Hz", confirm.pending_hz)
        };
        let prev_txt = if confirm.prev_hz == 0 {
            "Auto Max".to_string()
        } else {
            format!("{} Hz", confirm.prev_hz)
        };

        let (title, desc, primary_lbl, primary_act, cancel_lbl) =
            if let Some(deadline) = confirm.verify_deadline {
                let rem = deadline
                    .saturating_duration_since(Instant::now())
                    .as_secs()
                    .max(1);
                (
                    "Keep These Display Settings?",
                    format!("Now running {pending_txt}. Reverting to {prev_txt} in {rem}s..."),
                    "Keep Changes",
                    UiAction::KeepDisplayChange,
                    "Revert Now",
                )
            } else {
                (
                    "Apply Display Change?",
                    format!("Switch monitor refresh rate from {prev_txt} to {pending_txt}?"),
                    "Apply",
                    UiAction::ConfirmDisplayChange,
                    "Cancel",
                )
            };

        self.painter
            .draw_text(buf, w, h, 22, 22, w - 44, title, 16.5, [244, 248, 255, 255]);
        self.painter
            .draw_text(buf, w, h, 22, 58, w - 44, &desc, 12.5, [186, 204, 236, 245]);

        let bw = (w - 58) / 2;
        let by = h - 58;
        let h0 = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            22,
            by,
            bw,
            36,
            9,
            [accent[0], accent[1], accent[2], if h0 { 250 } else { 225 }],
        );
        let t0 = 22 + (bw - self.painter.measure_text(primary_lbl, 12.5)) / 2;
        self.painter
            .draw_text(buf, w, h, t0, by + 11, bw - 8, primary_lbl, 12.5, [250, 252, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + 22, oy + by).into(), (bw, 36).into()),
            action: primary_act,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
        hit_id += 1;

        let bx1 = 22 + bw + 14;
        let h1 = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            bx1,
            by,
            bw,
            36,
            9,
            if h1 { [156, 52, 72, 235] } else { [34, 42, 64, 225] },
        );
        let t1 = bx1 + (bw - self.painter.measure_text(cancel_lbl, 12.5)) / 2;
        self.painter
            .draw_text(buf, w, h, t1, by + 11, bw - 8, cancel_lbl, 12.5, [242, 246, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + bx1, oy + by).into(), (bw, 36).into()),
            action: UiAction::CancelRevertDisplayChange,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_unresponsive_app(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9920usize;
        let info = self.unresponsive_app.clone();
        let app_label = info
            .as_ref()
            .map(|i| {
                let name = if !i.app_id.trim().is_empty() {
                    i.app_id.trim()
                } else {
                    i.title.trim()
                };
                if name.is_empty() {
                    "Application".to_string()
                } else {
                    name.chars().take(36).collect::<String>()
                }
            })
            .unwrap_or_else(|| "Application".to_string());

        // Crisp warning badge top-right + high-contrast readable title
        fill_rounded_rect(buf, w, h, w - 134, 18, 112, 22, 6, [180, 74, 48, 220]);
        self.painter.draw_text(
            buf,
            w,
            h,
            w - 124,
            23,
            96,
            "Not Responding",
            10.5,
            [255, 246, 244, 255],
        );

        let heading = format!("{app_label} is not responding");
        self.painter.draw_text(
            buf,
            w,
            h,
            24,
            20,
            w - 166,
            &heading,
            16.5,
            [246, 249, 255, 255],
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            24,
            49,
            w - 48,
            "You can force-kill it now or wait longer to see if it recovers.",
            11.8,
            [184, 200, 228, 245],
        );
        fill_rounded_rect(buf, w, h, 24, 74, w - 48, 1, 0, [74, 92, 134, 130]);

        fill_rounded_rect(buf, w, h, 24, 86, w - 48, 72, 10, [18, 24, 42, 225]);
        let title_line = info
            .as_ref()
            .map(|i| {
                let t = i.title.trim();
                if t.is_empty() {
                    "(Untitled window)".to_string()
                } else {
                    t.chars().take(54).collect::<String>()
                }
            })
            .unwrap_or_else(|| "(Window)".to_string());
        let meta_line = if let Some(ref i) = info {
            let pid_str = i.pid.map(|p| format!("PID {p}")).unwrap_or_else(|| "PID unknown".to_string());
            let cursor_note = if i.is_fullscreen_game {
                " • Cursor unlocked"
            } else {
                ""
            };
            format!("Unresponsive for {}s • {pid_str}{cursor_note}", i.frozen_secs)
        } else {
            "Waiting for application response...".to_string()
        };
        self.painter.draw_text(
            buf,
            w,
            h,
            36,
            98,
            w - 72,
            &title_line,
            12.5,
            [236, 242, 255, 255],
        );
        self.painter.draw_text(
            buf,
            w,
            h,
            36,
            124,
            w - 72,
            &meta_line,
            11.2,
            [242, 198, 112, 250],
        );

        let btn_y = h - 56;
        let btn_h = 36;
        let gap = 12;
        let bw = (w - 48 - gap) / 2;
        let buttons: [(&str, UiAction, [u8; 4]); 2] = [
            (
                "Wait Longer",
                UiAction::WaitUnresponsiveApp,
                if self.hovered_hit_id == Some(hit_id) {
                    [56, 72, 112, 242]
                } else {
                    [34, 44, 72, 230]
                },
            ),
            (
                "Force Kill App",
                UiAction::KillUnresponsiveApp,
                if self.hovered_hit_id == Some(hit_id + 1) {
                    [225, 62, 80, 250]
                } else {
                    [188, 48, 66, 235]
                },
            ),
        ];
        for (i, (lbl, act, bg)) in buttons.into_iter().enumerate() {
            let bx = 24 + i as i32 * (bw + gap);
            fill_rounded_rect(buf, w, h, bx, btn_y, bw, btn_h, 9, bg);
            stroke_rounded_rect(
                buf,
                w,
                h,
                bx,
                btn_y,
                bw,
                btn_h,
                9,
                1,
                if i == 0 {
                    [accent[0], accent[1], accent[2], 140]
                } else {
                    [246, 120, 134, 180]
                },
            );
            let tx = bx + (bw - self.painter.measure_text(lbl, 12.5)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, btn_y + 11, bw - 12, lbl, 12.5, [248, 250, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + btn_y).into(), (bw, btn_h).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
    }

    fn draw_update_available(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        updates: &UpdateStatus,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9870usize;
        let tag = updates
            .github_latest_tag
            .clone()
            .or_else(|| updates.github_latest_known_tag.clone())
            .unwrap_or_default();
        self.painter
            .draw_text(buf, w, h, 24, 18, w - 48, "Velox WM GitHub Update", 17.0, [246, 249, 255, 255]);
        let head = if tag.is_empty() {
            format!("Running Velox v{}", updates.current_version)
        } else {
            format!("Release {tag} is ready (installed: v{})", updates.current_version)
        };
        self.painter
            .draw_text(buf, w, h, 24, 44, w - 48, &head, 12.2, [accent[0], accent[1], accent[2], 255]);

        let box_y = 70;
        let box_h = (h - 166).max(120);
        fill_rounded_rect(buf, w, h, 24, box_y, w - 48, box_h, 10, [13, 19, 34, 228]);
        stroke_rounded_rect(buf, w, h, 24, box_y, w - 48, box_h, 10, 1, [68, 92, 138, 135]);
        let notes_hdr = if tag.is_empty() {
            "What Was Changed (Release Notes)".to_string()
        } else {
            format!("What Was Changed in {tag}")
        };
        self.painter.draw_text(
            buf,
            w,
            h,
            34,
            box_y + 10,
            w - 68,
            &notes_hdr,
            11.5,
            [156, 212, 255, 245],
        );

        let wrapped = if updates.github_release_notes.trim().is_empty() {
            vec![
                "No release notes body provided on this GitHub release.".to_string(),
                "Check CHANGELOG.md or GitHub Releases for full details.".to_string(),
            ]
        } else {
            let max_chars = ((w - 76) / 6).max(40) as usize;
            let max_lines = ((box_h - 44) / 18).max(4) as usize;
            crate::updates::wrap_release_note_lines(&updates.github_release_notes, max_chars, max_lines)
        };
        let mut ly = box_y + 32;
        for line in wrapped {
            let col = if line.starts_with('[') {
                [136, 224, 192, 248]
            } else {
                [198, 212, 238, 240]
            };
            self.painter.draw_text(buf, w, h, 34, ly, w - 68, &line, 11.0, col);
            ly += 18;
        }

        let (status, col) = if let Some(err) = &updates.install_error {
            (err.clone(), [236, 120, 120, 255])
        } else if updates.downloading {
            ("Downloading package & verifying SHA-256 checksum...".to_string(), [244, 212, 100, 255])
        } else if updates.install_in_progress {
            ("Installing verified binaries & creating rollback snapshot...".to_string(), [244, 212, 100, 255])
        } else if updates.download_verified {
            let sha = updates.download_sha256.clone().unwrap_or_default();
            (format!("Downloaded & verified (SHA-256 {}...)", &sha[..sha.len().min(12)]), [72, 224, 152, 255])
        } else if let Some(url) = &updates.github_release_url {
            (
                format!("Snapshot created before install • {url}"),
                [140, 162, 198, 230],
            )
        } else {
            (
                "A verified rollback snapshot is created before anything is installed.".to_string(),
                [140, 162, 198, 230],
            )
        };
        self.painter
            .draw_text(buf, w, h, 24, box_y + box_h + 12, w - 48, &status, 11.0, col);

        let busy = updates.downloading || updates.install_in_progress;
        let btn_h = 36;
        let by = h - 54;
        let gap = 10;
        let bw = (w - 48 - gap * 2) / 3;
        let buttons: [(&str, UiAction, bool); 3] = [
            ("Download & Install", UiAction::UpdateDownloadInstall, true),
            ("Just Download", UiAction::UpdateDownloadOnly, false),
            ("Not Now", UiAction::UpdateNotNow, false),
        ];
        for (i, (label, act, primary)) in buttons.into_iter().enumerate() {
            let bx = 24 + i as i32 * (bw + gap);
            let hov = self.hovered_hit_id == Some(hit_id);
            let dim = busy && i < 2;
            let bg = if dim {
                [30, 38, 58, 160]
            } else if primary {
                [accent[0], accent[1], accent[2], if hov { 250 } else { 225 }]
            } else if hov {
                [52, 66, 100, 240]
            } else {
                [34, 44, 70, 225]
            };
            fill_rounded_rect(buf, w, h, bx, by, bw, btn_h, 9, bg);
            let tx = bx + (bw - self.painter.measure_text(label, 12.0)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, by + 11, bw - 8, label, 12.0, [246, 250, 255, 255]);
            if !dim {
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + bx, oy + by).into(), (bw, btn_h).into()),
                    action: act,
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
            }
            hit_id += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_reload_confirm(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        reason: &str,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9850usize;

        self.painter.draw_text(
            buf, w, h, 24, 20, w - 48, "Reload Velox", 17.0, [246, 249, 255, 255],
        );
        let sub = if reason.trim().is_empty() {
            "Restarts the compositor in place. Your window layout is restored.".to_string()
        } else {
            reason.to_string()
        };
        self.painter
            .draw_text(buf, w, h, 24, 46, w - 48, &sub, 11.5, [152, 170, 204, 240]);
        fill_rounded_rect(buf, w, h, 24, 70, w - 48, 1, 0, [68, 88, 132, 120]);

        let mut ly = 82;
        let report = self.reload_report.clone();
        let row = |ui: &mut Self, buf: &mut [u8], dot: [u8; 4], title: &str, detail: &str, ly: &mut i32| {
            fill_circle(buf, w, h, 32, *ly + 9, 4, dot);
            ui.painter.draw_text(buf, w, h, 46, *ly, w - 70, title, 12.2, [236, 242, 255, 255]);
            if !detail.is_empty() {
                ui.painter.draw_text(buf, w, h, 46, *ly + 15, w - 70, detail, 10.2, [140, 158, 192, 230]);
            }
            *ly += 30;
        };
        let checks_ok = report.as_ref().is_none_or(|r| r.all_checks_ok);
        if let Some(rep) = report {
            if let Some(snap) = &rep.latest_verified_snapshot {
                row(self, buf, [72, 224, 152, 255], "Verified rollback snapshot will be saved first", snap, &mut ly);
            } else {
                row(self, buf, [72, 224, 152, 255], "Verified rollback snapshot will be saved first", "", &mut ly);
            }
            if !rep.all_checks_ok {
                for c in rep.checks.iter().filter(|c| !c.ok) {
                    row(self, buf, [236, 96, 96, 255], &format!("{} failed", c.label), &c.detail, &mut ly);
                }
            }
            if !rep.running_games.is_empty() {
                row(
                    self, buf, [236, 168, 64, 255],
                    "Game detected — reopen it manually after reload succeeds",
                    &rep.running_games.join(", "), &mut ly,
                );
            }
            for wn in rep.unsaved_warnings.iter().take(3) {
                row(self, buf, [244, 212, 100, 255], &format!("Save first: {}", wn.window_title), &wn.reason, &mut ly);
            }
            if rep.unsaved_warnings.is_empty() && rep.running_games.is_empty() && rep.all_checks_ok {
                row(self, buf, [72, 224, 152, 255], "No unsaved work or games detected", "", &mut ly);
            }
        }

        let bw = (w - 58) / 2;
        let by = h - 54;
        let h0 = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            22,
            by,
            bw,
            36,
            9,
            if !checks_ok {
                [88, 42, 52, 220]
            } else if h0 {
                [accent[0], accent[1], accent[2], 250]
            } else {
                [accent[0], accent[1], accent[2], 222]
            },
        );
        let l0 = if checks_ok {
            "Snapshot & Reload"
        } else {
            "Reload Blocked (Verify Failed)"
        };
        let t0 = 22 + (bw - self.painter.measure_text(l0, 12.0)) / 2;
        self.painter
            .draw_text(buf, w, h, t0, by + 11, bw - 8, l0, 12.0, [246, 255, 250, 255]);
        if checks_ok {
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + 22, oy + by).into(), (bw, 36).into()),
                action: UiAction::SeamlessReloadWm,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
        }
        hit_id += 1;

        let bx1 = 22 + bw + 14;
        let h1 = self.hovered_hit_id == Some(hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            bx1,
            by,
            bw,
            36,
            9,
            if h1 { [156, 52, 72, 235] } else { [34, 42, 64, 225] },
        );
        let l1 = "Cancel";
        let t1 = bx1 + (bw - self.painter.measure_text(l1, 12.2)) / 2;
        self.painter
            .draw_text(buf, w, h, t1, by + 11, bw - 8, l1, 12.2, [242, 246, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + bx1, oy + by).into(), (bw, 36).into()),
            action: UiAction::CancelReloadConfirm,
            right_action: None,
            scroll_action: None,
            id: hit_id,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_notifications_drawer(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        apps: &[DesktopApp],
        notifs: &NotificationSnapshot,
        updates: &UpdateStatus,
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 9900usize;
        let mut y = 14;

        let sub = if notifs.cooldown_active {
            format!(
                "Cooldown {}s • {} received • Volume quieted",
                notifs.cooldown_remaining_secs, notifs.cooldown_received_count
            )
        } else if notifs.dbus_active {
            format!(
                "{} active • {} silent • D-Bus active",
                notifs.items.len(),
                notifs.quiet_unread_count
            )
        } else {
            format!("{} notifications", notifs.items.len())
        };
        self.painter
            .draw_text(buf, w, h, 18, y, 220, "Notifications", 15.5, [244, 247, 255, 255]);
        self.painter
            .draw_text(buf, w, h, 18, y + 20, 270, &sub, 10.5, [156, 174, 206, 235]);
        self.draw_close_btn(buf, w, h, ox, oy, y - 2, &mut hit_id);

        // Quick header action pills: DND, Updates, Clear
        let clear_act = if self.notif_tab == NotifDrawerTab::History {
            UiAction::ClearNotificationHistory
        } else {
            UiAction::ClearNotifications
        };
        let hdr_btns: [(&str, bool, UiAction, i32); 3] = [
            (
                if config.notifications_dnd { "DND: ON" } else { "DND" },
                config.notifications_dnd,
                UiAction::ToggleDnd,
                56,
            ),
            (
                if updates.checking { "..." } else { "Updates" },
                updates.local_update_ready || updates.github_latest_tag.is_some(),
                UiAction::CheckUpdatesNow,
                60,
            ),
            (
                if self.notif_tab == NotifDrawerTab::History {
                    "Clear H"
                } else {
                    "Clear"
                },
                false,
                clear_act,
                52,
            ),
        ];
        let mut hx = w - 48;
        for (lbl, active, act, bw) in hdr_btns.into_iter().rev() {
            hx -= bw + 6;
            let hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                hx,
                y - 2,
                bw,
                24,
                6,
                if active {
                    [accent[0], accent[1], accent[2], 225]
                } else if hov {
                    [48, 60, 92, 225]
                } else {
                    [26, 34, 54, 220]
                },
            );
            let tx = hx + (bw - self.painter.measure_text(lbl, 10.5)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 4, bw - 6, lbl, 10.5, [238, 244, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + hx, oy + y - 2).into(), (bw, 24).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 38;

        // Pixel-OS sub-tabs row: Inbox | Priority | Snoozed | History | Apps
        let mut tx_tab = 14;
        for tab in NotifDrawerTab::ALL {
            let count_suffix = match tab {
                NotifDrawerTab::Snoozed if !notifs.snoozed.is_empty() => {
                    format!(" ({})", notifs.snoozed.len())
                }
                NotifDrawerTab::Priority => {
                    let pc = notifs.items.iter().filter(|n| n.is_priority).count();
                    if pc > 0 { format!(" ({pc})") } else { String::new() }
                }
                _ => String::new(),
            };
            let lbl = format!("{}{}", tab.label(), count_suffix);
            let bw = (self.painter.measure_text(&lbl, 10.5) + 16).max(54);
            let active = self.notif_tab == *tab;
            let hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                tx_tab,
                y,
                bw,
                23,
                7,
                if active {
                    [accent[0], accent[1], accent[2], 228]
                } else if hov {
                    [42, 54, 84, 220]
                } else {
                    [20, 27, 46, 220]
                },
            );
            let ttx = tx_tab + (bw - self.painter.measure_text(&lbl, 10.5)) / 2;
            self.painter.draw_text(
                buf,
                w,
                h,
                ttx,
                y + 5,
                bw - 6,
                &lbl,
                10.5,
                [238, 244, 255, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + tx_tab, oy + y).into(), (bw, 23).into()),
                action: UiAction::SelectNotifTab(*tab),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            tx_tab += bw + 6;
        }
        y += 30;

        // Update / Seamless Live Reload Card
        let update_available = updates.local_update_ready || updates.github_latest_tag.is_some();
        if update_available && self.notif_tab == NotifDrawerTab::All {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 56, 10, [24, 52, 56, 235]);
            stroke_rounded_rect(buf, w, h, 14, y, w - 28, 56, 10, 1, [68, 212, 148, 170]);
            let utitle = if updates.local_update_ready {
                "Update Installed — Ready to Reload"
            } else {
                "GitHub Release Available"
            };
            let udesc = if let Some(ref tag) = updates.github_latest_tag {
                format!("Version {tag} • {}", updates.last_check_note)
            } else {
                updates.last_check_note.clone()
            };
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 8,
                w - 156,
                utitle,
                12.0,
                [235, 255, 246, 255],
            );
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 27,
                w - 156,
                &udesc,
                10.0,
                [172, 224, 200, 245],
            );
            let rb_x = w - 118;
            let rhov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                rb_x,
                y + 13,
                94,
                30,
                8,
                if rhov { [56, 206, 138, 245] } else { [42, 174, 118, 230] },
            );
            let rlbl = "Reload WM";
            let rtx = rb_x + (94 - self.painter.measure_text(rlbl, 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, rtx, y + 22, 88, rlbl, 11.0, [246, 255, 250, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + rb_x, oy + y + 13).into(), (94, 30).into()),
                action: UiAction::PromptReloadConfirm(utitle.to_string()),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            y += 64;
        }

        // Cooldown Banner when active
        if notifs.cooldown_active && matches!(self.notif_tab, NotifDrawerTab::All | NotifDrawerTab::Priority) {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 36, 8, [44, 36, 68, 235]);
            stroke_rounded_rect(buf, w, h, 14, y, w - 28, 36, 8, 1, [242, 182, 74, 150]);
            let ctxt = format!(
                "Cooldown active ({}s): alerts & volume lowered • {} quieted items below",
                notifs.cooldown_remaining_secs, notifs.cooldown_received_count
            );
            self.painter.draw_text(buf, w, h, 24, y + 11, w - 48, &ctxt, 10.5, [252, 224, 162, 255]);
            y += 42;
        }

        match self.notif_tab {
            NotifDrawerTab::Snoozed => {
                if notifs.snoozed.is_empty() {
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 66, 10, [20, 27, 46, 220]);
                    self.painter.draw_text(buf, w, h, 26, y + 14, w - 52, "No snoozed notifications", 12.5, [190, 206, 236, 240]);
                    self.painter.draw_text(buf, w, h, 26, y + 36, w - 52, "Use 'Zz' on any notification to remind yourself later", 10.5, [136, 154, 188, 225]);
                    return;
                }
                let now = notif_unix_now();
                for s in notifs.snoozed.iter().skip(self.notif_scroll.min(notifs.snoozed.len().saturating_sub(1))) {
                    if y + 66 > h - 12 { break; }
                    let rem_m = (s.snooze_until_epoch.saturating_sub(now) + 59) / 60;
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 60, 10, [22, 30, 50, 232]);
                    let shdr = format!("{} • wakes in {}m", s.app_name, rem_m.max(1));
                    self.painter.draw_text(buf, w, h, 24, y + 8, w - 130, &shdr, 10.5, [242, 198, 114, 245]);
                    self.painter.draw_text(buf, w, h, 24, y + 26, w - 130, &s.summary, 12.0, [240, 246, 255, 255]);
                    let rx = w - 98;
                    fill_rounded_rect(buf, w, h, rx, y + 16, 74, 26, 6, [accent[0], accent[1], accent[2], 220]);
                    self.painter.draw_text(buf, w, h, rx + 12, y + 23, 56, "Restore", 10.5, [246, 250, 255, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + rx, oy + y + 16).into(), (74, 26).into()),
                        action: UiAction::UnsnoozeNotification(s.id),
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                    y += 68;
                }
                return;
            }
            NotifDrawerTab::History => {
                if !config.notification_history_enabled {
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 62, 10, [20, 27, 46, 220]);
                    self.painter.draw_text(buf, w, h, 26, y + 22, w - 52, "Notification History is turned off in Settings", 11.5, [196, 210, 236, 240]);
                    return;
                }
                if notifs.history.is_empty() {
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 62, 10, [20, 27, 46, 220]);
                    self.painter.draw_text(buf, w, h, 26, y + 22, w - 52, "No recent notifications in history yet", 11.5, [196, 210, 236, 240]);
                    return;
                }
                for entry in notifs.history.iter().skip(self.notif_scroll.min(notifs.history.len().saturating_sub(1))) {
                    if y + 58 > h - 12 { break; }
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 52, 8, [20, 27, 46, 226]);
                    let line1 = format!(
                        "{} • {} • {} [{}]",
                        entry.app_name,
                        entry.category.short_tag(),
                        format_relative_time(entry.timestamp_epoch),
                        entry.status
                    );
                    self.painter.draw_text(buf, w, h, 24, y + 8, w - 48, &line1, 10.0, [156, 178, 214, 235]);
                    let line2 = entry.summary_recap.as_deref().unwrap_or(&entry.summary);
                    self.painter.draw_text(buf, w, h, 24, y + 26, w - 48, line2, 11.5, [236, 242, 255, 255]);
                    y += 58;
                }
                return;
            }
            NotifDrawerTab::Apps => {
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    18,
                    y,
                    w - 36,
                    "Per-app notification permissions (Allowed / Silent / Off)",
                    11.0,
                    [172, 192, 226, 240],
                );
                y += 22;
                let mut app_names: Vec<String> = notifs.seen_apps.clone();
                for app in apps.iter().take(24) {
                    if !app_names.iter().any(|n| n.eq_ignore_ascii_case(&app.name)) {
                        app_names.push(app.name.clone());
                    }
                }
                for app_name in app_names.into_iter().skip(self.notif_scroll) {
                    if y + 40 > h - 12 { break; }
                    let key = normalize_app_key(&app_name);
                    let disabled = config
                        .disabled_notification_apps
                        .iter()
                        .any(|a| normalize_app_key(a) == key);
                    let silent = !disabled
                        && config
                            .silent_notification_apps
                            .iter()
                            .any(|a| normalize_app_key(a) == key);
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 34, 8, [20, 27, 46, 226]);
                    self.painter.draw_text(buf, w, h, 24, y + 10, w - 180, &app_name, 11.5, [238, 244, 255, 255]);

                    let sil_x = w - 142;
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        sil_x,
                        y + 5,
                        56,
                        24,
                        6,
                        if silent { [112, 92, 168, 225] } else { [34, 44, 68, 220] },
                    );
                    self.painter.draw_text(buf, w, h, sil_x + 11, y + 11, 44, "Silent", 10.0, [236, 242, 255, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + sil_x, oy + y + 5).into(), (56, 24).into()),
                        action: UiAction::ToggleAppNotifSilent(app_name.clone()),
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;

                    let dis_x = w - 78;
                    let on_lbl = if disabled { "Off" } else { "On" };
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        dis_x,
                        y + 5,
                        54,
                        24,
                        6,
                        if disabled { [146, 54, 72, 225] } else { [42, 168, 116, 225] },
                    );
                    self.painter.draw_text(buf, w, h, dis_x + 17, y + 11, 36, on_lbl, 10.5, [246, 250, 255, 255]);
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + dis_x, oy + y + 5).into(), (54, 24).into()),
                        action: UiAction::ToggleAppNotifDisabled(app_name),
                        right_action: None,
                        scroll_action: None,
                        id: hit_id,
                    });
                    hit_id += 1;
                    y += 40;
                }
                return;
            }
            NotifDrawerTab::Priority | NotifDrawerTab::All => {}
        }

        // Group conversation summaries banner in Inbox/Priority when enabled & multi-message chats exist
        if config.notification_summaries_enabled
            && !notifs.conversation_groups.is_empty()
            && self.notif_scroll == 0
        {
            if let Some(grp) = notifs
                .conversation_groups
                .iter()
                .find(|g| g.count >= 2 && (self.notif_tab != NotifDrawerTab::Priority || g.is_priority))
            {
                if y + 52 <= h - 14 {
                    fill_rounded_rect(buf, w, h, 14, y, w - 28, 46, 9, [24, 34, 58, 232]);
                    stroke_rounded_rect(buf, w, h, 14, y, w - 28, 46, 9, 1, [accent[0], accent[1], accent[2], 120]);
                    let hdr = format!("Summary • {} ({} msgs · on-device AI)", grp.title, grp.count);
                    self.painter.draw_text(buf, w, h, 24, y + 7, w - 48, &hdr, 10.0, [accent[0], accent[1], accent[2], 255]);
                    self.painter.draw_text(buf, w, h, 24, y + 24, w - 48, &grp.recap, 10.5, [218, 230, 250, 250]);
                    y += 52;
                }
            }
        }

        let priority_only = self.notif_tab == NotifDrawerTab::Priority;
        let primary_items: Vec<&NotificationItem> = notifs
            .items
            .iter()
            .filter(|n| {
                if priority_only {
                    n.is_priority
                } else {
                    !(config.notification_organizer_enabled
                        && n.is_silent
                        && !n.is_priority
                        && ORGANIZER_SILENCEABLE_CATEGORIES
                            .iter()
                            .any(|c| c.eq_ignore_ascii_case(n.category.label())))
                }
            })
            .collect();
        let bundled_items: Vec<&NotificationItem> = if priority_only || !config.notification_organizer_enabled {
            Vec::new()
        } else {
            notifs
                .items
                .iter()
                .filter(|n| {
                    n.is_silent
                        && !n.is_priority
                        && ORGANIZER_SILENCEABLE_CATEGORIES
                            .iter()
                            .any(|c| c.eq_ignore_ascii_case(n.category.label()))
                })
                .collect()
        };

        if primary_items.is_empty() && bundled_items.is_empty() {
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 72, 10, [20, 27, 46, 220]);
            let empty_msg = if priority_only {
                "No Priority Conversations yet — tap ★ on any chat card"
            } else {
                "All caught up — no unread notifications"
            };
            self.painter.draw_text(buf, w, h, 28, y + 18, w - 56, empty_msg, 12.0, [188, 204, 234, 240]);
            self.painter.draw_text(buf, w, h, 28, y + 40, w - 56, "Listening on org.freedesktop.Notifications • Win+U to toggle", 10.0, [134, 152, 188, 225]);
            return;
        }

        let start = self.notif_scroll.min(primary_items.len().saturating_sub(1));
        for n in primary_items.iter().skip(start) {
            if !self.draw_notif_card(buf, w, h, ox, oy, &mut y, &mut hit_id, config, n) {
                return;
            }
        }

        // Pixel-OS On-Device AI Organizer Bundle card
        if !bundled_items.is_empty() && y + 58 <= h - 12 {
            let bh = 50;
            let hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                14,
                y,
                w - 28,
                bh,
                10,
                if hov { [32, 42, 68, 232] } else { [22, 29, 48, 228] },
            );
            stroke_rounded_rect(buf, w, h, 14, y, w - 28, bh, 10, 1, [96, 120, 170, 120]);
            let b_lbl = format!(
                "Bundled by Organizer ({} silent) · {}",
                bundled_items.len(),
                if self.notif_organizer_expanded { "Hide" } else { "Show" }
            );
            self.painter.draw_text(buf, w, h, 24, y + 8, w - 52, &b_lbl, 11.5, [218, 230, 252, 255]);
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 27,
                w - 52,
                "Uses AI on your device (may make mistakes) · Never sent to Google",
                9.5,
                [144, 166, 204, 225],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + 14, oy + y).into(), (w - 28, bh).into()),
                action: UiAction::ToggleOrganizerExpanded,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            y += bh + 6;

            if self.notif_organizer_expanded {
                if y + 28 <= h - 12 {
                    let mut cx_cat = 18;
                    for cat in ORGANIZER_SILENCEABLE_CATEGORIES {
                        let cw = (self.painter.measure_text(cat, 10.0) + 14).max(58);
                        if cx_cat + cw > w - 18 {
                            break;
                        }
                        let active = config
                            .organized_silenced_categories
                            .iter()
                            .any(|c| c.eq_ignore_ascii_case(cat));
                        fill_rounded_rect(
                            buf,
                            w,
                            h,
                            cx_cat,
                            y,
                            cw,
                            21,
                            6,
                            if active {
                                [accent[0], accent[1], accent[2], 220]
                            } else {
                                [28, 38, 62, 220]
                            },
                        );
                        let ttx = cx_cat + (cw - self.painter.measure_text(cat, 10.0)) / 2;
                        self.painter.draw_text(
                            buf,
                            w,
                            h,
                            ttx,
                            y + 4,
                            cw - 4,
                            cat,
                            10.0,
                            [238, 244, 255, 255],
                        );
                        self.popup_hits.push(HitRegion {
                            rect: Rectangle::new((ox + cx_cat, oy + y).into(), (cw, 21).into()),
                            action: UiAction::ToggleOrganizerSilenceCategory((*cat).to_string()),
                            right_action: None,
                            scroll_action: None,
                            id: hit_id,
                        });
                        hit_id += 1;
                        cx_cat += cw + 6;
                    }
                    y += 26;
                }
                for n in bundled_items {
                    if !self.draw_notif_card(buf, w, h, ox, oy, &mut y, &mut hit_id, config, n) {
                        break;
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_notif_card(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        y: &mut i32,
        hit_id: &mut usize,
        config: &Config,
        n: &NotificationItem,
    ) -> bool {
        let accent = config.accent_rgb();
        let editing_reply = self.notif_reply_target == Some(n.id);
        let expanded = n.expandable && !n.options.is_empty() && self.expanded_notifs.contains(&n.id);
        let has_chips = !n.actions.is_empty() || !n.suggested_actions.is_empty() || (n.expandable && !n.options.is_empty());
        let has_recap = config.notification_summaries_enabled && n.summary_recap.is_some();
        let mut card_h = 54;
        if !n.body.is_empty() || has_recap {
            card_h += 18;
        }
        if has_recap {
            card_h += 12;
        }
        if expanded {
            card_h += (n.options.len() as i32) * 26 + 6;
        }
        if editing_reply {
            card_h += 32;
        }
        if has_chips {
            card_h += 28;
        }
        if *y + card_h > h - 10 {
            return false;
        }

        let bar_col = if n.is_priority {
            [248, 198, 72, 255]
        } else {
            match n.urgency {
                NotificationUrgency::Critical => [232, 86, 104, 255],
                NotificationUrgency::Normal => [accent[0], accent[1], accent[2], 255],
                NotificationUrgency::Low => [110, 128, 166, 230],
            }
        };
        fill_rounded_rect(buf, w, h, 14, *y, w - 28, card_h, 10, [22, 30, 50, 232]);
        fill_rounded_rect(buf, w, h, 14, *y + 6, 3, card_h - 12, 2, bar_col);

        let tag = if n.is_priority {
            "★ Priority".to_string()
        } else if n.arrived_in_cooldown {
            "Cooldown".to_string()
        } else {
            n.category.short_tag().to_string()
        };
        let hdr = format!(
            "{} • {} • {}",
            n.app_name,
            tag,
            format_relative_time(n.timestamp_epoch)
        );
        self.painter
            .draw_text(buf, w, h, 26, *y + 8, w - 150, &hdr, 10.5, [156, 180, 218, 240]);
        self.painter
            .draw_text(buf, w, h, 26, *y + 24, w - 82, &n.summary, 12.5, [242, 247, 255, 255]);

        if let Some(ref recap) = n.summary_recap.as_ref().filter(|_| has_recap) {
            self.painter
                .draw_text(buf, w, h, 26, *y + 42, w - 52, recap, 10.5, [164, 224, 198, 248]);
            self.painter.draw_text(
                buf,
                w,
                h,
                26,
                *y + 56,
                w - 52,
                "On-device AI summary (may make mistakes)",
                9.0,
                [130, 150, 184, 215],
            );
        } else if !n.body.is_empty() {
            self.painter
                .draw_text(buf, w, h, 26, *y + 42, w - 52, &n.body, 11.0, [186, 202, 232, 240]);
        }

        // Top-right card action buttons: [x] Dismiss, [Zz] Snooze, [★] Priority, [Reply]
        let mut bx = w - 40;
        let draw_micro_btn = |hits: &mut Vec<HitRegion>,
                              painter: &mut UiPainter,
                              buf: &mut [u8],
                              id_ctr: &mut usize,
                              x: i32,
                              bw: i32,
                              lbl: &str,
                              bg: [u8; 4],
                              act: UiAction| {
            fill_rounded_rect(buf, w, h, x, *y + 7, bw, 19, 5, bg);
            let tx = x + (bw - painter.measure_text(lbl, 9.5)) / 2;
            painter.draw_text(buf, w, h, tx, *y + 11, bw - 4, lbl, 9.5, [238, 244, 255, 255]);
            hits.push(HitRegion {
                rect: Rectangle::new((ox + x, oy + *y + 7).into(), (bw, 19).into()),
                action: act,
                right_action: None,
                scroll_action: None,
                id: *id_ctr,
            });
            *id_ctr += 1;
        };

        draw_micro_btn(
            &mut self.popup_hits,
            &mut self.painter,
            buf,
            hit_id,
            bx,
            20,
            "x",
            if self.hovered_hit_id == Some(*hit_id) {
                [180, 58, 78, 235]
            } else {
                [32, 42, 66, 210]
            },
            UiAction::DismissNotification(n.id),
        );
        if config.allow_notification_snooze {
            bx -= 34;
            draw_micro_btn(
                &mut self.popup_hits,
                &mut self.painter,
                buf,
                hit_id,
                bx,
                30,
                "15m",
                if self.hovered_hit_id == Some(*hit_id) {
                    [78, 92, 134, 235]
                } else {
                    [32, 42, 66, 210]
                },
                UiAction::SnoozeNotification {
                    id: n.id,
                    secs: 900,
                },
            );
        }
        if let Some(ref ckey) = n.conversation_key {
            bx -= 26;
            draw_micro_btn(
                &mut self.popup_hits,
                &mut self.painter,
                buf,
                hit_id,
                bx,
                22,
                "★",
                if n.is_priority {
                    [202, 146, 36, 235]
                } else {
                    [32, 42, 66, 210]
                },
                UiAction::TogglePriorityConversation(ckey.clone()),
            );
        }
        if n.is_conversation || n.supports_inline_reply {
            bx -= 44;
            draw_micro_btn(
                &mut self.popup_hits,
                &mut self.painter,
                buf,
                hit_id,
                bx,
                40,
                "Reply",
                if editing_reply {
                    [accent[0], accent[1], accent[2], 235]
                } else {
                    [32, 42, 66, 210]
                },
                UiAction::OpenInlineReply(n.id),
            );
        }

        // Inline reply composer box
        if editing_reply {
            let ry = *y + card_h - if has_chips { 58 } else { 32 };
            fill_rounded_rect(buf, w, h, 24, ry, w - 108, 24, 6, [12, 18, 32, 245]);
            stroke_rounded_rect(buf, w, h, 24, ry, w - 108, 24, 6, 1, [accent[0], accent[1], accent[2], 190]);
            let prompt = if self.notif_reply_draft.is_empty() {
                "Type reply + Enter...".to_string()
            } else {
                format!("{}_", self.notif_reply_draft)
            };
            self.painter.draw_text(buf, w, h, 30, ry + 6, w - 120, &prompt, 10.5, [238, 244, 255, 255]);
            let sx = w - 78;
            fill_rounded_rect(buf, w, h, sx, ry, 52, 24, 6, [accent[0], accent[1], accent[2], 230]);
            self.painter.draw_text(buf, w, h, sx + 12, ry + 6, 36, "Send", 10.5, [246, 250, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + sx, oy + ry).into(), (52, 24).into()),
                action: UiAction::SendNotificationReply {
                    id: n.id,
                    text: self.notif_reply_draft.clone(),
                },
                right_action: None,
                scroll_action: None,
                id: *hit_id,
            });
            *hit_id += 1;
        }

        if expanded {
            let mut opt_y = *y + if has_recap { 70 } else if !n.body.is_empty() { 60 } else { 44 };
            for opt in &n.options {
                let hov = self.hovered_hit_id == Some(*hit_id);
                let row_bg = if !opt.available {
                    [20, 26, 40, 150]
                } else if opt.checked {
                    [accent[0], accent[1], accent[2], if hov { 245 } else { 215 }]
                } else if hov {
                    [44, 58, 92, 232]
                } else {
                    [26, 36, 58, 220]
                };
                fill_rounded_rect(buf, w, h, 24, opt_y, w - 48, 22, 6, row_bg);
                let mark = if !opt.available {
                    "○"
                } else if opt.checked {
                    "✓\u{FE0E}"
                } else {
                    "☐\u{FE0E}"
                };
                let line = if opt.available {
                    format!("{mark}  {}", opt.label)
                } else {
                    format!("{mark}  {} (unavailable)", opt.label)
                };
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    32,
                    opt_y + 5,
                    w - 64,
                    &line,
                    10.5,
                    if opt.available {
                        [244, 248, 255, 255]
                    } else {
                        [126, 138, 166, 185]
                    },
                );
                if opt.available {
                    self.popup_hits.push(HitRegion {
                        rect: Rectangle::new((ox + 24, oy + opt_y).into(), (w - 48, 22).into()),
                        action: UiAction::SelectNotifOption {
                            notif_id: n.id,
                            key: opt.key.clone(),
                        },
                        right_action: None,
                        scroll_action: None,
                        id: *hit_id,
                    });
                }
                *hit_id += 1;
                opt_y += 26;
            }
        }

        // Action + Smart Suggested Chips row
        if has_chips {
            let mut ax = 26;
            let row_y = *y + card_h - 27;
            if n.expandable && !n.options.is_empty() {
                let exp_lbl = if expanded { "▴ Hide" } else { "▾ Expand" };
                let ew = (self.painter.measure_text(exp_lbl, 10.5) + 14).clamp(64, 96);
                let hov = self.hovered_hit_id == Some(*hit_id);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    ax,
                    row_y,
                    ew,
                    21,
                    6,
                    if expanded {
                        [accent[0], accent[1], accent[2], 215]
                    } else if hov {
                        [48, 64, 98, 235]
                    } else {
                        [34, 46, 74, 225]
                    },
                );
                let etx = ax + (ew - self.painter.measure_text(exp_lbl, 10.5)) / 2;
                self.painter
                    .draw_text(buf, w, h, etx, row_y + 4, ew - 6, exp_lbl, 10.5, [244, 248, 255, 255]);
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + ax, oy + row_y).into(), (ew, 21).into()),
                    action: UiAction::ToggleNotifExpanded(n.id),
                    right_action: None,
                    scroll_action: None,
                    id: *hit_id,
                });
                *hit_id += 1;
                ax += ew + 6;
            }
            for act in n.actions.iter().take(2) {
                let aw = (self.painter.measure_text(&act.label, 10.5) + 16).clamp(56, 134);
                if ax + aw > w - 20 { break; }
                let hov = self.hovered_hit_id == Some(*hit_id);
                fill_rounded_rect(
                    buf,
                    w,
                    h,
                    ax,
                    row_y,
                    aw,
                    21,
                    6,
                    if hov { [accent[0], accent[1], accent[2], 235] } else { [38, 52, 84, 225] },
                );
                let atx = ax + (aw - self.painter.measure_text(&act.label, 10.5)) / 2;
                self.painter.draw_text(buf, w, h, atx, row_y + 4, aw - 6, &act.label, 10.5, [244, 248, 255, 255]);
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + ax, oy + row_y).into(), (aw, 21).into()),
                    action: UiAction::InvokeNotificationAction {
                        id: n.id,
                        key: act.key.clone(),
                    },
                    right_action: None,
                    scroll_action: None,
                    id: *hit_id,
                });
                *hit_id += 1;
                ax += aw + 6;
            }
            for sug in n.suggested_actions.iter().take(3) {
                let aw = (self.painter.measure_text(&sug.label, 10.5) + 16).clamp(58, 136);
                if ax + aw > w - 20 { break; }
                let hov = self.hovered_hit_id == Some(*hit_id);
                let chip_bg = if hov {
                    [accent[0], accent[1], accent[2], 235]
                } else {
                    match sug.kind {
                        SuggestedActionKind::CopyCode => [40, 104, 86, 225],
                        _ => [30, 44, 74, 225],
                    }
                };
                fill_rounded_rect(buf, w, h, ax, row_y, aw, 21, 6, chip_bg);
                let atx = ax + (aw - self.painter.measure_text(&sug.label, 10.5)) / 2;
                self.painter.draw_text(buf, w, h, atx, row_y + 4, aw - 6, &sug.label, 10.5, [238, 246, 255, 255]);
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + ax, oy + row_y).into(), (aw, 21).into()),
                    action: UiAction::RunSuggestedAction {
                        id: n.id,
                        kind: sug.kind,
                        payload: sug.payload.clone(),
                    },
                    right_action: None,
                    scroll_action: None,
                    id: *hit_id,
                });
                *hit_id += 1;
                ax += aw + 6;
            }
        }

        *y += card_h + 7;
        true
    }

    fn ensure_toast(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        config: &Config,
        notifs: &NotificationSnapshot,
        updates: &UpdateStatus,
        allow_toasts: bool,
    ) {
        self.toast_hits.clear();
        if !allow_toasts || self.active_popup == ActivePopup::Notifications {
            self.toast_buffer = None;
            self.toast_signature.clear();
            return;
        }
        let now = notif_unix_now();
        let active: Option<&NotificationItem> = notifs
            .items
            .iter()
            .find(|n| Self::toast_eligible(n, notifs, config, now));
        let Some(item) = active else {
            self.toast_buffer = None;
            self.toast_signature.clear();
            return;
        };

        let tw = 368.min(output_geo.size.w - 24).max(268);
        let first_sug = item.suggested_actions.first();
        let expanded =
            item.expandable && !item.options.is_empty() && self.expanded_notifs.contains(&item.id);
        let has_act = !item.actions.is_empty()
            || updates.local_update_ready
            || first_sug.is_some()
            || (item.expandable && !item.options.is_empty());
        let opt_h = if expanded {
            (item.options.len() as i32) * 26 + 6
        } else {
            0
        };
        let th = (if has_act { 98 } else { 76 }) + opt_h;
        let ph = config.panel_height.clamp(34, 56);
        let pad = if config.shelf_style == ShelfStyle::Floating { 16 } else { 10 };
        let tx = output_geo.loc.x + (output_geo.size.w - tw - 14).max(10);
        let ty = output_geo.loc.y
            + match config.panel_position {
                PanelPosition::Top => ph + pad,
                PanelPosition::Bottom => (output_geo.size.h - ph - th - pad).max(10),
            };
        self.toast_rect = Rectangle::new((tx, ty).into(), (tw, th).into());

        let sig = format!(
            "{}x{}@{},{}:{}:{}:{}:{}:{}:{}",
            tw,
            th,
            tx,
            ty,
            item.id,
            notifs.version,
            self.hovered_hit_id.unwrap_or(usize::MAX),
            updates.local_update_ready,
            config.allow_notification_snooze,
            expanded,
        );
        let accent = config.accent_rgb();
        if sig != self.toast_signature || self.toast_buffer.is_none() {
            self.toast_signature = sig;
            let needed = (tw * th * 4) as usize;
            if self.toast_pixels.len() != needed {
                self.toast_pixels.resize(needed, 0);
            } else {
                self.toast_pixels.fill(0);
            }
            let mut buf = std::mem::take(&mut self.toast_pixels);
            fill_rounded_rect(&mut buf, tw, th, 0, 0, tw, th, 12, [14, 19, 34, 245]);
            let border_col = if item.is_priority {
                [248, 198, 72, 200]
            } else {
                [accent[0], accent[1], accent[2], 165]
            };
            stroke_rounded_rect(&mut buf, tw, th, 0, 0, tw, th, 12, 1, border_col);
            let pri_prefix = if item.is_priority { "★ Priority • " } else { "" };
            let hdr = format!("{pri_prefix}{} • now", item.app_name);
            self.painter.draw_text(&mut buf, tw, th, 14, 10, tw - 76, &hdr, 10.5, border_col);
            self.painter.draw_text(&mut buf, tw, th, 14, 26, tw - 48, &item.summary, 12.5, [244, 248, 255, 255]);
            let preview = if config.notification_summaries_enabled {
                item.summary_recap.as_deref().unwrap_or(&item.body)
            } else {
                &item.body
            };
            if !preview.is_empty() {
                self.painter.draw_text(&mut buf, tw, th, 14, 44, tw - 32, preview, 11.0, [186, 204, 234, 240]);
            }
            if config.allow_notification_snooze {
                fill_rounded_rect(&mut buf, tw, th, tw - 66, 8, 30, 20, 6, [34, 44, 70, 220]);
                self.painter.draw_text(&mut buf, tw, th, tw - 62, 12, 24, "15m", 10.0, [222, 234, 255, 255]);
            }
            fill_rounded_rect(&mut buf, tw, th, tw - 30, 8, 22, 20, 6, [34, 44, 70, 220]);
            self.painter.draw_text(&mut buf, tw, th, tw - 23, 12, 16, "x", 11.0, [238, 244, 255, 255]);

            if expanded {
                let mut oy_opt = 64;
                for (oi, opt) in item.options.iter().enumerate() {
                    let hid = 9980 + oi;
                    let hov = self.hovered_hit_id == Some(hid);
                    let row_bg = if !opt.available {
                        [22, 28, 44, 155]
                    } else if opt.checked {
                        [accent[0], accent[1], accent[2], if hov { 245 } else { 220 }]
                    } else if hov {
                        [44, 58, 92, 235]
                    } else {
                        [28, 38, 62, 225]
                    };
                    fill_rounded_rect(&mut buf, tw, th, 14, oy_opt, tw - 28, 22, 6, row_bg);
                    let mark = if !opt.available {
                        "○"
                    } else if opt.checked {
                        "✓\u{FE0E}"
                    } else {
                        "☐\u{FE0E}"
                    };
                    let txt = if opt.available {
                        format!("{mark}  {}", opt.label)
                    } else {
                        format!("{mark}  {} (N/A)", opt.label)
                    };
                    self.painter.draw_text(
                        &mut buf,
                        tw,
                        th,
                        22,
                        oy_opt + 5,
                        tw - 44,
                        &txt,
                        10.5,
                        if opt.available {
                            [244, 248, 255, 255]
                        } else {
                            [130, 142, 170, 185]
                        },
                    );
                    oy_opt += 26;
                }
            }

            if has_act {
                let mut ax = 14;
                if item.expandable && !item.options.is_empty() {
                    let exp_lbl = if expanded { "▴ Hide" } else { "▾ Expand" };
                    let ew = 76;
                    fill_rounded_rect(
                        &mut buf,
                        tw,
                        th,
                        ax,
                        th - 30,
                        ew,
                        22,
                        6,
                        if expanded {
                            [accent[0], accent[1], accent[2], 220]
                        } else {
                            [38, 50, 82, 230]
                        },
                    );
                    let etx = ax + (ew - self.painter.measure_text(exp_lbl, 11.0)) / 2;
                    self.painter.draw_text(&mut buf, tw, th, etx, th - 25, ew - 6, exp_lbl, 11.0, [246, 250, 255, 255]);
                    ax += ew + 6;
                }
                if !item.actions.is_empty() || updates.local_update_ready || first_sug.is_some() {
                    let lbl = item
                        .actions
                        .first()
                        .map(|a| a.label.as_str())
                        .or_else(|| first_sug.map(|s| s.label.as_str()))
                        .unwrap_or("Reload WM Now");
                    let bw = (tw - ax - 14).min(156);
                    if bw >= 70 {
                        fill_rounded_rect(&mut buf, tw, th, ax, th - 30, bw, 22, 6, [accent[0], accent[1], accent[2], 225]);
                        let atx = ax + (bw - self.painter.measure_text(lbl, 11.0)) / 2;
                        self.painter.draw_text(&mut buf, tw, th, atx, th - 25, bw - 8, lbl, 11.0, [246, 250, 255, 255]);
                    }
                }
            }
            update_memory_buffer(&mut self.toast_buffer, &mut self.toast_buf_size, (tw, th), &buf);
            self.toast_pixels = buf;
        }

        if expanded {
            let mut oy_opt = 64;
            for (oi, opt) in item.options.iter().enumerate() {
                if opt.available {
                    self.toast_hits.push(HitRegion {
                        rect: Rectangle::new((tx + 14, ty + oy_opt).into(), (tw - 28, 22).into()),
                        action: UiAction::SelectNotifOption {
                            notif_id: item.id,
                            key: opt.key.clone(),
                        },
                        right_action: None,
                        scroll_action: None,
                        id: 9980 + oi,
                    });
                }
                oy_opt += 26;
            }
        }
        self.toast_hits.push(HitRegion {
            rect: Rectangle::new((tx, ty).into(), (tw, th).into()),
            action: UiAction::ToggleNotifications,
            right_action: Some(UiAction::DismissNotification(item.id)),
            scroll_action: None,
            id: 9990,
        });
        if has_act {
            let mut ax = 14;
            if item.expandable && !item.options.is_empty() {
                let ew = 76;
                self.toast_hits.push(HitRegion {
                    rect: Rectangle::new((tx + ax, ty + th - 30).into(), (ew, 22).into()),
                    action: UiAction::ToggleNotifExpanded(item.id),
                    right_action: None,
                    scroll_action: None,
                    id: 9994,
                });
                ax += ew + 6;
            }
            if !item.actions.is_empty() || updates.local_update_ready || first_sug.is_some() {
                let act = if let Some(first) = item.actions.first() {
                    UiAction::InvokeNotificationAction {
                        id: item.id,
                        key: first.key.clone(),
                    }
                } else if let Some(sug) = first_sug {
                    UiAction::RunSuggestedAction {
                        id: item.id,
                        kind: sug.kind,
                        payload: sug.payload.clone(),
                    }
                } else {
                    UiAction::PromptReloadConfirm("New compositor update ready to reload".to_string())
                };
                let bw = (tw - ax - 14).min(156);
                if bw >= 70 {
                    self.toast_hits.push(HitRegion {
                        rect: Rectangle::new((tx + ax, ty + th - 30).into(), (bw, 22).into()),
                        action: act,
                        right_action: None,
                        scroll_action: None,
                        id: 9991,
                    });
                }
            }
        }
        if config.allow_notification_snooze {
            self.toast_hits.push(HitRegion {
                rect: Rectangle::new((tx + tw - 66, ty + 8).into(), (30, 20).into()),
                action: UiAction::SnoozeNotification {
                    id: item.id,
                    secs: 900,
                },
                right_action: None,
                scroll_action: None,
                id: 9993,
            });
        }
        self.toast_hits.push(HitRegion {
            rect: Rectangle::new((tx + tw - 30, ty + 8).into(), (22, 20).into()),
            action: UiAction::DismissNotification(item.id),
            right_action: None,
            scroll_action: None,
            id: 9992,
        });
    }

    fn short_split_label(raw: &str, max_chars: usize) -> String {
        let trimmed = raw.trim();
        let source = if trimmed.is_empty() { "Window" } else { trimmed };
        let count = source.chars().count();
        if count <= max_chars {
            source.to_string()
        } else {
            let take = max_chars.saturating_sub(2).max(1);
            let mut out: String = source.chars().take(take).collect();
            out.push_str("..");
            out
        }
    }

    pub fn ensure_multitask_bar(&mut self, current_output_geo: Rectangle<i32, Logical>, config: &Config) {
        if self.active_popup != ActivePopup::None {
            self.multitask_hits.clear();
            self.multitask_buffer = None;
            self.multitask_signature.clear();
            self.multitask_rect = Rectangle::default();
            return;
        }
        let Some(ref sug) = self.multitask_suggestion else {
            self.multitask_hits.clear();
            self.multitask_buffer = None;
            self.multitask_signature.clear();
            self.multitask_rect = Rectangle::default();
            return;
        };
        if !current_output_geo.overlaps(sug.output_geo) {
            return;
        }

        self.multitask_hits.clear();
        let out_geo = sug.output_geo;
        let tw = 492.min(out_geo.size.w - 32).max(336);
        let th = 98;
        let ph = config.panel_height.clamp(34, 56);
        let pad = if config.shelf_style == ShelfStyle::Floating { 16 } else { 10 };
        let tx = out_geo.loc.x + ((out_geo.size.w - tw) / 2).max(12);
        let ty = out_geo.loc.y
            + match config.panel_position {
                PanelPosition::Top => ph + pad,
                PanelPosition::Bottom => (out_geo.size.h - ph - th - pad).max(12),
            };
        self.multitask_rect = Rectangle::new((tx, ty).into(), (tw, th).into());

        let has_video = sug.primary_is_video || sug.companion_is_video;
        let hovered = self.hovered_hit_id.unwrap_or(usize::MAX);
        let sig = format!(
            "{}x{}@{},{}:{}:{}:{}:{}:{}:{}:{},{},{},{}:{},{},{},{}",
            tw,
            th,
            tx,
            ty,
            sug.primary_id,
            sug.companion_id,
            sug.primary_title,
            sug.companion_title,
            has_video,
            hovered,
            sug.primary_rect.loc.x,
            sug.primary_rect.loc.y,
            sug.primary_rect.size.w,
            sug.primary_rect.size.h,
            sug.companion_rect.loc.x,
            sug.companion_rect.loc.y,
            sug.companion_rect.size.w,
            sug.companion_rect.size.h,
        );
        let accent = config.accent_rgb();
        if sig != self.multitask_signature || self.multitask_buffer.is_none() {
            self.multitask_signature = sig;
            let needed = (tw * th * 4) as usize;
            if self.multitask_pixels.len() != needed {
                self.multitask_pixels.resize(needed, 0);
            } else {
                self.multitask_pixels.fill(0);
            }
            let mut buf = std::mem::take(&mut self.multitask_pixels);
            fill_rounded_rect(&mut buf, tw, th, 0, 0, tw, th, 13, [14, 19, 34, 246]);
            stroke_rounded_rect(
                &mut buf,
                tw,
                th,
                0,
                0,
                tw,
                th,
                13,
                1,
                [accent[0], accent[1], accent[2], 188],
            );

            // Live proportional mini wireframe showing how both apps will look side by side
            let px = 12;
            let py = 13;
            let pw = 110;
            let ph_box = 72;
            fill_rounded_rect(&mut buf, tw, th, px, py, pw, ph_box, 8, [9, 13, 25, 245]);
            stroke_rounded_rect(
                &mut buf,
                tw,
                th,
                px,
                py,
                pw,
                ph_box,
                8,
                1,
                [66, 86, 126, 175],
            );

            let out_w = out_geo.size.w.max(1) as f32;
            let out_h = out_geo.size.h.max(1) as f32;
            let fx = px + 4;
            let fy = py + 4;
            let fw = pw - 8;
            let fh = ph_box - 8;

            let c_area = (sug.companion_rect.size.w.max(1) as i64 * sug.companion_rect.size.h.max(1) as i64) as f32;
            let p_area = (sug.primary_rect.size.w.max(1) as i64 * sug.primary_rect.size.h.max(1) as i64) as f32;
            let total_area = (c_area + p_area).max(1.0);
            let c_pct = ((c_area / total_area) * 100.0).round() as i32;
            let p_pct = 100 - c_pct;

            let mut panes = [
                (
                    false,
                    sug.companion_rect,
                    sug.companion_title.as_str(),
                    sug.companion_is_video,
                    c_pct,
                ),
                (
                    true,
                    sug.primary_rect,
                    sug.primary_title.as_str(),
                    sug.primary_is_video,
                    p_pct,
                ),
            ];
            panes.sort_by_key(|p| (p.1.loc.x, p.1.loc.y));

            for (is_prim, r, title, is_vid, pct) in panes {
                let mut rx = fx
                    + (((r.loc.x - out_geo.loc.x) as f32 / out_w) * fw as f32).round() as i32
                    + 1;
                let mut ry = fy
                    + (((r.loc.y - out_geo.loc.y) as f32 / out_h) * fh as f32).round() as i32
                    + 1;
                let min_rw = 18.min(fw.max(1));
                let min_rh = 18.min(fh.max(1));
                let rw = (((r.size.w as f32 / out_w) * fw as f32).round() as i32 - 2)
                    .clamp(min_rw, fw.max(min_rw));
                let rh = (((r.size.h as f32 / out_h) * fh as f32).round() as i32 - 2)
                    .clamp(min_rh, fh.max(min_rh));
                let max_rx = (fx + fw - rw).max(fx);
                let max_ry = (fy + fh - rh).max(fy);
                rx = rx.clamp(fx, max_rx);
                ry = ry.clamp(fy, max_ry);
                let (fill, edge, hdr) = if is_prim {
                    (
                        [accent[0], accent[1], accent[2], 74],
                        [accent[0], accent[1], accent[2], 235],
                        [accent[0], accent[1], accent[2], 145],
                    )
                } else {
                    ([46, 152, 210, 62], [104, 212, 248, 220], [82, 186, 234, 130])
                };
                fill_rounded_rect(&mut buf, tw, th, rx, ry, rw, rh, 5, fill);
                stroke_rounded_rect(&mut buf, tw, th, rx, ry, rw, rh, 5, 1, edge);
                fill_rounded_rect(&mut buf, tw, th, rx + 2, ry + 2, (rw - 4).max(8), 7, 3, hdr);
                let tag = if is_vid {
                    format!("{}%", pct)
                } else {
                    Self::short_split_label(title, 7)
                };
                self.painter.draw_text(
                    &mut buf,
                    tw,
                    th,
                    rx + 4,
                    ry + 14,
                    (rw - 8).max(12),
                    &tag,
                    8.5,
                    [240, 246, 255, 245],
                );
                let sub = if is_vid { "VIDEO" } else { "APP" };
                self.painter.draw_text(
                    &mut buf,
                    tw,
                    th,
                    rx + 4,
                    ry + 28,
                    (rw - 8).max(12),
                    sub,
                    8.0,
                    [196, 216, 244, 220],
                );
            }

            let cx = px + pw + 12;
            let max_text_w = (tw - cx - 34).max(120);
            let eyebrow = if has_video {
                "MULTITASKING • VIDEO PRIORITY SPLIT"
            } else {
                "MULTITASKING • SPLIT LAYOUT AVAILABLE"
            };
            self.painter.draw_text(
                &mut buf,
                tw,
                th,
                cx,
                12,
                max_text_w,
                eyebrow,
                10.0,
                [
                    accent[0].max(115),
                    accent[1].max(165),
                    accent[2].max(230),
                    255,
                ],
            );

            let left_name = Self::short_split_label(panes[0].2, 15);
            let right_name = Self::short_split_label(panes[1].2, 15);
            let summary = format!(
                "{} ({}%)  +  {} ({}%)",
                left_name, panes[0].4, right_name, panes[1].4
            );
            self.painter.draw_text(
                &mut buf,
                tw,
                th,
                cx,
                29,
                max_text_w + 16,
                &summary,
                12.5,
                [244, 248, 255, 255],
            );

            let btn_y = th - 36;
            let accept_w = 136.min((tw - cx - 98).max(108));
            let dismiss_w = 80;
            let accept_bg = if hovered == 9995 {
                [
                    accent[0].saturating_add(24),
                    accent[1].saturating_add(24),
                    accent[2].saturating_add(24),
                    245,
                ]
            } else {
                [accent[0], accent[1], accent[2], 222]
            };
            fill_rounded_rect(&mut buf, tw, th, cx, btn_y, accept_w, 26, 7, accept_bg);
            let accept_lbl = "Enter Split View";
            let atx = cx + ((accept_w - self.painter.measure_text(accept_lbl, 11.5)) / 2).max(6);
            self.painter.draw_text(
                &mut buf,
                tw,
                th,
                atx,
                btn_y + 7,
                accept_w - 10,
                accept_lbl,
                11.5,
                [250, 252, 255, 255],
            );

            let dx = cx + accept_w + 8;
            let dismiss_bg = if hovered == 9996 {
                [48, 62, 96, 240]
            } else {
                [34, 44, 70, 224]
            };
            fill_rounded_rect(&mut buf, tw, th, dx, btn_y, dismiss_w, 26, 7, dismiss_bg);
            let dtx = dx + ((dismiss_w - self.painter.measure_text("Not Now", 11.0)) / 2).max(6);
            self.painter.draw_text(
                &mut buf,
                tw,
                th,
                dtx,
                btn_y + 7,
                dismiss_w - 8,
                "Not Now",
                11.0,
                [218, 230, 250, 255],
            );

            let close_bg = if hovered == 9997 {
                [56, 70, 104, 240]
            } else {
                [32, 42, 66, 215]
            };
            fill_rounded_rect(&mut buf, tw, th, tw - 28, 10, 20, 20, 6, close_bg);
            self.painter
                .draw_text(&mut buf, tw, th, tw - 21, 14, 14, "x", 10.5, [232, 240, 255, 255]);

            update_memory_buffer(
                &mut self.multitask_buffer,
                &mut self.multitask_buf_size,
                (tw, th),
                &buf,
            );
            self.multitask_pixels = buf;
        }

        // Clicking the mini live preview diagram OR the primary button enters split view
        self.multitask_hits.push(HitRegion {
            rect: Rectangle::new((tx + 12, ty + 13).into(), (110, 72).into()),
            action: UiAction::AcceptMultitaskSuggestion,
            right_action: Some(UiAction::DismissMultitaskSuggestion),
            scroll_action: None,
            id: 9994,
        });
        let cx = 12 + 110 + 12;
        let accept_w = 136.min((tw - cx - 98).max(108));
        self.multitask_hits.push(HitRegion {
            rect: Rectangle::new((tx + cx, ty + th - 36).into(), (accept_w, 26).into()),
            action: UiAction::AcceptMultitaskSuggestion,
            right_action: None,
            scroll_action: None,
            id: 9995,
        });
        self.multitask_hits.push(HitRegion {
            rect: Rectangle::new((tx + cx + accept_w + 8, ty + th - 36).into(), (80, 26).into()),
            action: UiAction::DismissMultitaskSuggestion,
            right_action: None,
            scroll_action: None,
            id: 9996,
        });
        self.multitask_hits.push(HitRegion {
            rect: Rectangle::new((tx + tw - 28, ty + 10).into(), (20, 20).into()),
            action: UiAction::DismissMultitaskSuggestion,
            right_action: None,
            scroll_action: None,
            id: 9997,
        });
    }

    fn ensure_saver_overlay(
        &mut self,
        output_geo: Rectangle<i32, Logical>,
        config: &Config,
        allow_toasts: bool,
    ) {
        if !allow_toasts || !config.show_refresh_overlay {
            self.saver_overlay_buffer = None;
            self.saver_overlay_signature.clear();
            return;
        }
        let Some(out) = self
            .display_telemetry
            .outputs
            .iter()
            .find(|o| o.primary)
            .or_else(|| self.display_telemetry.outputs.first())
        else {
            self.saver_overlay_buffer = None;
            self.saver_overlay_signature.clear();
            return;
        };

        let pace_hz = if out.active_pacing_hz > 0 {
            out.active_pacing_hz
        } else {
            out.current_hz
        };
        let state_label = out.battery_saver_state.trim();
        let saver_active = !state_label.is_empty()
            && state_label != "Active"
            && state_label != "Normal"
            && state_label != "Fixed";
        let tag = if self.display_telemetry.detected_video_fps > 0 && config.video_battery_saver {
            format!("Video {}fps", self.display_telemetry.detected_video_fps)
        } else if saver_active {
            state_label.to_string()
        } else if out.vrr_enabled {
            "VRR".to_string()
        } else if config.seamless_refresh_overlay {
            "Seamless".to_string()
        } else {
            "KMS".to_string()
        };

        let label = if out.current_hz > 0 && pace_hz > 0 && pace_hz != out.current_hz {
            format!("{} • {}Hz -> {}Hz • {}", out.name, out.current_hz, pace_hz, tag)
        } else if pace_hz > 0 {
            format!("{} • {}Hz • {}", out.name, pace_hz, tag)
        } else {
            format!("{} • {}", out.name, tag)
        };

        let ow = (self.painter.measure_text(&label, 11.0) + 28)
            .clamp(124, (output_geo.size.w - 28).max(124));
        let oh = 26;
        let ph = config.panel_height.clamp(34, 56);
        let pad = if config.shelf_style == ShelfStyle::Floating { 16 } else { 10 };
        let toast_offset = if self.toast_buffer.is_some() {
            self.toast_rect.size.h + 8
        } else {
            0
        };
        let ox = output_geo.loc.x + (output_geo.size.w - ow - 14).max(10);
        let oy = output_geo.loc.y
            + match config.panel_position {
                PanelPosition::Top => ph + pad + toast_offset,
                PanelPosition::Bottom => (output_geo.size.h - ph - oh - pad - toast_offset).max(10),
            };
        self.saver_overlay_rect = Rectangle::new((ox, oy).into(), (ow, oh).into());

        let accent = config.accent_rgb();
        let dot_col = if config.battery_saver_modeset && saver_active {
            [245, 188, 66, 255]
        } else if saver_active || config.seamless_refresh_overlay {
            [72, 226, 152, 255]
        } else {
            [accent[0], accent[1], accent[2], 255]
        };
        let sig = format!(
            "{}x{}@{},{}:{}:{:02x}{:02x}{:02x}",
            ow, oh, ox, oy, label, dot_col[0], dot_col[1], dot_col[2]
        );
        if sig != self.saver_overlay_signature || self.saver_overlay_buffer.is_none() {
            self.saver_overlay_signature = sig;
            let needed = (ow * oh * 4) as usize;
            if self.saver_overlay_pixels.len() != needed {
                self.saver_overlay_pixels.resize(needed, 0);
            } else {
                self.saver_overlay_pixels.fill(0);
            }
            let mut buf = std::mem::take(&mut self.saver_overlay_pixels);
            fill_rounded_rect(&mut buf, ow, oh, 0, 0, ow, oh, 10, [12, 17, 30, 198]);
            stroke_rounded_rect(
                &mut buf,
                ow,
                oh,
                0,
                0,
                ow,
                oh,
                10,
                1,
                [accent[0], accent[1], accent[2], 110],
            );
            fill_circle(&mut buf, ow, oh, 11, oh / 2, 3, dot_col);
            self.painter.draw_text(
                &mut buf,
                ow,
                oh,
                19,
                7,
                ow - 24,
                &label,
                11.0,
                [232, 240, 255, 245],
            );
            update_memory_buffer(
                &mut self.saver_overlay_buffer,
                &mut self.saver_overlay_buf_size,
                (ow, oh),
                &buf,
            );
            self.saver_overlay_pixels = buf;
        }
    }

    fn draw_close_btn(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        y: i32,
        hit_id: &mut usize,
    ) {
        let hovered = self.hovered_hit_id == Some(*hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            w - 42,
            y,
            26,
            24,
            6,
            if hovered { [190, 62, 82, 235] } else { [34, 42, 64, 220] },
        );
        self.painter
            .draw_text(buf, w, h, w - 33, y + 5, 20, "X", 12.0, [242, 246, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + w - 42, oy + y).into(), (26, 24).into()),
            action: UiAction::ClosePopup,
            right_action: None,
            scroll_action: None,
            id: *hit_id,
        });
        *hit_id += 1;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_cc_toggle(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        cx: i32,
        cw: i32,
        y: &mut i32,
        hit_id: &mut usize,
        label: &str,
        enabled: bool,
        accent: [u8; 3],
        action: UiAction,
    ) {
        self.painter
            .draw_text(buf, w, h, cx, *y + 6, cw - 82, label, 12.5, [212, 222, 246, 255]);
        let bw = 66;
        let bx = cx + cw - bw;
        let hovered = self.hovered_hit_id == Some(*hit_id);
        let bg = if enabled {
            [accent[0], accent[1], accent[2], if hovered { 250 } else { 220 }]
        } else if hovered {
            [52, 62, 92, 225]
        } else {
            [32, 40, 62, 215]
        };
        fill_rounded_rect(buf, w, h, bx, *y, bw, 26, 7, bg);
        let txt = if enabled { "ON" } else { "OFF" };
        let tx = bx + (bw - self.painter.measure_text(txt, 12.0)) / 2;
        self.painter
            .draw_text(buf, w, h, tx, *y + 7, bw, txt, 12.0, [245, 248, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + bx, oy + *y).into(), (bw, 26).into()),
            action,
            right_action: None,
            scroll_action: None,
            id: *hit_id,
        });
        *hit_id += 1;
        *y += 33;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_cc_choice(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        cx: i32,
        cw: i32,
        y: &mut i32,
        hit_id: &mut usize,
        label: &str,
        value: &str,
        accent: [u8; 3],
        action: UiAction,
    ) {
        self.painter
            .draw_text(buf, w, h, cx, *y + 6, cw - 124, label, 12.5, [212, 222, 246, 255]);
        let bw = 112;
        let bx = cx + cw - bw;
        let hovered = self.hovered_hit_id == Some(*hit_id);
        let bg = if hovered {
            [accent[0], accent[1], accent[2], 220]
        } else {
            [32, 42, 68, 220]
        };
        fill_rounded_rect(buf, w, h, bx, *y, bw, 26, 7, bg);
        let tx = bx + (bw - self.painter.measure_text(value, 11.5)) / 2;
        self.painter
            .draw_text(buf, w, h, tx, *y + 7, bw, value, 11.5, [245, 248, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + bx, oy + *y).into(), (bw, 26).into()),
            action,
            right_action: None,
            scroll_action: None,
            id: *hit_id,
        });
        *hit_id += 1;
        *y += 33;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_cc_stepper(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        cx: i32,
        cw: i32,
        y: &mut i32,
        hit_id: &mut usize,
        label: &str,
        value: &str,
        accent: [u8; 3],
        dec_action: UiAction,
        inc_action: UiAction,
    ) {
        self.painter
            .draw_text(buf, w, h, cx, *y + 6, cw - 140, label, 12.5, [212, 222, 246, 255]);
        let right = cx + cw;
        let inc_x = right - 28;
        let val_x = inc_x - 64;
        let dec_x = val_x - 32;

        let dec_hover = self.hovered_hit_id == Some(*hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            dec_x,
            *y,
            28,
            26,
            6,
            if dec_hover { [accent[0], accent[1], accent[2], 220] } else { [32, 42, 68, 220] },
        );
        self.painter
            .draw_text(buf, w, h, dec_x + 11, *y + 6, 20, "-", 14.0, [245, 248, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + dec_x, oy + *y).into(), (28, 26).into()),
            action: dec_action,
            right_action: None,
            scroll_action: None,
            id: *hit_id,
        });
        *hit_id += 1;

        let vtx = val_x + (60 - self.painter.measure_text(value, 12.5)) / 2;
        self.painter
            .draw_text(buf, w, h, vtx, *y + 7, 60, value, 12.5, [238, 244, 255, 255]);

        let inc_hover = self.hovered_hit_id == Some(*hit_id);
        fill_rounded_rect(
            buf,
            w,
            h,
            inc_x,
            *y,
            28,
            26,
            6,
            if inc_hover { [accent[0], accent[1], accent[2], 220] } else { [32, 42, 68, 220] },
        );
        self.painter
            .draw_text(buf, w, h, inc_x + 10, *y + 6, 20, "+", 14.0, [245, 248, 255, 255]);
        self.popup_hits.push(HitRegion {
            rect: Rectangle::new((ox + inc_x, oy + *y).into(), (28, 26).into()),
            action: inc_action,
            right_action: None,
            scroll_action: None,
            id: *hit_id,
        });
        *hit_id += 1;
        *y += 33;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_cc_slider(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        cx: i32,
        cw: i32,
        y: &mut i32,
        hit_id: &mut usize,
        label: &str,
        val: i32,
        min: i32,
        max: i32,
        accent: [u8; 3],
        target: SliderTarget,
    ) {
        self.painter
            .draw_text(buf, w, h, cx, *y + 5, 225, label, 12.5, [212, 222, 246, 255]);
        let sw = (cw - 230).max(120);
        self.draw_slider(
            buf,
            w,
            h,
            ox,
            oy,
            cx + 230,
            *y,
            sw,
            val,
            min,
            max,
            accent,
            target,
            hit_id,
        );
        *y += 33;
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_start_menu(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
        apps: &[DesktopApp],
    ) {
        let accent = config.accent_rgb();
        let mut hit_id = 1000usize;
        let mut y = 14;

        self.painter
            .draw_text(buf, w, h, 18, y, 220, "Applications", 16.0, [242, 246, 255, 255]);

        let quick_buttons = [
            ("Terminal", UiAction::LaunchQuickTerminal, 76),
            ("Files", UiAction::LaunchQuickFiles, 62),
            ("Browser", UiAction::LaunchQuickBrowser, 74),
            ("Control", UiAction::ToggleSettings, 74),
        ];
        let mut qx = w - 16;
        for (label, action, bw) in quick_buttons.iter().rev() {
            qx -= *bw;
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if hovered {
                [accent[0], accent[1], accent[2], 215]
            } else {
                [28, 36, 58, 225]
            };
            fill_rounded_rect(buf, w, h, qx, y - 3, *bw, 26, 7, bg);
            let tx = qx + (*bw - self.painter.measure_text(label, 12.0)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, y + 3, *bw, label, 12.0, [238, 244, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + qx, oy + y - 3).into(), (*bw, 26).into()),
                action: action.clone(),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            qx -= 6;
        }
        y += 34;

        let search_w = w - 32;
        fill_rounded_rect(buf, w, h, 16, y, search_w, 34, 8, [20, 26, 44, 240]);
        stroke_rounded_rect(
            buf,
            w,
            h,
            16,
            y,
            search_w,
            34,
            8,
            1,
            [accent[0], accent[1], accent[2], 150],
        );
        if self.search_query.is_empty() {
            self.painter.draw_text(
                buf,
                w,
                h,
                28,
                y + 10,
                search_w - 60,
                "Type to search apps...",
                13.5,
                [128, 142, 174, 220],
            );
        } else {
            self.painter.draw_text(
                buf,
                w,
                h,
                28,
                y + 10,
                search_w - 72,
                &self.search_query,
                13.5,
                [245, 248, 255, 255],
            );
            let clr_x = w - 58;
            let hovered = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                clr_x,
                y + 5,
                36,
                24,
                6,
                if hovered { [72, 84, 118, 230] } else { [38, 46, 72, 220] },
            );
            self.painter
                .draw_text(buf, w, h, clr_x + 7, y + 10, 28, "Clr", 11.5, [232, 238, 252, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + clr_x, oy + y + 5).into(), (36, 24).into()),
                action: UiAction::ClearSearch,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
        }
        y += 44;

        let mut custom_cats: Vec<String> = Vec::new();
        for app in apps {
            if !app.hidden {
                if let Some(ref cc) = app.custom_category {
                    let trimmed = cc.trim();
                    if !trimmed.is_empty()
                        && !custom_cats.iter().any(|c| c.eq_ignore_ascii_case(trimmed))
                    {
                        custom_cats.push(trimmed.to_string());
                    }
                }
            }
        }
        custom_cats.sort_by_key(|c| c.to_ascii_lowercase());

        let mut cx = 16;
        let row_limit = w - 16;
        for &cat in AppCategory::TABS {
            let label = cat.label();
            let cw = self.painter.measure_text(label, 11.5) + 18;
            if cx + cw > row_limit && cx > 16 {
                cx = 16;
                y += 30;
            }
            let active = self.selected_custom_category.is_none() && self.selected_category == cat;
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if active {
                [accent[0], accent[1], accent[2], 230]
            } else if hovered {
                [44, 56, 86, 225]
            } else {
                [24, 30, 48, 210]
            };
            fill_rounded_rect(buf, w, h, cx, y, cw, 25, 7, bg);
            self.painter.draw_text(
                buf,
                w,
                h,
                cx + 9,
                y + 6,
                cw - 12,
                label,
                11.5,
                if active { [250, 252, 255, 255] } else { [192, 204, 230, 240] },
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + cx, oy + y).into(), (cw, 25).into()),
                action: UiAction::SelectCategory(cat),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            cx += cw + 6;
        }
        for cc in custom_cats {
            let cw = self.painter.measure_text(&cc, 11.5) + 18;
            if cx + cw > row_limit && cx > 16 {
                cx = 16;
                y += 30;
            }
            let active = self
                .selected_custom_category
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case(&cc));
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if active {
                [accent[0], accent[1], accent[2], 230]
            } else if hovered {
                [44, 56, 86, 225]
            } else {
                [30, 38, 60, 215]
            };
            fill_rounded_rect(buf, w, h, cx, y, cw, 25, 7, bg);
            self.painter.draw_text(
                buf,
                w,
                h,
                cx + 9,
                y + 6,
                cw - 12,
                &cc,
                11.5,
                if active { [250, 252, 255, 255] } else { [200, 214, 240, 240] },
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + cx, oy + y).into(), (cw, 25).into()),
                action: UiAction::SelectCustomCategory(cc),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            cx += cw + 6;
        }
        y += 32;

        let filtered = self.filtered_app_indices(apps);
        let in_filtered_category =
            self.selected_category != AppCategory::All || self.selected_custom_category.is_some();
        let all_match_count = if in_filtered_category {
            self.filtered_app_indices_all(apps).len()
        } else {
            filtered.len()
        };

        if in_filtered_category && !self.search_query.trim().is_empty() && all_match_count > 0 {
            let btn_lbl = format!("Search in All Categories ({all_match_count})");
            let max_bw = (w - 32).max(1);
            let bw = (self.painter.measure_text(&btn_lbl, 11.5) + 22)
                .clamp(170.min(max_bw), max_bw);
            let hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                16,
                y,
                bw,
                25,
                7,
                if hov {
                    [accent[0], accent[1], accent[2], 240]
                } else {
                    [34, 52, 86, 228]
                },
            );
            self.painter
                .draw_text(buf, w, h, 27, y + 6, bw - 16, &btn_lbl, 11.5, [238, 246, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + 16, oy + y).into(), (bw, 25).into()),
                action: UiAction::SearchInAllCategories,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            y += 31;
        } else if let Some((prev_cat, ref prev_custom)) = self.auto_switched_from_category {
            let prev_lbl = prev_custom.as_deref().unwrap_or_else(|| prev_cat.label());
            let info = format!("Switched from '{prev_lbl}' to All Apps");
            self.painter
                .draw_text(buf, w, h, 20, y + 5, w - 180, &info, 11.0, [166, 198, 236, 235]);
            let back_lbl = format!("Back to {prev_lbl}");
            let bw = (self.painter.measure_text(&back_lbl, 11.0) + 18).clamp(88, 160);
            let bx = w - 16 - bw;
            let hov = self.hovered_hit_id == Some(hit_id);
            fill_rounded_rect(
                buf,
                w,
                h,
                bx,
                y,
                bw,
                23,
                6,
                if hov { [54, 72, 112, 235] } else { [28, 38, 62, 225] },
            );
            let btx = bx + (bw - self.painter.measure_text(&back_lbl, 11.0)) / 2;
            self.painter
                .draw_text(buf, w, h, btx, y + 5, bw - 8, &back_lbl, 11.0, [236, 244, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + bx, oy + y).into(), (bw, 23).into()),
                action: UiAction::RestorePreviousCategory,
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            y += 29;
        }

        let footer_h = 46;
        let list_h = (h - y - footer_h - 8).max(48);
        let row_h = 44;
        let visible_rows = (list_h / row_h).max(1) as usize;
        let max_scroll = filtered.len().saturating_sub(visible_rows);
        if self.app_scroll > max_scroll {
            self.app_scroll = max_scroll;
        }

        if filtered.is_empty() {
            self.painter.draw_text(
                buf,
                w,
                h,
                24,
                y + 18,
                w - 48,
                "No matching applications in this category.",
                13.5,
                [148, 160, 190, 220],
            );
            if in_filtered_category && all_match_count > 0 {
                let lbl = format!("Search in All Categories ({all_match_count})");
                let bw = (self.painter.measure_text(&lbl, 12.5) + 28).clamp(180, 320);
                fill_rounded_rect(buf, w, h, 24, y + 48, bw, 32, 8, [accent[0], accent[1], accent[2], 235]);
                let tx = 24 + (bw - self.painter.measure_text(&lbl, 12.5)) / 2;
                self.painter.draw_text(buf, w, h, tx, y + 56, bw - 12, &lbl, 12.5, [246, 250, 255, 255]);
                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + 24, oy + y + 48).into(), (bw, 32).into()),
                    action: UiAction::SearchInAllCategories,
                    right_action: None,
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;
            }
        } else {
            for (vis_idx, &app_idx) in filtered
                .iter()
                .skip(self.app_scroll)
                .take(visible_rows)
                .enumerate()
            {
                let app = &apps[app_idx];
                let ry = y + (vis_idx as i32) * row_h;
                let hovered = self.hovered_hit_id == Some(hit_id);
                let kbd_sel = self.app_scroll + vis_idx == self.selected_app_row;

                let row_bg = if hovered {
                    [accent[0], accent[1], accent[2], 95]
                } else if kbd_sel {
                    [32, 42, 68, 215]
                } else {
                    [18, 24, 42, 160]
                };
                fill_rounded_rect(buf, w, h, 16, ry, w - 32, row_h - 4, 9, row_bg);

                let bc = app.badge_color;
                fill_rounded_rect(buf, w, h, 24, ry + 6, 28, 28, 8, [bc[0], bc[1], bc[2], 235]);
                let initial = app.name.chars().next().unwrap_or('A').to_uppercase().to_string();
                let itx = 24 + (28 - self.painter.measure_text(&initial, 14.0)) / 2;
                self.painter
                    .draw_text(buf, w, h, itx, ry + 13, 24, &initial, 14.0, [252, 254, 255, 255]);

                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    62,
                    ry + 6,
                    w - 140,
                    &app.name,
                    13.5,
                    [242, 246, 255, 255],
                );
                let sub = if app.comment.is_empty() {
                    app.effective_category_label()
                } else {
                    &app.comment
                };
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    62,
                    ry + 23,
                    w - 140,
                    sub,
                    11.0,
                    [146, 160, 192, 230],
                );

                let tag = if app.is_terminal_app() {
                    "Term"
                } else {
                    app.effective_category_label()
                };
                let tw = self.painter.measure_text(tag, 10.5) + 14;
                fill_rounded_rect(buf, w, h, w - 26 - tw, ry + 11, tw, 18, 5, [28, 36, 56, 200]);
                self.painter.draw_text(
                    buf,
                    w,
                    h,
                    w - 19 - tw,
                    ry + 14,
                    tw,
                    tag,
                    10.5,
                    [172, 188, 220, 235],
                );
                if self.newly_installed_app_ids.contains(&app.id) {
                    let nw = self.painter.measure_text("NEW", 10.0) + 12;
                    let nx = w - 26 - tw - 6 - nw;
                    fill_rounded_rect(
                        buf,
                        w,
                        h,
                        nx,
                        ry + 11,
                        nw,
                        18,
                        5,
                        [accent[0], accent[1], accent[2], 235],
                    );
                    self.painter.draw_text(
                        buf,
                        w,
                        h,
                        nx + 6,
                        ry + 14,
                        nw,
                        "NEW",
                        10.0,
                        [248, 252, 255, 255],
                    );
                }

                self.popup_hits.push(HitRegion {
                    rect: Rectangle::new((ox + 16, oy + ry).into(), (w - 32, row_h - 4).into()),
                    action: UiAction::LaunchApp(app_idx),
                    right_action: Some(UiAction::OpenContextMenu {
                        target: ContextTarget::LibraryApp(app_idx),
                        pos: (0, 0),
                    }),
                    scroll_action: None,
                    id: hit_id,
                });
                hit_id += 1;
            }
        }

        let fy = h - footer_h;
        fill_rounded_rect(buf, w, h, 16, fy, w - 32, 1, 0, [62, 80, 120, 110]);
        let count_text = format!("{} apps", filtered.len());
        self.painter
            .draw_text(buf, w, h, 20, fy + 15, 110, &count_text, 12.0, [152, 166, 196, 230]);

        let footer_btns: [(&str, UiAction, i32, [u8; 4]); 4] = [
            ("Rescan", UiAction::RescanApps, 66, [30, 38, 60, 220]),
            ("Exit Login", UiAction::QuitSession, 84, [42, 48, 72, 225]),
            ("Reboot", UiAction::SystemReboot, 66, [66, 42, 58, 225]),
            ("Power Off", UiAction::SystemPoweroff, 80, [145, 44, 62, 230]),
        ];
        let mut fx = w - 16;
        for (label, act, bw, base_col) in footer_btns.iter().rev() {
            fx -= *bw;
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if hovered {
                [
                    base_col[0].saturating_add(32),
                    base_col[1].saturating_add(32),
                    base_col[2].saturating_add(32),
                    245,
                ]
            } else {
                *base_col
            };
            fill_rounded_rect(buf, w, h, fx, fy + 10, *bw, 26, 7, bg);
            let tx = fx + (*bw - self.painter.measure_text(label, 11.5)) / 2;
            self.painter
                .draw_text(buf, w, h, tx, fy + 17, *bw, label, 11.5, [242, 245, 255, 255]);
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + fx, oy + fy + 10).into(), (*bw, 26).into()),
                action: act.clone(),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            hit_id += 1;
            fx -= 6;
        }
    }

    fn draw_power_menu(
        &mut self,
        buf: &mut [u8],
        w: i32,
        h: i32,
        ox: i32,
        oy: i32,
        config: &Config,
    ) {
        let accent = config.accent_rgb();
        let mut y = 14;
        let lock_lbl = match config.lock_screen_mode {
            crate::config::LockScreenMode::LightDm => "Lock via LightDM (Win+L)",
            crate::config::LockScreenMode::BuiltInLegacy => "Lock Screen (Win+L)",
        };
        let items = [
            (lock_lbl, UiAction::LockScreen, [40, 60, 100, 230]),
            ("Exit to LightDM", UiAction::QuitSession, [52, 64, 96, 220]),
            ("Reload Config & Apps", UiAction::ReloadConfig, [30, 40, 66, 220]),
            ("Suspend", UiAction::SystemSuspend, [30, 40, 66, 220]),
            ("Reboot", UiAction::SystemReboot, [84, 48, 66, 220]),
            ("Shut Down", UiAction::SystemPoweroff, [156, 46, 66, 230]),
        ];

        for (idx, (label, act, base_bg)) in items.iter().enumerate() {
            let hit_id = 3000 + idx;
            let hovered = self.hovered_hit_id == Some(hit_id);
            let bg = if hovered {
                [accent[0], accent[1], accent[2], 225]
            } else {
                *base_bg
            };
            fill_rounded_rect(buf, w, h, 14, y, w - 28, 34, 8, bg);
            self.painter.draw_text(
                buf,
                w,
                h,
                26,
                y + 10,
                w - 48,
                label,
                13.0,
                [244, 247, 255, 255],
            );
            self.popup_hits.push(HitRegion {
                rect: Rectangle::new((ox + 14, oy + y).into(), (w - 28, 34).into()),
                action: act.clone(),
                right_action: None,
                scroll_action: None,
                id: hit_id,
            });
            y += 40;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_lock_screen(
        &mut self,
        renderer: &mut GlesRenderer,
        out_geo: Rectangle<i32, Logical>,
        is_primary_ui: bool,
        scale: f64,
        config: &Config,
        password_input: &str,
        error_msg: &str,
        verifying: bool,
    ) -> Vec<MemoryRenderBufferRenderElement<GlesRenderer>> {
        let mut out = Vec::new();
        if !is_primary_ui || out_geo.size.w <= 0 || out_geo.size.h <= 0 {
            return out;
        }
        let now_sec = unix_secs_now();
        if now_sec != self.cached_clock_sec {
            self.cached_clock_sec = now_sec;
            self.cached_clock = current_local_clock(now_sec);
        }
        let clock_str = self.cached_clock.0.clone();
        let date_str = self.cached_clock.1.clone();
        let user = std::env::var("USER").unwrap_or_else(|_| "User".to_string());

        let cw = 396.min(out_geo.size.w - 32).max(280);
        let ch = 264;
        let accent = config.accent_rgb();
        let sig = format!(
            "{}x{}:{}:{}:{}:{}:{}:{}",
            cw,
            ch,
            clock_str,
            date_str,
            password_input.chars().count(),
            error_msg,
            verifying,
            config.accent_theme
        );
        if sig != self.lock_signature || self.lock_buffer.is_none() {
            self.lock_signature = sig;
            let needed = (cw * ch * 4) as usize;
            if self.lock_pixels.len() != needed {
                self.lock_pixels.resize(needed, 0);
            } else {
                self.lock_pixels.fill(0);
            }
            let mut buf = std::mem::take(&mut self.lock_pixels);
            fill_rounded_rect(&mut buf, cw, ch, 0, 0, cw, ch, 16, [12, 17, 32, 245]);
            stroke_rounded_rect(&mut buf, cw, ch, 0, 0, cw, ch, 16, 1, [accent[0], accent[1], accent[2], 190]);

            let clock_w = self.painter.measure_text(&clock_str, 40.0);
            self.painter.draw_text(
                &mut buf,
                cw,
                ch,
                ((cw - clock_w) / 2).max(16),
                20,
                cw - 32,
                &clock_str,
                40.0,
                [244, 248, 255, 255],
            );
            let date_w = self.painter.measure_text(&date_str, 13.0);
            self.painter.draw_text(
                &mut buf,
                cw,
                ch,
                ((cw - date_w) / 2).max(16),
                72,
                cw - 32,
                &date_str,
                13.0,
                [164, 184, 222, 240],
            );

            let user_lbl = format!("🔒 Locked • {user}");
            let uw = self.painter.measure_text(&user_lbl, 13.5);
            self.painter.draw_text(
                &mut buf,
                cw,
                ch,
                ((cw - uw) / 2).max(16),
                110,
                cw - 32,
                &user_lbl,
                13.5,
                [accent[0], accent[1], accent[2], 255],
            );

            // Password input box
            fill_rounded_rect(&mut buf, cw, ch, 32, 144, cw - 64, 38, 10, [18, 26, 46, 245]);
            stroke_rounded_rect(
                &mut buf,
                cw,
                ch,
                32,
                144,
                cw - 64,
                38,
                10,
                1,
                if !error_msg.is_empty() {
                    [236, 86, 106, 220]
                } else {
                    [accent[0], accent[1], accent[2], 175]
                },
            );
            let mask_len = password_input.chars().count();
            let pwd_disp = if mask_len == 0 {
                "Enter password to unlock".to_string()
            } else {
                "•".repeat(mask_len.min(28))
            };
            let pwd_col = if mask_len == 0 {
                [132, 148, 182, 225]
            } else {
                [244, 248, 255, 255]
            };
            let pw_w = self.painter.measure_text(&pwd_disp, 14.0);
            self.painter.draw_text(
                &mut buf,
                cw,
                ch,
                ((cw - pw_w) / 2).max(42),
                156,
                cw - 84,
                &pwd_disp,
                14.0,
                pwd_col,
            );

            let hint = if verifying {
                "Checking password..."
            } else if !error_msg.is_empty() {
                error_msg
            } else {
                "Press Enter to unlock • Esc clears input"
            };
            let hint_col = if !error_msg.is_empty() {
                [246, 118, 134, 255]
            } else {
                [148, 168, 206, 230]
            };
            let hw = self.painter.measure_text(hint, 11.5);
            self.painter.draw_text(
                &mut buf,
                cw,
                ch,
                ((cw - hw) / 2).max(20),
                204,
                cw - 40,
                hint,
                11.5,
                hint_col,
            );

            update_memory_buffer(&mut self.lock_buffer, &mut self.lock_buf_size, (cw, ch), &buf);
            self.lock_pixels = buf;
        }

        if let Some(ref buf) = self.lock_buffer {
            let lx = ((out_geo.size.w - cw) / 2).max(0);
            let ly = ((out_geo.size.h - ch) / 2).max(0);
            let pos = Point::<f64, Logical>::from((lx as f64, ly as f64))
                .to_physical_precise_round::<f64, i32>(scale);
            if let Ok(elem) = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                (pos.x as f64, pos.y as f64),
                buf,
                None,
                None,
                None,
                Kind::Unspecified,
            ) {
                out.push(elem);
            }
        }
        out
    }

    pub fn render_minimal_card_pixels(
        &mut self,
        w: i32,
        h: i32,
        title: &str,
        is_terminal: bool,
        focused: bool,
        config: &Config,
    ) -> Vec<u8> {
        let rw = w.max(48);
        let rh = h.max(36);
        let mut buf = vec![0u8; (rw * rh * 4) as usize];
        let accent = config.accent_rgb();
        let rad = config.corner_radius.clamp(6, 14).min(rw / 4).min(rh / 4);
        let bg = if focused {
            [18, 25, 44, 244]
        } else {
            [13, 18, 32, 236]
        };
        let border = if focused {
            [accent[0], accent[1], accent[2], 235]
        } else {
            [74, 96, 138, 170]
        };
        fill_rounded_rect(&mut buf, rw, rh, 0, 0, rw, rh, rad, bg);
        stroke_rounded_rect(&mut buf, rw, rh, 0, 0, rw, rh, rad, 1, border);

        let badge_sz = (rh - 16).clamp(18, 30);
        let bx = 10;
        let by = if rh >= 96 { 12 } else { (rh - badge_sz) / 2 };
        let badge_col = if focused {
            [accent[0], accent[1], accent[2], 235]
        } else if is_terminal {
            [32, 96, 114, 230]
        } else {
            [44, 58, 92, 230]
        };
        fill_rounded_rect(&mut buf, rw, rh, bx, by, badge_sz, badge_sz, 7, badge_col);
        let badge_txt = if is_terminal {
            ">_".to_string()
        } else {
            title
                .chars()
                .next()
                .unwrap_or('W')
                .to_uppercase()
                .to_string()
        };
        let bfont = if is_terminal { 10.5 } else { 12.0 };
        let btx = bx + ((badge_sz - self.painter.measure_text(&badge_txt, bfont)) / 2).max(1);
        self.painter.draw_text(
            &mut buf,
            rw,
            rh,
            btx,
            by + ((badge_sz - 12) / 2).max(2),
            badge_sz,
            &badge_txt,
            bfont,
            [248, 251, 255, 255],
        );

        let tx = bx + badge_sz + 8;
        let max_tw = (rw - tx - 8).max(16);
        if rh < 96 {
            self.painter.draw_text(
                &mut buf,
                rw,
                rh,
                tx,
                (rh - 12) / 2,
                max_tw,
                title,
                11.5,
                [238, 244, 255, 255],
            );
        } else {
            self.painter.draw_text(
                &mut buf,
                rw,
                rh,
                tx,
                by + 2,
                max_tw,
                title,
                12.5,
                [242, 247, 255, 255],
            );
            let meta_lbl = format!(
                "Minimal View  {}x{}",
                rw, rh
            );
            self.painter.draw_text(
                &mut buf,
                rw,
                rh,
                tx,
                by + 20,
                max_tw,
                &meta_lbl,
                10.5,
                [150, 174, 212, 225],
            );
            if rh >= 82 {
                self.painter.draw_text(
                    &mut buf,
                    rw,
                    rh,
                    10,
                    rh - 22,
                    rw - 20,
                    "Double-click or right-click to expand",
                    10.5,
                    [168, 188, 222, 220],
                );
            }
        }
        buf
    }
}

fn update_memory_buffer(
    slot: &mut Option<MemoryRenderBuffer>,
    cached_size: &mut (i32, i32),
    size: (i32, i32),
    pixels: &[u8],
) {
    if size.0 <= 0 || size.1 <= 0 {
        return;
    }
    if *cached_size != size || slot.is_none() {
        *slot = Some(MemoryRenderBuffer::new(
            DrmFourcc::Abgr8888,
            size,
            1,
            Transform::Normal,
            None,
        ));
        *cached_size = size;
    }
    if let Some(buf) = slot {
        let mut ctx = buf.render();
        let _ = ctx.draw(|dst| {
            let len = dst.len().min(pixels.len());
            dst[..len].copy_from_slice(&pixels[..len]);
            Ok::<_, ()>(vec![Rectangle::from_size(size.into())])
        });
    }
}

fn read_system_uptime() -> String {
    let Ok(raw) = std::fs::read_to_string("/proc/uptime") else {
        return "0m".to_string();
    };
    let secs = raw
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0) as u64;
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    if hours > 0 {
        format!("{}h {}m", hours, mins)
    } else {
        format!("{}m", mins)
    }
}

fn unix_secs_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn current_local_clock(secs: u64) -> (String, String, String) {
    let t = secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }

    let weekdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let wd = weekdays.get(tm.tm_wday as usize).copied().unwrap_or("Day");
    let mo = months.get(tm.tm_mon as usize).copied().unwrap_or("Mon");

    let clock = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
    let clock_full = format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec);
    let date = format!("{wd} {:02} {mo}", tm.tm_mday);
    (clock, date, clock_full)
}

fn current_local_ymd(secs: u64) -> (i32, u32, u32) {
    let t = secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&t, &mut tm);
    }
    (tm.tm_year + 1900, (tm.tm_mon + 1).max(1) as u32, tm.tm_mday.max(1) as u32)
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => if is_leap_year(year) { 29 } else { 28 },
        _ => 30,
    }
}

fn add_months(year: i32, month: u32, delta: i32) -> (i32, u32) {
    let total = year * 12 + (month as i32 - 1) + delta;
    let ny = total.div_euclid(12);
    let nm = (total.rem_euclid(12) + 1) as u32;
    (ny, nm)
}

/// Howard Hinnant civil date -> Monday=0..Sunday=6 day-of-week.
pub fn weekday_mon0(year: i32, month: u32, day: u32) -> u32 {
    let m = month as i32;
    let y = year - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    // 1970-01-01 was Thursday (index 3 in Mon=0..Sun=6)
    (days + 3).rem_euclid(7) as u32
}

fn month_name(month: u32) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "Month",
    }
}

fn format_full_date(year: i32, month: u32, day: u32) -> String {
    let wd_names = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    let wd = wd_names
        .get(weekday_mon0(year, month, day) as usize)
        .copied()
        .unwrap_or("Day");
    format!("{wd}, {} {day:02}, {year}", month_name(month))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::DesktopApp;

    fn sample_apps() -> Vec<DesktopApp> {
        vec![
            DesktopApp {
                id: "alacritty.desktop".into(),
                name: "Alacritty".into(),
                comment: "Terminal emulator".into(),
                exec_args: vec!["alacritty".into()],
                terminal: false,
                category: AppCategory::System,
                badge_color: [66, 135, 245],
                ..DesktopApp::default()
            },
            DesktopApp {
                id: "firefox.desktop".into(),
                name: "Firefox".into(),
                comment: "Web Browser".into(),
                exec_args: vec!["firefox".into()],
                terminal: false,
                category: AppCategory::Internet,
                badge_color: [240, 120, 60],
                ..DesktopApp::default()
            },
        ]
    }

    #[test]
    fn filters_and_scrolls_start_menu_apps() {
        let mut ui = ShellUi::new();
        let apps = sample_apps();
        assert_eq!(ui.filtered_app_indices(&apps), vec![0, 1]);

        ui.selected_category = AppCategory::Internet;
        assert_eq!(ui.filtered_app_indices(&apps), vec![1]);

        // Smart switch moves to All automatically when typing a query absent in current category
        ui.search_query = "term".into();
        assert!(ui.apply_search_smart_switch(&apps));
        assert_eq!(ui.selected_category, AppCategory::All);
        assert_eq!(ui.filtered_app_indices(&apps), vec![0]);
    }

    #[test]
    fn chromeos_shelf_active_apps_calendar_and_alt_tab_work() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        let apps = sample_apps();
        let sys = SystemSnapshot::default();
        let ws_counts = [1, 0, 0, 0, 0, 0, 0, 0, 0];
        let tasks = vec![TaskWindowInfo {
            title: "Alacritty".into(),
            focused: true,
            floating: false,
            always_on_top: true,
            minimized: false,
            maximized: false,
            is_terminal: true,
            minimal_view: false,
            app_id: "Alacritty".into(),
            icon_name: String::new(),
            ..Default::default()
        }];
        let globals = vec![GlobalWindowInfo {
            workspace: 0,
            index_in_ws: 0,
            title: "Alacritty".into(),
            focused: true,
            floating: false,
            always_on_top: true,
            minimized: false,
            maximized: false,
            is_terminal: true,
            minimal_view: false,
            output_name: String::new(),
        }];

        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let primary_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let secondary_geo = Rectangle::new((1920, 0).into(), (2560, 1440).into());
        ui.ensure_panel(
            primary_geo,
            &cfg,
            0,
            &ws_counts,
            &tasks,
            globals.len(),
            &sys,
            &notifs,
            &updates,
            "14:30",
            "Thu 26 Nov",
        );

        let notif_hit = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleNotifications)
            .expect("notifications pill hit");
        assert_eq!(
            ui.click_at(
                ((notif_hit.rect.loc.x + 10) as f64, (notif_hit.rect.loc.y + 10) as f64).into(),
                false
            ),
            Some(UiAction::ToggleNotifications)
        );
        ui.toggle_notifications();
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert!((ui.popup_rect.loc.x + ui.popup_rect.size.w / 2 - ui.anchor_notif).abs() <= 140);
        ui.close_popup();

        let active_hit = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleActiveApps)
            .expect("active apps pill hit");
        assert_eq!(
            ui.click_at(
                ((active_hit.rect.loc.x + 10) as f64, (active_hit.rect.loc.y + 10) as f64).into(),
                false
            ),
            Some(UiAction::ToggleActiveApps)
        );

        let cal_hit = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleCalendar)
            .expect("calendar pill hit");
        assert_eq!(
            ui.click_at(
                ((cal_hit.rect.loc.x + 10) as f64, (cal_hit.rect.loc.y + 10) as f64).into(),
                false
            ),
            Some(UiAction::ToggleCalendar)
        );

        // Verify pill anchoring: Network pill popup opens near the Network pill, not screen center!
        ui.toggle_network_popup();
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert!((ui.popup_rect.loc.x + ui.popup_rect.size.w / 2 - ui.anchor_net).abs() <= 140);

        ui.step_alt_tab(2, true);
        assert!(ui.is_alt_tab_open());
        assert_eq!(ui.alt_tab_index, 1);
        ui.step_alt_tab(2, true);
        assert_eq!(ui.alt_tab_index, 0);

        ui.toggle_start_menu();
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        let app_hit = ui
            .popup_hits
            .iter()
            .find(|h| matches!(h.action, UiAction::LaunchApp(0)))
            .expect("first app hit");
        assert_eq!(
            ui.click_at(
                ((app_hit.rect.loc.x + 10) as f64, (app_hit.rect.loc.y + 10) as f64).into(),
                false
            ),
            Some(UiAction::LaunchApp(0))
        );

        // Calendar math: 2024 leap year Feb = 29, 2026-11-26 = Thursday (Mon=0 -> 3)
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(weekday_mon0(2026, 11, 26), 3);

        // Display confirmation: immediate zero-blink apply & clean cancel
        ui.prompt_display_confirm(60, 0, VrrMode::Off);
        assert_eq!(ui.active_popup, ActivePopup::DisplayConfirm);
        assert_eq!(ui.confirm_and_apply_display_immediately(), Some(60));
        assert_eq!(ui.active_popup, ActivePopup::None);
        ui.trim_caches();

        ui.prompt_display_confirm(60, 0, VrrMode::Auto);
        assert_eq!(ui.active_popup, ActivePopup::DisplayConfirm);
        assert_eq!(ui.revert_display_confirm(), None);
        assert_eq!(ui.active_popup, ActivePopup::None);

        // Reload confirmation modal warns before snapshot reload and provides Confirm/Cancel hits.
        ui.prompt_reload_confirm("Update installed");
        assert!(matches!(ui.active_popup, ActivePopup::ReloadConfirm { .. }));
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        let confirm_hit = ui
            .popup_hits
            .iter()
            .find(|h| h.action == UiAction::SeamlessReloadWm)
            .expect("reload confirm button hit");
        assert_eq!(
            ui.click_at(
                ((confirm_hit.rect.loc.x + 10) as f64, (confirm_hit.rect.loc.y + 10) as f64).into(),
                false
            ),
            Some(UiAction::SeamlessReloadWm)
        );
        let cancel_hit = ui
            .popup_hits
            .iter()
            .find(|h| h.action == UiAction::CancelReloadConfirm)
            .expect("reload cancel button hit");
        assert_eq!(
            ui.click_at(
                ((cancel_hit.rect.loc.x + 10) as f64, (cancel_hit.rect.loc.y + 10) as f64).into(),
                false
            ),
            Some(UiAction::CancelReloadConfirm)
        );
        ui.close_popup();

        // When shelf_visible is false (fullscreen taskbar locked), panel pointer hits are disabled.
        ui.shelf_visible = false;
        let panel_pt: Point<f64, Logical> = (
            (ui.panel_rect.loc.x + 20) as f64,
            (ui.panel_rect.loc.y + 12) as f64,
        )
            .into();
        assert!(!ui.captures_pointer(panel_pt));
        assert_eq!(ui.click_at(panel_pt, false), None);

        // Taskbar right-click menu exposes Pin on Top and Open Another Window alongside Close Window.
        ui.shelf_visible = true;
        ui.open_context_menu(ContextTarget::TaskbarWindow(0), (200, 1020));
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleAlwaysOnTopWindow(0)));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::OpenNewInstanceWindow(0)));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::CloseWindow(0)));

        // Built-in terminal right-click context menu exposes Copy, Paste, and Open Another Window.
        ui.open_context_menu(ContextTarget::Terminal, (320, 260));
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::TerminalCopyPrimary));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::TerminalPasteClipboard));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::OpenNewTerminalForFocused));

        // Multi-monitor context menu stays on the second monitor instead of clamping onto primary monitor edge.
        ui.open_context_menu(ContextTarget::Desktop, (2800, 600));
        ui.ensure_popup(primary_geo, secondary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert_eq!(ui.popup_rect.loc, (2800, 600).into());
        assert!(secondary_geo.overlaps(ui.popup_rect));
        assert!(!primary_geo.overlaps(ui.popup_rect));
        assert!(ui.captures_pointer((2820.0, 620.0).into()));
        assert_eq!(ui.click_at((2820.0, 620.0).into(), false), Some(UiAction::LaunchQuickTerminal));
        ui.open_context_menu(ContextTarget::Desktop, (4460, 1430));
        ui.ensure_popup(primary_geo, secondary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_rect.loc.x + ui.popup_rect.size.w <= secondary_geo.loc.x + secondary_geo.size.w - 10);
        assert!(ui.popup_rect.loc.y + ui.popup_rect.size.h <= secondary_geo.loc.y + secondary_geo.size.h - 16);
        ui.close_popup();

        // Zero-black-screen seamless refresh overlay renders pass-through HUD when enabled.
        ui.display_telemetry.outputs.push(crate::config::OutputTelemetry {
            name: "DP-1".to_string(),
            width: 1920,
            height: 1080,
            current_hz: 144,
            preferred_hz: 144,
            available_hz: vec![144, 120, 60],
            resolution_modes: Vec::new(),
            scale_x100: 100,
            primary: true,
            vrr_capable: true,
            vrr_requires_modeset: false,
            vrr_enabled: false,
            battery_saver_state: "Idle 24Hz".to_string(),
            active_pacing_hz: 24,
        });
        cfg.show_refresh_overlay = true;
        ui.ensure_saver_overlay(primary_geo, &cfg, true);
        assert!(ui.saver_overlay_buffer.is_some());
        assert!(!ui.captures_pointer((ui.saver_overlay_rect.loc.x as f64 + 5.0, ui.saver_overlay_rect.loc.y as f64 + 5.0).into()));
        cfg.show_refresh_overlay = false;
        ui.ensure_saver_overlay(primary_geo, &cfg, true);
        assert!(ui.saver_overlay_buffer.is_none());

        // Floating Smart Multitasking card renders live side-by-side layout preview & responds to Accept/Dismiss.
        let vid_split_left = Rectangle::new((1928, 8).into(), (1620, 1424).into());
        let side_split_right = Rectangle::new((3556, 8).into(), (916, 1424).into());
        ui.multitask_suggestion = Some(MultitaskSuggestion {
            primary_id: 42,
            companion_id: 7,
            primary_title: "Alacritty".to_string(),
            companion_title: "Zen".to_string(),
            primary_zone: SnapZone::RightHalf,
            companion_zone: SnapZone::LeftHalf,
            primary_rect: side_split_right,
            companion_rect: vid_split_left,
            primary_is_video: false,
            companion_is_video: true,
            output_name: "DisplayPort-3".to_string(),
            output_geo: secondary_geo,
            expires_at: Instant::now() + std::time::Duration::from_secs(10),
        });
        ui.ensure_multitask_bar(secondary_geo, &cfg);
        assert!(ui.multitask_buffer.is_some());
        assert!(secondary_geo.overlaps(ui.multitask_rect));
        let acc_hit = ui
            .multitask_hits
            .iter()
            .find(|h| h.action == UiAction::AcceptMultitaskSuggestion && h.id == 9995)
            .expect("accept split button");
        let dis_hit = ui
            .multitask_hits
            .iter()
            .find(|h| h.action == UiAction::DismissMultitaskSuggestion && h.id == 9996)
            .expect("dismiss split button");
        let acc_pt: Point<f64, Logical> =
            ((acc_hit.rect.loc.x + 8) as f64, (acc_hit.rect.loc.y + 8) as f64).into();
        let dis_pt: Point<f64, Logical> =
            ((dis_hit.rect.loc.x + 8) as f64, (dis_hit.rect.loc.y + 8) as f64).into();
        assert!(ui.captures_pointer(acc_pt));
        assert_eq!(ui.click_at(acc_pt, false), Some(UiAction::AcceptMultitaskSuggestion));
        assert_eq!(ui.click_at(dis_pt, false), Some(UiAction::DismissMultitaskSuggestion));
        assert_eq!(ui.click_at(acc_pt, true), Some(UiAction::DismissMultitaskSuggestion));
        ui.open_popup(ActivePopup::StartMenu);
        ui.ensure_multitask_bar(secondary_geo, &cfg);
        assert!(ui.multitask_buffer.is_none());
        ui.close_popup();

        // Taskbar-only OLED dim scales pixel brightness while keeping floating rounded corners transparent.
        ui.panel_idle_dim_alpha = 0.0;
        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let bright_center = ui.panel_pixels[((19 * ui.panel_buf_size.0 as usize) + (ui.panel_buf_size.0 as usize / 2)) * 4];
        ui.panel_idle_dim_alpha = 0.45;
        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let dimmed_center = ui.panel_pixels[((19 * ui.panel_buf_size.0 as usize) + (ui.panel_buf_size.0 as usize / 2)) * 4];
        let top_left_corner_alpha = ui.panel_pixels[3];
        assert!(dimmed_center <= bright_center);
        assert_eq!(top_left_corner_alpha, 0);
        ui.panel_idle_dim_alpha = 0.0;
    }

    #[test]
    fn start_menu_right_click_opens_library_context_without_launching() {
        let mut ui = ShellUi::new();
        let cfg = Config::default();
        let apps = sample_apps();
        let sys = SystemSnapshot::default();
        let ws_counts = [0usize; 9];
        let tasks = Vec::new();
        let globals = Vec::new();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let primary_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());

        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 0, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        ui.open_popup(ActivePopup::StartMenu);
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");

        let app_hit = ui
            .popup_hits
            .iter()
            .find(|h| h.action == UiAction::LaunchApp(0))
            .expect("start menu app hit");
        let click_pt: Point<f64, Logical> =
            ((app_hit.rect.loc.x + 24) as f64, (app_hit.rect.loc.y + 16) as f64).into();

        // Left-click launches the app.
        assert_eq!(ui.click_at(click_pt, false), Some(UiAction::LaunchApp(0)));
        // Right-click opens LibraryApp context menu at cursor coordinates instead of launching.
        assert_eq!(
            ui.click_at(click_pt, true),
            Some(UiAction::OpenContextMenu {
                target: ContextTarget::LibraryApp(0),
                pos: (click_pt.x.round() as i32, click_pt.y.round() as i32),
            })
        );
        // Right-clicking a button without right_action returns None instead of running left action.
        let rescan_hit = ui
            .popup_hits
            .iter()
            .find(|h| h.action == UiAction::RescanApps)
            .expect("rescan button hit");
        let rescan_pt: Point<f64, Logical> =
            ((rescan_hit.rect.loc.x + 8) as f64, (rescan_hit.rect.loc.y + 8) as f64).into();
        assert_eq!(ui.click_at(rescan_pt, true), None);

        ui.open_context_menu(ContextTarget::LibraryApp(0), (400, 420));
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::EditLibraryAppInSettings(0)));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleLibraryAppTerminal(0)));
    }

    #[test]
    fn customizable_taskbar_quick_tiles_reorder_and_toggle_anchors() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        let apps = sample_apps();
        let sys = SystemSnapshot::default();
        let ws_counts = [0usize; 9];
        let tasks = Vec::new();
        let globals = Vec::new();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let primary_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());

        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 0, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let orig_vol = ui.anchor_vol;
        let orig_notif = ui.anchor_notif;
        assert!(orig_vol < orig_notif);

        // Move Volume rightward past Notif and hide Brightness pill.
        for _ in 0..6 {
            assert!(cfg.move_taskbar_tile("vol", 1));
        }
        assert!(cfg.toggle_taskbar_tile_visible("bright"));
        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 0, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert!(ui.anchor_vol > ui.anchor_notif);
        assert!(!ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleBrightnessPopup));

        ui.open_popup(ActivePopup::QuickSettings);
        ui.customize_quick_tiles = true;
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| matches!(h.action, UiAction::MoveTaskbarQuickTile(_, -1))));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ResetTaskbarQuickTiles));
    }

    #[test]
    fn taskbar_right_click_unlock_dnd_media_bt_and_alignment_work() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        let apps = sample_apps();
        let mut sys = SystemSnapshot::default();
        sys.bluetooth_on = true;
        sys.bluetooth_connected_device = "Sony WH-1000XM5".to_string();
        sys.media_players.push(crate::system_ctrl::MediaPlayerInfo {
            bus_name: "org.mpris.MediaPlayer2.spotify".to_string(),
            identity: "Spotify".to_string(),
            playback_status: "Playing".to_string(),
            title: "Chopin Nocturne".to_string(),
            artist: "Rubinstein".to_string(),
        });
        let ws_counts = [1, 0, 0, 0, 0, 0, 0, 0, 0];
        let tasks = vec![TaskWindowInfo {
            title: "Alacritty".into(),
            focused: true,
            floating: false,
            always_on_top: false,
            minimized: false,
            maximized: false,
            is_terminal: true,
            minimal_view: false,
            app_id: "Alacritty".into(),
            icon_name: String::new(),
            ..Default::default()
        }];
        let globals = Vec::new();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let primary_geo = Rectangle::new((0, 0).into(), (1920, 1080).into());

        // 1. Window alignment Left vs Center vs Right shifts window button X coordinates
        cfg.taskbar_dynamic_width = false;
        cfg.taskbar_app_alignment = TaskbarAppAlignment::Left;
        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let left_win_x = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::FocusWindow(0))
            .expect("left aligned window hit")
            .rect
            .loc
            .x;

        cfg.taskbar_app_alignment = TaskbarAppAlignment::Center;
        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let center_win_x = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::FocusWindow(0))
            .expect("center aligned window hit")
            .rect
            .loc
            .x;

        cfg.taskbar_app_alignment = TaskbarAppAlignment::Right;
        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let right_win_x = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::FocusWindow(0))
            .expect("right aligned window hit")
            .rect
            .loc
            .x;
        assert!(left_win_x < center_win_x && center_win_x < right_win_x);
        cfg.taskbar_dynamic_width = true;
        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");

        // 2. Separate Wi-Fi, Bluetooth, and Media Player tiles exist and open their own popups;
        // right-clicking the Bluetooth tile quick-toggles Bluetooth directly unless in Edit Mode.
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleNetworkPopup));
        let bt_hit_rect = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleBluetoothPopup)
            .expect("bluetooth tile hit")
            .rect;
        let bt_pt: Point<f64, Logical> = (
            (bt_hit_rect.loc.x + bt_hit_rect.size.w / 2) as f64,
            (bt_hit_rect.loc.y + bt_hit_rect.size.h / 2) as f64,
        )
            .into();
        assert_eq!(ui.click_at(bt_pt, false), Some(UiAction::ToggleBluetoothPopup));
        assert_eq!(ui.click_at(bt_pt, true), Some(UiAction::ToggleBluetooth));
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleMediaPopup));

        ui.toggle_media_popup();
        ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::MediaPlayPause));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::MediaNext));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::MediaPrev));
        ui.close_popup();

        // 3. Right-click anywhere on empty taskbar opens ContextTarget::TaskbarPanel with Unlock option
        let empty_panel_pt: Point<f64, Logical> = (
            (ui.panel_rect.loc.x + 620) as f64,
            (ui.panel_rect.loc.y + 12) as f64,
        )
            .into();
        let right_click_act = ui.click_at(empty_panel_pt, true);
        assert!(matches!(
            right_click_act,
            Some(UiAction::OpenContextMenu {
                target: ContextTarget::TaskbarPanel { .. },
                ..
            })
        ));

        // 4. Unlocking taskbar edit mode enables direct Drag-and-Drop reordering of tiles
        // and exposes the tile-scoped taskbar context menu on Bluetooth right-click.
        ui.taskbar_edit_mode = true;
        ui.ensure_panel(primary_geo, &cfg, 0, &ws_counts, &tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let bt_edit_rect = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::BeginTaskbarTileDrag("bluetooth".to_string()))
            .expect("bluetooth drag hit in edit mode")
            .rect;
        let bt_edit_pt: Point<f64, Logical> = (
            (bt_edit_rect.loc.x + bt_edit_rect.size.w / 2) as f64,
            (bt_edit_rect.loc.y + bt_edit_rect.size.h / 2) as f64,
        )
            .into();
        let bt_edit_act = ui.click_at(bt_edit_pt, true);
        assert!(matches!(
            bt_edit_act,
            Some(UiAction::OpenContextMenu {
                target: ContextTarget::TaskbarPanel {
                    tile_id: Some(ref id),
                },
                ..
            }) if id == "bluetooth"
        ));
        if let Some(UiAction::OpenContextMenu { target, pos }) = bt_edit_act {
            ui.open_context_menu(target, pos);
            ui.ensure_popup(primary_geo, primary_geo, &cfg, &ws_counts, &tasks, &globals, &apps, &sys, &notifs, &updates, "14:30:00");
            assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleBluetooth));
            assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleTaskbarEditMode));
            ui.close_popup();
        }
        assert!(ui
            .panel_hits
            .iter()
            .any(|h| h.action == UiAction::BeginTaskbarTileDrag("media".to_string())));
        ui.begin_taskbar_tile_drag("media".to_string());
        let notif_slot = ui
            .taskbar_tile_slots
            .iter()
            .find(|(id, _)| id == "notif")
            .map(|(_, r)| r)
            .copied()
            .expect("notif slot");
        ui.update_taskbar_tile_drag(((notif_slot.loc.x + 10) as f64, (notif_slot.loc.y + 10) as f64).into());
        let (dragged_id, target_idx) = ui.end_taskbar_tile_drag().expect("finished tile drag");
        assert_eq!(dragged_id, "media");
        assert!(cfg.move_taskbar_tile_to_index(&dragged_id, target_idx));
        assert_eq!(cfg.effective_taskbar_tiles().last().map(String::as_str), Some("media"));
    }

    #[test]
    fn compact_animated_tiles_media_visibility_workspaces_and_dynamic_classic_work() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        let mut sys = SystemSnapshot::default();
        sys.wifi_enabled = true;
        sys.network_label = "HomeFiber-5G".to_string();
        sys.bluetooth_on = true;
        sys.bluetooth_connected_device = "WH-1000XM5".to_string();
        sys.media_players.push(crate::system_ctrl::MediaPlayerInfo {
            bus_name: "org.mpris.MediaPlayer2.firefox.instance123".to_string(),
            identity: "Mozilla Firefox".to_string(),
            playback_status: "Playing".to_string(),
            title: "Cyberpunk OST Mix".to_string(),
            artist: "Various".to_string(),
        });

        let ws_counts = [1, 0, 0, 0, 0, 0, 0, 0, 0];
        let updates = UpdateStatus::default();
        let notifs = NotificationSnapshot::default();
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());

        // 1. Dynamic workspaces default to 5 + '+' expander up to 9, and power uses monochrome icon only
        let hidden_player_tasks = vec![TaskWindowInfo {
            title: "Velox WM — nvim".into(),
            focused: true,
            floating: false,
            always_on_top: false,
            minimized: false,
            maximized: false,
            is_terminal: true,
            minimal_view: false,
            app_id: "Alacritty".into(),
            icon_name: String::new(),
            ..Default::default()
        }];
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &hidden_player_tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let ws_hits = ui
            .panel_hits
            .iter()
            .filter(|h| matches!(h.action, UiAction::SwitchWorkspace(_)))
            .count();
        assert_eq!(ws_hits, 5);
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::ExpandWorkspaceSlot));
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::TogglePowerMenu));
        // Media player is on another workspace -> tile IS shown
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleMediaPopup));

        // 2. When the user is actively watching that playing video in Firefox, media tile hides
        let watching_tasks = vec![TaskWindowInfo {
            title: "Cyberpunk OST Mix - YouTube — Mozilla Firefox".into(),
            focused: true,
            floating: false,
            always_on_top: false,
            minimized: false,
            maximized: false,
            is_terminal: false,
            minimal_view: false,
            app_id: "firefox".into(),
            icon_name: String::new(),
            ..Default::default()
        }];
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &watching_tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert!(!ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleMediaPopup));

        // 3. When user switches to a different Firefox tab while audio still plays, media tile returns
        let other_tab_tasks = vec![TaskWindowInfo {
            title: "GitHub Pull Requests — Mozilla Firefox".into(),
            focused: true,
            floating: false,
            always_on_top: false,
            minimized: false,
            maximized: false,
            is_terminal: false,
            minimal_view: false,
            app_id: "firefox".into(),
            icon_name: String::new(),
            ..Default::default()
        }];
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &other_tab_tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleMediaPopup));

        // 4. Hovering a compact tray icon eases tile_hover_anim > 0 and widens the pill smoothly
        let wifi_rest = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleNetworkPopup)
            .expect("wifi hit at rest")
            .rect;
        assert!(wifi_rest.size.w <= 40, "expected compact icon-only pill at rest, got {}", wifi_rest.size.w);
        assert!(ui.update_hover(((wifi_rest.loc.x + 8) as f64, (wifi_rest.loc.y + 8) as f64).into()));
        for _ in 0..8 {
            ui.step_tile_animations(0.016, &cfg);
        }
        assert!(ui.is_animating());
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &other_tab_tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let wifi_expanded = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleNetworkPopup)
            .expect("wifi hit when hovering")
            .rect;
        assert!(wifi_expanded.size.w > wifi_rest.size.w);

        // 5. Dynamic Classic Anti-Burn-In drops floating panel margins to full 0..1920 edge-to-edge width
        cfg.shelf_style = ShelfStyle::Floating;
        ui.dynamic_classic_active = false;
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &other_tab_tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert!(ui.panel_rect.size.w < geo.size.w);
        ui.dynamic_classic_active = true;
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &other_tab_tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert_eq!(ui.panel_rect.size.w, geo.size.w);
        assert_eq!(ui.panel_rect.loc.x, 0);
    }

    #[test]
    fn multi_monitor_spanned_and_filtered_panels_route_hits_and_ws_indices() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        cfg.multi_monitor_taskbar = crate::config::MultiMonitorTaskbarMode::SpannedAcross;
        cfg.taskbar_per_monitor_windows = true;
        let geo_left = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let geo_right = Rectangle::new((1920, 0).into(), (1920, 1080).into());
        let ws_counts = [2, 0, 0, 0, 0, 0, 0, 0, 0];
        let sys = SystemSnapshot::default();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let tasks = vec![
            TaskWindowInfo {
                title: "Left App".into(),
                focused: false,
                ws_index: 0,
                output_name: "DP-1".into(),
                ..Default::default()
            },
            TaskWindowInfo {
                title: "Right App".into(),
                focused: true,
                ws_index: 1,
                output_name: "DP-2".into(),
                ..Default::default()
            },
        ];

        ui.ensure_panel_inner(
            geo_left,
            "",
            PanelSpanRole::SpanLeft,
            1,
            &cfg,
            0,
            &ws_counts,
            &tasks[..1],
            2,
            &sys,
            &notifs,
            &updates,
            "14:30",
            "Thu 26 Nov",
        );
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleStartMenu));
        assert!(!ui.panel_hits.iter().any(|h| h.action == UiAction::TogglePowerMenu));
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::FocusWindow(0)));

        let mut cache_right = PanelSurfaceCache::default();
        ui.swap_extra_panel_fields(&mut cache_right);
        ui.ensure_panel_inner(
            geo_right,
            "1920@0",
            PanelSpanRole::SpanRight,
            21000,
            &cfg,
            0,
            &ws_counts,
            &tasks[1..],
            2,
            &sys,
            &notifs,
            &updates,
            "14:30",
            "Thu 26 Nov",
        );
        cache_right.visible = true;
        assert!(!ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleStartMenu));
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::TogglePowerMenu));
        assert!(
            ui.panel_hits.iter().any(|h| h.action == UiAction::FocusWindow(1)),
            "filtered right monitor tile must keep global workspace index 1"
        );
        ui.swap_extra_panel_fields(&mut cache_right);
        ui.extra_panels.insert("1920@0".into(), cache_right);

        // Right monitor hit test routes clicks cleanly without clobbering primary panel hits.
        let pwr_rect = ui.extra_panels["1920@0"]
            .hits
            .iter()
            .find(|h| h.action == UiAction::TogglePowerMenu)
            .expect("power button on right spanned panel")
            .rect;
        let act = ui.click_at(((pwr_rect.loc.x + 6) as f64, (pwr_rect.loc.y + 6) as f64).into(), false);
        assert_eq!(act, Some(UiAction::TogglePowerMenu));
        assert!(ui.panel_hit_at_panel_geo(((pwr_rect.loc.x + 6) as f64, (pwr_rect.loc.y + 6) as f64).into()).is_some());
    }

    #[test]
    fn compact_smart_app_tiles_animate_open_and_drag_reorder_routes_slots() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        cfg.taskbar_app_tile_style = TaskbarAppTileStyle::CompactSmart;
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let ws_counts = [2, 0, 0, 0, 0, 0, 0, 0, 0];
        let sys = SystemSnapshot::default();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let tasks = vec![
            TaskWindowInfo {
                title: "Discord".into(),
                focused: false,
                ws_index: 0,
                ..Default::default()
            },
            TaskWindowInfo {
                title: "Firefox".into(),
                focused: true,
                ws_index: 1,
                ..Default::default()
            },
        ];

        ui.app_focus_mask = vec![(0, false), (1, true)];
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &tasks, 2, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let slot0_rest = ui.app_tile_slots[0].1;
        let slot1_rest = ui.app_tile_slots[1].1;
        assert!(
            slot0_rest.size.w <= 42 && slot1_rest.size.w >= 112,
            "unfocused app must start compact (w={}) while focused is expanded (w={})",
            slot0_rest.size.w,
            slot1_rest.size.w
        );

        // Hovering compact unfocused app 0 animates it wider without disturbing tile order
        assert!(ui.update_hover(((slot0_rest.loc.x + 12) as f64, (slot0_rest.loc.y + 12) as f64).into()));
        for _ in 0..8 {
            ui.step_tile_animations(0.016, &cfg);
        }
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &tasks, 2, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert!(ui.app_tile_slots[0].1.size.w > slot0_rest.size.w);

        // Dragging tile 0 across center of tile 1 emits (0, 1) swap
        ui.begin_app_tile_press(0, ((slot0_rest.loc.x + 10) as f64, (slot0_rest.loc.y + 12) as f64).into());
        assert_eq!(ui.update_app_tile_drag(((slot0_rest.loc.x + 12) as f64, (slot0_rest.loc.y + 12) as f64).into()), None);
        let slot1_cur = ui.app_tile_slots[1].1;
        let swap = ui.update_app_tile_drag(((slot1_cur.loc.x + slot1_cur.size.w - 16) as f64, (slot1_cur.loc.y + 12) as f64).into());
        assert_eq!(swap, Some((0, 1)));
        assert_eq!(ui.finish_app_tile_press_or_drag(), None);
    }

    #[test]
    fn independent_all_uses_single_right_tray_isolates_hover_and_hides_paused_media() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        cfg.multi_monitor_taskbar = crate::config::MultiMonitorTaskbarMode::IndependentAll;
        cfg.taskbar_single_tray = true;
        let geo_left = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let geo_right = Rectangle::new((1920, 0).into(), (1920, 1080).into());
        let ws_counts = [1, 0, 0, 0, 0, 0, 0, 0, 0];
        let updates = UpdateStatus::default();
        let notifs = NotificationSnapshot::default();
        let mut sys = SystemSnapshot::default();
        // Paused player must NOT show media tile on panel
        sys.media_players.push(crate::system_ctrl::MediaPlayerInfo {
            bus_name: "org.mpris.MediaPlayer2.spotify".into(),
            identity: "Spotify".into(),
            playback_status: "Paused".into(),
            title: "Paused Track".into(),
            artist: "Artist".into(),
        });
        let tasks = vec![TaskWindowInfo {
            title: "Editor".into(),
            focused: false,
            ws_index: 0,
            ..Default::default()
        }];

        // 1. Secondary/left monitor gets AppsOnlyLeft (Apps+Workspaces+Windows, no tray)
        ui.ensure_panel_inner(
            geo_left,
            "",
            PanelSpanRole::AppsOnlyLeft,
            1,
            &cfg,
            0,
            &ws_counts,
            &tasks,
            1,
            &sys,
            &notifs,
            &updates,
            "14:30",
            "Thu 26 Nov",
        );
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleStartMenu));
        assert!(!ui.panel_hits.iter().any(|h| h.action == UiAction::TogglePowerMenu));
        assert!(!ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleNetworkPopup));

        // 2. Rightmost monitor gets Full (Apps + Tray + Clock + Power) and paused media stays hidden
        let mut cache_right = PanelSurfaceCache::default();
        ui.swap_extra_panel_fields(&mut cache_right);
        ui.ensure_panel_inner(
            geo_right,
            "1920@0",
            PanelSpanRole::Full,
            21000,
            &cfg,
            0,
            &ws_counts,
            &tasks,
            1,
            &sys,
            &notifs,
            &updates,
            "14:30",
            "Thu 26 Nov",
        );
        cache_right.visible = true;
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleStartMenu));
        assert!(ui.panel_hits.iter().any(|h| h.action == UiAction::TogglePowerMenu));
        assert!(!ui.panel_hits.iter().any(|h| h.action == UiAction::ToggleMediaPopup));
        let right_wifi_rect = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleNetworkPopup)
            .expect("wifi on rightmost monitor")
            .rect;
        ui.swap_extra_panel_fields(&mut cache_right);
        ui.extra_panels.insert("1920@0".into(), cache_right);

        // 3. With single_tray = false (duplicated full trays), hovering monitor 1 wifi NEVER expands monitor 2 wifi
        cfg.taskbar_single_tray = false;
        ui.ensure_panel(geo_left, &cfg, 0, &ws_counts, &tasks, 1, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let left_wifi_rest = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleNetworkPopup)
            .expect("wifi on left full panel")
            .rect;
        assert!(ui.update_hover(((left_wifi_rest.loc.x + 8) as f64, (left_wifi_rest.loc.y + 8) as f64).into()));
        for _ in 0..8 {
            ui.step_tile_animations(0.016, &cfg);
        }
        assert!(
            ui.tile_hover_anim.get("wifi").copied().unwrap_or(0.0) > 0.2,
            "hovered primary panel wifi anim should grow"
        );
        assert_eq!(
            ui.extra_panels["1920@0"]
                .tile_hover_anim
                .get("wifi")
                .copied()
                .unwrap_or(0.0),
            0.0,
            "non-hovered monitor panel must NOT mirror tile hover animation"
        );
        assert_eq!(right_wifi_rect.size.w, left_wifi_rest.size.w);
    }

    #[test]
    fn new_app_dot_renders_accent_badge_and_clears_when_start_menu_opens() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        cfg.accent_theme = "Emerald".to_string();
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let ws_counts = [0; 9];
        let sys = SystemSnapshot::default();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();

        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &[], 0, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let sig_before = ui.panel_signature.clone();

        ui.mark_apps_updated(&["brand-new.desktop".to_string()]);
        assert!(ui.has_new_apps_dot);
        assert!(ui.newly_installed_app_ids.contains("brand-new.desktop"));
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &[], 0, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert_ne!(ui.panel_signature, sig_before);
        let accent = cfg.accent_rgb();
        assert!(
            ui.panel_pixels
                .chunks_exact(4)
                .any(|px| px[0] == accent[0] && px[1] == accent[1] && px[2] == accent[2] && px[3] == 255),
            "expected selected accent badge dot rendered on Apps button"
        );

        ui.toggle_start_menu();
        assert!(!ui.has_new_apps_dot);
        assert!(ui.newly_installed_app_ids.contains("brand-new.desktop"));
        ui.close_popup();
        assert!(ui.newly_installed_app_ids.is_empty());
    }

    #[test]
    fn dynamic_width_floating_taskbar_adapts_centered_to_open_windows() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        cfg.shelf_style = ShelfStyle::Floating;
        cfg.taskbar_dynamic_width = true;
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let ws_counts = [3, 0, 0, 0, 0, 0, 0, 0, 0];
        let sys = SystemSnapshot::default();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();

        // 0 open windows -> slim centered floating dock
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &[], 0, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let w0 = ui.panel_rect.size.w;
        let x0 = ui.panel_rect.loc.x;
        assert!(w0 < 900 && w0 > 350, "expected compact empty dock width, got {w0}");
        assert!((x0 + w0 / 2 - 960).abs() <= 2, "expected centered dock at x={x0}, w={w0}");

        // Opening 3 windows sets wider target and smoothly animates panel wider while staying centered
        let three_tasks: Vec<TaskWindowInfo> = (0..3)
            .map(|i| TaskWindowInfo {
                title: format!("App Window {i}"),
                focused: i == 0,
                ws_index: i,
                ..Default::default()
            })
            .collect();
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &three_tasks, 3, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert!(ui.is_animating(), "changing window count should animate dynamic width");
        for _ in 0..24 {
            ui.step_tile_animations(0.016, &cfg);
        }
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &three_tasks, 3, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let w3 = ui.panel_rect.size.w;
        let x3 = ui.panel_rect.loc.x;
        assert!(w3 > w0 + 300 && w3 < 1892, "expected expanded window-matched width, got {w3}");
        assert!((x3 + w3 / 2 - 960).abs() <= 2, "expected centered 3-win dock at x={x3}, w={w3}");

        // Disabling dynamic width restores full-width floating bar
        cfg.taskbar_dynamic_width = false;
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &three_tasks, 3, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        assert_eq!(ui.panel_rect.size.w, 1920 - 28);
        assert_eq!(ui.panel_rect.loc.x, 14);
    }

    #[test]
    fn smooth_top_to_bottom_flip_and_fullscreen_shelf_transitions_progress_cleanly() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        cfg.animations_enabled = true;
        cfg.panel_position = PanelPosition::Top;

        // First settle at Top
        let (pos0, off0, a0) = ui.step_current_shelf_transitions(true, 0.016, &cfg);
        assert_eq!(pos0, PanelPosition::Top);
        assert_eq!(off0, 0);
        assert!((a0 - 1.0).abs() < 0.001);
        assert!(!ui.is_animating());

        // Switch target to Bottom -> phase 1 slides UP off Top edge before flipping to Bottom
        cfg.panel_position = PanelPosition::Bottom;
        let (pos_mid, off_mid, a_mid) = ui.step_current_shelf_transitions(true, 0.05, &cfg);
        assert_eq!(pos_mid, PanelPosition::Top);
        assert!(off_mid < 0 && a_mid < 1.0, "exiting Top edge must slide upward with reduced alpha");
        assert!(ui.is_animating());

        // Finish exit + enter on Bottom
        for _ in 0..30 {
            ui.step_current_shelf_transitions(true, 0.016, &cfg);
        }
        let (pos_done, off_done, a_done) = ui.step_current_shelf_transitions(true, 0.016, &cfg);
        assert_eq!(pos_done, PanelPosition::Bottom);
        assert_eq!(off_done, 0);
        assert!((a_done - 1.0).abs() < 0.001);
        assert!(!ui.is_animating());

        // Initialize scrim on desktop (no fullscreen), then enter fullscreen -> slides down and fades in
        assert_eq!(ui.step_fullscreen_scrim("DP-1", false, 0.016, &cfg), 0.0);
        let (fs_pos, fs_off, fs_alpha) = ui.step_current_shelf_transitions(false, 0.04, &cfg);
        assert_eq!(fs_pos, PanelPosition::Bottom);
        assert!(fs_off > 0 && fs_alpha < 1.0);
        let scrim_mid = ui.step_fullscreen_scrim("DP-1", true, 0.06, &cfg);
        assert!(scrim_mid > 0.05 && scrim_mid < 1.0);
        assert!(ui.is_animating());
    }

    #[test]
    fn chromeos_wifi_popup_lists_networks_prompts_password_and_connects() {
        let mut ui = ShellUi::new();
        let cfg = Config::default();
        let mut sys = SystemSnapshot::default();
        sys.wifi_enabled = true;
        sys.network_label = "HomeFiber-5G".to_string();
        sys.wifi_networks = vec![
            crate::system_ctrl::WifiNetwork {
                ssid: "HomeFiber-5G".into(),
                signal: 88,
                security: "WPA2".into(),
                in_use: true,
                saved: true,
            },
            crate::system_ctrl::WifiNetwork {
                ssid: "Office-Secure".into(),
                signal: 71,
                security: "WPA2".into(),
                in_use: false,
                saved: false,
            },
            crate::system_ctrl::WifiNetwork {
                ssid: "CafeGuest".into(),
                signal: 49,
                security: "Open".into(),
                in_use: false,
                saved: false,
            },
        ];
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let ws_counts = [0; 9];
        let updates = UpdateStatus::default();
        let notifs = NotificationSnapshot::default();

        ui.toggle_network_popup();
        ui.ensure_popup(geo, geo, &cfg, &ws_counts, &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ScanWifi));
        assert!(
            ui.popup_hits
                .iter()
                .any(|h| h.action == UiAction::DisconnectWifi("HomeFiber-5G".into()))
        );
        let office_rect = ui
            .popup_hits
            .iter()
            .find(|h| h.action == UiAction::SelectWifiNetwork("Office-Secure".into()))
            .expect("available network hit")
            .rect;
        assert_eq!(
            ui.click_at(((office_rect.loc.x + 12) as f64, (office_rect.loc.y + 12) as f64).into(), false),
            Some(UiAction::SelectWifiNetwork("Office-Secure".into()))
        );

        ui.wifi_password_target = Some("Office-Secure".into());
        ui.wifi_password_draft = "secret123".into();
        ui.ensure_popup(geo, geo, &cfg, &ws_counts, &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::SubmitWifiPassword));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::CancelWifiPassword));
    }

    #[test]
    fn audio_mixer_popup_omits_dsp_controls_refreshes_on_disconnect_and_updates_popup_renders() {
        let mut ui = ShellUi::new();
        let cfg = Config::default();
        let mut sys = SystemSnapshot::default();
        sys.dsp_active = true;
        sys.dsp_using_ladspa = true;
        sys.dsp_target_sink = Some("alsa_output.pci".into());
        sys.sinks.push(crate::system_ctrl::AudioDevice {
            index: 1,
            name: "alsa_output.pci".into(),
            description: "Studio DAC".into(),
            volume_pct: 72,
            muted: false,
            is_default: true,
            disabled: false,
            is_virtual_role: false,
        });
        sys.sinks.push(crate::system_ctrl::AudioDevice {
            index: 2,
            name: "bluez_output.AA_BB_CC_DD_EE_FF.1".into(),
            description: "Buds Pro".into(),
            volume_pct: 80,
            muted: false,
            is_default: false,
            disabled: false,
            is_virtual_role: false,
        });
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let ws_counts = [0; 9];
        let mut updates = UpdateStatus::default();
        updates.github_latest_tag = Some("v9.9.9".to_string());
        updates.github_release_url = Some("https://github.com/example/velox/releases/tag/v9.9.9".to_string());
        let notifs = NotificationSnapshot::default();

        ui.toggle_audio_mixer();
        ui.ensure_popup(geo, geo, &cfg, &ws_counts, &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        let sig_before = ui.popup_signature.clone();

        // Quick Panel must keep audiophile tuning strictly inside velox-settings.
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::LaunchAudioStudioSettings));
        assert!(ui.popup_hits.iter().all(|h| matches!(
            h.action,
            UiAction::LaunchAudioStudioSettings
                | UiAction::ClosePopup
                | UiAction::ToggleSinkMute(_)
                | UiAction::ToggleSourceMute(_)
                | UiAction::SetDefaultSink(_)
                | UiAction::SetDefaultSource(_)
                | UiAction::CycleRoleRouting { .. }
                | UiAction::CycleInputRoleRouting { .. }
                | UiAction::StartSliderDrag {
                    target: SliderTarget::MasterSink { .. }
                        | SliderTarget::MasterSource { .. }
                        | SliderTarget::Brightness,
                    ..
                }
        )));
        // Anti-clipping locks master slider range to 0..=100 by default
        assert!(ui.popup_hits.iter().any(|h| matches!(
            h.action,
            UiAction::StartSliderDrag {
                target: SliderTarget::MasterSink { .. },
                min: 0,
                max: 100,
                ..
            }
        )));

        // Disconnecting an audio sink must immediately change popup signature so the UI refreshes.
        sys.sinks.pop();
        ui.ensure_popup(geo, geo, &cfg, &ws_counts, &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert_ne!(sig_before, ui.popup_signature);

        // GitHub Update Available modal exposes Download & Install / Just Download / Not Now.
        ui.active_popup = ActivePopup::UpdateAvailable;
        ui.ensure_popup(geo, geo, &cfg, &ws_counts, &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::UpdateDownloadInstall));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::UpdateDownloadOnly));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::UpdateNotNow));
    }

    #[test]
    fn centered_app_tiles_stay_at_display_center_with_asymmetric_trays_and_multi_monitor() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        assert_eq!(cfg.taskbar_app_alignment, TaskbarAppAlignment::Center);
        cfg.shelf_style = ShelfStyle::Full;
        cfg.taskbar_dynamic_width = false;

        let geo_left = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let geo_right = Rectangle::new((1920, 0).into(), (1920, 1080).into());
        let ws_counts = [2, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut sys = SystemSnapshot::default();
        sys.wifi_enabled = true;
        sys.network_label = "UltraFast-5GHz-Home".to_string();
        sys.bluetooth_on = true;
        sys.bluetooth_connected_device = "WH-1000XM5".to_string();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let tasks = vec![
            TaskWindowInfo {
                title: "Firefox".into(),
                focused: true,
                ws_index: 0,
                ..Default::default()
            },
            TaskWindowInfo {
                title: "Discord".into(),
                focused: false,
                ws_index: 1,
                ..Default::default()
            },
        ];

        ui.ensure_panel(geo_left, &cfg, 0, &ws_counts, &tasks, 2, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let app0 = ui.app_tile_slots[0].1;
        let app1 = ui.app_tile_slots[1].1;
        let group_mid = (app0.loc.x + app1.loc.x + app1.size.w) / 2;
        assert!(
            (group_mid - 960).abs() <= 2,
            "expected centered app tiles around display center 960, got {group_mid}"
        );

        // Hovering a right quick tile (Wi-Fi) must NOT nudge centered app tiles off center
        let wifi_r = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleNetworkPopup)
            .unwrap()
            .rect;
        ui.update_hover(((wifi_r.loc.x + 6) as f64, (wifi_r.loc.y + 6) as f64).into());
        for _ in 0..8 {
            ui.step_tile_animations(0.016, &cfg);
        }
        ui.ensure_panel(geo_left, &cfg, 0, &ws_counts, &tasks, 2, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let app0_after = ui.app_tile_slots[0].1;
        let app1_after = ui.app_tile_slots[1].1;
        let group_mid_after = (app0_after.loc.x + app1_after.loc.x + app1_after.size.w) / 2;
        assert!((group_mid_after - 960).abs() <= 2);

        // Left-only tray panel and Right-only tray panel each center app tiles at their own monitor mid
        ui.ensure_panel_inner(geo_left, "l", PanelSpanRole::AppsOnlyLeft, 20000, &cfg, 0, &ws_counts, &tasks, 2, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let l_mid = (ui.app_tile_slots[0].1.loc.x + ui.app_tile_slots[1].1.loc.x + ui.app_tile_slots[1].1.size.w) / 2;
        assert!((l_mid - 960).abs() <= 2, "AppsOnlyLeft display center got {l_mid}");

        ui.ensure_panel_inner(geo_right, "r", PanelSpanRole::SpanRight, 21000, &cfg, 0, &ws_counts, &tasks, 2, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let r_mid = (ui.app_tile_slots[0].1.loc.x + ui.app_tile_slots[1].1.loc.x + ui.app_tile_slots[1].1.size.w) / 2;
        assert!((r_mid - 2880).abs() <= 2, "SpanRight display center got {r_mid}");

        // Floating dynamic-width dock ALSO keeps app window tiles dead center on 960
        cfg.shelf_style = ShelfStyle::Floating;
        cfg.taskbar_dynamic_width = true;
        cfg.animations_enabled = false;
        ui.ensure_panel(geo_left, &cfg, 0, &ws_counts, &tasks, 2, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let float_mid = (ui.app_tile_slots[0].1.loc.x + ui.app_tile_slots[1].1.loc.x + ui.app_tile_slots[1].1.size.w) / 2;
        assert!((float_mid - 960).abs() <= 2, "Floating dynamic-width display center got {float_mid}");
    }

    #[test]
    fn bluetooth_popup_and_quick_settings_expose_devices_scan_connect_and_disconnect() {
        let mut ui = ShellUi::new();
        let cfg = Config::default();
        let mut sys = SystemSnapshot::default();
        sys.bluetooth_on = true;
        sys.bluetooth_connected_device = "WH-1000XM5".into();
        sys.bt_devices = vec![
            crate::system_ctrl::BluetoothDevice {
                mac: "AA:BB:CC:DD:EE:01".into(),
                name: "WH-1000XM5".into(),
                paired: true,
                connected: true,
                has_audio: true,
                has_mic: true,
                rssi: Some(-46),
                battery_pct: Some(82),
                battery_parts: vec![
                    crate::system_ctrl::BluetoothBatteryPart {
                        label: "Left".into(),
                        pct: 82,
                        charging: false,
                    },
                    crate::system_ctrl::BluetoothBatteryPart {
                        label: "Right".into(),
                        pct: 88,
                        charging: false,
                    },
                    crate::system_ctrl::BluetoothBatteryPart {
                        label: "Case".into(),
                        pct: 60,
                        charging: true,
                    },
                ],
                battery_status: "Charging".into(),
            },
            crate::system_ctrl::BluetoothDevice {
                mac: "AA:BB:CC:DD:EE:02".into(),
                name: "Keychron K8".into(),
                paired: true,
                connected: false,
                has_audio: false,
                has_mic: false,
                rssi: Some(-62),
                ..Default::default()
            },
        ];
        sys.bt_audio_devices.push(crate::system_ctrl::BluetoothAudioDevice {
            mac: "AA:BB:CC:DD:EE:01".into(),
            name: "WH-1000XM5".into(),
            has_audio: true,
            has_mic: true,
            active_profile: "a2dp-sink-aac".into(),
            active_mode: "audio_only".into(),
            active_codec_label: "AAC".into(),
            available_codecs: vec![
                crate::system_ctrl::BluetoothCodecOption {
                    profile_id: "a2dp-sink-ldac".into(),
                    label: "LDAC".into(),
                    quality_tier: "Hi-Res · up to 990 kbps".into(),
                    is_hfp: false,
                    active: false,
                },
                crate::system_ctrl::BluetoothCodecOption {
                    profile_id: "a2dp-sink-aac".into(),
                    label: "AAC".into(),
                    quality_tier: "Balanced · 256 kbps".into(),
                    is_hfp: false,
                    active: true,
                },
                crate::system_ctrl::BluetoothCodecOption {
                    profile_id: "headset-head-unit-msbc".into(),
                    label: "mSBC".into(),
                    quality_tier: "HD Voice + Mic · 16 kHz".into(),
                    is_hfp: true,
                    active: false,
                },
            ],
            ..Default::default()
        });
        sys.bt_pairing_prompt = Some(crate::system_ctrl::BtPairingPrompt {
            id: 7,
            mac: "AA:BB:CC:DD:EE:02".into(),
            device_name: "Keychron K8".into(),
            kind: crate::system_ctrl::BtPairingPromptKind::ConfirmPasskey("654321".into()),
        });
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        let ws_counts = [0; 9];
        let updates = UpdateStatus::default();
        let notifs = NotificationSnapshot::default();

        ui.toggle_bluetooth_popup();
        ui.ensure_popup(geo, geo, &cfg, &ws_counts, &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleBluetooth));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ScanBluetooth));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::RefreshSystem));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::DisconnectBluetooth("AA:BB:CC:DD:EE:01".into())));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ConnectBluetooth("AA:BB:CC:DD:EE:02".into())));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ForgetBluetooth("AA:BB:CC:DD:EE:02".into())));

        // Clicking an inactive codec opens an impact confirmation prompt with Continue & Cancel actions.
        let ldac_prompt = ui
            .popup_hits
            .iter()
            .find_map(|h| match &h.action {
                UiAction::PromptBluetoothCodecSwitch(p) if p.target_codec_label == "LDAC" => {
                    Some(p.clone())
                }
                _ => None,
            })
            .expect("LDAC codec chip prompt action");
        assert!(ldac_prompt.impact_lines.iter().any(|l| l.contains("LDAC")));
        ui.bt_codec_prompt = Some(ldac_prompt);
        ui.ensure_popup(geo, geo, &cfg, &ws_counts, &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ConfirmBluetoothCodecSwitch));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::CancelBluetoothCodecSwitch));
        ui.bt_codec_prompt = None;
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::RespondBluetoothPairing {
            prompt_id: 7,
            accepted: true,
            input: None,
        }));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::RespondBluetoothPairing {
            prompt_id: 7,
            accepted: false,
            input: None,
        }));

        ui.open_popup(ActivePopup::QuickSettings);
        ui.ensure_popup(geo, geo, &cfg, &ws_counts, &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ScanBluetooth));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleBluetoothPopup));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ConnectBluetooth("AA:BB:CC:DD:EE:02".into())));
    }

    #[test]
    fn extra_workspace_tile_expands_close_button_on_hover_and_keeps_compact_hits_stable() {
        let mut ui = ShellUi::new();
        let mut cfg = Config::default();
        cfg.taskbar_app_tile_style = TaskbarAppTileStyle::CompactSmart;
        cfg.initial_visible_workspaces = 5;
        ui.visible_workspace_count = 6; // e.g. user opened Desktop 6 via '+'

        let geo = Rectangle::new((0, 0).into(), (1366, 768).into());
        let ws_counts = [4, 0, 0, 0, 0, 0, 0, 0, 0];
        let sys = SystemSnapshot::default();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let tasks: Vec<TaskWindowInfo> = (0..16)
            .map(|i| TaskWindowInfo {
                title: format!("App {i}"),
                focused: i == 3,
                ws_index: i,
                ..Default::default()
            })
            .collect();

        ui.app_focus_mask = tasks.iter().map(|t| (t.ws_index, t.focused)).collect();
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &tasks, 16, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");

        // All 16 app tiles must remain visible (never truncated off-screen on compression)
        let focus_hits_before: Vec<_> = ui
            .panel_hits
            .iter()
            .filter(|h| matches!(h.action, UiAction::FocusWindow(_)))
            .collect();
        assert_eq!(focus_hits_before.len(), 16);
        let net_id_before = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleNetworkPopup)
            .expect("wifi hit before")
            .id;

        // No CloseWorkspace(5) visible before hovering desktop 6
        assert!(!ui.panel_hits.iter().any(|h| h.action == UiAction::CloseWorkspace(5)));
        let ws6_rect = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::SwitchWorkspace(5))
            .expect("desktop 6 tile")
            .rect;

        // Hover desktop 6 -> expands dynamically and reveals CloseWorkspace(5)
        assert!(ui.update_hover(((ws6_rect.loc.x + 8) as f64, (ws6_rect.loc.y + 8) as f64).into()));
        for _ in 0..10 {
            ui.step_tile_animations(0.016, &cfg);
        }
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &tasks, 16, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let close_ws6 = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::CloseWorkspace(5))
            .expect("close x button next to desktop 6")
            .rect;
        assert!(ui.update_hover(((close_ws6.loc.x + 6) as f64, (close_ws6.loc.y + 8) as f64).into()));
        for _ in 0..4 {
            ui.step_tile_animations(0.016, &cfg);
        }
        assert!(ui.tile_hover_anim.get("ws_5").copied().unwrap_or(0.0) > 0.5);

        // Hover app tile 0 until expanded (>= 112px) and confirm downstream tray hit ID stays invariant
        let app0 = ui.app_tile_slots[0].1;
        assert!(ui.update_hover(((app0.loc.x + 8) as f64, (app0.loc.y + 8) as f64).into()));
        for _ in 0..16 {
            ui.step_tile_animations(0.016, &cfg);
        }
        ui.ensure_panel(geo, &cfg, 0, &ws_counts, &tasks, 16, &sys, &notifs, &updates, "14:30", "Thu 26 Nov");
        let focus_hits_after = ui
            .panel_hits
            .iter()
            .filter(|h| matches!(h.action, UiAction::FocusWindow(_)))
            .count();
        assert_eq!(focus_hits_after, 16);
        let net_id_after = ui
            .panel_hits
            .iter()
            .find(|h| h.action == UiAction::ToggleNetworkPopup)
            .expect("wifi hit after")
            .id;
        assert_eq!(net_id_before, net_id_after, "app hover expansion must not shift tray hit IDs");
    }

    #[test]
    fn unresponsive_app_popup_renders_centered_wait_and_kill_actions() {
        let mut ui = ShellUi::new();
        let cfg = Config::default();
        let sys = SystemSnapshot::default();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());
        ui.unresponsive_app = Some(UnresponsiveAppInfo {
            win_id: 42,
            pid: Some(12345),
            title: "Hung Game".into(),
            app_id: "steam_app_1234".into(),
            output_name: "DP-1".into(),
            frozen_secs: 37,
            is_fullscreen_game: true,
        });
        ui.open_popup(ActivePopup::UnresponsiveApp);
        ui.ensure_popup(geo, geo, &cfg, &[1, 0, 0, 0, 0, 0, 0, 0, 0], &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::WaitUnresponsiveApp));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::KillUnresponsiveApp));
        let cx = ui.popup_rect.loc.x + ui.popup_rect.size.w / 2;
        let cy = ui.popup_rect.loc.y + ui.popup_rect.size.h / 2;
        assert!((cx - 960).abs() <= 4 && (cy - 540).abs() <= 4);
    }

    #[test]
    fn brightness_and_quick_settings_expose_oled_dynamic_and_va_guard_controls() {
        let mut ui = ShellUi::new();
        let cfg = Config::default();
        let sys = SystemSnapshot::default();
        let notifs = NotificationSnapshot::default();
        let updates = UpdateStatus::default();
        let geo = Rectangle::new((0, 0).into(), (1920, 1080).into());

        ui.open_popup(ActivePopup::Brightness);
        ui.ensure_popup(geo, geo, &cfg, &[1; 9], &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::CycleDynamicBrightnessMode));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleVaBurnInGuard));

        ui.open_popup(ActivePopup::QuickSettings);
        ui.ensure_popup(geo, geo, &cfg, &[1; 9], &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::CycleDynamicBrightnessMode));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleVaBurnInGuard));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleDynamicBacklightSync));

        ui.open_popup(ActivePopup::ControlCenter);
        ui.settings_tab = SettingsTab::DisplayPower;
        ui.ensure_popup(geo, geo, &cfg, &[1; 9], &[], &[], &[], &sys, &notifs, &updates, "14:30:00");
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::CycleDynamicBrightnessMode));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleVaBurnInGuard));
        assert!(ui.popup_hits.iter().any(|h| h.action == UiAction::ToggleDynamicBacklightSync));
    }
}

fn is_media_player_window_visible(
    player: &crate::system_ctrl::MediaPlayerInfo,
    tasks: &[TaskWindowInfo],
) -> bool {
    let has_covering_max = tasks.iter().any(|t| !t.minimized && t.maximized);
    let id_low = player.identity.trim().to_ascii_lowercase();
    let bus_short = player
        .bus_name
        .strip_prefix("org.mpris.MediaPlayer2.")
        .unwrap_or(&player.bus_name)
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let title_low = player.title.trim().to_ascii_lowercase();
    let is_browser_source = ["firefox", "chrom", "brave", "vivaldi", "opera", "edge", "zen", "librewolf", "floorp"]
        .iter()
        .any(|b| id_low.contains(b) || bus_short.contains(b));

    for t in tasks {
        if t.minimized {
            continue;
        }
        if has_covering_max && !t.focused && !t.always_on_top {
            continue;
        }
        let win_title = t.title.to_ascii_lowercase();
        let win_app = t.app_id.to_ascii_lowercase();
        let matches_identity =
            !id_low.is_empty() && (win_app.contains(&id_low) || win_title.contains(&id_low));
        let matches_bus =
            !bus_short.is_empty() && (win_app.contains(&bus_short) || win_title.contains(&bus_short));
        let matches_title = title_low.len() >= 3 && win_title.contains(&title_low);
        if is_browser_source && title_low.len() >= 3 {
            if matches_title && (matches_identity || matches_bus || t.focused) {
                return true;
            }
        } else if matches_identity || matches_bus || matches_title {
            return true;
        }
    }
    false
}

fn advice_for_tasks(
    tasks: &[TaskWindowInfo],
    monitor_width: i32,
    current_mode: LayoutMode,
) -> LayoutAdvice {
    let summaries: Vec<WindowTelemetrySummary> = tasks
        .iter()
        .map(|t| WindowTelemetrySummary {
            app_id: t.app_id.clone(),
            title: t.title.clone(),
            is_terminal: t.is_terminal,
            is_comms: crate::system_ctrl::classify_auto_comms_stream(
                &t.app_id, &t.app_id, &t.title, "",
            ),
            is_game: false,
            floating: t.floating,
            snapped: false,
            maximized: t.maximized,
            fullscreen: false,
            minimized: t.minimized,
            output_name: String::new(),
        })
        .collect();
    recommend_layout_mode(&summaries, monitor_width, current_mode)
}

fn blit_rgba_icon(
    dst: &mut [u8],
    dst_w: i32,
    dst_h: i32,
    x: i32,
    y: i32,
    icon_w: i32,
    icon_h: i32,
    icon_rgba: &[u8],
) {
    if icon_rgba.len() < (icon_w * icon_h * 4) as usize {
        return;
    }
    for iy in 0..icon_h {
        let dy = y + iy;
        if dy < 0 || dy >= dst_h {
            continue;
        }
        for ix in 0..icon_w {
            let dx = x + ix;
            if dx < 0 || dx >= dst_w {
                continue;
            }
            let s_idx = ((iy * icon_w + ix) * 4) as usize;
            let sa = icon_rgba[s_idx + 3] as u32;
            if sa == 0 {
                continue;
            }
            let d_idx = ((dy * dst_w + dx) * 4) as usize;
            let inv = 255 - sa;
            dst[d_idx] = ((icon_rgba[s_idx] as u32 * sa + dst[d_idx] as u32 * inv) / 255) as u8;
            dst[d_idx + 1] =
                ((icon_rgba[s_idx + 1] as u32 * sa + dst[d_idx + 1] as u32 * inv) / 255) as u8;
            dst[d_idx + 2] =
                ((icon_rgba[s_idx + 2] as u32 * sa + dst[d_idx + 2] as u32 * inv) / 255) as u8;
            dst[d_idx + 3] = dst[d_idx + 3].max(sa as u8);
        }
    }
}
