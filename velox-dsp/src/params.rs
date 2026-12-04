use std::f64::consts::PI;

use crate::devices::AcousticDeviceProfile;

pub const EQ_BAND_FREQS: [f32; 10] = [
    31.5, 63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0,
];

pub const EQ_BAND_LABELS: [&str; 10] = [
    "31", "63", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpatialMode {
    #[default]
    Off,
    DtsXHeadphone,
    ThxSpatial,
    DolbyAtmos,
}

impl SpatialMode {
    pub const ALL: &'static [Self] = &[
        Self::Off,
        Self::DtsXHeadphone,
        Self::ThxSpatial,
        Self::DolbyAtmos,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Standard Stereo",
            Self::DtsXHeadphone => "DTS:X Headphone",
            Self::ThxSpatial => "THX Spatial",
            Self::DolbyAtmos => "Dolby Atmos",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::DtsXHeadphone => "DTS:X",
            Self::ThxSpatial => "THX",
            Self::DolbyAtmos => "Atmos",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::DtsXHeadphone => "dtsx",
            Self::ThxSpatial => "thx",
            Self::DolbyAtmos => "atmos",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "dtsx" | "dts:x" | "dts_x" | "dts" => Self::DtsXHeadphone,
            "thx" | "thx_spatial" => Self::ThxSpatial,
            "atmos" | "dolby" | "dolby_atmos" => Self::DolbyAtmos,
            _ => Self::Off,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Off => "Direct audiophile stereo pipeline using calibrated M/S stage width & optional Bauer crossfeed",
            Self::DtsXHeadphone => "Logitech PRO-G 50mm & headset 360° out-of-head binaural pinna/ITD precision with tight studio reflections",
            Self::ThxSpatial => "Wide enveloping THX cinema dome with lush side/rear wraparound stage & anchored center dialogue",
            Self::DolbyAtmos => "3D object spatializer with overhead height pinna cues, velvet ceiling early reflections & deep LFE sub impact",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpatialChannelsMode {
    #[default]
    Stereo20,
    Surround51,
    Surround71,
}

impl SpatialChannelsMode {
    pub const ALL: &'static [Self] = &[Self::Stereo20, Self::Surround51, Self::Surround71];

    pub fn from_channels(ch: u8) -> Self {
        match ch {
            6 => Self::Surround51,
            8 => Self::Surround71,
            _ => Self::Stereo20,
        }
    }

    pub fn channel_count(self) -> u8 {
        match self {
            Self::Stereo20 => 2,
            Self::Surround51 => 6,
            Self::Surround71 => 8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stereo20 => "2.0 Stereo",
            Self::Surround51 => "5.1 Surround",
            Self::Surround71 => "7.1 Surround",
        }
    }

    pub fn pipewire_positions(self) -> &'static str {
        match self {
            Self::Stereo20 => "[ FL FR ]",
            Self::Surround51 => "[ FL FR FC LFE RL RR ]",
            Self::Surround71 => "[ FL FR FC LFE RL RR SL SR ]",
        }
    }

    pub fn ladspa_label(self) -> &'static str {
        match self {
            Self::Stereo20 => "velox_audiophile_dsp",
            Self::Surround51 => "velox_spatial_51",
            Self::Surround71 => "velox_spatial_71",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DspPreset {
    ReferenceFlat,
    #[default]
    AudiophileStudio,
    AudiophileHiEnd,
    CleanRebass,
    DeepDynamicBass,
    CrystalCinema,
    CompetitivePrecision,
    LateNight,
    Custom,
}

impl DspPreset {
    pub const ALL: &'static [Self] = &[
        Self::ReferenceFlat,
        Self::AudiophileStudio,
        Self::AudiophileHiEnd,
        Self::CleanRebass,
        Self::DeepDynamicBass,
        Self::CrystalCinema,
        Self::CompetitivePrecision,
        Self::LateNight,
        Self::Custom,
    ];

    pub const SELECTABLE: &'static [Self] = &[
        Self::ReferenceFlat,
        Self::AudiophileStudio,
        Self::AudiophileHiEnd,
        Self::CleanRebass,
        Self::DeepDynamicBass,
        Self::CrystalCinema,
        Self::CompetitivePrecision,
        Self::LateNight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ReferenceFlat => "Reference Flat",
            Self::AudiophileStudio => "Audiophile Studio",
            Self::AudiophileHiEnd => "Hi-End 3D Upgrade",
            Self::CleanRebass => "Clean Rebass + Guard",
            Self::DeepDynamicBass => "Deep Dynamic Bass",
            Self::CrystalCinema => "Crystal Vocal & Cinema",
            Self::CompetitivePrecision => "Precision Wide Stage",
            Self::LateNight => "Late Night",
            Self::Custom => "Custom",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::ReferenceFlat => "Flat",
            Self::AudiophileStudio => "Studio",
            Self::AudiophileHiEnd => "Hi-End",
            Self::CleanRebass => "Rebass",
            Self::DeepDynamicBass => "Dyn Bass",
            Self::CrystalCinema => "Cinema",
            Self::CompetitivePrecision => "3D Detail",
            Self::LateNight => "Night",
            Self::Custom => "Custom",
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::ReferenceFlat => "reference_flat",
            Self::AudiophileStudio => "audiophile_studio",
            Self::AudiophileHiEnd => "audiophile_hi_end",
            Self::CleanRebass => "clean_rebass",
            Self::DeepDynamicBass => "deep_dynamic_bass",
            Self::CrystalCinema => "crystal_cinema",
            Self::CompetitivePrecision => "competitive_precision",
            Self::LateNight => "late_night",
            Self::Custom => "custom",
        }
    }

    pub fn from_key(key: &str) -> Self {
        match key.trim().to_ascii_lowercase().as_str() {
            "reference_flat" | "flat" | "reference" => Self::ReferenceFlat,
            "audiophile_studio" | "studio" | "audiophile" => Self::AudiophileStudio,
            "audiophile_hi_end" | "hi_end" | "hifi" | "3d" => Self::AudiophileHiEnd,
            "clean_rebass" | "rebass" => Self::CleanRebass,
            "deep_dynamic_bass" | "dynamic_bass" | "bass" => Self::DeepDynamicBass,
            "crystal_cinema" | "cinema" | "vocal" => Self::CrystalCinema,
            "competitive_precision" | "fps" | "precision" | "wide" => Self::CompetitivePrecision,
            "late_night" | "night" | "quiet" => Self::LateNight,
            "custom" => Self::Custom,
            _ => Self::AudiophileStudio,
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ReferenceFlat => {
                "Bit-clean neutral curve with subsonic rumble guard and -0.3 dBFS brickwall peak limiter"
            }
            Self::AudiophileStudio => {
                "Tight sub-bass weight, clean midrange separation, open clear treble, zero harshness"
            }
            Self::AudiophileHiEnd => {
                "Flagship open-back 1.56x holographic stage, fast harmonic air & crisp driver upgrade"
            }
            Self::CleanRebass => {
                "Huge sub-58Hz rebass weight + wide 1.48x stage + clean coil/membrane peak ducking (zero buzz)"
            }
            Self::DeepDynamicBass => {
                "Program-dependent deep punch that tightens automatically under heavy kick peaks"
            }
            Self::CrystalCinema => {
                "Elevated vocal dialogue presence, crisp highs, adaptive volume, balanced stage"
            }
            Self::CompetitivePrecision => {
                "Ultra-wide 1.68x directional soundstage + 36Hz mud-free sub + razor vocal/footstep focus"
            }
            Self::LateNight => {
                "Equal-loudness contour + smart dynamic volume so quiet speech stays clear without spikes"
            }
            Self::Custom => "User-calibrated audiophile DSP curve",
        }
    }

    pub fn params(self) -> DspParams {
        match self {
            Self::ReferenceFlat => DspParams {
                enabled: true,
                preset: Self::ReferenceFlat,
                preamp_db: 0.0,
                auto_headroom: true,
                subsonic_hpf_hz: 20.0,
                dynamic_bass_enabled: false,
                dynamic_bass_db: 0.0,
                dynamic_bass_freq_hz: 75.0,
                dynamic_bass_punch: 0.55,
                warmth_mud_cut_db: 0.0,
                vocal_presence_db: 0.0,
                clarity_enabled: false,
                clear_treble_db: 0.0,
                treble_freq_hz: 8000.0,
                air_shimmer_db: 0.0,
                de_ess_amount: 0.15,
                dynamic_volume_enabled: false,
                dynamic_volume_amount: 0.4,
                dynamic_volume_target_lufs: -16.0,
                dynamic_volume_max_boost_db: 7.0,
                normalize_enabled: false,
                normalize_strength: 0.0,
                power_utilization_pct: 100.0,
                band_peak_guard: true,
                membrane_guard: true,
                spl_cap_db: 0,
                stereo_width: 1.0,
                crossfeed_amount: 0.0,
                channel_balance: 0.0,
                tube_warmth: 0.0,
                spatial_mode: SpatialMode::Off,
                spatial_channels: SpatialChannelsMode::Stereo20,
                spatial_intensity: 0.78,
                sub_bass_depth: 0.0,
                limiter_enabled: true,
                limiter_ceiling_db: -0.3,
                limiter_release_ms: 55.0,
                soft_clip_enabled: true,
                eq_bands_db: [0.0; 10],
            },
            Self::AudiophileStudio => DspParams::default(),
            Self::DeepDynamicBass => DspParams {
                enabled: true,
                preset: Self::DeepDynamicBass,
                preamp_db: 0.0,
                auto_headroom: true,
                subsonic_hpf_hz: 26.0,
                dynamic_bass_enabled: true,
                dynamic_bass_db: 6.5,
                dynamic_bass_freq_hz: 64.0,
                dynamic_bass_punch: 0.78,
                warmth_mud_cut_db: -2.0,
                vocal_presence_db: 2.0,
                clarity_enabled: true,
                clear_treble_db: 3.6,
                treble_freq_hz: 5400.0,
                air_shimmer_db: 2.4,
                de_ess_amount: 0.20,
                dynamic_volume_enabled: true,
                dynamic_volume_amount: 0.36,
                dynamic_volume_target_lufs: -14.5,
                dynamic_volume_max_boost_db: 7.5,
                normalize_enabled: true,
                normalize_strength: 0.56,
                power_utilization_pct: 165.0,
                band_peak_guard: true,
                membrane_guard: true,
                spl_cap_db: 0,
                stereo_width: 1.16,
                crossfeed_amount: 0.06,
                channel_balance: 0.0,
                tube_warmth: 0.08,
                spatial_mode: SpatialMode::Off,
                spatial_channels: SpatialChannelsMode::Stereo20,
                spatial_intensity: 0.78,
                sub_bass_depth: 0.65,
                limiter_enabled: true,
                limiter_ceiling_db: -0.25,
                limiter_release_ms: 65.0,
                soft_clip_enabled: true,
                eq_bands_db: [1.5, 2.0, 0.5, -1.4, 0.2, 0.8, 1.5, 2.2, 2.5, 1.8],
            },
            Self::CrystalCinema => DspParams {
                enabled: true,
                preset: Self::CrystalCinema,
                preamp_db: 0.0,
                auto_headroom: true,
                subsonic_hpf_hz: 28.0,
                dynamic_bass_enabled: true,
                dynamic_bass_db: 3.8,
                dynamic_bass_freq_hz: 78.0,
                dynamic_bass_punch: 0.65,
                warmth_mud_cut_db: -1.8,
                vocal_presence_db: 3.0,
                clarity_enabled: true,
                clear_treble_db: 3.8,
                treble_freq_hz: 5200.0,
                air_shimmer_db: 2.4,
                de_ess_amount: 0.25,
                dynamic_volume_enabled: true,
                dynamic_volume_amount: 0.48,
                dynamic_volume_target_lufs: -14.5,
                dynamic_volume_max_boost_db: 8.5,
                normalize_enabled: true,
                normalize_strength: 0.62,
                power_utilization_pct: 155.0,
                band_peak_guard: true,
                membrane_guard: true,
                spl_cap_db: 0,
                stereo_width: 1.24,
                crossfeed_amount: 0.10,
                channel_balance: 0.0,
                tube_warmth: 0.04,
                spatial_mode: SpatialMode::Off,
                spatial_channels: SpatialChannelsMode::Stereo20,
                spatial_intensity: 0.80,
                sub_bass_depth: 0.55,
                limiter_enabled: true,
                limiter_ceiling_db: -0.35,
                limiter_release_ms: 75.0,
                soft_clip_enabled: true,
                eq_bands_db: [0.5, 1.0, 0.0, -1.4, 0.5, 1.2, 2.2, 2.8, 2.4, 1.8],
            },
            Self::LateNight => DspParams {
                enabled: true,
                preset: Self::LateNight,
                preamp_db: 0.0,
                auto_headroom: true,
                subsonic_hpf_hz: 32.0,
                dynamic_bass_enabled: true,
                dynamic_bass_db: 4.0,
                dynamic_bass_freq_hz: 86.0,
                dynamic_bass_punch: 0.85,
                warmth_mud_cut_db: -1.5,
                vocal_presence_db: 2.4,
                clarity_enabled: true,
                clear_treble_db: 3.2,
                treble_freq_hz: 5400.0,
                air_shimmer_db: 1.8,
                de_ess_amount: 0.32,
                dynamic_volume_enabled: true,
                dynamic_volume_amount: 0.78,
                dynamic_volume_target_lufs: -14.5,
                dynamic_volume_max_boost_db: 10.5,
                normalize_enabled: true,
                normalize_strength: 0.78,
                power_utilization_pct: 140.0,
                band_peak_guard: true,
                membrane_guard: true,
                spl_cap_db: 0,
                stereo_width: 1.04,
                crossfeed_amount: 0.16,
                channel_balance: 0.0,
                tube_warmth: 0.08,
                spatial_mode: SpatialMode::Off,
                spatial_channels: SpatialChannelsMode::Stereo20,
                spatial_intensity: 0.70,
                sub_bass_depth: 0.35,
                limiter_enabled: true,
                limiter_ceiling_db: -0.8,
                limiter_release_ms: 85.0,
                soft_clip_enabled: true,
                eq_bands_db: [0.0, 1.5, 0.8, -0.8, 0.5, 1.2, 1.8, 2.2, 1.8, 1.0],
            },
            Self::AudiophileHiEnd => DspParams {
                enabled: true,
                preset: Self::AudiophileHiEnd,
                preamp_db: 0.0,
                auto_headroom: true,
                subsonic_hpf_hz: 22.0,
                dynamic_bass_enabled: true,
                dynamic_bass_db: 3.2,
                dynamic_bass_freq_hz: 58.0,
                dynamic_bass_punch: 0.72,
                warmth_mud_cut_db: -2.2,
                vocal_presence_db: 2.4,
                clarity_enabled: true,
                clear_treble_db: 4.4,
                treble_freq_hz: 5000.0,
                air_shimmer_db: 3.4,
                de_ess_amount: 0.16,
                dynamic_volume_enabled: true,
                dynamic_volume_amount: 0.28,
                dynamic_volume_target_lufs: -14.5,
                dynamic_volume_max_boost_db: 7.5,
                normalize_enabled: true,
                normalize_strength: 0.50,
                power_utilization_pct: 170.0,
                band_peak_guard: true,
                membrane_guard: true,
                spl_cap_db: 0,
                stereo_width: 1.56,
                crossfeed_amount: 0.02,
                channel_balance: 0.0,
                tube_warmth: 0.0,
                spatial_mode: SpatialMode::Off,
                spatial_channels: SpatialChannelsMode::Stereo20,
                spatial_intensity: 0.78,
                sub_bass_depth: 0.42,
                limiter_enabled: true,
                limiter_ceiling_db: -0.20,
                limiter_release_ms: 55.0,
                soft_clip_enabled: true,
                eq_bands_db: [0.8, 1.0, -0.4, -1.8, 0.2, 1.0, 2.2, 2.8, 3.2, 3.0],
            },
            Self::CleanRebass => DspParams {
                enabled: true,
                preset: Self::CleanRebass,
                preamp_db: 0.0,
                auto_headroom: true,
                subsonic_hpf_hz: 26.0,
                dynamic_bass_enabled: true,
                dynamic_bass_db: 7.4,
                dynamic_bass_freq_hz: 58.0,
                dynamic_bass_punch: 0.88,
                warmth_mud_cut_db: -2.4,
                vocal_presence_db: 2.4,
                clarity_enabled: true,
                clear_treble_db: 4.0,
                treble_freq_hz: 5200.0,
                air_shimmer_db: 2.8,
                de_ess_amount: 0.18,
                dynamic_volume_enabled: true,
                dynamic_volume_amount: 0.36,
                dynamic_volume_target_lufs: -14.5,
                dynamic_volume_max_boost_db: 8.0,
                normalize_enabled: true,
                normalize_strength: 0.56,
                power_utilization_pct: 175.0,
                band_peak_guard: true,
                membrane_guard: true,
                spl_cap_db: 0,
                stereo_width: 1.48,
                crossfeed_amount: 0.02,
                channel_balance: 0.0,
                tube_warmth: 0.06,
                spatial_mode: SpatialMode::Off,
                spatial_channels: SpatialChannelsMode::Stereo20,
                spatial_intensity: 0.78,
                sub_bass_depth: 0.84,
                limiter_enabled: true,
                limiter_ceiling_db: -0.30,
                limiter_release_ms: 85.0,
                soft_clip_enabled: true,
                eq_bands_db: [2.2, 2.6, 0.0, -2.0, 0.2, 0.8, 1.8, 2.5, 2.8, 2.4],
            },
            Self::CompetitivePrecision => DspParams {
                enabled: true,
                preset: Self::CompetitivePrecision,
                preamp_db: 0.0,
                auto_headroom: true,
                subsonic_hpf_hz: 36.0,
                dynamic_bass_enabled: true,
                dynamic_bass_db: 1.8,
                dynamic_bass_freq_hz: 74.0,
                dynamic_bass_punch: 0.85,
                warmth_mud_cut_db: -2.8,
                vocal_presence_db: 3.4,
                clarity_enabled: true,
                clear_treble_db: 4.4,
                treble_freq_hz: 4800.0,
                air_shimmer_db: 3.0,
                de_ess_amount: 0.20,
                dynamic_volume_enabled: true,
                dynamic_volume_amount: 0.34,
                dynamic_volume_target_lufs: -14.5,
                dynamic_volume_max_boost_db: 7.5,
                normalize_enabled: true,
                normalize_strength: 0.55,
                power_utilization_pct: 160.0,
                band_peak_guard: true,
                membrane_guard: true,
                spl_cap_db: 0,
                stereo_width: 1.68,
                crossfeed_amount: 0.0,
                channel_balance: 0.0,
                tube_warmth: 0.0,
                spatial_mode: SpatialMode::Off,
                spatial_channels: SpatialChannelsMode::Stereo20,
                spatial_intensity: 0.85,
                sub_bass_depth: 0.25,
                limiter_enabled: true,
                limiter_ceiling_db: -0.25,
                limiter_release_ms: 55.0,
                soft_clip_enabled: true,
                eq_bands_db: [-1.2, -0.4, 0.0, -2.0, 0.5, 1.2, 2.4, 3.2, 2.6, 2.0],
            },
            Self::Custom => Self::AudiophileStudio.params(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DspParams {
    pub enabled: bool,
    pub preset: DspPreset,
    pub preamp_db: f32,
    pub auto_headroom: bool,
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
    pub spatial_mode: SpatialMode,
    pub spatial_channels: SpatialChannelsMode,
    pub spatial_intensity: f32,
    pub sub_bass_depth: f32,
    pub limiter_enabled: bool,
    pub limiter_ceiling_db: f32,
    pub limiter_release_ms: f32,
    pub soft_clip_enabled: bool,
    pub eq_bands_db: [f32; 10],
}

impl Default for DspParams {
    fn default() -> Self {
        Self {
            enabled: true,
            preset: DspPreset::AudiophileStudio,
            preamp_db: 0.0,
            auto_headroom: true,
            subsonic_hpf_hz: 28.0,
            dynamic_bass_enabled: true,
            dynamic_bass_db: 3.2,
            dynamic_bass_freq_hz: 72.0,
            dynamic_bass_punch: 0.68,
            warmth_mud_cut_db: -2.0,
            vocal_presence_db: 2.0,
            clarity_enabled: true,
            clear_treble_db: 3.6,
            treble_freq_hz: 5200.0,
            air_shimmer_db: 2.4,
            de_ess_amount: 0.20,
            dynamic_volume_enabled: true,
            dynamic_volume_amount: 0.32,
            dynamic_volume_target_lufs: -14.5,
            dynamic_volume_max_boost_db: 7.5,
            normalize_enabled: true,
            normalize_strength: 0.54,
            power_utilization_pct: 155.0,
            band_peak_guard: true,
            membrane_guard: true,
            spl_cap_db: 0,
            stereo_width: 1.06,
            crossfeed_amount: 0.0,
            channel_balance: 0.0,
            tube_warmth: 0.0,
            spatial_mode: SpatialMode::Off,
            spatial_channels: SpatialChannelsMode::Stereo20,
            spatial_intensity: 0.78,
            sub_bass_depth: 0.48,
            limiter_enabled: true,
            limiter_ceiling_db: -0.3,
            limiter_release_ms: 60.0,
            soft_clip_enabled: true,
            eq_bands_db: [0.0; 10],
        }
    }
}

impl DspParams {
    pub fn sanitized(mut self) -> Self {
        let clamp_fin = |v: f32, lo: f32, hi: f32, def: f32| -> f32 {
            if v.is_finite() {
                v.clamp(lo, hi)
            } else {
                def
            }
        };
        self.preamp_db = clamp_fin(self.preamp_db, -18.0, 6.0, 0.0);
        self.subsonic_hpf_hz = if self.subsonic_hpf_hz.is_finite() && self.subsonic_hpf_hz > 1.0 {
            self.subsonic_hpf_hz.clamp(16.0, 180.0)
        } else {
            0.0
        };
        self.dynamic_bass_db = clamp_fin(self.dynamic_bass_db, 0.0, 14.0, 3.2);
        self.dynamic_bass_freq_hz = clamp_fin(self.dynamic_bass_freq_hz, 28.0, 160.0, 72.0);
        self.dynamic_bass_punch = clamp_fin(self.dynamic_bass_punch, 0.0, 1.0, 0.68);
        self.warmth_mud_cut_db = clamp_fin(self.warmth_mud_cut_db, -8.0, 4.0, -2.0);
        self.vocal_presence_db = clamp_fin(self.vocal_presence_db, -6.0, 8.0, 2.0);
        self.clear_treble_db = clamp_fin(self.clear_treble_db, -6.0, 12.0, 3.6);
        self.treble_freq_hz = clamp_fin(self.treble_freq_hz, 3800.0, 14000.0, 5200.0);
        self.air_shimmer_db = clamp_fin(self.air_shimmer_db, -4.0, 10.0, 2.4);
        self.de_ess_amount = clamp_fin(self.de_ess_amount, 0.0, 1.0, 0.20);
        self.dynamic_volume_amount = clamp_fin(self.dynamic_volume_amount, 0.0, 1.0, 0.50);
        self.dynamic_volume_target_lufs =
            clamp_fin(self.dynamic_volume_target_lufs, -24.0, -10.0, -15.0);
        self.dynamic_volume_max_boost_db =
            clamp_fin(self.dynamic_volume_max_boost_db, 0.0, 12.0, 8.5);
        self.normalize_strength = clamp_fin(self.normalize_strength, 0.0, 1.0, 0.72);
        self.power_utilization_pct = clamp_fin(self.power_utilization_pct, 100.0, 200.0, 145.0);
        self.spl_cap_db = match self.spl_cap_db {
            75 | 85 => self.spl_cap_db,
            _ => 0,
        };
        self.stereo_width = clamp_fin(self.stereo_width, 0.5, 2.2, 1.06);
        self.crossfeed_amount = clamp_fin(self.crossfeed_amount, 0.0, 1.0, 0.0);
        self.channel_balance = clamp_fin(self.channel_balance, -1.0, 1.0, 0.0);
        self.tube_warmth = clamp_fin(self.tube_warmth, 0.0, 1.0, 0.0);
        self.spatial_intensity = clamp_fin(self.spatial_intensity, 0.0, 1.0, 0.78);
        self.sub_bass_depth = clamp_fin(self.sub_bass_depth, 0.0, 1.0, 0.48);
        self.limiter_ceiling_db = clamp_fin(self.limiter_ceiling_db, -16.0, -0.1, -0.3);
        self.limiter_release_ms = clamp_fin(self.limiter_release_ms, 15.0, 250.0, 60.0);
        for (i, g) in self.eq_bands_db.iter_mut().enumerate() {
            *g = clamp_fin(*g, -12.0, 12.0, 0.0);
            let _ = i;
        }
        self
    }

    pub fn spl_cap_ceiling_db(spl_cap_db: u8) -> Option<f32> {
        match spl_cap_db {
            75 => Some(-11.0),
            85 => Some(-5.5),
            _ => None,
        }
    }

    pub fn effective_ceiling_db(&self) -> f32 {
        match Self::spl_cap_ceiling_db(self.spl_cap_db) {
            Some(cap) => self.limiter_ceiling_db.min(cap).clamp(-16.0, -0.1),
            None => self.limiter_ceiling_db.clamp(-16.0, -0.1),
        }
    }

    /// Computes optional static headroom compensation (dB <= 0).
    /// When the per-Hz spectral peak guard + 5 ms lookahead limiter are active, zero static attenuation
    /// is applied so full destination volume & clarity are preserved without dragging quiet audio down.
    pub fn computed_headroom_trim_db(&self) -> f64 {
        if !self.enabled || !self.auto_headroom || (self.band_peak_guard && self.limiter_enabled) {
            return 0.0;
        }
        let mut peak_boost = 0.0_f64;
        if self.dynamic_bass_enabled {
            peak_boost = peak_boost.max(self.dynamic_bass_db as f64 * 0.45);
        }
        if self.clarity_enabled {
            peak_boost = peak_boost
                .max((self.clear_treble_db.max(0.0) + self.air_shimmer_db.max(0.0)) as f64 * 0.35);
            peak_boost = peak_boost.max(self.vocal_presence_db.max(0.0) as f64 * 0.35);
        }
        let max_eq_pos = self
            .eq_bands_db
            .iter()
            .copied()
            .fold(0.0_f32, f32::max)
            .max(0.0) as f64;
        peak_boost += max_eq_pos * 0.35;
        -(peak_boost * 0.35).clamp(0.0, 4.5)
    }

    pub fn apply_device_profile(&mut self, profile: &AcousticDeviceProfile) {
        self.enabled = true;
        self.preset = DspPreset::Custom;
        self.preamp_db = 0.0;
        self.subsonic_hpf_hz = profile.subsonic_hpf_hz;
        self.dynamic_bass_enabled = profile.dynamic_bass_db > 0.05;
        self.dynamic_bass_db = profile.dynamic_bass_db;
        self.dynamic_bass_freq_hz = profile.dynamic_bass_freq_hz;
        self.dynamic_bass_punch = profile.dynamic_bass_punch;
        self.clarity_enabled = true;
        self.warmth_mud_cut_db = profile.mud_cut_db;
        self.vocal_presence_db = profile.vocal_presence_db;
        self.clear_treble_db = profile.clear_treble_db;
        self.treble_freq_hz = profile.treble_freq_hz;
        self.air_shimmer_db = profile.air_shimmer_db;
        self.de_ess_amount = profile.de_ess_amount;
        self.crossfeed_amount = profile.crossfeed_amount;
        self.stereo_width = profile.stereo_width;
        self.eq_bands_db = profile.eq_bands_db;
        self.power_utilization_pct = profile
            .power_utilization_pct
            .clamp(100.0, profile.max_safe_power_pct);
        self.spl_cap_db = profile.spl_cap_db;
        self.limiter_enabled = true;
        self.limiter_ceiling_db = profile.limiter_ceiling_db;
        self.membrane_guard = profile.membrane_guard;
        self.band_peak_guard = true;
        self.normalize_enabled = true;
        self.sub_bass_depth = if profile.subsonic_hpf_hz > 70.0 {
            0.0
        } else if profile.id.contains("rebass") {
            0.84
        } else if profile.id.contains("dtsx") || profile.id.contains("pro_x") {
            0.72
        } else if profile.is_headphone_like() || matches!(profile.category, crate::devices::DeviceCategory::Desktop21Sub) {
            0.58
        } else {
            0.40
        };
        if profile.id == "logitech_pro_x_dtsx" {
            self.spatial_mode = SpatialMode::DtsXHeadphone;
            self.spatial_channels = SpatialChannelsMode::Surround71;
            self.spatial_intensity = 0.86;
        }
        if profile.spl_cap_db == 75 {
            self.normalize_strength = 0.78;
            self.dynamic_volume_enabled = true;
            self.dynamic_volume_amount = 0.55;
            self.dynamic_volume_target_lufs = -19.0;
        } else if profile.spl_cap_db == 85 {
            self.normalize_strength = 0.76;
            self.dynamic_volume_enabled = true;
            self.dynamic_volume_amount = 0.55;
            self.dynamic_volume_target_lufs = -16.5;
        } else {
            self.normalize_strength = 0.54;
            self.dynamic_volume_enabled = true;
            self.dynamic_volume_amount = 0.34;
            self.dynamic_volume_target_lufs = -14.5;
        }
        *self = self.sanitized();
    }

    /// Analytical magnitude response in dB at frequency `freq_hz` (`20..20000 Hz`) for UI curves.
    pub fn magnitude_response_db(&self, freq_hz: f32, sample_rate: f32) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        let p = self.sanitized();
        let sr = (sample_rate as f64).clamp(22050.0, 384000.0);
        let w = (2.0 * PI * (freq_hz as f64).clamp(10.0, sr * 0.45)) / sr;
        let mut db = 0.0_f64;

        if p.subsonic_hpf_hz > 1.0 {
            let c = BiquadCoeffs::highpass(
                sr,
                p.subsonic_hpf_hz as f64,
                std::f64::consts::FRAC_1_SQRT_2,
            );
            db += c.magnitude_db_at(w);
        }
        if p.dynamic_bass_enabled && p.dynamic_bass_db.abs() > 0.01 {
            let c = BiquadCoeffs::lowshelf(sr, p.dynamic_bass_freq_hz as f64, 0.72, p.dynamic_bass_db as f64);
            db += c.magnitude_db_at(w);
        }
        if p.clarity_enabled {
            if p.warmth_mud_cut_db.abs() > 0.01 {
                db += BiquadCoeffs::peaking(sr, 260.0, 1.1, p.warmth_mud_cut_db as f64).magnitude_db_at(w);
            }
            if p.vocal_presence_db.abs() > 0.01 {
                db += BiquadCoeffs::peaking(sr, 2650.0, 0.85, p.vocal_presence_db as f64).magnitude_db_at(w);
            }
            if p.clear_treble_db.abs() > 0.01 {
                db += BiquadCoeffs::highshelf(sr, p.treble_freq_hz as f64, 0.71, p.clear_treble_db as f64)
                    .magnitude_db_at(w);
            }
            if p.air_shimmer_db.abs() > 0.01 {
                db += BiquadCoeffs::highshelf(sr, 13500.0, 0.75, p.air_shimmer_db as f64)
                    .magnitude_db_at(w);
            }
        }
        for (i, &g) in p.eq_bands_db.iter().enumerate() {
            if g.abs() > 0.01 {
                db += BiquadCoeffs::peaking(sr, EQ_BAND_FREQS[i] as f64, 1.41, g as f64)
                    .magnitude_db_at(w);
            }
        }
        db.clamp(-24.0, 24.0) as f32
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BiquadCoeffs {
    pub b0: f64,
    pub b1: f64,
    pub b2: f64,
    pub a1: f64,
    pub a2: f64,
}

impl Default for BiquadCoeffs {
    fn default() -> Self {
        Self::identity()
    }
}

impl BiquadCoeffs {
    pub const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
        }
    }

    pub fn lowpass(sample_rate: f64, freq: f64, q: f64) -> Self {
        let f = freq.clamp(10.0, sample_rate * 0.45);
        let q = q.clamp(0.1, 18.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 - cos_w0) * 0.5) / a0,
            b1: (1.0 - cos_w0) / a0,
            b2: ((1.0 - cos_w0) * 0.5) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    pub fn highpass(sample_rate: f64, freq: f64, q: f64) -> Self {
        let f = freq.clamp(10.0, sample_rate * 0.45);
        let q = q.clamp(0.1, 18.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: ((1.0 + cos_w0) * 0.5) / a0,
            b1: -(1.0 + cos_w0) / a0,
            b2: ((1.0 + cos_w0) * 0.5) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    pub fn bandpass(sample_rate: f64, freq: f64, q: f64) -> Self {
        let f = freq.clamp(20.0, sample_rate * 0.45);
        let q = q.clamp(0.2, 18.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: alpha / a0,
            b1: 0.0,
            b2: -alpha / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    pub fn allpass(sample_rate: f64, freq: f64, q: f64) -> Self {
        let f = freq.clamp(16.0, sample_rate * 0.45);
        let q = q.clamp(0.2, 18.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - alpha) / a0,
            b1: (-2.0 * cos_w0) / a0,
            b2: (1.0 + alpha) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha) / a0,
        }
    }

    pub fn peaking(sample_rate: f64, freq: f64, q: f64, gain_db: f64) -> Self {
        if gain_db.abs() < 1e-4 {
            return Self::identity();
        }
        let f = freq.clamp(16.0, sample_rate * 0.45);
        let q = q.clamp(0.2, 18.0);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1: (-2.0 * cos_w0) / a0,
            b2: (1.0 - alpha * a) / a0,
            a1: (-2.0 * cos_w0) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    pub fn lowshelf(sample_rate: f64, freq: f64, q: f64, gain_db: f64) -> Self {
        if gain_db.abs() < 1e-4 {
            return Self::identity();
        }
        let f = freq.clamp(16.0, sample_rate * 0.45);
        let q = q.clamp(0.2, 4.0);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        Self {
            b0: (a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0,
            b1: (2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0)) / a0,
            b2: (a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0,
            a1: (-2.0 * ((a - 1.0) + (a + 1.0) * cos_w0)) / a0,
            a2: ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0,
        }
    }

    pub fn highshelf(sample_rate: f64, freq: f64, q: f64, gain_db: f64) -> Self {
        if gain_db.abs() < 1e-4 {
            return Self::identity();
        }
        let f = freq.clamp(100.0, sample_rate * 0.45);
        let q = q.clamp(0.2, 4.0);
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f / sample_rate;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        Self {
            b0: (a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha)) / a0,
            b1: (-2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0)) / a0,
            b2: (a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha)) / a0,
            a1: (2.0 * ((a - 1.0) - (a + 1.0) * cos_w0)) / a0,
            a2: ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha) / a0,
        }
    }

    pub fn magnitude_db_at(&self, w: f64) -> f64 {
        let cw = w.cos();
        let cw2 = (2.0 * w).cos();
        let sw = w.sin();
        let sw2 = (2.0 * w).sin();
        let num_r = self.b0 + self.b1 * cw + self.b2 * cw2;
        let num_i = -self.b1 * sw - self.b2 * sw2;
        let den_r = 1.0 + self.a1 * cw + self.a2 * cw2;
        let den_i = -self.a1 * sw - self.a2 * sw2;
        let mag2 = (num_r * num_r + num_i * num_i) / (den_r * den_r + den_i * den_i).max(1e-24);
        10.0 * mag2.max(1e-12).log10()
    }
}
