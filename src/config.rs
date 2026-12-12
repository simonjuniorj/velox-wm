use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

pub use crate::dynamic_display::DynamicBrightnessMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanelPosition {
    Top,
    Bottom,
}

impl PanelPosition {
    pub fn toggle(self) -> Self {
        match self {
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Bottom => "Bottom",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShelfStyle {
    Floating,
    Full,
}

impl ShelfStyle {
    pub fn toggle(self) -> Self {
        match self {
            Self::Floating => Self::Full,
            Self::Full => Self::Floating,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Floating => "ChromeOS Pill",
            Self::Full => "Full Width",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutMode {
    MasterStack,
    Columns,
    Grid,
    ThreeColumn,
    Monocle,
    Floating,
}

impl LayoutMode {
    pub const ALL: [LayoutMode; 6] = [
        Self::MasterStack,
        Self::Columns,
        Self::Grid,
        Self::ThreeColumn,
        Self::Monocle,
        Self::Floating,
    ];

    pub fn cycle(self) -> Self {
        match self {
            Self::MasterStack => Self::Columns,
            Self::Columns => Self::Grid,
            Self::Grid => Self::ThreeColumn,
            Self::ThreeColumn => Self::Monocle,
            Self::Monocle => Self::Floating,
            Self::Floating => Self::MasterStack,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MasterStack => "Master-Stack",
            Self::Columns => "Columns",
            Self::Grid => "Smart Grid",
            Self::ThreeColumn => "Focus Center",
            Self::Monocle => "Focus Stack",
            Self::Floating => "Floating",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::MasterStack => "Tile",
            Self::Columns => "Cols",
            Self::Grid => "Grid",
            Self::ThreeColumn => "3-Col",
            Self::Monocle => "Stack",
            Self::Floating => "Float",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::MasterStack => "Main window + vertical stack for 2–3 tasks",
            Self::Columns => "Equal vertical strips for side-by-side compare",
            Self::Grid => "Balanced quadrant grid for 3–6+ open apps",
            Self::ThreeColumn => "Wide focal app in center with side columns",
            Self::Monocle => "Full usable area focus stack (Alt+Tab to flip)",
            Self::Floating => "Free placement + corner & edge snap zones",
        }
    }
}

pub const ACCENT_PRESETS: &[(&str, [u8; 3])] = &[
    ("Cobalt", [66, 135, 245]),
    ("Violet", [147, 94, 247]),
    ("Emerald", [36, 198, 138]),
    ("Cyan", [38, 198, 218]),
    ("Amber", [245, 166, 35]),
    ("Crimson", [235, 77, 107]),
    ("Rose", [244, 114, 182]),
    ("Mint", [52, 211, 153]),
];

pub const WALLPAPER_PRESETS: &[&str] =
    &["Aurora", "Nebula", "Ocean", "Emerald", "Sunset", "Carbon"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VrrMode {
    Auto,
    AlwaysOn,
    Off,
}

impl Default for VrrMode {
    fn default() -> Self {
        Self::Auto
    }
}

impl VrrMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Auto => Self::AlwaysOn,
            Self::AlwaysOn => Self::Off,
            Self::Off => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Video / Idle)",
            Self::AlwaysOn => "Always On",
            Self::Off => "Off",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Auto => "VRR Auto",
            Self::AlwaysOn => "VRR On",
            Self::Off => "VRR Off",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplaySleepMode {
    BlackScreen,
    DpmsSleep,
}

impl Default for DisplaySleepMode {
    fn default() -> Self {
        Self::DpmsSleep
    }
}

impl DisplaySleepMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::BlackScreen => Self::DpmsSleep,
            Self::DpmsSleep => Self::BlackScreen,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::DpmsSleep => "Display Sleep (DPMS)",
            Self::BlackScreen => "Black Screen Curtain",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::DpmsSleep => "DPMS Sleep",
            Self::BlackScreen => "Black Out",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskbarAppAlignment {
    Left,
    Center,
    Right,
}

impl Default for TaskbarAppAlignment {
    fn default() -> Self {
        Self::Center
    }
}

impl TaskbarAppAlignment {
    pub fn cycle(self) -> Self {
        match self {
            Self::Left => Self::Center,
            Self::Center => Self::Right,
            Self::Right => Self::Left,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left Aligned",
            Self::Center => "Centered",
            Self::Right => "Right Aligned",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Center => "Center",
            Self::Right => "Right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskbarExpansionMode {
    DynamicInline,
    AnchoredPopover,
}

impl Default for TaskbarExpansionMode {
    fn default() -> Self {
        Self::DynamicInline
    }
}

impl TaskbarExpansionMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::DynamicInline => Self::AnchoredPopover,
            Self::AnchoredPopover => Self::DynamicInline,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::DynamicInline => "Dynamic Inline Bar + Popover",
            Self::AnchoredPopover => "Compact Anchored Popover",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MultiMonitorTaskbarMode {
    PrimaryOnly,
    IndependentAll,
    SpannedAcross,
}

impl Default for MultiMonitorTaskbarMode {
    fn default() -> Self {
        Self::PrimaryOnly
    }
}

impl MultiMonitorTaskbarMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::PrimaryOnly => Self::IndependentAll,
            Self::IndependentAll => Self::SpannedAcross,
            Self::SpannedAcross => Self::PrimaryOnly,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PrimaryOnly => "Primary Monitor Only",
            Self::IndependentAll => "Same Full Bar on Every Monitor",
            Self::SpannedAcross => "Span Across Monitors (Apps L / Tray R)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::PrimaryOnly => "Primary",
            Self::IndependentAll => "All Bars",
            Self::SpannedAcross => "Spanned",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskbarAppTileStyle {
    Expanded,
    CompactSmart,
}

impl Default for TaskbarAppTileStyle {
    fn default() -> Self {
        Self::Expanded
    }
}

impl TaskbarAppTileStyle {
    pub fn toggle(self) -> Self {
        match self {
            Self::Expanded => Self::CompactSmart,
            Self::CompactSmart => Self::Expanded,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Expanded => "Expanded App Titles + Close",
            Self::CompactSmart => "Compact Icons (Expand Hover / Focused)",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowTelemetrySummary {
    pub app_id: String,
    pub title: String,
    pub is_terminal: bool,
    pub is_comms: bool,
    pub is_game: bool,
    pub floating: bool,
    pub snapped: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub minimized: bool,
    pub output_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutAdvice {
    pub recommended_mode: LayoutMode,
    pub alternate_mode: LayoutMode,
    pub reason: String,
    pub summary: String,
}

impl Default for LayoutAdvice {
    fn default() -> Self {
        Self {
            recommended_mode: LayoutMode::MasterStack,
            alternate_mode: LayoutMode::Columns,
            reason: "Clean balanced workspace ready for incoming apps.".to_string(),
            summary: "0 open windows".to_string(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceTelemetry {
    pub active_workspace: usize,
    pub monitor_count: usize,
    pub focused_output: String,
    pub focused_output_width: i32,
    pub current_layout: LayoutMode,
    pub windows: Vec<WindowTelemetrySummary>,
    pub advice: LayoutAdvice,
}

impl Default for LayoutMode {
    fn default() -> Self {
        Self::MasterStack
    }
}

fn telemetry_load<T: serde::de::DeserializeOwned + Default>(path: Option<PathBuf>) -> T {
    let Some(path) = path else {
        return T::default();
    };
    let Some(raw) = crate::updates::read_private_file_to_string(&path, false) else {
        return T::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn telemetry_save<T: Serialize>(value: &T, path: Option<PathBuf>) -> bool {
    let Some(path) = path else {
        return false;
    };
    let Ok(json) = serde_json::to_string(value) else {
        return false;
    };
    crate::updates::write_private_file_atomic(&path, json.as_bytes()).is_ok()
}

impl WorkspaceTelemetry {
    pub fn path() -> Option<PathBuf> {
        Some(crate::updates::private_runtime_dir().join("velox-workspace.json"))
    }

    pub fn modified_nanos() -> u128 {
        Self::path()
            .map(|p| crate::updates::private_file_modified_nanos(&p))
            .unwrap_or(0)
    }

    pub fn load() -> Self {
        telemetry_load(Self::path())
    }

    pub fn save(&self) -> bool {
        telemetry_save(self, Self::path())
    }
}

/// Recommends the best multitasking `LayoutMode` for the currently open visible windows on one monitor.
pub fn recommend_layout_mode(
    windows: &[WindowTelemetrySummary],
    monitor_width: i32,
    current_mode: LayoutMode,
) -> LayoutAdvice {
    let visible: Vec<&WindowTelemetrySummary> = windows.iter().filter(|w| !w.minimized).collect();
    let count = visible.len();
    let terms = visible.iter().filter(|w| w.is_terminal).count();
    let comms = visible.iter().filter(|w| w.is_comms).count();
    let games = visible.iter().filter(|w| w.is_game || w.fullscreen).count();
    let manual = visible.iter().filter(|w| w.floating || w.snapped).count();
    let summary = format!(
        "{count} visible ({terms} terminal · {comms} comms · {manual} snapped/float)"
    );

    if games > 0 && count <= 2 {
        return LayoutAdvice {
            recommended_mode: LayoutMode::Floating,
            alternate_mode: LayoutMode::MasterStack,
            reason: "Game or fullscreen app active — Floating avoids re-tiling your viewport."
                .to_string(),
            summary,
        };
    }
    if count <= 1 {
        let (rec, alt, reason) = if manual > 0 {
            (
                LayoutMode::Floating,
                LayoutMode::MasterStack,
                "Single floating window open — Floating lets you snap freely to any half/corner.",
            )
        } else {
            (
                LayoutMode::MasterStack,
                LayoutMode::Columns,
                "1 window open — Master-Stack keeps full screen ready and splits automatically for the next app.",
            )
        };
        return LayoutAdvice {
            recommended_mode: rec,
            alternate_mode: alt,
            reason: reason.to_string(),
            summary,
        };
    }
    if manual >= 2 {
        let (rec, alt, reason) = if count >= 4 {
            (
                LayoutMode::Grid,
                LayoutMode::Floating,
                "Multiple aligned windows detected — Smart Grid locks them neatly with even gaps, or stay Floating.",
            )
        } else {
            (
                LayoutMode::Floating,
                LayoutMode::Grid,
                "Custom corner/edge alignment active — keep Floating to preserve spots, or Grid to equalize.",
            )
        };
        return LayoutAdvice {
            recommended_mode: rec,
            alternate_mode: alt,
            reason: reason.to_string(),
            summary,
        };
    }
    if count == 2 {
        let (rec, alt, reason) = if comms > 0 || terms > 0 {
            (
                LayoutMode::Columns,
                LayoutMode::MasterStack,
                "2 apps open (work + chat/terminal) — Columns gives both crisp side-by-side width.",
            )
        } else {
            (
                LayoutMode::MasterStack,
                LayoutMode::Columns,
                "2 active apps — Master-Stack emphasizes your main focus pane cleanly.",
            )
        };
        return LayoutAdvice {
            recommended_mode: rec,
            alternate_mode: alt,
            reason: reason.to_string(),
            summary,
        };
    }
    if count == 3 {
        if monitor_width >= 1800 {
            return LayoutAdvice {
                recommended_mode: LayoutMode::ThreeColumn,
                alternate_mode: LayoutMode::MasterStack,
                reason: "3 apps on wide monitor — Focus Center keeps primary app wide with chat/terminal flanking.".to_string(),
                summary,
            };
        }
        return LayoutAdvice {
            recommended_mode: LayoutMode::MasterStack,
            alternate_mode: LayoutMode::Grid,
            reason: "3 open apps — Master-Stack gives 1 focal pane + 2 stacked utilities."
                .to_string(),
            summary,
        };
    }

    let rec = if current_mode == LayoutMode::Monocle {
        LayoutMode::Monocle
    } else {
        LayoutMode::Grid
    };
    LayoutAdvice {
        recommended_mode: rec,
        alternate_mode: if rec == LayoutMode::Grid {
            LayoutMode::ThreeColumn
        } else {
            LayoutMode::Grid
        },
        reason: format!(
            "{count} apps open — Smart Grid keeps every tile readable without shrinking into slivers."
        ),
        summary,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResolutionModes {
    pub width: i32,
    pub height: i32,
    pub hz: Vec<u32>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorConfig {
    pub name: String,
    pub width: i32,
    pub height: i32,
    pub refresh_hz: u32,
    pub scale: f32,
    pub vrr_mode: Option<VrrMode>,
    pub primary: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputTelemetry {
    pub name: String,
    pub width: i32,
    pub height: i32,
    pub current_hz: u32,
    pub preferred_hz: u32,
    pub available_hz: Vec<u32>,
    pub resolution_modes: Vec<ResolutionModes>,
    pub scale_x100: u32,
    pub primary: bool,
    pub vrr_capable: bool,
    pub vrr_requires_modeset: bool,
    pub vrr_enabled: bool,
    pub battery_saver_state: String,
    pub active_pacing_hz: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayTelemetry {
    pub outputs: Vec<OutputTelemetry>,
    pub detected_video_fps: u32,
    pub dynamic_brightness_active: bool,
    pub dynamic_brightness_mode_label: String,
    pub dynamic_scene_apl_pct: u8,
    pub dynamic_gain_pct: u8,
    pub dynamic_power_saved_pct: u8,
    pub effective_backlight_pct: u8,
    pub idle_dim_stage_label: String,
    pub low_latency_active: bool,
    pub mouse_devices: Vec<String>,
    pub mouse_polling_hz: u32,
    pub mouse_jumps_blocked: u64,
    pub mouse_accel_disabled: bool,
    pub mouse_raw_input_active: bool,
    pub mouse_battery_pct: Option<u8>,
    pub mouse_battery_charging: bool,
    pub mouse_battery_model: String,
}

impl DisplayTelemetry {
    pub fn path() -> Option<PathBuf> {
        Some(crate::updates::private_runtime_dir().join("velox-display.json"))
    }

    pub fn save(&self) -> bool {
        telemetry_save(self, Self::path())
    }

    pub fn modified_nanos() -> u128 {
        Self::path()
            .map(|p| crate::updates::private_file_modified_nanos(&p))
            .unwrap_or(0)
    }

    pub fn load() -> Self {
        telemetry_load(Self::path())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefreshPlan {
    pub effective_pace_hz: u32,
    pub target_kms_hz: u32,
    pub use_vrr: bool,
    pub label: String,
}

#[allow(clippy::too_many_arguments)]
pub fn compute_effective_refresh_plan(
    base_cap_hz: u32,
    monitor_max_hz: u32,
    available_hz: &[u32],
    vrr_mode: VrrMode,
    vrr_capable: bool,
    video_battery_saver: bool,
    idle_refresh_hz: u32,
    battery_saver_modeset: bool,
    seamless_refresh_overlay: bool,
    input_idle_secs: f32,
    animating: bool,
    dragging: bool,
    detected_video_fps: u32,
    visible_content_active: bool,
    low_latency_mode: bool,
) -> RefreshPlan {
    let max_hz = monitor_max_hz.max(60);
    let user_cap = if base_cap_hz > 0 {
        pick_nearest_mode_hz(base_cap_hz, available_hz).unwrap_or(base_cap_hz.min(max_hz))
    } else {
        max_hz
    };
    let steady_kms_hz = if seamless_refresh_overlay {
        max_hz
    } else {
        user_cap
    };

    if low_latency_mode {
        let use_vrr = vrr_capable && vrr_mode == VrrMode::AlwaysOn;
        return RefreshPlan {
            effective_pace_hz: user_cap,
            target_kms_hz: if use_vrr { max_hz } else { user_cap },
            use_vrr,
            label: if use_vrr {
                format!("Low Latency {user_cap}Hz (VRR)")
            } else {
                format!("Low Latency {user_cap}Hz")
            },
        };
    }

    if animating || dragging || input_idle_secs < 2.2 {
        let use_vrr = vrr_capable && vrr_mode == VrrMode::AlwaysOn;
        return RefreshPlan {
            effective_pace_hz: user_cap,
            target_kms_hz: steady_kms_hz,
            use_vrr,
            label: if use_vrr {
                format!("Active {user_cap}Hz (VRR)")
            } else if seamless_refresh_overlay && user_cap < steady_kms_hz {
                format!("Overlay {user_cap}Hz ({steady_kms_hz}Hz Panel)")
            } else {
                format!("Active {user_cap}Hz")
            },
        };
    }

    if visible_content_active || detected_video_fps > 0 {
        let use_vrr = vrr_capable && vrr_mode != VrrMode::Off;
        if video_battery_saver && detected_video_fps > 0 && detected_video_fps < user_cap {
            let video_hz = detected_video_fps.clamp(10, user_cap.max(10));
            if use_vrr {
                return RefreshPlan {
                    effective_pace_hz: video_hz,
                    target_kms_hz: steady_kms_hz,
                    use_vrr: true,
                    label: format!("Video {video_hz}Hz (VRR)"),
                };
            }
            if battery_saver_modeset && !seamless_refresh_overlay && input_idle_secs >= 2.0 {
                let kms_hz = pick_saver_kms_hz(video_hz, user_cap, available_hz)
                    .unwrap_or(steady_kms_hz);
                return RefreshPlan {
                    effective_pace_hz: video_hz,
                    target_kms_hz: kms_hz,
                    use_vrr: false,
                    label: format!("Video {kms_hz}Hz (KMS)"),
                };
            }
            if seamless_refresh_overlay {
                let overlay_hz = video_hz.clamp(24, 60).min(user_cap);
                return RefreshPlan {
                    effective_pace_hz: overlay_hz,
                    target_kms_hz: steady_kms_hz,
                    use_vrr: false,
                    label: format!("Video {overlay_hz}Hz (Overlay)"),
                };
            }
        }
        // On fixed-refresh outputs without video battery saver (or unquantized motion), present
        // incoming frames at full cap VBlank pacing with zero artificial sleep.
        let always_vrr = vrr_capable && vrr_mode == VrrMode::AlwaysOn;
        return RefreshPlan {
            effective_pace_hz: user_cap,
            target_kms_hz: steady_kms_hz,
            use_vrr: always_vrr,
            label: if detected_video_fps > 0 {
                if seamless_refresh_overlay && user_cap < steady_kms_hz {
                    format!("Video {user_cap}Hz (Overlay)")
                } else {
                    format!("Video Sync {user_cap}Hz")
                }
            } else if always_vrr {
                format!("Motion {user_cap}Hz (VRR)")
            } else if seamless_refresh_overlay && user_cap < steady_kms_hz {
                format!("Overlay {user_cap}Hz")
            } else {
                format!("Smooth {user_cap}Hz")
            },
        };
    }

    if video_battery_saver && idle_refresh_hz > 0 && input_idle_secs >= 3.0 {
        let idle_hz = idle_refresh_hz.clamp(10, user_cap.max(10));
        let use_vrr = vrr_capable && vrr_mode != VrrMode::Off;
        let target_kms_hz = if use_vrr || seamless_refresh_overlay {
            steady_kms_hz
        } else if battery_saver_modeset && input_idle_secs >= 5.0 {
            pick_saver_kms_hz(idle_hz, user_cap, available_hz).unwrap_or(steady_kms_hz)
        } else {
            steady_kms_hz
        };
        return RefreshPlan {
            effective_pace_hz: idle_hz,
            target_kms_hz,
            use_vrr,
            label: if use_vrr {
                format!("Idle {idle_hz}Hz (VRR)")
            } else if target_kms_hz < steady_kms_hz {
                format!("Idle {target_kms_hz}Hz (KMS)")
            } else if seamless_refresh_overlay {
                format!("Idle {idle_hz}Hz (Overlay)")
            } else {
                format!("Idle {idle_hz}Hz (Saver)")
            },
        };
    }

    let use_vrr = vrr_capable && vrr_mode == VrrMode::AlwaysOn;
    RefreshPlan {
        effective_pace_hz: user_cap,
        target_kms_hz: steady_kms_hz,
        use_vrr,
        label: if use_vrr {
            format!("VRR {user_cap}Hz")
        } else if seamless_refresh_overlay && user_cap < steady_kms_hz {
            format!("Overlay {user_cap}Hz")
        } else {
            format!("Native {user_cap}Hz")
        },
    }
}

pub fn pick_nearest_mode_hz(target: u32, available_hz: &[u32]) -> Option<u32> {
    if available_hz.is_empty() || target == 0 {
        return None;
    }
    available_hz
        .iter()
        .copied()
        .min_by_key(|&hz| (hz.abs_diff(target), std::cmp::Reverse(hz)))
}

fn pick_saver_kms_hz(desired_min_hz: u32, cap_hz: u32, available_hz: &[u32]) -> Option<u32> {
    available_hz
        .iter()
        .copied()
        .filter(|&hz| hz >= desired_min_hz && hz < cap_hz)
        .min()
        .or_else(|| {
            available_hz
                .iter()
                .copied()
                .filter(|&hz| hz < cap_hz)
                .min_by_key(|&hz| hz.abs_diff(desired_min_hz))
        })
}

pub const DEFAULT_TASKBAR_QUICK_TILES: &[&str] = &[
    "float",
    "media",
    "vol",
    "bright",
    "wifi",
    "bluetooth",
    "control",
    "bg_processes",
    "notif",
];

pub const DEFAULT_QUICK_PANEL_TILES: &[&str] = &[
    "wifi",
    "bluetooth",
    "layout",
    "edge_snap",
    "dim_inactive",
    "video_saver",
    "low_latency",
];

fn default_taskbar_quick_tiles() -> Vec<String> {
    DEFAULT_TASKBAR_QUICK_TILES
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

fn default_quick_panel_tiles() -> Vec<String> {
    DEFAULT_QUICK_PANEL_TILES
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

fn default_true() -> bool {
    true
}

fn default_mouse_jump_threshold_px() -> u16 {
    140
}

fn default_initial_visible_workspaces() -> usize {
    5
}

fn default_kb_layout() -> String {
    "pl".to_string()
}

fn default_kb_model() -> String {
    "pc105".to_string()
}

fn default_kb_options() -> String {
    "grp:alt_shift_toggle".to_string()
}

fn default_dsp_preset() -> String {
    "audiophile_studio".to_string()
}

fn default_dsp_quantum() -> u32 {
    1024
}

fn default_dsp_sample_rate() -> u32 {
    48000
}

fn default_dsp_preamp_db() -> f32 {
    0.0
}

fn default_dsp_subsonic_hz() -> f32 {
    28.0
}

fn default_dsp_dyn_bass_db() -> f32 {
    3.2
}

fn default_dsp_dyn_bass_freq() -> f32 {
    72.0
}

fn default_dsp_dyn_bass_punch() -> f32 {
    0.68
}

fn default_dsp_mud_cut_db() -> f32 {
    -1.2
}

fn default_dsp_vocal_pres_db() -> f32 {
    1.0
}

fn default_dsp_clear_treble_db() -> f32 {
    2.2
}

fn default_dsp_treble_freq() -> f32 {
    8200.0
}

fn default_dsp_air_shimmer_db() -> f32 {
    1.2
}

fn default_dsp_de_ess() -> f32 {
    0.35
}

fn default_dsp_dyn_vol_amount() -> f32 {
    0.50
}

fn default_dsp_dyn_vol_target() -> f32 {
    -15.0
}

fn default_dsp_dyn_vol_max_boost() -> f32 {
    8.5
}

fn default_dsp_normalize_strength() -> f32 {
    0.72
}

fn default_dsp_power_utilization_pct() -> f32 {
    145.0
}

fn default_dsp_device_profile() -> String {
    "auto_safe".to_string()
}

fn default_dsp_stereo_width() -> f32 {
    1.06
}

fn default_dsp_limiter_ceiling() -> f32 {
    -0.3
}

fn default_dsp_limiter_release() -> f32 {
    60.0
}

fn default_dsp_eq_bands() -> [f32; 10] {
    [0.0; 10]
}

fn default_dsp_spatial_mode() -> String {
    "off".to_string()
}

fn default_dsp_spatial_channels() -> u8 {
    2
}

fn default_dsp_spatial_intensity() -> f32 {
    0.78
}

fn default_dsp_sub_bass_depth() -> f32 {
    0.48
}

fn default_dynamic_brightness_mode() -> DynamicBrightnessMode {
    DynamicBrightnessMode::SamsungDynamic
}

fn default_dyn_contrast_strength() -> f32 {
    0.72
}

fn default_dyn_black_floor() -> f32 {
    0.78
}

fn default_dyn_visibility_boost() -> f32 {
    0.65
}

fn default_idle_dim_level() -> f32 {
    0.86
}

pub fn quick_tile_label(id: &str) -> &'static str {
    match id {
        "float" => "Float / Layout",
        "media" => "Media Player",
        "vol" => "Volume",
        "bright" => "Brightness",
        "wifi" => "Wi-Fi",
        "bluetooth" => "Bluetooth",
        "control" => "Tile Control",
        "bg_processes" => "Bg Processes",
        "notif" => "Notifications",
        "layout" => "Layout Mode",
        "edge_snap" => "Edge Snap",
        "dim_inactive" => "Dim Inactive",
        "video_saver" => "Video Saver",
        "low_latency" => "Low Latency",
        _ => "Tile",
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LockScreenMode {
    #[default]
    LightDm,
    BuiltInLegacy,
}

impl LockScreenMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::LightDm => "LightDM Greeter (secure)",
            Self::BuiltInLegacy => "Compositor Overlay (legacy)",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::LightDm => "Locks via dm-tool: your session keeps running, but unlocking needs the LightDM greeter + PAM",
            Self::BuiltInLegacy => "Built-in overlay lock inside the compositor (not isolated from the session)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutSpec {
    pub id: &'static str,
    pub category: &'static str,
    pub label: &'static str,
    pub default_combo: &'static str,
}

pub const SHORTCUT_CATALOG: &[ShortcutSpec] = &[
    ShortcutSpec { id: "start_menu", category: "System", label: "Open App Library / Start Menu", default_combo: "Win+S" },
    ShortcutSpec { id: "lock_screen", category: "System", label: "Lock Screen (LightDM / Locker)", default_combo: "Win+L" },
    ShortcutSpec { id: "power_menu", category: "System", label: "Power & Session Menu", default_combo: "Win+X" },
    ShortcutSpec { id: "launch_terminal", category: "Apps", label: "Launch Terminal", default_combo: "Win+Enter" },
    ShortcutSpec { id: "launch_files", category: "Apps", label: "Launch File Manager", default_combo: "Win+E" },
    ShortcutSpec { id: "launch_settings", category: "Apps", label: "Open Velox Settings", default_combo: "Win+I" },
    ShortcutSpec { id: "audio_mixer", category: "Quick Panels", label: "Open Audio Quick Panel", default_combo: "Win+V" },
    ShortcutSpec { id: "quick_settings", category: "Quick Panels", label: "Open Control Panel", default_combo: "Win+A" },
    ShortcutSpec { id: "notifications", category: "Quick Panels", label: "Open Notifications Drawer", default_combo: "Win+U" },
    ShortcutSpec { id: "calendar", category: "Quick Panels", label: "Open Calendar & Clock", default_combo: "Win+N" },
    ShortcutSpec { id: "active_apps", category: "Quick Panels", label: "Open Task Manager / Active Apps", default_combo: "Ctrl+Shift+Esc" },
    ShortcutSpec { id: "task_view", category: "Windows", label: "Open Task View", default_combo: "Win+Tab" },
    ShortcutSpec { id: "alt_tab_next", category: "Windows", label: "Window Switcher (Next)", default_combo: "Alt+Tab" },
    ShortcutSpec { id: "close_window", category: "Windows", label: "Close Focused Window", default_combo: "Alt+F4" },
    ShortcutSpec { id: "show_desktop", category: "Windows", label: "Show Desktop", default_combo: "Win+D" },
    ShortcutSpec { id: "snap_left", category: "Multitasking", label: "Snap Window Left Half", default_combo: "Win+Left" },
    ShortcutSpec { id: "snap_right", category: "Multitasking", label: "Snap Window Right Half", default_combo: "Win+Right" },
    ShortcutSpec { id: "expand_maximize", category: "Multitasking", label: "Expand / Maximize Window", default_combo: "Win+Up" },
    ShortcutSpec { id: "shrink_minimize", category: "Multitasking", label: "Shrink / Minimize Window", default_combo: "Win+Down" },
    ShortcutSpec { id: "toggle_floating", category: "Multitasking", label: "Toggle Window Floating", default_combo: "Win+F" },
    ShortcutSpec { id: "toggle_fullscreen", category: "Multitasking", label: "Toggle Window Fullscreen", default_combo: "Win+M" },
    ShortcutSpec { id: "toggle_always_on_top", category: "Multitasking", label: "Toggle Always On Top", default_combo: "Win+T" },
    ShortcutSpec { id: "move_next_monitor", category: "Multitasking", label: "Move Window to Next Monitor", default_combo: "Win+Shift+M" },
    ShortcutSpec { id: "workspace_prev", category: "Workspaces", label: "Previous Workspace", default_combo: "Ctrl+Win+Left" },
    ShortcutSpec { id: "workspace_next", category: "Workspaces", label: "Next Workspace", default_combo: "Ctrl+Win+Right" },
    ShortcutSpec { id: "cycle_kb_layout", category: "Input & WM", label: "Cycle Keyboard Layout", default_combo: "Ctrl+Win+Space" },
    ShortcutSpec { id: "seamless_reload", category: "Input & WM", label: "Seamless Reload WM", default_combo: "Ctrl+Win+Shift+R" },
    ShortcutSpec { id: "quit_session", category: "Input & WM", label: "Exit Session to LightDM", default_combo: "Win+Shift+E" },
    ShortcutSpec { id: "ws_1", category: "Workspaces", label: "Switch to Workspace 1", default_combo: "Win+1" },
    ShortcutSpec { id: "ws_2", category: "Workspaces", label: "Switch to Workspace 2", default_combo: "Win+2" },
    ShortcutSpec { id: "ws_3", category: "Workspaces", label: "Switch to Workspace 3", default_combo: "Win+3" },
    ShortcutSpec { id: "ws_4", category: "Workspaces", label: "Switch to Workspace 4", default_combo: "Win+4" },
    ShortcutSpec { id: "ws_5", category: "Workspaces", label: "Switch to Workspace 5", default_combo: "Win+5" },
    ShortcutSpec { id: "ws_6", category: "Workspaces", label: "Switch to Workspace 6", default_combo: "Win+6" },
    ShortcutSpec { id: "ws_7", category: "Workspaces", label: "Switch to Workspace 7", default_combo: "Win+7" },
    ShortcutSpec { id: "ws_8", category: "Workspaces", label: "Switch to Workspace 8", default_combo: "Win+8" },
    ShortcutSpec { id: "ws_9", category: "Workspaces", label: "Switch to Workspace 9", default_combo: "Win+9" },
    ShortcutSpec { id: "move_ws_1", category: "Workspaces", label: "Move Window to Workspace 1", default_combo: "Win+Shift+1" },
    ShortcutSpec { id: "move_ws_2", category: "Workspaces", label: "Move Window to Workspace 2", default_combo: "Win+Shift+2" },
    ShortcutSpec { id: "move_ws_3", category: "Workspaces", label: "Move Window to Workspace 3", default_combo: "Win+Shift+3" },
    ShortcutSpec { id: "move_ws_4", category: "Workspaces", label: "Move Window to Workspace 4", default_combo: "Win+Shift+4" },
    ShortcutSpec { id: "move_ws_5", category: "Workspaces", label: "Move Window to Workspace 5", default_combo: "Win+Shift+5" },
    ShortcutSpec { id: "move_ws_6", category: "Workspaces", label: "Move Window to Workspace 6", default_combo: "Win+Shift+6" },
    ShortcutSpec { id: "move_ws_7", category: "Workspaces", label: "Move Window to Workspace 7", default_combo: "Win+Shift+7" },
    ShortcutSpec { id: "move_ws_8", category: "Workspaces", label: "Move Window to Workspace 8", default_combo: "Win+Shift+8" },
    ShortcutSpec { id: "move_ws_9", category: "Workspaces", label: "Move Window to Workspace 9", default_combo: "Win+Shift+9" },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedShortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
    pub key: String,
}

pub fn normalize_shortcut_key_name(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    match t.to_ascii_lowercase().as_str() {
        "return" | "kp_enter" | "enter" => "Enter".to_string(),
        "escape" | "esc" => "Esc".to_string(),
        "space" | " " => "Space".to_string(),
        "tab" | "iso_left_tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "left" => "Left".to_string(),
        "right" => "Right".to_string(),
        "up" => "Up".to_string(),
        "down" => "Down".to_string(),
        "delete" => "Delete".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "page_up" | "prior" => "PageUp".to_string(),
        "page_down" | "next" => "PageDown".to_string(),
        "exclam" => "1".to_string(),
        "at" => "2".to_string(),
        "numbersign" => "3".to_string(),
        "dollar" => "4".to_string(),
        "percent" => "5".to_string(),
        "asciicircum" => "6".to_string(),
        "ampersand" => "7".to_string(),
        "asterisk" => "8".to_string(),
        "parenleft" => "9".to_string(),
        "parenright" => "0".to_string(),
        "super_l" | "super_r" | "super" | "win" | "logo" => "Super".to_string(),
        other => {
            if other.len() == 1 {
                other.to_ascii_uppercase()
            } else if other.starts_with('f') && other[1..].chars().all(|c| c.is_ascii_digit()) {
                other.to_ascii_uppercase()
            } else {
                let mut chs = other.chars();
                match chs.next() {
                    Some(first) => format!("{}{}", first.to_ascii_uppercase(), chs.as_str()),
                    None => String::new(),
                }
            }
        }
    }
}

pub fn format_shortcut_combo(
    ctrl: bool,
    alt: bool,
    shift: bool,
    super_key: bool,
    key: &str,
) -> String {
    let norm = normalize_shortcut_key_name(key);
    if norm.is_empty() {
        return String::new();
    }
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl".to_string());
    }
    if alt {
        parts.push("Alt".to_string());
    }
    if shift {
        parts.push("Shift".to_string());
    }
    if super_key && norm != "Super" {
        parts.push("Win".to_string());
    }
    parts.push(norm);
    parts.join("+")
}

pub fn parse_shortcut_combo(raw: &str) -> Option<ParsedShortcut> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("disabled") || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut super_key = false;
    let mut key = String::new();
    for part in trimmed.split('+') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" | "mod1" => alt = true,
            "shift" => shift = true,
            "win" | "super" | "meta" | "logo" | "mod4" => super_key = true,
            _ => key = normalize_shortcut_key_name(p),
        }
    }
    if key.is_empty() && super_key && !ctrl && !alt && !shift {
        key = "Super".to_string();
    }
    if key.is_empty() {
        return None;
    }
    Some(ParsedShortcut {
        ctrl,
        alt,
        shift,
        super_key,
        key,
    })
}

/// User-saved per-device acoustic override so edited rebass, soundstage, and EQ tuning
/// persists across restarts and hardware replugs, and can be reverted cleanly to factory defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedAcousticTuning {
    pub preamp_db: f32,
    pub subsonic_hpf_hz: f32,
    pub dynamic_bass_enabled: bool,
    pub dynamic_bass_db: f32,
    pub dynamic_bass_freq_hz: f32,
    pub dynamic_bass_punch: f32,
    pub warmth_mud_cut_db: f32,
    pub vocal_presence_db: f32,
    pub clarity_enabled: bool,
    pub clear_treble_db: f32,
    pub treble_freq_hz: f32,
    pub air_shimmer_db: f32,
    pub de_ess_amount: f32,
    pub dynamic_volume_enabled: bool,
    pub dynamic_volume_amount: f32,
    pub dynamic_volume_target_lufs: f32,
    pub dynamic_volume_max_boost_db: f32,
    pub normalize_enabled: bool,
    pub normalize_strength: f32,
    pub power_utilization_pct: f32,
    pub band_peak_guard: bool,
    pub membrane_guard: bool,
    pub spl_cap_db: u8,
    pub stereo_width: f32,
    pub crossfeed_amount: f32,
    pub channel_balance: f32,
    pub tube_warmth: f32,
    pub limiter_enabled: bool,
    pub limiter_ceiling_db: f32,
    pub limiter_release_ms: f32,
    pub soft_clip_enabled: bool,
    pub eq_bands_db: [f32; 10],
    pub spatial_mode: String,
    pub spatial_channels: u8,
    pub spatial_intensity: f32,
    pub sub_bass_depth: f32,
}

impl Default for SavedAcousticTuning {
    fn default() -> Self {
        Self::from_params(&velox_dsp::DspParams::default())
    }
}

impl SavedAcousticTuning {
    pub fn from_params(p: &velox_dsp::DspParams) -> Self {
        let s = p.sanitized();
        Self {
            preamp_db: s.preamp_db,
            subsonic_hpf_hz: s.subsonic_hpf_hz,
            dynamic_bass_enabled: s.dynamic_bass_enabled,
            dynamic_bass_db: s.dynamic_bass_db,
            dynamic_bass_freq_hz: s.dynamic_bass_freq_hz,
            dynamic_bass_punch: s.dynamic_bass_punch,
            warmth_mud_cut_db: s.warmth_mud_cut_db,
            vocal_presence_db: s.vocal_presence_db,
            clarity_enabled: s.clarity_enabled,
            clear_treble_db: s.clear_treble_db,
            treble_freq_hz: s.treble_freq_hz,
            air_shimmer_db: s.air_shimmer_db,
            de_ess_amount: s.de_ess_amount,
            dynamic_volume_enabled: s.dynamic_volume_enabled,
            dynamic_volume_amount: s.dynamic_volume_amount,
            dynamic_volume_target_lufs: s.dynamic_volume_target_lufs,
            dynamic_volume_max_boost_db: s.dynamic_volume_max_boost_db,
            normalize_enabled: s.normalize_enabled,
            normalize_strength: s.normalize_strength,
            power_utilization_pct: s.power_utilization_pct,
            band_peak_guard: s.band_peak_guard,
            membrane_guard: s.membrane_guard,
            spl_cap_db: s.spl_cap_db,
            stereo_width: s.stereo_width,
            crossfeed_amount: s.crossfeed_amount,
            channel_balance: s.channel_balance,
            tube_warmth: s.tube_warmth,
            limiter_enabled: s.limiter_enabled,
            limiter_ceiling_db: s.limiter_ceiling_db,
            limiter_release_ms: s.limiter_release_ms,
            soft_clip_enabled: s.soft_clip_enabled,
            eq_bands_db: s.eq_bands_db,
            spatial_mode: s.spatial_mode.as_key().to_string(),
            spatial_channels: s.spatial_channels.channel_count(),
            spatial_intensity: s.spatial_intensity,
            sub_bass_depth: s.sub_bass_depth,
        }
    }

    pub fn apply_to_params(&self, p: &mut velox_dsp::DspParams, max_safe_power_pct: f32) {
        p.preamp_db = self.preamp_db;
        p.subsonic_hpf_hz = self.subsonic_hpf_hz;
        p.dynamic_bass_enabled = self.dynamic_bass_enabled;
        p.dynamic_bass_db = self.dynamic_bass_db;
        p.dynamic_bass_freq_hz = self.dynamic_bass_freq_hz;
        p.dynamic_bass_punch = self.dynamic_bass_punch;
        p.warmth_mud_cut_db = self.warmth_mud_cut_db;
        p.vocal_presence_db = self.vocal_presence_db;
        p.clarity_enabled = self.clarity_enabled;
        p.clear_treble_db = self.clear_treble_db;
        p.treble_freq_hz = self.treble_freq_hz;
        p.air_shimmer_db = self.air_shimmer_db;
        p.de_ess_amount = self.de_ess_amount;
        p.dynamic_volume_enabled = self.dynamic_volume_enabled;
        p.dynamic_volume_amount = self.dynamic_volume_amount;
        p.dynamic_volume_target_lufs = self.dynamic_volume_target_lufs;
        p.dynamic_volume_max_boost_db = self.dynamic_volume_max_boost_db;
        p.normalize_enabled = self.normalize_enabled;
        p.normalize_strength = self.normalize_strength;
        p.power_utilization_pct = self
            .power_utilization_pct
            .clamp(100.0, max_safe_power_pct.clamp(100.0, 200.0));
        p.band_peak_guard = self.band_peak_guard;
        p.membrane_guard = self.membrane_guard;
        p.spl_cap_db = self.spl_cap_db;
        p.stereo_width = self.stereo_width;
        p.crossfeed_amount = self.crossfeed_amount;
        p.channel_balance = self.channel_balance;
        p.tube_warmth = self.tube_warmth;
        p.limiter_enabled = self.limiter_enabled;
        p.limiter_ceiling_db = self.limiter_ceiling_db;
        p.limiter_release_ms = self.limiter_release_ms;
        p.soft_clip_enabled = self.soft_clip_enabled;
        p.eq_bands_db = self.eq_bands_db;
        p.spatial_mode = velox_dsp::SpatialMode::from_key(&self.spatial_mode);
        p.spatial_channels = velox_dsp::SpatialChannelsMode::from_channels(self.spatial_channels);
        p.spatial_intensity = self.spatial_intensity;
        p.sub_bass_depth = self.sub_bass_depth;
        *p = p.sanitized();
    }
}

/// Normalizes a hardware sink/card identifier so Bluetooth reconnects or profile switches
/// (`bluez_output.<MAC>.a2dp-sink` vs `.headset-head-unit` vs `.1`) share one remembered key.
pub fn canonical_audio_device_key(sink_or_card: &str) -> String {
    let trimmed = sink_or_card.trim();
    if let Some(rest) = trimmed
        .strip_prefix("bluez_output.")
        .or_else(|| trimmed.strip_prefix("bluez_input."))
        .or_else(|| trimmed.strip_prefix("bluez_card."))
    {
        let mac_part = rest.split('.').next().unwrap_or(rest).trim();
        if !mac_part.is_empty() {
            return format!("bt:{}", mac_part.to_ascii_uppercase());
        }
    }
    if let Some(mac_part) = trimmed.strip_prefix("bt:") {
        return format!("bt:{}", mac_part.trim().to_ascii_uppercase());
    }
    trimmed.to_string()
}

/// Full per-device remembered audio + DSP configuration persisted across reconnects and device switches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedDeviceAudioState {
    pub device_profile: String,
    pub dsp_preset: String,
    pub dsp_enabled: bool,
    pub dsp_apply_to_comms: bool,
    pub tuning: SavedAcousticTuning,
    pub volume_pct: Option<u8>,
    pub muted: Option<bool>,
    pub bt_preferred_mode: Option<String>,
    pub sample_rate: Option<u32>,
}

impl Default for SavedDeviceAudioState {
    fn default() -> Self {
        Self {
            device_profile: "auto_safe".to_string(),
            dsp_preset: "audiophile_studio".to_string(),
            dsp_enabled: true,
            dsp_apply_to_comms: false,
            tuning: SavedAcousticTuning::default(),
            volume_pct: None,
            muted: None,
            bt_preferred_mode: None,
            sample_rate: None,
        }
    }
}

impl SavedDeviceAudioState {
    pub fn to_dsp_params(&self, max_safe_power_pct: f32) -> velox_dsp::DspParams {
        let mut p = velox_dsp::DspPreset::from_key(&self.dsp_preset).params();
        p.enabled = self.dsp_enabled;
        self.tuning.apply_to_params(&mut p, max_safe_power_pct);
        p
    }
}

/// Runtime configuration for velox-wm, atomically persisted to `~/.config/velox-wm/config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub background_color: [f32; 4],
    pub wallpaper_preset: String,
    pub wallpaper_path: Option<String>,
    pub use_custom_wallpaper: bool,
    pub accent_theme: String,
    pub panel_position: PanelPosition,
    pub shelf_style: ShelfStyle,
    pub panel_height: i32,
    pub panel_opacity: u8,
    pub corner_radius: i32,
    pub border_width: i32,
    pub terminal_cmd: String,
    pub browser_cmd: String,
    pub files_cmd: String,
    pub launcher_cmd: String,
    pub settings_cmd: String,
    pub autostart: Vec<String>,
    pub auto_launch_terminal_on_login: bool,
    pub gap_px: i32,
    pub master_ratio: f32,
    pub layout_mode: LayoutMode,
    pub auto_tile: bool,
    pub edge_snap: bool,
    pub windows_shortcuts: bool,
    #[serde(default)]
    pub custom_shortcuts: BTreeMap<String, String>,
    pub show_system_processes: bool,
    pub output_refresh_hz: u32,
    pub vrr_mode: VrrMode,
    pub video_battery_saver: bool,
    pub idle_refresh_hz: u32,
    pub battery_saver_modeset: bool,
    pub seamless_refresh_overlay: bool,
    pub show_refresh_overlay: bool,
    pub confirm_before_display_apply: bool,
    pub monitors: Vec<MonitorConfig>,
    pub freeze_hidden_windows: bool,
    pub game_pointer_lock: bool,
    pub lock_fullscreen_taskbar: bool,
    #[serde(default = "default_true")]
    pub mouse_accel_enabled: bool,
    #[serde(default)]
    pub mouse_sensitivity: f32,
    #[serde(default)]
    pub mouse_raw_input: bool,
    #[serde(default = "default_true")]
    pub mouse_anti_jump: bool,
    #[serde(default = "default_mouse_jump_threshold_px")]
    pub mouse_jump_threshold_px: u16,
    #[serde(default)]
    pub low_latency_mode: bool,
    pub dim_unfocused_windows: bool,
    pub unfocused_dim_opacity: f32,
    pub unfocused_window_opacity: f32,
    pub dim_exclude_fullscreen: bool,
    pub auto_clean_ram_cache: bool,
    pub ram_cache_threshold_pct: u8,
    pub app_prewarm_cache: bool,
    pub notifications_dnd: bool,
    pub allow_notification_snooze: bool,
    pub hide_silent_notifications_in_status_bar: bool,
    pub notification_cooldown_enabled: bool,
    pub notification_organizer_enabled: bool,
    pub organized_silenced_categories: Vec<String>,
    pub notification_summaries_enabled: bool,
    pub notification_history_enabled: bool,
    pub priority_conversations: Vec<String>,
    pub disabled_notification_apps: Vec<String>,
    pub silent_notification_apps: Vec<String>,
    pub app_category_overrides: BTreeMap<String, String>,
    pub idle_dim_secs: u32,
    pub idle_sleep_secs: u32,
    pub idle_sleep_mode: DisplaySleepMode,
    pub idle_inhibit_on_video: bool,
    pub lock_on_sleep: bool,
    #[serde(default = "default_dynamic_brightness_mode")]
    pub dynamic_brightness_mode: DynamicBrightnessMode,
    #[serde(default = "default_dyn_contrast_strength")]
    pub dynamic_contrast_strength: f32,
    #[serde(default = "default_dyn_black_floor")]
    pub dynamic_black_floor: f32,
    #[serde(default = "default_dyn_visibility_boost")]
    pub dynamic_visibility_boost: f32,
    #[serde(default = "default_true")]
    pub dynamic_power_backlight_sync: bool,
    #[serde(default)]
    pub dynamic_brightness_in_games: bool,
    #[serde(default = "default_true")]
    pub va_burnin_guard: bool,
    #[serde(default = "default_idle_dim_level")]
    pub idle_dim_level: f32,
    #[serde(default)]
    pub lock_screen_mode: LockScreenMode,
    pub check_github_updates: bool,
    pub github_update_repo: String,
    #[serde(default)]
    pub dismissed_update_tag: String,
    pub saved_volume_pct: Option<u8>,
    pub saved_muted: Option<bool>,
    pub saved_mic_volume_pct: Option<u8>,
    pub saved_mic_muted: Option<bool>,
    pub saved_brightness_pct: Option<u8>,
    #[serde(default)]
    pub saved_bluetooth_enabled: Option<bool>,
    pub saved_power_profile: Option<String>,
    pub focus_follows_mouse: bool,
    pub animations_enabled: bool,
    pub animation_speed: f32,
    pub comms_output_device: Option<String>,
    pub media_output_device: Option<String>,
    #[serde(default)]
    pub comms_input_device: Option<String>,
    #[serde(default)]
    pub media_input_device: Option<String>,
    #[serde(default = "default_true")]
    pub enable_virtual_role_devices: bool,
    #[serde(default)]
    pub audio_app_role_overrides: BTreeMap<String, String>,
    pub auto_route_audio_roles: bool,
    pub disabled_audio_sinks: Vec<String>,
    pub disabled_audio_sources: Vec<String>,
    pub min_window_size: (i32, i32),
    #[serde(default = "default_taskbar_quick_tiles")]
    pub taskbar_quick_tiles: Vec<String>,
    #[serde(default)]
    pub hidden_quick_tiles: Vec<String>,
    #[serde(default = "default_quick_panel_tiles")]
    pub quick_panel_tiles: Vec<String>,
    #[serde(default = "default_true")]
    pub minimal_view_enabled: bool,
    #[serde(default = "default_kb_layout")]
    pub kb_layout: String,
    #[serde(default)]
    pub kb_variant: String,
    #[serde(default = "default_kb_model")]
    pub kb_model: String,
    #[serde(default = "default_kb_options")]
    pub kb_options: String,
    #[serde(default)]
    pub kb_extra_layouts: Vec<String>,
    #[serde(default)]
    pub taskbar_app_alignment: TaskbarAppAlignment,
    #[serde(default)]
    pub taskbar_expansion_mode: TaskbarExpansionMode,
    #[serde(default = "default_initial_visible_workspaces")]
    pub initial_visible_workspaces: usize,
    #[serde(default = "default_true")]
    pub dynamic_classic_on_expand: bool,
    #[serde(default)]
    pub multi_monitor_taskbar: MultiMonitorTaskbarMode,
    #[serde(default = "default_true")]
    pub taskbar_per_monitor_windows: bool,
    #[serde(default = "default_true")]
    pub alt_tab_current_monitor_only: bool,
    #[serde(default)]
    pub taskbar_app_tile_style: TaskbarAppTileStyle,
    #[serde(default = "default_true")]
    pub taskbar_single_tray: bool,
    #[serde(default = "default_true")]
    pub taskbar_dynamic_width: bool,
    #[serde(default = "default_true")]
    pub audio_prevent_clipping: bool,
    #[serde(default = "default_true")]
    pub audio_dsp_enabled: bool,
    #[serde(default)]
    pub audio_dsp_apply_to_comms: bool,
    #[serde(default = "default_dsp_preset")]
    pub audio_dsp_preset: String,
    #[serde(default = "default_dsp_quantum")]
    pub audio_dsp_quantum: u32,
    #[serde(default = "default_dsp_sample_rate")]
    pub audio_dsp_sample_rate: u32,
    #[serde(default = "default_dsp_preamp_db")]
    pub audio_dsp_preamp_db: f32,
    #[serde(default = "default_true")]
    pub audio_dsp_auto_headroom: bool,
    #[serde(default = "default_dsp_subsonic_hz")]
    pub audio_dsp_subsonic_hz: f32,
    #[serde(default = "default_true")]
    pub audio_dsp_dynamic_bass_enabled: bool,
    #[serde(default = "default_dsp_dyn_bass_db")]
    pub audio_dsp_dynamic_bass_db: f32,
    #[serde(default = "default_dsp_dyn_bass_freq")]
    pub audio_dsp_dynamic_bass_freq_hz: f32,
    #[serde(default = "default_dsp_dyn_bass_punch")]
    pub audio_dsp_dynamic_bass_punch: f32,
    #[serde(default = "default_dsp_mud_cut_db")]
    pub audio_dsp_mud_cut_db: f32,
    #[serde(default = "default_dsp_vocal_pres_db")]
    pub audio_dsp_vocal_presence_db: f32,
    #[serde(default = "default_true")]
    pub audio_dsp_clarity_enabled: bool,
    #[serde(default = "default_dsp_clear_treble_db")]
    pub audio_dsp_clear_treble_db: f32,
    #[serde(default = "default_dsp_treble_freq")]
    pub audio_dsp_treble_freq_hz: f32,
    #[serde(default = "default_dsp_air_shimmer_db")]
    pub audio_dsp_air_shimmer_db: f32,
    #[serde(default = "default_dsp_de_ess")]
    pub audio_dsp_de_ess_amount: f32,
    #[serde(default = "default_true")]
    pub audio_dsp_dynamic_volume_enabled: bool,
    #[serde(default = "default_dsp_dyn_vol_amount")]
    pub audio_dsp_dynamic_volume_amount: f32,
    #[serde(default = "default_dsp_dyn_vol_target")]
    pub audio_dsp_dynamic_volume_target_lufs: f32,
    #[serde(default = "default_dsp_dyn_vol_max_boost")]
    pub audio_dsp_dynamic_volume_max_boost_db: f32,
    #[serde(default = "default_true")]
    pub audio_dsp_normalize_enabled: bool,
    #[serde(default = "default_dsp_normalize_strength")]
    pub audio_dsp_normalize_strength: f32,
    #[serde(default = "default_dsp_power_utilization_pct")]
    pub audio_dsp_power_utilization_pct: f32,
    #[serde(default = "default_true")]
    pub audio_dsp_band_peak_guard: bool,
    #[serde(default = "default_true")]
    pub audio_dsp_membrane_guard: bool,
    #[serde(default)]
    pub audio_dsp_spl_cap_db: u8,
    #[serde(default = "default_dsp_device_profile")]
    pub audio_active_device_profile: String,
    #[serde(default)]
    pub audio_device_profiles: BTreeMap<String, String>,
    #[serde(default)]
    pub audio_custom_profile_overrides: BTreeMap<String, SavedAcousticTuning>,
    #[serde(default)]
    pub audio_device_states: BTreeMap<String, SavedDeviceAudioState>,
    #[serde(default)]
    pub audio_recent_output_devices: Vec<String>,
    #[serde(default = "default_dsp_stereo_width")]
    pub audio_dsp_stereo_width: f32,
    #[serde(default)]
    pub audio_dsp_crossfeed_amount: f32,
    #[serde(default)]
    pub audio_dsp_channel_balance: f32,
    #[serde(default)]
    pub audio_dsp_tube_warmth: f32,
    #[serde(default = "default_true")]
    pub audio_dsp_limiter_enabled: bool,
    #[serde(default = "default_dsp_limiter_ceiling")]
    pub audio_dsp_limiter_ceiling_db: f32,
    #[serde(default = "default_dsp_limiter_release")]
    pub audio_dsp_limiter_release_ms: f32,
    #[serde(default = "default_true")]
    pub audio_dsp_soft_clip_enabled: bool,
    #[serde(default = "default_dsp_eq_bands")]
    pub audio_dsp_eq_bands_db: [f32; 10],
    #[serde(default = "default_dsp_spatial_mode")]
    pub audio_dsp_spatial_mode: String,
    #[serde(default = "default_dsp_spatial_channels")]
    pub audio_dsp_spatial_channels: u8,
    #[serde(default = "default_dsp_spatial_intensity")]
    pub audio_dsp_spatial_intensity: f32,
    #[serde(default = "default_dsp_sub_bass_depth")]
    pub audio_dsp_sub_bass_depth: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            background_color: [0.0157, 0.0275, 0.0784, 1.0],
            wallpaper_preset: "Aurora".to_string(),
            wallpaper_path: None,
            use_custom_wallpaper: true,
            accent_theme: "Cobalt".to_string(),
            panel_position: PanelPosition::Bottom,
            shelf_style: ShelfStyle::Floating,
            panel_height: 44,
            panel_opacity: 224,
            corner_radius: 12,
            border_width: 2,
            terminal_cmd: "alacritty".to_string(),
            browser_cmd: "zen-browser".to_string(),
            files_cmd: "thunar".to_string(),
            launcher_cmd: "fuzzel".to_string(),
            settings_cmd: "velox-settings".to_string(),
            autostart: vec![
                "/usr/lib/polkit-gnome/polkit-gnome-authentication-agent-1".to_string(),
            ],
            auto_launch_terminal_on_login: false,
            gap_px: 10,
            master_ratio: 0.55,
            layout_mode: LayoutMode::MasterStack,
            auto_tile: true,
            edge_snap: true,
            windows_shortcuts: true,
            custom_shortcuts: BTreeMap::new(),
            show_system_processes: false,
            output_refresh_hz: 0,
            vrr_mode: VrrMode::Off,
            video_battery_saver: true,
            idle_refresh_hz: 24,
            battery_saver_modeset: false,
            seamless_refresh_overlay: true,
            show_refresh_overlay: true,
            confirm_before_display_apply: true,
            monitors: Vec::new(),
            freeze_hidden_windows: true,
            game_pointer_lock: true,
            lock_fullscreen_taskbar: true,
            mouse_accel_enabled: true,
            mouse_sensitivity: 0.0,
            mouse_raw_input: false,
            mouse_anti_jump: true,
            mouse_jump_threshold_px: default_mouse_jump_threshold_px(),
            low_latency_mode: false,
            dim_unfocused_windows: true,
            unfocused_dim_opacity: 0.22,
            unfocused_window_opacity: 1.0,
            dim_exclude_fullscreen: true,
            auto_clean_ram_cache: true,
            ram_cache_threshold_pct: 78,
            app_prewarm_cache: true,
            notifications_dnd: false,
            allow_notification_snooze: true,
            hide_silent_notifications_in_status_bar: false,
            notification_cooldown_enabled: true,
            notification_organizer_enabled: true,
            organized_silenced_categories: vec![
                "Promotions".to_string(),
                "News".to_string(),
            ],
            notification_summaries_enabled: true,
            notification_history_enabled: true,
            priority_conversations: Vec::new(),
            disabled_notification_apps: Vec::new(),
            silent_notification_apps: Vec::new(),
            app_category_overrides: BTreeMap::new(),
            idle_dim_secs: 300,
            idle_sleep_secs: 900,
            idle_sleep_mode: DisplaySleepMode::DpmsSleep,
            idle_inhibit_on_video: true,
            lock_on_sleep: false,
            dynamic_brightness_mode: default_dynamic_brightness_mode(),
            dynamic_contrast_strength: default_dyn_contrast_strength(),
            dynamic_black_floor: default_dyn_black_floor(),
            dynamic_visibility_boost: default_dyn_visibility_boost(),
            dynamic_power_backlight_sync: true,
            dynamic_brightness_in_games: false,
            va_burnin_guard: true,
            idle_dim_level: default_idle_dim_level(),
            lock_screen_mode: LockScreenMode::LightDm,
            check_github_updates: true,
            github_update_repo: "simonjuniorj/velox-wm".to_string(),
            dismissed_update_tag: String::new(),
            saved_volume_pct: None,
            saved_muted: None,
            saved_mic_volume_pct: None,
            saved_mic_muted: None,
            saved_brightness_pct: None,
            saved_bluetooth_enabled: None,
            saved_power_profile: None,
            focus_follows_mouse: false,
            animations_enabled: true,
            animation_speed: 0.28,
            comms_output_device: None,
            media_output_device: None,
            comms_input_device: None,
            media_input_device: None,
            enable_virtual_role_devices: true,
            audio_app_role_overrides: BTreeMap::new(),
            auto_route_audio_roles: true,
            disabled_audio_sinks: Vec::new(),
            disabled_audio_sources: Vec::new(),
            min_window_size: (340, 240),
            taskbar_quick_tiles: default_taskbar_quick_tiles(),
            hidden_quick_tiles: Vec::new(),
            quick_panel_tiles: default_quick_panel_tiles(),
            minimal_view_enabled: true,
            kb_layout: default_kb_layout(),
            kb_variant: String::new(),
            kb_model: default_kb_model(),
            kb_options: default_kb_options(),
            kb_extra_layouts: Vec::new(),
            taskbar_app_alignment: TaskbarAppAlignment::Center,
            taskbar_expansion_mode: TaskbarExpansionMode::DynamicInline,
            initial_visible_workspaces: default_initial_visible_workspaces(),
            dynamic_classic_on_expand: true,
            multi_monitor_taskbar: MultiMonitorTaskbarMode::PrimaryOnly,
            taskbar_per_monitor_windows: true,
            alt_tab_current_monitor_only: true,
            taskbar_app_tile_style: TaskbarAppTileStyle::Expanded,
            taskbar_single_tray: true,
            taskbar_dynamic_width: true,
            audio_prevent_clipping: true,
            audio_dsp_enabled: true,
            audio_dsp_apply_to_comms: false,
            audio_dsp_preset: default_dsp_preset(),
            audio_dsp_quantum: default_dsp_quantum(),
            audio_dsp_sample_rate: default_dsp_sample_rate(),
            audio_dsp_preamp_db: default_dsp_preamp_db(),
            audio_dsp_auto_headroom: true,
            audio_dsp_subsonic_hz: default_dsp_subsonic_hz(),
            audio_dsp_dynamic_bass_enabled: true,
            audio_dsp_dynamic_bass_db: default_dsp_dyn_bass_db(),
            audio_dsp_dynamic_bass_freq_hz: default_dsp_dyn_bass_freq(),
            audio_dsp_dynamic_bass_punch: default_dsp_dyn_bass_punch(),
            audio_dsp_mud_cut_db: default_dsp_mud_cut_db(),
            audio_dsp_vocal_presence_db: default_dsp_vocal_pres_db(),
            audio_dsp_clarity_enabled: true,
            audio_dsp_clear_treble_db: default_dsp_clear_treble_db(),
            audio_dsp_treble_freq_hz: default_dsp_treble_freq(),
            audio_dsp_air_shimmer_db: default_dsp_air_shimmer_db(),
            audio_dsp_de_ess_amount: default_dsp_de_ess(),
            audio_dsp_dynamic_volume_enabled: true,
            audio_dsp_dynamic_volume_amount: default_dsp_dyn_vol_amount(),
            audio_dsp_dynamic_volume_target_lufs: default_dsp_dyn_vol_target(),
            audio_dsp_dynamic_volume_max_boost_db: default_dsp_dyn_vol_max_boost(),
            audio_dsp_normalize_enabled: true,
            audio_dsp_normalize_strength: default_dsp_normalize_strength(),
            audio_dsp_power_utilization_pct: default_dsp_power_utilization_pct(),
            audio_dsp_band_peak_guard: true,
            audio_dsp_membrane_guard: true,
            audio_dsp_spl_cap_db: 0,
            audio_active_device_profile: default_dsp_device_profile(),
            audio_device_profiles: BTreeMap::new(),
            audio_custom_profile_overrides: BTreeMap::new(),
            audio_device_states: BTreeMap::new(),
            audio_recent_output_devices: Vec::new(),
            audio_dsp_stereo_width: default_dsp_stereo_width(),
            audio_dsp_crossfeed_amount: 0.0,
            audio_dsp_channel_balance: 0.0,
            audio_dsp_tube_warmth: 0.0,
            audio_dsp_limiter_enabled: true,
            audio_dsp_limiter_ceiling_db: default_dsp_limiter_ceiling(),
            audio_dsp_limiter_release_ms: default_dsp_limiter_release(),
            audio_dsp_soft_clip_enabled: true,
            audio_dsp_eq_bands_db: default_dsp_eq_bands(),
            audio_dsp_spatial_mode: default_dsp_spatial_mode(),
            audio_dsp_spatial_channels: default_dsp_spatial_channels(),
            audio_dsp_spatial_intensity: default_dsp_spatial_intensity(),
            audio_dsp_sub_bass_depth: default_dsp_sub_bass_depth(),
        }
    }
}

impl Config {
    pub fn effective_shortcut(&self, id: &str) -> Option<String> {
        if let Some(custom) = self.custom_shortcuts.get(id) {
            let t = custom.trim();
            if t.is_empty() || t.eq_ignore_ascii_case("disabled") {
                return None;
            }
            return Some(t.to_string());
        }
        SHORTCUT_CATALOG
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.default_combo.to_string())
    }

    pub fn is_shortcut_customized(&self, id: &str) -> bool {
        self.custom_shortcuts.contains_key(id)
    }

    pub fn set_custom_shortcut(&mut self, id: &str, combo: Option<&str>) {
        let default_combo = SHORTCUT_CATALOG
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.default_combo)
            .unwrap_or("");
        match combo {
            None => {
                self.custom_shortcuts.remove(id);
            }
            Some(c) if c.trim().eq_ignore_ascii_case(default_combo) => {
                self.custom_shortcuts.remove(id);
            }
            Some(c) => {
                self.custom_shortcuts.insert(id.to_string(), c.trim().to_string());
            }
        }
    }
}

pub const SUPPORTED_FILES_APPS: &[&str] = &[
    "dolphin",
    "cosmic-files",
    "nautilus",
    "thunar",
    "nemo",
    "pcmanfm",
];

pub fn xdg_config_home() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|s| !s.is_empty())
                .map(|h| PathBuf::from(h).join(".config"))
        })
}

pub fn installed_xdg_portals() -> Vec<String> {
    let mut found = Vec::new();
    for dir in [
        "/usr/share/xdg-desktop-portal/portals",
        "/usr/local/share/xdg-desktop-portal/portals",
    ] {
        let Ok(rd) = fs::read_dir(dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("portal") {
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    let name = stem.to_ascii_lowercase();
                    if !found.contains(&name) {
                        found.push(name);
                    }
                }
            }
        }
    }
    found.sort();
    found
}

/// Maps the configured default file manager to preferred `xdg-desktop-portal` backends,
/// falling back to Dolphin's `kde` portal whenever the file manager lacks its own portal picker.
pub fn preferred_portal_candidates_for_files_app(files_cmd: &str) -> Vec<&'static str> {
    let base = Path::new(files_cmd.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match base.as_str() {
        "dolphin" | "krusader" => vec!["kde", "gtk"],
        "cosmic-files" => vec!["cosmic", "kde", "gtk"],
        "nautilus" | "org.gnome.nautilus" => vec!["gnome", "kde", "gtk"],
        _ => vec!["kde", "gtk"],
    }
}

pub fn resolve_file_picker_portal_chain(files_cmd: &str, installed_portals: &[String]) -> Vec<String> {
    let candidates = preferred_portal_candidates_for_files_app(files_cmd);
    if installed_portals.is_empty() {
        return candidates.into_iter().map(str::to_string).collect();
    }
    let mut resolved: Vec<String> = candidates
        .iter()
        .copied()
        .filter(|c| installed_portals.iter().any(|p| p.eq_ignore_ascii_case(c)))
        .map(str::to_string)
        .collect();
    if resolved.is_empty() {
        if installed_portals.iter().any(|p| p.eq_ignore_ascii_case("kde")) {
            resolved.push("kde".to_string());
        }
        if installed_portals.iter().any(|p| p.eq_ignore_ascii_case("gtk")) {
            resolved.push("gtk".to_string());
        }
    }
    resolved
}

pub fn render_velox_portals_conf(files_cmd: &str, installed_portals: &[String]) -> String {
    let chain = resolve_file_picker_portal_chain(files_cmd, installed_portals);
    let joined = if chain.is_empty() {
        "kde;gtk;".to_string()
    } else {
        format!("{};", chain.join(";"))
    };
    format!(
        "# Managed by velox-wm from files_cmd preference (falls back to Dolphin/KDE file picker when no bespoke portal exists)\n\
         [preferred]\n\
         default={joined}\n\
         org.freedesktop.impl.portal.FileChooser={joined}\n"
    )
}

pub fn portal_config_path() -> Option<PathBuf> {
    xdg_config_home().map(|cfg| cfg.join("xdg-desktop-portal/velox-portals.conf"))
}

pub fn sync_file_picker_portal_at(
    path: &Path,
    files_cmd: &str,
    installed_portals: &[String],
) -> bool {
    let rendered = render_velox_portals_conf(files_cmd, installed_portals);
    if crate::updates::read_private_file_to_string(path, false).as_deref() == Some(rendered.as_str())
    {
        return false;
    }
    crate::updates::write_private_file_atomic(path, rendered.as_bytes()).is_ok()
}

pub fn sync_file_picker_portal(files_cmd: &str) -> bool {
    let Some(path) = portal_config_path() else {
        return false;
    };
    let installed = installed_xdg_portals();
    sync_file_picker_portal_at(&path, files_cmd, &installed)
}

impl Config {
    pub fn config_dir() -> Option<PathBuf> {
        xdg_config_home().map(|p| p.join("velox-wm"))
    }

    pub fn config_path() -> Option<PathBuf> {
        Self::config_dir().map(|d| d.join("config.toml"))
    }

    pub fn config_modified_nanos() -> u128 {
        Self::config_path()
            .and_then(|p| fs::metadata(p).ok())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    }

    pub fn load_or_create() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };

        if path.exists() {
            match fs::read_to_string(&path) {
                Ok(raw) => match toml::from_str::<Config>(&raw) {
                    Ok(mut cfg) => {
                        // Keep legacy `auto_tile` boolean synchronized with `layout_mode`.
                        if !cfg.auto_tile && cfg.layout_mode != LayoutMode::Floating {
                            cfg.layout_mode = LayoutMode::Floating;
                        } else if cfg.auto_tile && cfg.layout_mode == LayoutMode::Floating {
                            cfg.auto_tile = false;
                        }
                        return cfg;
                    }
                    Err(err) => {
                        tracing::warn!(?err, ?path, "Failed to parse config.toml, using defaults");
                    }
                },
                Err(err) => {
                    tracing::warn!(?err, ?path, "Failed to read config.toml, using defaults");
                }
            }
        } else {
            let default = Self::default();
            let _ = default.save();
            return default;
        }

        Self::default()
    }

    /// Atomically saves preferences to `~/.config/velox-wm/config.toml` and returns true on success.
    pub fn save(&self) -> bool {
        let Some(dir) = Self::config_dir() else {
            return false;
        };
        if let Err(err) = fs::create_dir_all(&dir) {
            tracing::warn!(?err, ?dir, "Failed to create config directory");
            return false;
        }
        let path = dir.join("config.toml");
        let tmp_path = dir.join("config.toml.tmp");
        match toml::to_string_pretty(self) {
            Ok(serialized) => {
                if let Err(err) = fs::write(&tmp_path, serialized) {
                    tracing::warn!(?err, ?tmp_path, "Failed to write temp config.toml");
                    return false;
                }
                if let Err(err) = fs::rename(&tmp_path, &path) {
                    tracing::warn!(?err, ?path, "Failed to rename config.toml");
                    return false;
                }
                true
            }
            Err(err) => {
                tracing::warn!(?err, "Failed to serialize config.toml");
                false
            }
        }
    }

    pub fn accent_rgb(&self) -> [u8; 3] {
        ACCENT_PRESETS
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(&self.accent_theme))
            .map(|(_, rgb)| *rgb)
            .unwrap_or(ACCENT_PRESETS[0].1)
    }

    pub fn monitor_cfg(&self, name: &str) -> Option<&MonitorConfig> {
        self.monitors.iter().find(|m| m.name == name)
    }

    pub fn monitor_cfg_mut(&mut self, name: &str) -> &mut MonitorConfig {
        if let Some(pos) = self.monitors.iter().position(|m| m.name == name) {
            return &mut self.monitors[pos];
        }
        self.monitors.push(MonitorConfig {
            name: name.to_string(),
            scale: 1.0,
            ..MonitorConfig::default()
        });
        self.monitors.last_mut().expect("pushed monitor config")
    }

    pub fn resolve_wallpaper_path(&self) -> Option<PathBuf> {
        if !self.use_custom_wallpaper {
            return None;
        }
        if let Some(ref p) = self.wallpaper_path {
            let expanded = expand_tilde(p);
            if expanded.exists() {
                return Some(expanded);
            }
        }
        let dir = Self::config_dir()?;
        for ext in ["png", "jpg", "jpeg", "webp"] {
            let candidate = dir.join(format!("wallpaper.{ext}"));
            if candidate.exists() {
                return Some(candidate);
            }
        }
        None
    }

    fn normalize_tile_list(list: &[String], defaults: &[&str]) -> Vec<String> {
        let mut out = Vec::new();
        let has_bt_in_list = list.iter().any(|x| x == "bluetooth");
        let defaults_has_bt = defaults.contains(&"bluetooth");
        for item in list {
            if defaults.contains(&item.as_str()) && !out.iter().any(|x| x == item) {
                out.push(item.clone());
                // If migrating an older config that had combined "wifi", place split "bluetooth" right next to "wifi".
                if item == "wifi" && defaults_has_bt && !has_bt_in_list {
                    out.push("bluetooth".to_string());
                }
            }
        }
        for def in defaults {
            if !out.iter().any(|x| x == def) {
                out.push((*def).to_string());
            }
        }
        out
    }

    pub fn all_taskbar_tiles_ordered(&self) -> Vec<(String, bool)> {
        Self::normalize_tile_list(&self.taskbar_quick_tiles, DEFAULT_TASKBAR_QUICK_TILES)
            .into_iter()
            .map(|id| {
                let visible = !self.hidden_quick_tiles.iter().any(|h| h == &id);
                (id, visible)
            })
            .collect()
    }

    pub fn effective_taskbar_tiles(&self) -> Vec<String> {
        let mut visible: Vec<String> = self
            .all_taskbar_tiles_ordered()
            .into_iter()
            .filter(|(_, show)| *show)
            .map(|(id, _)| id)
            .collect();
        if visible.is_empty() {
            visible.push("control".to_string());
        }
        visible
    }

    pub fn move_taskbar_tile(&mut self, id: &str, delta: isize) -> bool {
        let mut order =
            Self::normalize_tile_list(&self.taskbar_quick_tiles, DEFAULT_TASKBAR_QUICK_TILES);
        let Some(pos) = order.iter().position(|t| t == id) else {
            return false;
        };
        let target = pos as isize + delta;
        if target < 0 || target >= order.len() as isize {
            return false;
        }
        order.swap(pos, target as usize);
        self.taskbar_quick_tiles = order;
        true
    }

    pub fn move_taskbar_tile_to_index(&mut self, id: &str, target_idx: usize) -> bool {
        let mut order =
            Self::normalize_tile_list(&self.taskbar_quick_tiles, DEFAULT_TASKBAR_QUICK_TILES);
        let Some(pos) = order.iter().position(|t| t == id) else {
            return false;
        };
        let clamped = target_idx.min(order.len().saturating_sub(1));
        if pos == clamped {
            return false;
        }
        let item = order.remove(pos);
        order.insert(clamped, item);
        self.taskbar_quick_tiles = order;
        true
    }

    pub fn toggle_taskbar_tile_visible(&mut self, id: &str) -> bool {
        if let Some(pos) = self.hidden_quick_tiles.iter().position(|h| h == id) {
            self.hidden_quick_tiles.remove(pos);
            true
        } else {
            // Always keep at least one quick tile so the user can reopen customization.
            let visible_count = self
                .all_taskbar_tiles_ordered()
                .iter()
                .filter(|(_, v)| *v)
                .count();
            if visible_count > 1 {
                self.hidden_quick_tiles.push(id.to_string());
                true
            } else {
                false
            }
        }
    }

    pub fn reset_taskbar_tiles(&mut self) {
        self.taskbar_quick_tiles = default_taskbar_quick_tiles();
        self.hidden_quick_tiles.clear();
        self.quick_panel_tiles = default_quick_panel_tiles();
    }

    pub fn effective_quick_panel_tiles(&self) -> Vec<String> {
        Self::normalize_tile_list(&self.quick_panel_tiles, DEFAULT_QUICK_PANEL_TILES)
    }

    pub fn move_quick_panel_tile(&mut self, id: &str, delta: isize) -> bool {
        let mut order =
            Self::normalize_tile_list(&self.quick_panel_tiles, DEFAULT_QUICK_PANEL_TILES);
        let Some(pos) = order.iter().position(|t| t == id) else {
            return false;
        };
        let target = pos as isize + delta;
        if target < 0 || target >= order.len() as isize {
            return false;
        }
        order.swap(pos, target as usize);
        self.quick_panel_tiles = order;
        true
    }

    pub fn active_kb_layout_list(&self) -> Vec<String> {
        let mut list = Vec::new();
        let primary = self.kb_layout.trim();
        if !primary.is_empty() {
            list.push(primary.to_string());
        } else {
            list.push("pl".to_string());
        }
        for extra in &self.kb_extra_layouts {
            let trimmed = extra.trim();
            if !trimmed.is_empty() && !list.iter().any(|l| l == trimmed) {
                list.push(trimmed.to_string());
            }
        }
        list
    }

    pub fn effective_kb_layouts_csv(&self) -> String {
        self.active_kb_layout_list().join(",")
    }

    pub fn effective_kb_variants_csv(&self) -> String {
        let layouts = self.active_kb_layout_list();
        let primary_var = self.kb_variant.trim();
        if layouts.len() <= 1 {
            return primary_var.to_string();
        }
        if primary_var.is_empty() {
            return String::new();
        }
        let mut vars = vec![primary_var.to_string()];
        for _ in 1..layouts.len() {
            vars.push(String::new());
        }
        vars.join(",")
    }

    pub fn toggle_extra_kb_layout(&mut self, code: &str) -> bool {
        let code = code.trim();
        if code.is_empty() || code == self.kb_layout.trim() {
            return false;
        }
        if let Some(pos) = self.kb_extra_layouts.iter().position(|c| c.trim() == code) {
            self.kb_extra_layouts.remove(pos);
        } else {
            self.kb_extra_layouts.push(code.to_string());
        }
        true
    }

    pub fn cycle_kb_layout(&mut self) -> String {
        let mut list = self.active_kb_layout_list();
        if list.len() <= 1 {
            return self.kb_layout.clone();
        }
        let first = list.remove(0);
        list.push(first);
        self.kb_layout = list.remove(0);
        self.kb_extra_layouts = list;
        // Clear variant if switching to a different layout family unless user re-picks
        self.kb_variant.clear();
        self.kb_layout.clone()
    }

    pub fn effective_initial_visible_workspaces(&self) -> usize {
        self.initial_visible_workspaces.clamp(1, 9)
    }

    pub fn effective_min_window_size(&self) -> (i32, i32) {
        (
            self.min_window_size.0.clamp(120, 1200),
            self.min_window_size.1.clamp(90, 900),
        )
    }

    pub fn normalize_audio_app_key(raw: &str) -> String {
        raw.trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_string()
    }

    pub fn set_audio_app_role(&mut self, app_key: &str, role: Option<&str>) {
        let key = Self::normalize_audio_app_key(app_key);
        if key.is_empty() {
            return;
        }
        match role.map(|r| r.trim().to_ascii_lowercase()).as_deref() {
            Some("comms") | Some("comm") => {
                self.audio_app_role_overrides.insert(key, "comms".to_string());
            }
            Some("playback") | Some("media") => {
                self.audio_app_role_overrides.insert(key, "playback".to_string());
            }
            _ => {
                self.audio_app_role_overrides.remove(&key);
            }
        }
    }

    /// Returns the safe maximum digital volume slider limit (`100%` unity when anti-clipping is active).
    pub fn max_hardware_volume_pct(&self) -> u8 {
        if self.audio_prevent_clipping { 100 } else { 150 }
    }

    pub fn effective_dsp_quantum(&self) -> u32 {
        match self.audio_dsp_quantum {
            128 | 256 | 512 | 1024 | 2048 => self.audio_dsp_quantum,
            _ => 1024,
        }
    }

    pub fn effective_dsp_sample_rate(&self) -> u32 {
        match self.audio_dsp_sample_rate {
            44100 | 48000 | 88200 | 96000 | 192000 => self.audio_dsp_sample_rate,
            _ => 48000,
        }
    }

    pub fn to_dsp_params(&self) -> velox_dsp::DspParams {
        velox_dsp::DspParams {
            enabled: self.audio_dsp_enabled,
            preset: velox_dsp::DspPreset::from_key(&self.audio_dsp_preset),
            preamp_db: self.audio_dsp_preamp_db,
            auto_headroom: self.audio_dsp_auto_headroom,
            subsonic_hpf_hz: self.audio_dsp_subsonic_hz,
            dynamic_bass_enabled: self.audio_dsp_dynamic_bass_enabled,
            dynamic_bass_db: self.audio_dsp_dynamic_bass_db,
            dynamic_bass_freq_hz: self.audio_dsp_dynamic_bass_freq_hz,
            dynamic_bass_punch: self.audio_dsp_dynamic_bass_punch,
            warmth_mud_cut_db: self.audio_dsp_mud_cut_db,
            vocal_presence_db: self.audio_dsp_vocal_presence_db,
            clarity_enabled: self.audio_dsp_clarity_enabled,
            clear_treble_db: self.audio_dsp_clear_treble_db,
            treble_freq_hz: self.audio_dsp_treble_freq_hz,
            air_shimmer_db: self.audio_dsp_air_shimmer_db,
            de_ess_amount: self.audio_dsp_de_ess_amount,
            dynamic_volume_enabled: self.audio_dsp_dynamic_volume_enabled,
            dynamic_volume_amount: self.audio_dsp_dynamic_volume_amount,
            dynamic_volume_target_lufs: self.audio_dsp_dynamic_volume_target_lufs,
            dynamic_volume_max_boost_db: self.audio_dsp_dynamic_volume_max_boost_db,
            normalize_enabled: self.audio_dsp_normalize_enabled,
            normalize_strength: self.audio_dsp_normalize_strength,
            power_utilization_pct: self.audio_dsp_power_utilization_pct,
            band_peak_guard: self.audio_dsp_band_peak_guard,
            membrane_guard: self.audio_dsp_membrane_guard,
            spl_cap_db: self.audio_dsp_spl_cap_db,
            stereo_width: self.audio_dsp_stereo_width,
            crossfeed_amount: self.audio_dsp_crossfeed_amount,
            channel_balance: self.audio_dsp_channel_balance,
            tube_warmth: self.audio_dsp_tube_warmth,
            limiter_enabled: self.audio_dsp_limiter_enabled,
            limiter_ceiling_db: self.audio_dsp_limiter_ceiling_db,
            limiter_release_ms: self.audio_dsp_limiter_release_ms,
            soft_clip_enabled: self.audio_dsp_soft_clip_enabled,
            eq_bands_db: self.audio_dsp_eq_bands_db,
            spatial_mode: velox_dsp::SpatialMode::from_key(&self.audio_dsp_spatial_mode),
            spatial_channels: velox_dsp::SpatialChannelsMode::from_channels(self.audio_dsp_spatial_channels),
            spatial_intensity: self.audio_dsp_spatial_intensity,
            sub_bass_depth: self.audio_dsp_sub_bass_depth,
        }
        .sanitized()
    }

    pub fn apply_dsp_params(&mut self, params: &velox_dsp::DspParams) {
        let p = params.sanitized();
        self.audio_dsp_enabled = p.enabled;
        self.audio_dsp_preset = p.preset.as_key().to_string();
        self.audio_dsp_preamp_db = p.preamp_db;
        self.audio_dsp_auto_headroom = p.auto_headroom;
        self.audio_dsp_subsonic_hz = p.subsonic_hpf_hz;
        self.audio_dsp_dynamic_bass_enabled = p.dynamic_bass_enabled;
        self.audio_dsp_dynamic_bass_db = p.dynamic_bass_db;
        self.audio_dsp_dynamic_bass_freq_hz = p.dynamic_bass_freq_hz;
        self.audio_dsp_dynamic_bass_punch = p.dynamic_bass_punch;
        self.audio_dsp_mud_cut_db = p.warmth_mud_cut_db;
        self.audio_dsp_vocal_presence_db = p.vocal_presence_db;
        self.audio_dsp_clarity_enabled = p.clarity_enabled;
        self.audio_dsp_clear_treble_db = p.clear_treble_db;
        self.audio_dsp_treble_freq_hz = p.treble_freq_hz;
        self.audio_dsp_air_shimmer_db = p.air_shimmer_db;
        self.audio_dsp_de_ess_amount = p.de_ess_amount;
        self.audio_dsp_dynamic_volume_enabled = p.dynamic_volume_enabled;
        self.audio_dsp_dynamic_volume_amount = p.dynamic_volume_amount;
        self.audio_dsp_dynamic_volume_target_lufs = p.dynamic_volume_target_lufs;
        self.audio_dsp_dynamic_volume_max_boost_db = p.dynamic_volume_max_boost_db;
        self.audio_dsp_normalize_enabled = p.normalize_enabled;
        self.audio_dsp_normalize_strength = p.normalize_strength;
        self.audio_dsp_power_utilization_pct = p.power_utilization_pct;
        self.audio_dsp_band_peak_guard = p.band_peak_guard;
        self.audio_dsp_membrane_guard = p.membrane_guard;
        self.audio_dsp_spl_cap_db = p.spl_cap_db;
        self.audio_dsp_stereo_width = p.stereo_width;
        self.audio_dsp_crossfeed_amount = p.crossfeed_amount;
        self.audio_dsp_channel_balance = p.channel_balance;
        self.audio_dsp_tube_warmth = p.tube_warmth;
        self.audio_dsp_limiter_enabled = p.limiter_enabled;
        self.audio_dsp_limiter_ceiling_db = p.limiter_ceiling_db;
        self.audio_dsp_limiter_release_ms = p.limiter_release_ms;
        self.audio_dsp_soft_clip_enabled = p.soft_clip_enabled;
        self.audio_dsp_eq_bands_db = p.eq_bands_db;
        self.audio_dsp_spatial_mode = p.spatial_mode.as_key().to_string();
        self.audio_dsp_spatial_channels = p.spatial_channels.channel_count();
        self.audio_dsp_spatial_intensity = p.spatial_intensity;
        self.audio_dsp_sub_bass_depth = p.sub_bass_depth;
    }

    pub fn apply_dsp_preset(&mut self, preset: velox_dsp::DspPreset) {
        if preset == velox_dsp::DspPreset::Custom {
            self.audio_dsp_preset = preset.as_key().to_string();
        } else {
            let mut params = preset.params();
            params.spl_cap_db = self.audio_dsp_spl_cap_db;
            params.membrane_guard = self.audio_dsp_membrane_guard;
            params.spatial_mode = velox_dsp::SpatialMode::from_key(&self.audio_dsp_spatial_mode);
            params.spatial_channels =
                velox_dsp::SpatialChannelsMode::from_channels(self.audio_dsp_spatial_channels);
            params.spatial_intensity = self.audio_dsp_spatial_intensity;
            self.apply_dsp_params(&params);
        }
    }

    pub fn bind_and_apply_device_profile(&mut self, hw_sink: Option<&str>, profile_id: &str) {
        let profile = velox_dsp::profile_by_id(profile_id);
        self.audio_active_device_profile = profile.id.to_string();
        if let Some(sink) = hw_sink.filter(|s| !s.trim().is_empty()) {
            if profile.id == "auto_safe" {
                self.audio_device_profiles.remove(sink);
            } else {
                self.audio_device_profiles
                    .insert(sink.to_string(), profile.id.to_string());
            }
        }
        let mut dsp = self.to_dsp_params();
        dsp.apply_device_profile(profile);
        if let Some(custom) = self.audio_custom_profile_overrides.get(profile.id) {
            custom.apply_to_params(&mut dsp, profile.max_safe_power_pct);
        }
        self.apply_dsp_params(&dsp);
    }

    pub fn reference_tuning_for_profile(&self, profile_id: &str) -> SavedAcousticTuning {
        let profile = velox_dsp::profile_by_id(profile_id);
        let mut dsp = self.to_dsp_params();
        dsp.apply_device_profile(profile);
        if let Some(custom) = self.audio_custom_profile_overrides.get(profile.id) {
            custom.apply_to_params(&mut dsp, profile.max_safe_power_pct);
        }
        SavedAcousticTuning::from_params(&dsp)
    }

    pub fn has_saved_profile_override(&self, profile_id: &str) -> bool {
        let profile = velox_dsp::profile_by_id(profile_id);
        self.audio_custom_profile_overrides.contains_key(profile.id)
    }

    pub fn has_unsaved_profile_edits(&self, profile_id: &str) -> bool {
        let current = SavedAcousticTuning::from_params(&self.to_dsp_params());
        current != self.reference_tuning_for_profile(profile_id)
    }

    pub fn save_active_profile_tuning(&mut self, hw_sink: Option<&str>, profile_id: &str) {
        let profile = velox_dsp::profile_by_id(profile_id);
        self.audio_active_device_profile = profile.id.to_string();
        if let Some(sink) = hw_sink.filter(|s| !s.trim().is_empty())
            && profile.id != "auto_safe"
        {
            self.audio_device_profiles
                .insert(sink.to_string(), profile.id.to_string());
        }
        let tuning = SavedAcousticTuning::from_params(&self.to_dsp_params());
        self.audio_custom_profile_overrides
            .insert(profile.id.to_string(), tuning);
        if let Some(sink) = hw_sink.filter(|s| !s.trim().is_empty()) {
            self.remember_device_audio_state(sink, None, None, None);
        }
    }

    pub fn lookup_device_audio_state(&self, hw_sink: &str) -> Option<&SavedDeviceAudioState> {
        let trimmed = hw_sink.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.audio_device_states
            .get(trimmed)
            .or_else(|| self.audio_device_states.get(&canonical_audio_device_key(trimmed)))
    }

    pub fn lookup_device_profile_id(&self, hw_sink: &str) -> Option<&str> {
        let trimmed = hw_sink.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.lookup_device_audio_state(trimmed)
            .map(|s| s.device_profile.as_str())
            .filter(|id| !id.trim().is_empty())
            .or_else(|| {
                self.audio_device_profiles
                    .get(trimmed)
                    .or_else(|| self.audio_device_profiles.get(&canonical_audio_device_key(trimmed)))
                    .map(String::as_str)
            })
    }

    pub fn to_device_audio_state(
        &self,
        volume_pct: Option<u8>,
        muted: Option<bool>,
        bt_mode: Option<&str>,
    ) -> SavedDeviceAudioState {
        SavedDeviceAudioState {
            device_profile: self.audio_active_device_profile.clone(),
            dsp_preset: self.audio_dsp_preset.clone(),
            dsp_enabled: self.audio_dsp_enabled,
            dsp_apply_to_comms: self.audio_dsp_apply_to_comms,
            tuning: SavedAcousticTuning::from_params(&self.to_dsp_params()),
            volume_pct,
            muted,
            bt_preferred_mode: bt_mode.map(|m| m.to_string()),
            sample_rate: Some(self.audio_dsp_sample_rate),
        }
    }

    pub fn remember_device_audio_state(
        &mut self,
        hw_sink: &str,
        volume_pct: Option<u8>,
        muted: Option<bool>,
        bt_mode: Option<&str>,
    ) {
        let trimmed = hw_sink.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = canonical_audio_device_key(trimmed);
        let prev = self.lookup_device_audio_state(trimmed).cloned();
        let next_vol = volume_pct.or_else(|| prev.as_ref().and_then(|s| s.volume_pct));
        let next_muted = muted.or_else(|| prev.as_ref().and_then(|s| s.muted));
        let next_bt = bt_mode
            .map(str::to_string)
            .or_else(|| prev.as_ref().and_then(|s| s.bt_preferred_mode.clone()));
        let state = self.to_device_audio_state(next_vol, next_muted, next_bt.as_deref());
        if self.audio_active_device_profile != "auto_safe" {
            self.audio_device_profiles
                .insert(key.clone(), self.audio_active_device_profile.clone());
        }
        self.audio_device_states.insert(key, state);
    }

    pub fn apply_saved_device_audio_state(&mut self, st: &SavedDeviceAudioState) {
        let profile = velox_dsp::profile_by_id(&st.device_profile);
        self.audio_active_device_profile = profile.id.to_string();
        self.audio_dsp_enabled = st.dsp_enabled;
        self.audio_dsp_apply_to_comms = st.dsp_apply_to_comms;
        self.audio_dsp_preset = st.dsp_preset.clone();
        if let Some(sr) = st.sample_rate {
            self.audio_dsp_sample_rate = sr.clamp(44100, 192000);
        }
        let dsp = st.to_dsp_params(profile.max_safe_power_pct);
        self.apply_dsp_params(&dsp);
        self.audio_dsp_enabled = st.dsp_enabled;
    }

    pub fn record_recent_output_device(&mut self, hw_sink: &str) {
        let trimmed = hw_sink.trim();
        if trimmed.is_empty() {
            return;
        }
        let canon = canonical_audio_device_key(trimmed);
        self.audio_recent_output_devices
            .retain(|existing| canonical_audio_device_key(existing) != canon && existing != trimmed);
        self.audio_recent_output_devices.insert(0, trimmed.to_string());
        self.audio_recent_output_devices.truncate(12);
    }

    pub fn pick_fallback_output_device<'a>(
        &self,
        failed_sink: &str,
        available_sinks: &'a [String],
    ) -> Option<&'a str> {
        let failed_canon = canonical_audio_device_key(failed_sink);
        for prev in &self.audio_recent_output_devices {
            let prev_canon = canonical_audio_device_key(prev);
            if prev_canon == failed_canon || prev == failed_sink {
                continue;
            }
            if let Some(found) = available_sinks
                .iter()
                .find(|s| *s == prev || canonical_audio_device_key(s) == prev_canon)
            {
                return Some(found.as_str());
            }
        }
        None
    }

    /// Reverts active DSP parameters either back to the saved user override (if modified after saving)
    /// or cleanly restores factory profile defaults (`to_factory = true` or when no unsaved delta exists).
    pub fn revert_profile_tuning(&mut self, profile_id: &str, to_factory: bool) {
        let profile = velox_dsp::profile_by_id(profile_id);
        if to_factory || !self.has_unsaved_profile_edits(profile.id) {
            self.audio_custom_profile_overrides.remove(profile.id);
        }
        let mut dsp = self.to_dsp_params();
        dsp.apply_device_profile(profile);
        if let Some(custom) = self.audio_custom_profile_overrides.get(profile.id) {
            custom.apply_to_params(&mut dsp, profile.max_safe_power_pct);
        }
        self.apply_dsp_params(&dsp);
    }
}

fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return Path::new(&home).join(rest);
        }
    }
    PathBuf::from(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_toml() {
        let mut cfg = Config::default();
        cfg.accent_theme = "Violet".to_string();
        cfg.gap_px = 16;
        cfg.panel_position = PanelPosition::Bottom;
        cfg.shelf_style = ShelfStyle::Floating;
        cfg.layout_mode = LayoutMode::Columns;
        cfg.comms_output_device = Some("headset".to_string());

        let serialized = toml::to_string_pretty(&cfg).expect("serialize config");
        let parsed: Config = toml::from_str(&serialized).expect("deserialize config");
        assert_eq!(parsed.accent_theme, "Violet");
        assert_eq!(parsed.gap_px, 16);
        assert_eq!(parsed.panel_position, PanelPosition::Bottom);
        assert_eq!(parsed.shelf_style, ShelfStyle::Floating);
        assert_eq!(parsed.layout_mode, LayoutMode::Columns);
        assert_eq!(parsed.comms_output_device.as_deref(), Some("headset"));
        assert_eq!(parsed.accent_rgb(), [147, 94, 247]);
        assert!(parsed.windows_shortcuts);
        assert!(!parsed.show_system_processes);
        assert_eq!(parsed.vrr_mode, VrrMode::Off);
        assert!(parsed.video_battery_saver);
        assert_eq!(parsed.idle_refresh_hz, 24);
        assert!(!parsed.battery_saver_modeset);
        assert!(parsed.seamless_refresh_overlay);
        assert!(parsed.show_refresh_overlay);
        assert!(parsed.monitors.is_empty());
        assert!(parsed.disabled_audio_sinks.is_empty());
        assert!(parsed.disabled_audio_sources.is_empty());
        assert!(parsed.dim_unfocused_windows);
        assert!(!parsed.focus_follows_mouse);
        assert!(parsed.freeze_hidden_windows);
        assert!(parsed.game_pointer_lock);
        assert!(parsed.lock_fullscreen_taskbar);
        assert!(parsed.auto_clean_ram_cache);
        assert!(parsed.allow_notification_snooze);
        assert!(!parsed.hide_silent_notifications_in_status_bar);
        assert!(parsed.notification_cooldown_enabled);
        assert!(parsed.notification_organizer_enabled);
        assert!(parsed.notification_summaries_enabled);
        assert!(parsed.notification_history_enabled);
        assert_eq!(parsed.idle_dim_secs, 300);
        assert_eq!(parsed.idle_sleep_secs, 900);
        assert_eq!(parsed.idle_sleep_mode, DisplaySleepMode::DpmsSleep);
        assert!(parsed.minimal_view_enabled);
        assert!(parsed.enable_virtual_role_devices);
        assert!(parsed.dynamic_classic_on_expand);
        assert_eq!(parsed.effective_initial_visible_workspaces(), 5);
        assert_eq!(parsed.effective_min_window_size(), (340, 240));
        assert_eq!(parsed.taskbar_quick_tiles.len(), DEFAULT_TASKBAR_QUICK_TILES.len());

        cfg.set_audio_app_role("Google Chrome", Some("comms"));
        assert_eq!(
            cfg.audio_app_role_overrides.get("google-chrome").map(String::as_str),
            Some("comms")
        );
        cfg.set_audio_app_role("Google Chrome", None);
        assert!(cfg.audio_app_role_overrides.is_empty());
        assert_eq!(parsed.multi_monitor_taskbar, MultiMonitorTaskbarMode::PrimaryOnly);
        assert!(parsed.taskbar_per_monitor_windows);
        assert!(parsed.alt_tab_current_monitor_only);
        assert_eq!(parsed.taskbar_app_tile_style, TaskbarAppTileStyle::Expanded);
        assert!(parsed.taskbar_single_tray);
        assert!(parsed.taskbar_dynamic_width);
        assert!(parsed.audio_prevent_clipping);
        assert!(parsed.audio_dsp_enabled);
        assert!(parsed.audio_dsp_limiter_enabled);
        assert!(parsed.audio_dsp_normalize_enabled);
        assert!(parsed.audio_dsp_band_peak_guard);
        assert!(parsed.audio_dsp_membrane_guard);
        assert_eq!(parsed.audio_dsp_spl_cap_db, 0);
        assert_eq!(parsed.audio_active_device_profile, "auto_safe");
        assert!(parsed.audio_dsp_power_utilization_pct >= 135.0);
        assert_eq!(parsed.max_hardware_volume_pct(), 100);
        assert_eq!(parsed.effective_dsp_quantum(), 1024);
        assert_eq!(parsed.effective_dsp_sample_rate(), 48000);
        assert!(parsed.audio_dsp_limiter_enabled);

        let mut sr_cfg = parsed.clone();
        sr_cfg.audio_dsp_sample_rate = 192000;
        assert_eq!(sr_cfg.effective_dsp_sample_rate(), 192000);
    }

    #[test]
    fn legacy_config_without_dsp_fields_deserializes_with_safe_defaults() {
        let legacy = r#"
            accent_theme = "Cobalt"
            gap_px = 12
            saved_volume_pct = 85
        "#;
        let parsed: Config = toml::from_str(legacy).expect("legacy config parses without DSP fields");
        assert_eq!(parsed.saved_volume_pct, Some(85));
        assert!(parsed.audio_prevent_clipping);
        assert!(parsed.audio_dsp_enabled);
        assert!(parsed.audio_dsp_limiter_enabled);
        assert!(parsed.audio_dsp_normalize_enabled);
        assert!(parsed.audio_dsp_band_peak_guard);
        assert!(parsed.audio_dsp_membrane_guard);
        assert_eq!(parsed.audio_active_device_profile, "auto_safe");
        assert_eq!(parsed.max_hardware_volume_pct(), 100);
        assert_eq!(parsed.to_dsp_params().preset, velox_dsp::DspPreset::AudiophileStudio);
        assert_eq!(parsed.dynamic_brightness_mode, DynamicBrightnessMode::SamsungDynamic);
        assert!(parsed.dynamic_power_backlight_sync);
        assert!(parsed.va_burnin_guard);
        assert!(!parsed.dynamic_brightness_in_games);
        assert!((parsed.idle_dim_level - 0.86).abs() < 0.001);

        let mut mod_cfg = parsed.clone();
        mod_cfg.apply_dsp_preset(velox_dsp::DspPreset::DeepDynamicBass);
        assert_eq!(mod_cfg.audio_dsp_preset, "deep_dynamic_bass");
        assert!(mod_cfg.audio_dsp_dynamic_bass_db > 5.0);
        mod_cfg.bind_and_apply_device_profile(Some("alsa_output.pci.analog"), "logitech_z623");
        assert_eq!(
            mod_cfg.audio_device_profiles.get("alsa_output.pci.analog").map(String::as_str),
            Some("logitech_z623")
        );
        assert!(mod_cfg.audio_dsp_power_utilization_pct >= 175.0);
        mod_cfg.bind_and_apply_device_profile(Some("bluez_output.AA"), "philips_tak5500al_safe75");
        assert_eq!(mod_cfg.audio_dsp_spl_cap_db, 75);
        mod_cfg.audio_prevent_clipping = false;
        assert_eq!(mod_cfg.max_hardware_volume_pct(), 150);

        // Save custom rebass & wide stage tuning for PRO X Rebass, persist/re-apply, then revert to factory
        mod_cfg.bind_and_apply_device_profile(Some("usb_pro_x"), "logitech_pro_x_rebass");
        mod_cfg.audio_dsp_stereo_width = 1.88;
        mod_cfg.audio_dsp_dynamic_bass_db = 9.0;
        mod_cfg.audio_dsp_eq_bands_db[0] = 3.5;
        assert!(mod_cfg.has_unsaved_profile_edits("logitech_pro_x_rebass"));
        mod_cfg.save_active_profile_tuning(Some("usb_pro_x"), "logitech_pro_x_rebass");
        assert!(mod_cfg.has_saved_profile_override("logitech_pro_x_rebass"));
        assert!(!mod_cfg.has_unsaved_profile_edits("logitech_pro_x_rebass"));

        let saved_toml = toml::to_string(&mod_cfg).expect("serialize custom profile overrides");
        let mut reloaded: Config = toml::from_str(&saved_toml).expect("reload custom profile overrides");
        reloaded.bind_and_apply_device_profile(Some("usb_pro_x"), "logitech_pro_x_rebass");
        assert!((reloaded.audio_dsp_stereo_width - 1.88).abs() < 1e-4);
        assert!((reloaded.audio_dsp_dynamic_bass_db - 9.0).abs() < 1e-4);

        // Editing without saving -> revert restores saved custom values first; second revert restores factory defaults
        reloaded.audio_dsp_stereo_width = 0.90;
        assert!(reloaded.has_unsaved_profile_edits("logitech_pro_x_rebass"));
        reloaded.revert_profile_tuning("logitech_pro_x_rebass", false);
        assert!((reloaded.audio_dsp_stereo_width - 1.88).abs() < 1e-4);
        reloaded.revert_profile_tuning("logitech_pro_x_rebass", true);
        assert!(!reloaded.has_saved_profile_override("logitech_pro_x_rebass"));
        let factory_rebass = velox_dsp::profile_by_id("logitech_pro_x_rebass");
        assert!((reloaded.audio_dsp_stereo_width - factory_rebass.stereo_width).abs() < 1e-4);

        // Per-device remembered audio settings + automatic fallback to last output when buds disconnect
        reloaded.record_recent_output_device("alsa_output.pci.z623");
        reloaded.bind_and_apply_device_profile(Some("alsa_output.pci.z623"), "logitech_z623");
        reloaded.audio_dsp_dynamic_bass_db = 7.2;
        reloaded.remember_device_audio_state("alsa_output.pci.z623", Some(82), Some(false), None);

        reloaded.record_recent_output_device("bluez_output.AA_BB_CC.a2dp-sink");
        reloaded.bind_and_apply_device_profile(Some("bluez_output.AA_BB_CC.a2dp-sink"), "jbl_xtreme_3");
        reloaded.audio_dsp_dynamic_bass_db = 4.5;
        reloaded.remember_device_audio_state(
            "bluez_output.AA_BB_CC.a2dp-sink",
            Some(64),
            Some(false),
            Some("mic_audio"),
        );

        let avail = vec![
            "alsa_output.pci.z623".to_string(),
            "alsa_output.hdmi.unused".to_string(),
        ];
        let fb = reloaded
            .pick_fallback_output_device("bluez_output.AA_BB_CC.a2dp-sink", &avail)
            .expect("returns previous active device");
        assert_eq!(fb, "alsa_output.pci.z623");
        let saved_z623 = reloaded.lookup_device_audio_state(fb).unwrap().clone();
        reloaded.apply_saved_device_audio_state(&saved_z623);
        assert_eq!(reloaded.audio_active_device_profile, "logitech_z623");
        assert!((reloaded.audio_dsp_dynamic_bass_db - 7.2).abs() < 1e-4);
        // Canonical BT key matches across profile suffixes
        assert_eq!(
            reloaded
                .lookup_device_audio_state("bluez_output.AA_BB_CC.headset-head-unit")
                .and_then(|s| s.bt_preferred_mode.as_deref()),
            Some("mic_audio")
        );
    }

    #[test]
    fn layout_modes_and_advisor_recommend_sensible_layouts() {
        assert_eq!(LayoutMode::MasterStack.cycle(), LayoutMode::Columns);
        assert_eq!(LayoutMode::Columns.cycle(), LayoutMode::Grid);
        assert_eq!(LayoutMode::Grid.cycle(), LayoutMode::ThreeColumn);
        assert_eq!(LayoutMode::ThreeColumn.cycle(), LayoutMode::Monocle);
        assert_eq!(LayoutMode::Monocle.cycle(), LayoutMode::Floating);
        assert_eq!(LayoutMode::Floating.cycle(), LayoutMode::MasterStack);

        let two_mixed = vec![
            WindowTelemetrySummary {
                app_id: "firefox".to_string(),
                ..WindowTelemetrySummary::default()
            },
            WindowTelemetrySummary {
                app_id: "discord".to_string(),
                is_comms: true,
                ..WindowTelemetrySummary::default()
            },
        ];
        let a2 = recommend_layout_mode(&two_mixed, 1920, LayoutMode::MasterStack);
        assert_eq!(a2.recommended_mode, LayoutMode::Columns);

        let three_wide = vec![
            WindowTelemetrySummary::default(),
            WindowTelemetrySummary {
                is_terminal: true,
                ..WindowTelemetrySummary::default()
            },
            WindowTelemetrySummary {
                is_comms: true,
                ..WindowTelemetrySummary::default()
            },
        ];
        let a3 = recommend_layout_mode(&three_wide, 2560, LayoutMode::Columns);
        assert_eq!(a3.recommended_mode, LayoutMode::ThreeColumn);

        let four_apps = vec![
            WindowTelemetrySummary::default(),
            WindowTelemetrySummary::default(),
            WindowTelemetrySummary::default(),
            WindowTelemetrySummary::default(),
        ];
        let a4 = recommend_layout_mode(&four_apps, 1920, LayoutMode::Columns);
        assert_eq!(a4.recommended_mode, LayoutMode::Grid);

        let snapped = vec![
            WindowTelemetrySummary {
                snapped: true,
                ..WindowTelemetrySummary::default()
            },
            WindowTelemetrySummary {
                floating: true,
                ..WindowTelemetrySummary::default()
            },
        ];
        let am = recommend_layout_mode(&snapped, 1920, LayoutMode::Floating);
        assert_eq!(am.recommended_mode, LayoutMode::Floating);
    }

    #[test]
    fn quick_tile_customization_reorders_and_toggles_cleanly() {
        let mut cfg = Config::default();
        assert!(cfg.move_taskbar_tile("notif", -1));
        assert_eq!(cfg.effective_taskbar_tiles().last().map(String::as_str), Some("bg_processes"));
        cfg.toggle_taskbar_tile_visible("wifi");
        assert!(!cfg.effective_taskbar_tiles().iter().any(|t| t == "wifi"));
        cfg.reset_taskbar_tiles();
        assert_eq!(cfg.effective_taskbar_tiles(), default_taskbar_quick_tiles());
    }

    #[test]
    fn video_battery_saver_and_vrr_plan_works() {
        let modes = [60, 120, 144];
        let active = compute_effective_refresh_plan(
            0,
            144,
            &modes,
            VrrMode::Auto,
            true,
            true,
            10,
            true,
            false,
            0.2,
            false,
            false,
            30,
            true,
            false,
        );
        assert_eq!(active.effective_pace_hz, 144);
        assert!(!active.use_vrr);

        let video_vrr = compute_effective_refresh_plan(
            0,
            144,
            &modes,
            VrrMode::Auto,
            true,
            true,
            10,
            true,
            false,
            2.5,
            false,
            false,
            30,
            true,
            false,
        );
        assert_eq!(video_vrr.effective_pace_hz, 30);
        assert_eq!(video_vrr.target_kms_hz, 144);
        assert!(video_vrr.use_vrr);

        // Fixed-refresh display with seamless refresh overlay + video battery saver: paces smoothly at video fps while keeping KMS at 144Hz.
        let video_non_vrr_overlay = compute_effective_refresh_plan(
            0,
            144,
            &modes,
            VrrMode::Off,
            false,
            true,
            24,
            false,
            true,
            8.0,
            false,
            false,
            30,
            true,
            false,
        );
        assert_eq!(video_non_vrr_overlay.effective_pace_hz, 30);
        assert_eq!(video_non_vrr_overlay.target_kms_hz, 144);
        assert!(!video_non_vrr_overlay.use_vrr);

        // Active video whose exact fps isn't matched (detected_video_fps=0) still stays full native Hz.
        let unquantized_video = compute_effective_refresh_plan(
            0,
            144,
            &modes,
            VrrMode::Auto,
            true,
            true,
            24,
            false,
            true,
            10.0,
            false,
            false,
            0,
            true,
            false,
        );
        assert_eq!(unquantized_video.effective_pace_hz, 144);

        let video_non_vrr_kms = compute_effective_refresh_plan(
            0,
            144,
            &modes,
            VrrMode::Auto,
            false,
            true,
            10,
            true,
            false,
            4.0,
            false,
            false,
            30,
            true,
            false,
        );
        assert_eq!(video_non_vrr_kms.effective_pace_hz, 30);
        assert_eq!(video_non_vrr_kms.target_kms_hz, 60);
        assert!(!video_non_vrr_kms.use_vrr);

        // Truly static screen (no input and no visible surface commits) engages idle downclock.
        let idle_vrr = compute_effective_refresh_plan(
            0,
            144,
            &modes,
            VrrMode::Auto,
            true,
            true,
            10,
            true,
            true,
            5.0,
            false,
            false,
            0,
            false,
            false,
        );
        assert_eq!(idle_vrr.effective_pace_hz, 10);
        assert_eq!(idle_vrr.target_kms_hz, 144);
        assert!(idle_vrr.use_vrr);

        // Seamless refresh overlay keeps KMS steady at 144Hz even when capping active desktop to 60Hz (0 black screen!).
        let overlay_cap = compute_effective_refresh_plan(
            60,
            144,
            &modes,
            VrrMode::Off,
            false,
            true,
            24,
            true,
            true,
            0.2,
            false,
            false,
            0,
            true,
            false,
        );
        assert_eq!(overlay_cap.effective_pace_hz, 60);
        assert_eq!(overlay_cap.target_kms_hz, 144);

        // Low Latency Mode overrides battery saver and keeps full native refresh unthrottled.
        let low_lat = compute_effective_refresh_plan(
            0,
            144,
            &modes,
            VrrMode::Auto,
            true,
            true,
            10,
            true,
            false,
            12.0,
            false,
            false,
            30,
            false,
            true,
        );
        assert_eq!(low_lat.effective_pace_hz, 144);
        assert_eq!(low_lat.target_kms_hz, 144);
        assert!(!low_lat.use_vrr);
    }

    #[test]
    fn custom_shortcuts_and_lock_mode_preserve_defaults_and_override_cleanly() {
        let mut cfg = Config::default();
        assert_eq!(cfg.lock_screen_mode, LockScreenMode::LightDm);
        assert_eq!(cfg.effective_shortcut("lock_screen").as_deref(), Some("Win+L"));
        assert!(!cfg.is_shortcut_customized("lock_screen"));

        let formatted = format_shortcut_combo(true, true, false, false, "l");
        assert_eq!(formatted, "Ctrl+Alt+L");
        let parsed = parse_shortcut_combo(&formatted).unwrap();
        assert!(parsed.ctrl && parsed.alt && !parsed.shift && !parsed.super_key);
        assert_eq!(parsed.key, "L");

        cfg.set_custom_shortcut("lock_screen", Some(&formatted));
        assert!(cfg.is_shortcut_customized("lock_screen"));
        assert_eq!(
            cfg.effective_shortcut("lock_screen").as_deref(),
            Some("Ctrl+Alt+L")
        );

        // Reset back to default removes explicit override
        cfg.set_custom_shortcut("lock_screen", None);
        assert!(!cfg.is_shortcut_customized("lock_screen"));
        assert_eq!(cfg.effective_shortcut("lock_screen").as_deref(), Some("Win+L"));
    }

    #[test]
    fn telemetry_roundtrip_enforces_0600_and_rejects_symlinks() {
        use std::os::unix::fs::PermissionsExt;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("velox_telemetry_sec_{nanos}"));
        let _ = fs::remove_dir_all(&dir);

        let ws_path = dir.join("velox-workspace.json");
        let sample = WorkspaceTelemetry {
            active_workspace: 3,
            monitor_count: 2,
            ..WorkspaceTelemetry::default()
        };
        assert!(telemetry_save(&sample, Some(ws_path.clone())));
        let mode = fs::symlink_metadata(&ws_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded: WorkspaceTelemetry = telemetry_load(Some(ws_path.clone()));
        assert_eq!(loaded.active_workspace, 3);
        assert_eq!(loaded.monitor_count, 2);

        // Symlink telemetry target must be rejected cleanly on save & load.
        let victim = dir.join("victim.json");
        fs::write(&victim, br#"{"active_workspace":9}"#).unwrap();
        let sym = dir.join("sym-display.json");
        std::os::unix::fs::symlink(&victim, &sym).unwrap();
        assert!(!telemetry_save(&DisplayTelemetry::default(), Some(sym.clone())));
        assert_eq!(
            fs::read_to_string(&victim).unwrap(),
            r#"{"active_workspace":9}"#
        );
        let sym_loaded: DisplayTelemetry = telemetry_load(Some(sym));
        assert_eq!(sym_loaded, DisplayTelemetry::default());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_picker_portal_prefers_files_app_or_falls_back_to_dolphin_kde() {
        let installed = vec![
            "cosmic".to_string(),
            "gtk".to_string(),
            "kde".to_string(),
        ];
        assert_eq!(
            resolve_file_picker_portal_chain("dolphin", &installed),
            vec!["kde", "gtk"]
        );
        assert_eq!(
            resolve_file_picker_portal_chain("cosmic-files", &installed),
            vec!["cosmic", "kde", "gtk"]
        );
        // Without gnome.portal installed, Nautilus falls back to Dolphin (kde) instead of gtk.
        assert_eq!(
            resolve_file_picker_portal_chain("nautilus", &installed),
            vec!["kde", "gtk"]
        );
        let with_gnome = vec!["gnome".to_string(), "gtk".to_string(), "kde".to_string()];
        assert_eq!(
            resolve_file_picker_portal_chain("nautilus", &with_gnome),
            vec!["gnome", "kde", "gtk"]
        );
        // File managers without their own portal picker (Thunar, PCManFM, Nemo) use Dolphin (kde) first.
        assert_eq!(
            resolve_file_picker_portal_chain("thunar", &installed),
            vec!["kde", "gtk"]
        );
        assert_eq!(
            resolve_file_picker_portal_chain("pcmanfm", &installed),
            vec!["kde", "gtk"]
        );

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("velox_portal_test_{nanos}"));
        let _ = fs::remove_dir_all(&dir);
        let conf = dir.join("velox-portals.conf");
        assert!(sync_file_picker_portal_at(&conf, "thunar", &installed));
        assert!(!sync_file_picker_portal_at(&conf, "thunar", &installed));
        let text = fs::read_to_string(&conf).unwrap();
        assert!(text.contains("org.freedesktop.impl.portal.FileChooser=kde;gtk;"));
        assert!(sync_file_picker_portal_at(&conf, "cosmic-files", &installed));
        let text2 = fs::read_to_string(&conf).unwrap();
        assert!(text2.contains("org.freedesktop.impl.portal.FileChooser=cosmic;kde;gtk;"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn saved_hardware_brightness_and_bluetooth_roundtrip_toml() {
        let base: Config = toml::from_str("").expect("default config parses");
        assert_eq!(base.saved_brightness_pct, None);
        assert_eq!(base.saved_bluetooth_enabled, None);
        assert!(base.mouse_accel_enabled);
        assert!(!base.mouse_raw_input);
        assert!(base.mouse_anti_jump);
        assert_eq!(base.mouse_jump_threshold_px, 140);
        assert!(!base.low_latency_mode);

        let mut cfg = Config::default();
        cfg.saved_brightness_pct = Some(5);
        cfg.saved_bluetooth_enabled = Some(false);
        cfg.mouse_accel_enabled = false;
        cfg.mouse_sensitivity = -0.25;
        cfg.mouse_raw_input = true;
        cfg.mouse_anti_jump = true;
        cfg.mouse_jump_threshold_px = 180;
        cfg.low_latency_mode = true;
        let serialized = toml::to_string_pretty(&cfg).expect("serialize config");
        let parsed: Config = toml::from_str(&serialized).expect("re-parse config");
        assert_eq!(parsed.saved_brightness_pct, Some(5));
        assert_eq!(parsed.saved_bluetooth_enabled, Some(false));
        assert!(!parsed.mouse_accel_enabled);
        assert!((parsed.mouse_sensitivity - (-0.25)).abs() < 0.001);
        assert!(parsed.mouse_raw_input);
        assert!(parsed.mouse_anti_jump);
        assert_eq!(parsed.mouse_jump_threshold_px, 180);
        assert!(parsed.low_latency_mode);
    }
}
