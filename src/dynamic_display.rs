use serde::{Deserialize, Serialize};

pub const ZONE_COLS: usize = 8;
pub const ZONE_ROWS: usize = 4;
pub const ZONE_COUNT: usize = ZONE_COLS * ZONE_ROWS;

/// Content-adaptive display contrast & dynamic brightness mode ("OLED system" for LCD/VA/OLED).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicBrightnessMode {
    Off,
    EcoSave,
    SamsungDynamic,
    OledTrueContrast,
}

impl Default for DynamicBrightnessMode {
    fn default() -> Self {
        Self::SamsungDynamic
    }
}

impl DynamicBrightnessMode {
    pub const ALL: [Self; 4] = [
        Self::Off,
        Self::EcoSave,
        Self::SamsungDynamic,
        Self::OledTrueContrast,
    ];

    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::EcoSave,
            Self::EcoSave => Self::SamsungDynamic,
            Self::SamsungDynamic => Self::OledTrueContrast,
            Self::OledTrueContrast => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::EcoSave => "Eco Power Saver",
            Self::SamsungDynamic => "Samsung Dynamic",
            Self::OledTrueContrast => "True OLED Contrast",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => "Dyn: Off",
            Self::EcoSave => "Dyn: Eco",
            Self::SamsungDynamic => "Dyn: Samsung",
            Self::OledTrueContrast => "Dyn: OLED+",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Off => "Native panel output (direct scanout, no local contrast shaping)",
            Self::EcoSave => "Gentle APL power saving & softer whites while keeping UI natural",
            Self::SamsungDynamic => {
                "Samsung LED/VA UHD-Dimming style: deep dark zones, punchy contrast & legible text"
            }
            Self::OledTrueContrast => {
                "Deepest pitch-black VA shadow floor, local backlight dim & vivid highlights"
            }
        }
    }

    pub fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Mode-scaled curve weights: `(contrast_mult, black_floor_mult, max_zone_dim, vibrancy, max_hw_cut)`.
    pub fn tuning(self) -> (f32, f32, f32, f32, f32) {
        match self {
            Self::Off => (0.0, 0.0, 0.0, 0.0, 0.0),
            Self::EcoSave => (0.45, 0.42, 0.28, 0.03, 0.28),
            Self::SamsungDynamic => (0.95, 0.88, 0.54, 0.08, 0.36),
            Self::OledTrueContrast => (1.15, 1.08, 0.70, 0.10, 0.44),
        }
    }
}

/// Multi-stage inactivity dimming stages engineered to avoid abrupt pops and prevent VA/OLED burn-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleDimStage {
    Active,
    TaskbarSoft,
    PreDim,
    DeepDim,
    BurnInGuard,
    VideoTheater,
}

impl IdleDimStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::TaskbarSoft => "Panel Soft Fade",
            Self::PreDim => "Comfort Pre-Dim",
            Self::DeepDim => "Deep Idle Dim",
            Self::BurnInGuard => "VA Burn-In Guard",
            Self::VideoTheater => "Theater Focus",
        }
    }

    pub fn is_idle_dimmed(self) -> bool {
        matches!(self, Self::PreDim | Self::DeepDim | Self::BurnInGuard)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProgressiveIdlePlan {
    pub stage: IdleDimStage,
    pub screen_dim_alpha: f32,
    pub highlight_cap: f32,
    pub taskbar_dim_alpha: f32,
    pub theater_dim_alpha: f32,
    pub burnin_orbit_active: bool,
    pub burnin_elapsed_secs: f32,
    pub sleep_due: bool,
}

/// Computes progressive inactivity dimming stages so users aren't surprised by an early cut-off,
/// while static UI elements, bright white peaks, and subpixel boundaries are protected from VA/OLED burn-in.
#[allow(clippy::too_many_arguments)]
pub fn compute_progressive_idle_plan(
    raw_idle_secs: u64,
    idle_dim_secs: u32,
    idle_sleep_secs: u32,
    idle_inhibit_on_video: bool,
    video_playing: bool,
    va_burnin_guard: bool,
    idle_dim_level: f32,
    suppress_taskbar_dim: bool,
) -> ProgressiveIdlePlan {
    let deep_level = idle_dim_level.clamp(0.40, 0.94);

    if video_playing {
        let next_theater = if idle_dim_secs == 0 {
            false
        } else {
            let theater_delay = (idle_dim_secs as u64 / 3)
                .clamp(45, 90)
                .min(idle_dim_secs as u64);
            raw_idle_secs >= theater_delay
        };
        let sleep_due = if idle_inhibit_on_video {
            false
        } else {
            idle_sleep_secs > 0 && raw_idle_secs >= idle_sleep_secs as u64
        };
        let taskbar_dim = if suppress_taskbar_dim {
            0.0
        } else if next_theater {
            0.66
        } else if idle_dim_secs > 0 {
            let tb_delay = compute_taskbar_delay_secs(idle_dim_secs);
            if raw_idle_secs >= tb_delay {
                0.24
            } else {
                0.0
            }
        } else {
            0.0
        };
        return ProgressiveIdlePlan {
            stage: if next_theater {
                IdleDimStage::VideoTheater
            } else if taskbar_dim > 0.01 {
                IdleDimStage::TaskbarSoft
            } else {
                IdleDimStage::Active
            },
            screen_dim_alpha: 0.0,
            highlight_cap: 1.0,
            taskbar_dim_alpha: taskbar_dim,
            theater_dim_alpha: if next_theater { 0.76 } else { 0.0 },
            burnin_orbit_active: false,
            burnin_elapsed_secs: 0.0,
            sleep_due,
        };
    }

    let sleep_due = idle_sleep_secs > 0 && raw_idle_secs >= idle_sleep_secs as u64;
    if idle_dim_secs == 0 {
        return ProgressiveIdlePlan {
            stage: IdleDimStage::Active,
            screen_dim_alpha: 0.0,
            highlight_cap: 1.0,
            taskbar_dim_alpha: 0.0,
            theater_dim_alpha: 0.0,
            burnin_orbit_active: false,
            burnin_elapsed_secs: 0.0,
            sleep_due,
        };
    }

    let dim_u64 = idle_dim_secs as u64;
    let taskbar_delay = compute_taskbar_delay_secs(idle_dim_secs);
    let pre_dim_delay = if dim_u64 >= 60 {
        (dim_u64 * 2 / 3).max(dim_u64.saturating_sub(45))
    } else {
        dim_u64
    };
    let burnin_offset = (dim_u64 / 2).clamp(60, 180);
    let burnin_delay = dim_u64.saturating_add(burnin_offset);

    if va_burnin_guard && raw_idle_secs >= burnin_delay {
        let burn_alpha = (deep_level + 0.08).clamp(0.88, 0.95);
        return ProgressiveIdlePlan {
            stage: IdleDimStage::BurnInGuard,
            screen_dim_alpha: burn_alpha,
            highlight_cap: 0.24,
            taskbar_dim_alpha: if suppress_taskbar_dim { 0.0 } else { 0.88 },
            theater_dim_alpha: 0.0,
            burnin_orbit_active: true,
            burnin_elapsed_secs: (raw_idle_secs - burnin_delay) as f32,
            sleep_due,
        };
    }

    if raw_idle_secs >= dim_u64 {
        return ProgressiveIdlePlan {
            stage: IdleDimStage::DeepDim,
            screen_dim_alpha: deep_level,
            highlight_cap: if va_burnin_guard { 0.42 } else { 0.68 },
            taskbar_dim_alpha: if suppress_taskbar_dim { 0.0 } else { 0.72 },
            theater_dim_alpha: 0.0,
            burnin_orbit_active: false,
            burnin_elapsed_secs: 0.0,
            sleep_due,
        };
    }

    if va_burnin_guard && dim_u64 >= 60 && raw_idle_secs >= pre_dim_delay {
        return ProgressiveIdlePlan {
            stage: IdleDimStage::PreDim,
            screen_dim_alpha: 0.24,
            highlight_cap: 0.86,
            taskbar_dim_alpha: if suppress_taskbar_dim { 0.0 } else { 0.34 },
            theater_dim_alpha: 0.0,
            burnin_orbit_active: false,
            burnin_elapsed_secs: 0.0,
            sleep_due,
        };
    }

    if raw_idle_secs >= taskbar_delay {
        return ProgressiveIdlePlan {
            stage: if suppress_taskbar_dim {
                IdleDimStage::Active
            } else {
                IdleDimStage::TaskbarSoft
            },
            screen_dim_alpha: 0.0,
            highlight_cap: 1.0,
            taskbar_dim_alpha: if suppress_taskbar_dim { 0.0 } else { 0.24 },
            theater_dim_alpha: 0.0,
            burnin_orbit_active: false,
            burnin_elapsed_secs: 0.0,
            sleep_due,
        };
    }

    ProgressiveIdlePlan {
        stage: IdleDimStage::Active,
        screen_dim_alpha: 0.0,
        highlight_cap: 1.0,
        taskbar_dim_alpha: 0.0,
        theater_dim_alpha: 0.0,
        burnin_orbit_active: false,
        burnin_elapsed_secs: 0.0,
        sleep_due,
    }
}

/// Computes when gentle taskbar soft-fade begins without startling the user prematurely
/// (e.g. 5 min idle_dim waits 120s instead of an abrupt 25s cutoff).
pub fn compute_taskbar_delay_secs(idle_dim_secs: u32) -> u64 {
    if idle_dim_secs == 0 {
        return u64::MAX;
    }
    ((idle_dim_secs as u64) / 2)
        .clamp(45, 120)
        .min(idle_dim_secs as u64)
}

/// Computes a smooth, imperceptible +/- 2.0 physical-pixel Lissajous pixel-orbit shift during
/// prolonged Stage-3 idle so sharp VA/OLED text & borders never burn stationary subpixel edges.
pub fn compute_pixel_orbit_offset(burnin_elapsed_secs: f32, active: bool) -> (f32, f32) {
    if !active || !burnin_elapsed_secs.is_finite() {
        return (0.0, 0.0);
    }
    let phase = burnin_elapsed_secs.max(0.0) * (std::f32::consts::TAU / 90.0);
    let dx = (phase.sin() * 2.0).clamp(-2.0, 2.0);
    let dy = ((phase * 0.5 + 0.75).cos() * 2.0).clamp(-2.0, 2.0);
    (dx, dy)
}

#[derive(Debug, Clone, PartialEq)]
pub struct SampledFrameMetrics {
    pub apl: f32,
    pub dark_fraction: f32,
    pub bright_fraction: f32,
    pub peak_luma: f32,
    pub zone_luma: [f32; ZONE_COUNT],
    pub zone_peak: [f32; ZONE_COUNT],
}

impl Default for SampledFrameMetrics {
    fn default() -> Self {
        Self {
            apl: 0.5,
            dark_fraction: 0.3,
            bright_fraction: 0.15,
            peak_luma: 0.8,
            zone_luma: [0.5; ZONE_COUNT],
            zone_peak: [0.8; ZONE_COUNT],
        }
    }
}

/// Computes global APL, dark pixel ratio, highlight peak, and an 8x4 local zone luminance map
/// from a tiny downsampled GPU framebuffer readback (`32x18` RGBA/BGRA byte buffer).
pub fn analyze_sampled_rgba_frame(
    pixels: &[u8],
    width: usize,
    height: usize,
    is_bgra: bool,
) -> SampledFrameMetrics {
    if width == 0 || height == 0 || pixels.len() < width * height * 4 {
        return SampledFrameMetrics::default();
    }

    let mut zone_sum = [0.0f32; ZONE_COUNT];
    let mut zone_cnt = [0u32; ZONE_COUNT];
    let mut zone_max = [0.0f32; ZONE_COUNT];
    let mut total_luma = 0.0f64;
    let mut dark_pixels = 0u32;
    let mut bright_pixels = 0u32;
    let mut peak = 0.0f32;
    let total_pixels = (width * height) as f32;

    for y in 0..height {
        let row = (y * ZONE_ROWS / height).min(ZONE_ROWS - 1);
        let row_base = y * width * 4;
        for x in 0..width {
            let idx = row_base + x * 4;
            let (r, g, b) = if is_bgra {
                (
                    pixels[idx + 2] as f32 / 255.0,
                    pixels[idx + 1] as f32 / 255.0,
                    pixels[idx] as f32 / 255.0,
                )
            } else {
                (
                    pixels[idx] as f32 / 255.0,
                    pixels[idx + 1] as f32 / 255.0,
                    pixels[idx + 2] as f32 / 255.0,
                )
            };
            let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
            total_luma += luma as f64;
            if luma < 0.16 {
                dark_pixels += 1;
            } else if luma > 0.72 {
                bright_pixels += 1;
            }
            if luma > peak {
                peak = luma;
            }
            let col = (x * ZONE_COLS / width).min(ZONE_COLS - 1);
            let z = row * ZONE_COLS + col;
            zone_sum[z] += luma;
            zone_cnt[z] += 1;
            if luma > zone_max[z] {
                zone_max[z] = luma;
            }
        }
    }

    let mut zone_luma = [0.5f32; ZONE_COUNT];
    for z in 0..ZONE_COUNT {
        if zone_cnt[z] > 0 {
            zone_luma[z] = (zone_sum[z] / zone_cnt[z] as f32).clamp(0.0, 1.0);
        }
    }

    SampledFrameMetrics {
        apl: ((total_luma as f32) / total_pixels).clamp(0.0, 1.0),
        dark_fraction: (dark_pixels as f32 / total_pixels).clamp(0.0, 1.0),
        bright_fraction: (bright_pixels as f32 / total_pixels).clamp(0.0, 1.0),
        peak_luma: peak.clamp(0.0, 1.0),
        zone_luma,
        zone_peak: zone_max,
    }
}

/// Computes real physical backlight target (`%`) from user's baseline slider, scene APL,
/// Dynamic Brightness mode, and progressive VA burn-in idle stage.
/// Clamp an `f32` safely without panicking even if `min > max` or an input is `NaN`.
#[inline]
fn safe_clamp_f32(val: f32, lo: f32, hi: f32) -> f32 {
    let min_v = if lo.is_finite() { lo } else { 0.0 };
    let max_v = if hi.is_finite() { hi.max(min_v) } else { min_v };
    if !val.is_finite() {
        return min_v;
    }
    val.clamp(min_v, max_v)
}

/// Maps hardware backlight baseline + scene APL + idle stage into a smooth
/// target backlight percentage (`5..=100`).
pub fn compute_backlight_target_pct(
    baseline_pct: u8,
    mode: DynamicBrightnessMode,
    backlight_sync: bool,
    apl: f32,
    dark_fraction: f32,
    idle_stage: IdleDimStage,
    va_burnin_guard: bool,
) -> u8 {
    let base = baseline_pct.clamp(5, 100);
    if !backlight_sync {
        return base;
    }

    let stage_mult = match idle_stage {
        IdleDimStage::BurnInGuard => {
            return (base.min(18)).max(5);
        }
        IdleDimStage::DeepDim => {
            if va_burnin_guard {
                0.35
            } else {
                0.48
            }
        }
        IdleDimStage::PreDim => 0.78,
        IdleDimStage::VideoTheater => 0.94,
        IdleDimStage::Active | IdleDimStage::TaskbarSoft => 1.0,
    };

    let safe_apl = if apl.is_finite() { apl.clamp(0.0, 1.0) } else { 0.5 };
    let safe_dark = if dark_fraction.is_finite() {
        dark_fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let (_, _, _, _, max_hw_cut) = mode.tuning();
    let dyn_mult = if !mode.is_active() || max_hw_cut <= 0.0 {
        1.0
    } else {
        // Dark scenes reduce physical LED power cleanly; sparse highlights soften the cut slightly.
        let darkness = (1.0 - safe_apl).clamp(0.0, 1.0) * 0.65 + safe_dark * 0.35;
        let cut = max_hw_cut * ((darkness - 0.18).max(0.0) / 0.82).clamp(0.0, 1.0);
        (1.0 - cut).clamp(0.50, 1.0)
    };

    let raw_floor = if idle_stage.is_idle_dimmed() {
        5.0
    } else {
        (base as f32 * 0.38).max(12.0)
    };
    let floor_pct = raw_floor.min(base as f32).max(5.0);
    safe_clamp_f32((base as f32 * stage_mult * dyn_mult).round(), floor_pct, base as f32) as u8
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShaderUniformPacket {
    /// Column-major 4x4 matrices covering cols 0..3 (`zl`) and cols 4..7 (`zr`) across rows 0..3.
    pub zones_left: [f32; 16],
    pub zones_right: [f32; 16],
    /// `(contrast_strength, black_floor, visibility_boost, global_gain)`
    pub dyn_vec: [f32; 4],
    /// `(apl_adapt, vibrancy, shoulder_lift, effect_mix)`
    pub tone_vec: [f32; 4],
    /// `(idle_screen_dim, highlight_cap, shift_u, shift_v)`
    pub idle_vec: [f32; 4],
}

#[derive(Debug, Clone)]
pub struct DynamicOutputState {
    pub cur_zone_gain: [f32; ZONE_COUNT],
    pub target_zone_gain: [f32; ZONE_COUNT],
    pub cur_apl: f32,
    pub target_apl: f32,
    pub cur_dark_fraction: f32,
    pub target_dark_fraction: f32,
    pub cur_global_gain: f32,
    pub target_global_gain: f32,
    pub cur_shoulder_lift: f32,
    pub target_shoulder_lift: f32,
    pub cur_contrast: f32,
    pub target_contrast: f32,
    pub cur_black_floor: f32,
    pub target_black_floor: f32,
    pub cur_visibility_boost: f32,
    pub target_visibility_boost: f32,
    pub cur_vibrancy: f32,
    pub target_vibrancy: f32,
    pub cur_mix: f32,
    pub target_mix: f32,
    pub estimated_power_saved_pct: u8,
    pub last_uniform_sig: [i32; 12],
}

impl Default for DynamicOutputState {
    fn default() -> Self {
        Self {
            cur_zone_gain: [1.0; ZONE_COUNT],
            target_zone_gain: [1.0; ZONE_COUNT],
            cur_apl: 0.45,
            target_apl: 0.45,
            cur_dark_fraction: 0.35,
            target_dark_fraction: 0.35,
            cur_global_gain: 1.0,
            target_global_gain: 1.0,
            cur_shoulder_lift: 0.0,
            target_shoulder_lift: 0.0,
            cur_contrast: 0.0,
            target_contrast: 0.0,
            cur_black_floor: 0.0,
            target_black_floor: 0.0,
            cur_visibility_boost: 0.0,
            target_visibility_boost: 0.0,
            cur_vibrancy: 0.0,
            target_vibrancy: 0.0,
            cur_mix: 0.0,
            target_mix: 0.0,
            estimated_power_saved_pct: 0,
            last_uniform_sig: [0; 12],
        }
    }
}

impl DynamicOutputState {
    pub fn update_targets(
        &mut self,
        metrics: &SampledFrameMetrics,
        mode: DynamicBrightnessMode,
        contrast_pref: f32,
        black_floor_pref: f32,
        visibility_pref: f32,
        hw_backlight_cut_ratio: f32,
    ) {
        self.target_apl = metrics.apl.clamp(0.0, 1.0);
        self.target_dark_fraction = metrics.dark_fraction.clamp(0.0, 1.0);

        if !mode.is_active() {
            self.target_zone_gain = [1.0; ZONE_COUNT];
            self.target_global_gain = 1.0;
            self.target_shoulder_lift = 0.0;
            self.target_contrast = 0.0;
            self.target_black_floor = 0.0;
            self.target_visibility_boost = 0.0;
            self.target_vibrancy = 0.0;
            self.target_mix = 0.0;
            self.estimated_power_saved_pct = 0;
            return;
        }

        let (c_mult, b_mult, max_zone_dim, vib, _) = mode.tuning();
        let contrast = (contrast_pref.clamp(0.0, 1.0) * c_mult).clamp(0.0, 1.0);
        let black_floor = (black_floor_pref.clamp(0.0, 1.0) * b_mult).clamp(0.0, 1.0);
        let vis = visibility_pref.clamp(0.0, 1.0);

        // Brighten visibly needed zones smoothly while dimming empty dark regions.
        // Includes neighbor spatial bleed smoothing so sharp UI rectangles don't create harsh halos.
        let mut raw_zones = [1.0f32; ZONE_COUNT];
        for z in 0..ZONE_COUNT {
            let zl = metrics.zone_luma[z];
            let zp = metrics.zone_peak[z];
            // A zone containing legible white text/subtitles on dark ground has high zp even if zl is low:
            // keep gain high enough so foreground elements never dip dimly, while pixel-level shader drops the black bg!
            let important_activity = (zl * 0.65 + zp * 0.35 * vis).clamp(0.0, 1.0);
            let dark_excess = (1.0 - important_activity / 0.42).clamp(0.0, 1.0);
            raw_zones[z] = (1.0 - max_zone_dim * dark_excess).clamp(0.28, 1.0);
        }

        // Spatial 3x3 smoothing kernel across the 8x4 zone grid prevents any blocky banding.
        for r in 0..ZONE_ROWS {
            for c in 0..ZONE_COLS {
                let mut acc = 0.0f32;
                let mut wsum = 0.0f32;
                for dr in -1i32..=1 {
                    for dc in -1i32..=1 {
                        let rr = (r as i32 + dr).clamp(0, ZONE_ROWS as i32 - 1) as usize;
                        let cc = (c as i32 + dc).clamp(0, ZONE_COLS as i32 - 1) as usize;
                        let w = if dr == 0 && dc == 0 {
                            4.0
                        } else if dr == 0 || dc == 0 {
                            2.0
                        } else {
                            1.0
                        };
                        acc += raw_zones[rr * ZONE_COLS + cc] * w;
                        wsum += w;
                    }
                }
                self.target_zone_gain[r * ZONE_COLS + c] = (acc / wsum).clamp(0.28, 1.0);
            }
        }

        // Global dynamic luminance trims very dark scenes slightly AND tames harsh all-white power glare.
        let white_glare_trim = ((metrics.apl - 0.65).max(0.0) / 0.35) * 0.10 * contrast;
        let dark_scene_trim = ((0.35 - metrics.apl).max(0.0) / 0.35) * 0.14 * max_zone_dim;
        self.target_global_gain = (1.0 - white_glare_trim - dark_scene_trim).clamp(0.76, 1.02);

        // Compensate readable midtone/highlight punch when local dimming or physical backlight lowers panel draw.
        let dim_comp = hw_backlight_cut_ratio.clamp(0.0, 0.45) * (0.45 + 0.35 * vis);
        let dark_scene_pop = ((0.50 - metrics.apl).max(0.0) / 0.50) * 0.16 * vis;
        self.target_shoulder_lift = (dim_comp + dark_scene_pop).clamp(0.0, 0.34);

        self.target_contrast = contrast;
        self.target_black_floor = black_floor;
        self.target_visibility_boost = vis;
        self.target_vibrancy = vib;
        self.target_mix = 1.0;

        let mean_zone: f32 = self.target_zone_gain.iter().sum::<f32>() / ZONE_COUNT as f32;
        let pixel_cut = (1.0 - mean_zone * self.target_global_gain).max(0.0);
        let black_sink_cut = metrics.dark_fraction * black_floor * 0.12;
        let total_saved = (1.0 - (1.0 - pixel_cut - black_sink_cut) * (1.0 - hw_backlight_cut_ratio))
            .clamp(0.0, 0.72);
        self.estimated_power_saved_pct = (total_saved * 100.0).round() as u8;
    }

    /// Asymmetric temporal filter: reacts swiftly when brightening so new text/highlights are never
    /// sluggish, while easing dark dimming smoothly so eye adaptation is zero-flicker.
    pub fn step(&mut self, dt_secs: f32) -> bool {
        let dt = dt_secs.clamp(0.001, 0.10);
        let smooth = |cur: &mut f32, target: f32, attack_speed: f32, release_speed: f32| -> bool {
            let diff = target - *cur;
            if diff.abs() <= 0.0015 {
                let changed = (*cur - target).abs() > 1e-5;
                *cur = target;
                return changed;
            }
            let speed = if diff > 0.0 { attack_speed } else { release_speed };
            let factor = (dt * speed).clamp(0.02, 0.75);
            *cur += diff * factor;
            true
        };

        let mut moving = false;
        for z in 0..ZONE_COUNT {
            if smooth(&mut self.cur_zone_gain[z], self.target_zone_gain[z], 9.0, 3.2) {
                moving = true;
            }
        }
        moving |= smooth(&mut self.cur_apl, self.target_apl, 4.5, 4.5);
        moving |= smooth(&mut self.cur_dark_fraction, self.target_dark_fraction, 4.5, 4.5);
        moving |= smooth(&mut self.cur_global_gain, self.target_global_gain, 8.0, 3.0);
        moving |= smooth(&mut self.cur_shoulder_lift, self.target_shoulder_lift, 7.0, 3.5);
        moving |= smooth(&mut self.cur_contrast, self.target_contrast, 8.0, 6.0);
        moving |= smooth(&mut self.cur_black_floor, self.target_black_floor, 8.0, 6.0);
        moving |= smooth(&mut self.cur_visibility_boost, self.target_visibility_boost, 8.0, 6.0);
        moving |= smooth(&mut self.cur_vibrancy, self.target_vibrancy, 8.0, 6.0);
        moving |= smooth(&mut self.cur_mix, self.target_mix, 10.0, 8.0);
        moving
    }

    /// Returns true if quantized shader state changed enough to warrant re-blitting a static frame.
    pub fn update_signature(
        &mut self,
        idle_screen_dim: f32,
        highlight_cap: f32,
        shift_uv: (f32, f32),
    ) -> bool {
        let q = |v: f32| (v * 255.0).round() as i32;
        let qz = |idxs: &[usize]| -> i32 {
            let avg: f32 = idxs.iter().map(|&i| self.cur_zone_gain[i]).sum::<f32>() / idxs.len() as f32;
            (avg * 255.0).round() as i32
        };
        let sig = [
            q(self.cur_mix),
            q(self.cur_contrast),
            q(self.cur_black_floor),
            q(self.cur_visibility_boost),
            q(self.cur_global_gain),
            q(self.cur_shoulder_lift),
            q(idle_screen_dim),
            q(highlight_cap),
            (shift_uv.0 * 10_000.0).round() as i32,
            (shift_uv.1 * 10_000.0).round() as i32,
            qz(&[0, 1, 2, 3, 8, 9, 10, 11, 16, 17, 18, 19, 24, 25, 26, 27]),
            qz(&[4, 5, 6, 7, 12, 13, 14, 15, 20, 21, 22, 23, 28, 29, 30, 31]),
        ];
        if sig != self.last_uniform_sig {
            self.last_uniform_sig = sig;
            true
        } else {
            false
        }
    }

    pub fn shader_uniforms(
        &self,
        idle_screen_dim: f32,
        highlight_cap: f32,
        shift_uv: (f32, f32),
    ) -> ShaderUniformPacket {
        let mut zones_left = [1.0f32; 16];
        let mut zones_right = [1.0f32; 16];
        // Column-major mat4 (`transpose: false`): mat[row][col] -> row is column-index in mat4 (`u_zl[row]`).
        for r in 0..ZONE_ROWS {
            for c in 0..4 {
                zones_left[r * 4 + c] = self.cur_zone_gain[r * ZONE_COLS + c];
                zones_right[r * 4 + c] = self.cur_zone_gain[r * ZONE_COLS + (c + 4)];
            }
        }
        ShaderUniformPacket {
            zones_left,
            zones_right,
            dyn_vec: [
                self.cur_contrast,
                self.cur_black_floor,
                self.cur_visibility_boost,
                self.cur_global_gain,
            ],
            tone_vec: [
                self.cur_apl,
                self.cur_vibrancy,
                self.cur_shoulder_lift,
                self.cur_mix,
            ],
            idle_vec: [
                idle_screen_dim.clamp(0.0, 0.96),
                highlight_cap.clamp(0.20, 1.0),
                shift_uv.0,
                shift_uv.1,
            ],
        }
    }
}

pub const OLED_DYNAMIC_FRAGMENT_SHADER: &str = r#"#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform mat4 u_zl;
uniform mat4 u_zr;
uniform vec4 u_dyn;
uniform vec4 u_tone;
uniform vec4 u_idle;

void main() {
    // Keep active sampling strictly 1:1 on highp v_coords; only offset/clamp during burn-in orbit.
    vec2 uv = (abs(u_idle.z) + abs(u_idle.w) > 1e-6)
        ? clamp(v_coords + u_idle.zw, vec2(0.0005), vec2(0.9995))
        : v_coords;
    vec4 color = texture2D(tex, uv);

#if defined(NO_ALPHA)
    color.a = 1.0;
#endif

    vec3 base = clamp(color.rgb, vec3(0.0), vec3(1.0));
    float luma = dot(base, vec3(0.2126, 0.7152, 0.0722));
    vec3 proc = base;

    if (u_tone.w > 0.005) {
        float gx = clamp(uv.x * 8.0 - 0.5, 0.0, 7.0);
        float gy = clamp(uv.y * 4.0 - 0.5, 0.0, 3.0);
        vec4 wxl = max(vec4(0.0), vec4(1.0) - abs(vec4(0.0, 1.0, 2.0, 3.0) - gx));
        vec4 wxr = max(vec4(0.0), vec4(1.0) - abs(vec4(4.0, 5.0, 6.0, 7.0) - gx));
        vec4 wy  = max(vec4(0.0), vec4(1.0) - abs(vec4(0.0, 1.0, 2.0, 3.0) - gy));
        vec4 row_vals = vec4(
            dot(u_zl[0], wxl) + dot(u_zr[0], wxr),
            dot(u_zl[1], wxl) + dot(u_zr[1], wxr),
            dot(u_zl[2], wxl) + dot(u_zr[2], wxr),
            dot(u_zl[3], wxl) + dot(u_zr[3], wxr)
        );
        float zone_gain = dot(row_vals, wy);

        float shadow_band = 1.0 - smoothstep(0.015, 0.22, luma);
        float black_sink = 1.0 - clamp(u_dyn.y * 0.72 * shadow_band, 0.0, 0.84);

        float peak_px = max(base.r, max(base.g, base.b));
        float vis_pixel = smoothstep(0.14, 0.62, mix(luma, peak_px, 0.30));
        float eff_zone = mix(zone_gain, max(zone_gain, 0.94), u_dyn.z * vis_pixel);

        float doc_soften = 1.0 - smoothstep(0.55, 0.88, u_tone.x) * 0.65;
        float s_amt = clamp(u_dyn.x * doc_soften, 0.0, 1.0);
        float luma_safe = max(luma, 0.0001);
        float luma_pow = pow(luma_safe, mix(1.0, 1.24, s_amt));
        float s_curve = mix(luma_pow, luma * luma * (3.0 - 2.0 * luma), 0.55);
        float shoulder = 1.0 + u_tone.z * smoothstep(0.10, 0.72, luma) * (1.0 - smoothstep(0.78, 1.0, luma));
        float target_luma = mix(luma, s_curve, s_amt * 0.75) * shoulder;

        float combined_gain = clamp(u_dyn.w * eff_zone * black_sink * (target_luma / luma_safe), 0.0, 1.38);
        proc = base * combined_gain;

        float proc_luma = dot(proc, vec3(0.2126, 0.7152, 0.0722));
        float chroma_mask = smoothstep(0.04, 0.24, luma) * (1.0 - smoothstep(0.70, 0.96, luma));
        proc = mix(vec3(proc_luma), proc, 1.0 + u_tone.y * chroma_mask * doc_soften);
        proc = mix(base, clamp(proc, vec3(0.0), vec3(1.0)), clamp(u_tone.w, 0.0, 1.0));
    }

    if (u_idle.y < 0.999) {
        float p_luma = dot(proc, vec3(0.2126, 0.7152, 0.0722));
        float peak_mask = smoothstep(0.30, 0.92, p_luma);
        proc *= mix(1.0, u_idle.y, peak_mask);
    }
    proc *= (1.0 - clamp(u_idle.x, 0.0, 0.96));

    vec4 out_col = vec4(clamp(proc, vec3(0.0), vec3(1.0)), color.a) * alpha;

#if defined(DEBUG_FLAGS)
    if (tint == 1.0) {
        out_col = vec4(0.0, 0.2, 0.0, 0.2) + out_col * 0.8;
    }
#endif

    gl_FragColor = out_col;
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zone_analysis_separates_dark_zones_from_bright_elements() {
        // 8x4 synthetic frame: left half pitch dark (RGB 8), right half bright content (RGB 220).
        let w = 16;
        let h = 8;
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let v = if x < w / 2 { 8 } else { 220 };
                rgba[i] = v;
                rgba[i + 1] = v;
                rgba[i + 2] = v;
                rgba[i + 3] = 255;
            }
        }
        let m = analyze_sampled_rgba_frame(&rgba, w, h, false);
        assert!(m.apl > 0.35 && m.apl < 0.55);
        assert!((m.dark_fraction - 0.5).abs() < 0.05);
        assert!(m.zone_luma[0] < 0.06);
        assert!(m.zone_luma[ZONE_COLS - 1] > 0.80);

        let mut st = DynamicOutputState::default();
        st.update_targets(&m, DynamicBrightnessMode::SamsungDynamic, 0.72, 0.78, 0.65, 0.15);
        // Dark left zones dim much deeper than bright right zones.
        assert!(st.target_zone_gain[0] < st.target_zone_gain[ZONE_COLS - 1]);
        assert!(st.target_zone_gain[ZONE_COLS - 1] > 0.85);
        assert!(st.estimated_power_saved_pct >= 15);
    }

    #[test]
    fn progressive_idle_avoids_early_surprise_and_protects_va_burnin() {
        // For 5-min idle_dim (300s): 25s stays completely crisp/active (fixes abrupt premature dim).
        let at_25 = compute_progressive_idle_plan(25, 300, 900, true, false, true, 0.86, false);
        assert_eq!(at_25.stage, IdleDimStage::Active);
        assert_eq!(at_25.taskbar_dim_alpha, 0.0);
        assert_eq!(at_25.screen_dim_alpha, 0.0);

        // Taskbar gently softens after ~120s without dimming the active workspace.
        let at_130 = compute_progressive_idle_plan(130, 300, 900, true, false, true, 0.86, false);
        assert_eq!(at_130.stage, IdleDimStage::TaskbarSoft);
        assert!(at_130.taskbar_dim_alpha > 0.15 && at_130.taskbar_dim_alpha < 0.35);
        assert_eq!(at_130.screen_dim_alpha, 0.0);

        // Pre-dim comfort warning starts around 255s before deep dim.
        let at_260 = compute_progressive_idle_plan(260, 300, 900, true, false, true, 0.86, false);
        assert_eq!(at_260.stage, IdleDimStage::PreDim);
        assert!(at_260.screen_dim_alpha > 0.15 && at_260.screen_dim_alpha < 0.35);
        assert!(at_260.highlight_cap < 0.95);

        // Deep VA/OLED idle dim at 300s + strong peak white limiter.
        let at_310 = compute_progressive_idle_plan(310, 300, 900, true, false, true, 0.86, false);
        assert_eq!(at_310.stage, IdleDimStage::DeepDim);
        assert!((at_310.screen_dim_alpha - 0.86).abs() < 0.01);
        assert!(at_310.highlight_cap < 0.50);
        assert!(!at_310.burnin_orbit_active);

        // Extended idle enters Stage-3 BurnInGuard with micro-orbit pixel shift.
        let at_470 = compute_progressive_idle_plan(470, 300, 900, true, false, true, 0.86, false);
        assert_eq!(at_470.stage, IdleDimStage::BurnInGuard);
        assert!(at_470.burnin_orbit_active);
        assert!(at_470.screen_dim_alpha >= 0.90);
        assert!(at_470.highlight_cap <= 0.25);

        let (dx, dy) = compute_pixel_orbit_offset(22.5, true);
        assert!(dx.abs() <= 2.0 && dy.abs() <= 2.0);
        assert!(dx.abs() > 0.1 || dy.abs() > 0.1);
        assert_eq!(compute_pixel_orbit_offset(22.5, false), (0.0, 0.0));
    }

    #[test]
    fn hardware_backlight_sync_saves_power_on_dark_and_restores_bright() {
        let dark_pct = compute_backlight_target_pct(
            80,
            DynamicBrightnessMode::SamsungDynamic,
            true,
            0.08,
            0.85,
            IdleDimStage::Active,
            true,
        );
        let bright_pct = compute_backlight_target_pct(
            80,
            DynamicBrightnessMode::SamsungDynamic,
            true,
            0.85,
            0.05,
            IdleDimStage::Active,
            true,
        );
        let burn_pct = compute_backlight_target_pct(
            80,
            DynamicBrightnessMode::SamsungDynamic,
            true,
            0.50,
            0.30,
            IdleDimStage::BurnInGuard,
            true,
        );
        assert!(dark_pct < bright_pct);
        assert!(dark_pct >= 45 && bright_pct == 80);
        assert!(burn_pct <= 18);
    }

    #[test]
    fn compute_backlight_target_pct_never_panics_for_low_baselines_or_nan() {
        let stages = [
            IdleDimStage::Active,
            IdleDimStage::TaskbarSoft,
            IdleDimStage::VideoTheater,
            IdleDimStage::PreDim,
            IdleDimStage::DeepDim,
            IdleDimStage::BurnInGuard,
        ];
        for base in [0u8, 1, 5, 8, 11, 12, 18, 50, 100] {
            for mode in DynamicBrightnessMode::ALL {
                for stage in stages {
                    for va in [false, true] {
                        let p = compute_backlight_target_pct(base, mode, true, 0.0, 1.0, stage, va);
                        assert!((5..=100).contains(&p));
                        assert!(p <= base.clamp(5, 100) || stage == IdleDimStage::BurnInGuard);
                        let p_nan = compute_backlight_target_pct(
                            base,
                            mode,
                            true,
                            f32::NAN,
                            f32::INFINITY,
                            stage,
                            va,
                        );
                        assert!((5..=100).contains(&p_nan));
                    }
                }
            }
        }
    }

    #[test]
    fn oled_fragment_shader_uses_highp_uv_and_direct_zero_shift_sampling() {
        assert!(OLED_DYNAMIC_FRAGMENT_SHADER.contains("#ifdef GL_FRAGMENT_PRECISION_HIGH"));
        assert!(OLED_DYNAMIC_FRAGMENT_SHADER.contains("precision highp float;"));
        assert!(OLED_DYNAMIC_FRAGMENT_SHADER.contains(": v_coords;"));
    }
}
