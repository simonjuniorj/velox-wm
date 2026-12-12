use std::{
    fs::{self, OpenOptions},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::atomic::{AtomicU32, AtomicU64, Ordering, fence},
};

use crate::params::{DspParams, DspPreset, SpatialChannelsMode, SpatialMode};

pub const SHM_MAGIC: u64 = 0x564C_5844_5350_3034;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DspLiveTelemetry {
    pub seq: u64,
    pub sample_rate_hz: u32,
    pub active_frames: u64,
    pub in_peak_l_db: f32,
    pub in_peak_r_db: f32,
    pub out_peak_l_db: f32,
    pub out_peak_r_db: f32,
    pub limiter_gr_db: f32,
    pub dyn_bass_active_db: f32,
    pub dyn_vol_gain_db: f32,
    pub de_ess_gr_db: f32,
    pub clipped_peaks_saved: u64,
    pub active_power_pct: f32,
    pub band_gr_db: [f32; 4],
    pub band_level_db: [f32; 4],
    pub membrane_load_pct: f32,
}

impl DspLiveTelemetry {
    pub fn silent(sample_rate_hz: u32) -> Self {
        Self {
            seq: 0,
            sample_rate_hz,
            active_frames: 0,
            in_peak_l_db: -96.0,
            in_peak_r_db: -96.0,
            out_peak_l_db: -96.0,
            out_peak_r_db: -96.0,
            limiter_gr_db: 0.0,
            dyn_bass_active_db: 0.0,
            dyn_vol_gain_db: 0.0,
            de_ess_gr_db: 0.0,
            clipped_peaks_saved: 0,
            active_power_pct: 100.0,
            band_gr_db: [0.0; 4],
            band_level_db: [-96.0; 4],
            membrane_load_pct: 0.0,
        }
    }
}

#[repr(C)]
pub struct VeloxDspShm {
    pub magic: AtomicU64,
    pub ctrl_seq: AtomicU64,
    pub flags: AtomicU32,
    pub preset_idx: AtomicU32,
    pub preamp_db: AtomicU32,
    pub subsonic_hpf_hz: AtomicU32,
    pub dynamic_bass_db: AtomicU32,
    pub dynamic_bass_freq_hz: AtomicU32,
    pub dynamic_bass_punch: AtomicU32,
    pub warmth_mud_cut_db: AtomicU32,
    pub vocal_presence_db: AtomicU32,
    pub clear_treble_db: AtomicU32,
    pub treble_freq_hz: AtomicU32,
    pub air_shimmer_db: AtomicU32,
    pub de_ess_amount: AtomicU32,
    pub dynamic_volume_amount: AtomicU32,
    pub dynamic_volume_target_lufs: AtomicU32,
    pub dynamic_volume_max_boost_db: AtomicU32,
    pub normalize_strength: AtomicU32,
    pub power_utilization_pct: AtomicU32,
    pub spl_cap_db: AtomicU32,
    pub stereo_width: AtomicU32,
    pub crossfeed_amount: AtomicU32,
    pub channel_balance: AtomicU32,
    pub tube_warmth: AtomicU32,
    pub spatial_mode: AtomicU32,
    pub spatial_channels: AtomicU32,
    pub spatial_intensity: AtomicU32,
    pub sub_bass_depth: AtomicU32,
    pub limiter_ceiling_db: AtomicU32,
    pub limiter_release_ms: AtomicU32,
    pub eq_bands_db: [AtomicU32; 10],

    pub telem_seq: AtomicU64,
    pub sample_rate_hz: AtomicU32,
    pub in_peak_l_db: AtomicU32,
    pub in_peak_r_db: AtomicU32,
    pub out_peak_l_db: AtomicU32,
    pub out_peak_r_db: AtomicU32,
    pub limiter_gr_db: AtomicU32,
    pub dyn_bass_active_db: AtomicU32,
    pub dyn_vol_gain_db: AtomicU32,
    pub de_ess_gr_db: AtomicU32,
    pub active_power_pct: AtomicU32,
    pub band_gr_db: [AtomicU32; 4],
    pub band_level_db: [AtomicU32; 4],
    pub membrane_load_pct: AtomicU32,
    pub active_frames: AtomicU64,
    pub clipped_peaks_saved: AtomicU64,
}

const FLAG_ENABLED: u32 = 1 << 0;
const FLAG_AUTO_HEADROOM: u32 = 1 << 1;
const FLAG_DYN_BASS: u32 = 1 << 2;
const FLAG_CLARITY: u32 = 1 << 3;
const FLAG_DYN_VOL: u32 = 1 << 4;
const FLAG_LIMITER: u32 = 1 << 5;
const FLAG_SOFT_CLIP: u32 = 1 << 6;
const FLAG_NORMALIZE: u32 = 1 << 7;
const FLAG_BAND_PEAK_GUARD: u32 = 1 << 8;
const FLAG_MEMBRANE_GUARD: u32 = 1 << 9;

fn preset_to_u32(p: DspPreset) -> u32 {
    match p {
        DspPreset::ReferenceFlat => 0,
        DspPreset::AudiophileStudio => 1,
        DspPreset::DeepDynamicBass => 2,
        DspPreset::CrystalCinema => 3,
        DspPreset::LateNight => 4,
        DspPreset::AudiophileHiEnd => 6,
        DspPreset::CleanRebass => 7,
        DspPreset::CompetitivePrecision => 8,
        DspPreset::Custom => 5,
    }
}

fn u32_to_preset(v: u32) -> DspPreset {
    match v {
        0 => DspPreset::ReferenceFlat,
        1 => DspPreset::AudiophileStudio,
        2 => DspPreset::DeepDynamicBass,
        3 => DspPreset::CrystalCinema,
        4 => DspPreset::LateNight,
        6 => DspPreset::AudiophileHiEnd,
        7 => DspPreset::CleanRebass,
        8 => DspPreset::CompetitivePrecision,
        _ => DspPreset::Custom,
    }
}

fn spatial_mode_to_u32(m: SpatialMode) -> u32 {
    match m {
        SpatialMode::Off => 0,
        SpatialMode::DtsXHeadphone => 1,
        SpatialMode::ThxSpatial => 2,
        SpatialMode::DolbyAtmos => 3,
    }
}

fn u32_to_spatial_mode(v: u32) -> SpatialMode {
    match v {
        1 => SpatialMode::DtsXHeadphone,
        2 => SpatialMode::ThxSpatial,
        3 => SpatialMode::DolbyAtmos,
        _ => SpatialMode::Off,
    }
}

impl VeloxDspShm {
    pub fn init_defaults(&self) {
        self.write_params(&DspParams::default());
        self.sample_rate_hz.store(48000, Ordering::Relaxed);
        self.in_peak_l_db.store((-96.0f32).to_bits(), Ordering::Relaxed);
        self.in_peak_r_db.store((-96.0f32).to_bits(), Ordering::Relaxed);
        self.out_peak_l_db.store((-96.0f32).to_bits(), Ordering::Relaxed);
        self.out_peak_r_db.store((-96.0f32).to_bits(), Ordering::Relaxed);
        self.limiter_gr_db.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.dyn_bass_active_db.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.dyn_vol_gain_db.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.de_ess_gr_db.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.active_power_pct.store((100.0f32).to_bits(), Ordering::Relaxed);
        for b in &self.band_gr_db {
            b.store(0.0f32.to_bits(), Ordering::Relaxed);
        }
        for b in &self.band_level_db {
            b.store((-96.0f32).to_bits(), Ordering::Relaxed);
        }
        self.membrane_load_pct.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.active_frames.store(0, Ordering::Relaxed);
        self.clipped_peaks_saved.store(0, Ordering::Relaxed);
        self.telem_seq.store(0, Ordering::Relaxed);
        fence(Ordering::Release);
        self.magic.store(SHM_MAGIC, Ordering::Release);
    }

    pub fn write_params(&self, p: &DspParams) {
        let s = p.sanitized();
        let mut flags = 0u32;
        if s.enabled {
            flags |= FLAG_ENABLED;
        }
        if s.auto_headroom {
            flags |= FLAG_AUTO_HEADROOM;
        }
        if s.dynamic_bass_enabled {
            flags |= FLAG_DYN_BASS;
        }
        if s.clarity_enabled {
            flags |= FLAG_CLARITY;
        }
        if s.dynamic_volume_enabled {
            flags |= FLAG_DYN_VOL;
        }
        if s.limiter_enabled {
            flags |= FLAG_LIMITER;
        }
        if s.soft_clip_enabled {
            flags |= FLAG_SOFT_CLIP;
        }
        if s.normalize_enabled {
            flags |= FLAG_NORMALIZE;
        }
        if s.band_peak_guard {
            flags |= FLAG_BAND_PEAK_GUARD;
        }
        if s.membrane_guard {
            flags |= FLAG_MEMBRANE_GUARD;
        }
        self.flags.store(flags, Ordering::Relaxed);
        self.preset_idx.store(preset_to_u32(s.preset), Ordering::Relaxed);
        self.preamp_db.store(s.preamp_db.to_bits(), Ordering::Relaxed);
        self.subsonic_hpf_hz
            .store(s.subsonic_hpf_hz.to_bits(), Ordering::Relaxed);
        self.dynamic_bass_db
            .store(s.dynamic_bass_db.to_bits(), Ordering::Relaxed);
        self.dynamic_bass_freq_hz
            .store(s.dynamic_bass_freq_hz.to_bits(), Ordering::Relaxed);
        self.dynamic_bass_punch
            .store(s.dynamic_bass_punch.to_bits(), Ordering::Relaxed);
        self.warmth_mud_cut_db
            .store(s.warmth_mud_cut_db.to_bits(), Ordering::Relaxed);
        self.vocal_presence_db
            .store(s.vocal_presence_db.to_bits(), Ordering::Relaxed);
        self.clear_treble_db
            .store(s.clear_treble_db.to_bits(), Ordering::Relaxed);
        self.treble_freq_hz
            .store(s.treble_freq_hz.to_bits(), Ordering::Relaxed);
        self.air_shimmer_db
            .store(s.air_shimmer_db.to_bits(), Ordering::Relaxed);
        self.de_ess_amount
            .store(s.de_ess_amount.to_bits(), Ordering::Relaxed);
        self.dynamic_volume_amount
            .store(s.dynamic_volume_amount.to_bits(), Ordering::Relaxed);
        self.dynamic_volume_target_lufs
            .store(s.dynamic_volume_target_lufs.to_bits(), Ordering::Relaxed);
        self.dynamic_volume_max_boost_db
            .store(s.dynamic_volume_max_boost_db.to_bits(), Ordering::Relaxed);
        self.normalize_strength
            .store(s.normalize_strength.to_bits(), Ordering::Relaxed);
        self.power_utilization_pct
            .store(s.power_utilization_pct.to_bits(), Ordering::Relaxed);
        self.spl_cap_db
            .store(s.spl_cap_db as u32, Ordering::Relaxed);
        self.stereo_width
            .store(s.stereo_width.to_bits(), Ordering::Relaxed);
        self.crossfeed_amount
            .store(s.crossfeed_amount.to_bits(), Ordering::Relaxed);
        self.channel_balance
            .store(s.channel_balance.to_bits(), Ordering::Relaxed);
        self.tube_warmth
            .store(s.tube_warmth.to_bits(), Ordering::Relaxed);
        self.spatial_mode
            .store(spatial_mode_to_u32(s.spatial_mode), Ordering::Relaxed);
        self.spatial_channels
            .store(s.spatial_channels.channel_count() as u32, Ordering::Relaxed);
        self.spatial_intensity
            .store(s.spatial_intensity.to_bits(), Ordering::Relaxed);
        self.sub_bass_depth
            .store(s.sub_bass_depth.to_bits(), Ordering::Relaxed);
        self.limiter_ceiling_db
            .store(s.limiter_ceiling_db.to_bits(), Ordering::Relaxed);
        self.limiter_release_ms
            .store(s.limiter_release_ms.to_bits(), Ordering::Relaxed);
        for (dst, &v) in self.eq_bands_db.iter().zip(s.eq_bands_db.iter()) {
            dst.store(v.to_bits(), Ordering::Relaxed);
        }
        fence(Ordering::Release);
        self.ctrl_seq.fetch_add(1, Ordering::Release);
    }

    pub fn read_params(&self) -> DspParams {
        let flags = self.flags.load(Ordering::Acquire);
        let mut eq = [0.0f32; 10];
        for (dst, src) in eq.iter_mut().zip(self.eq_bands_db.iter()) {
            *dst = f32::from_bits(src.load(Ordering::Relaxed));
        }
        DspParams {
            enabled: flags & FLAG_ENABLED != 0,
            preset: u32_to_preset(self.preset_idx.load(Ordering::Relaxed)),
            preamp_db: f32::from_bits(self.preamp_db.load(Ordering::Relaxed)),
            auto_headroom: flags & FLAG_AUTO_HEADROOM != 0,
            subsonic_hpf_hz: f32::from_bits(self.subsonic_hpf_hz.load(Ordering::Relaxed)),
            dynamic_bass_enabled: flags & FLAG_DYN_BASS != 0,
            dynamic_bass_db: f32::from_bits(self.dynamic_bass_db.load(Ordering::Relaxed)),
            dynamic_bass_freq_hz: f32::from_bits(self.dynamic_bass_freq_hz.load(Ordering::Relaxed)),
            dynamic_bass_punch: f32::from_bits(self.dynamic_bass_punch.load(Ordering::Relaxed)),
            warmth_mud_cut_db: f32::from_bits(self.warmth_mud_cut_db.load(Ordering::Relaxed)),
            vocal_presence_db: f32::from_bits(self.vocal_presence_db.load(Ordering::Relaxed)),
            clarity_enabled: flags & FLAG_CLARITY != 0,
            clear_treble_db: f32::from_bits(self.clear_treble_db.load(Ordering::Relaxed)),
            treble_freq_hz: f32::from_bits(self.treble_freq_hz.load(Ordering::Relaxed)),
            air_shimmer_db: f32::from_bits(self.air_shimmer_db.load(Ordering::Relaxed)),
            de_ess_amount: f32::from_bits(self.de_ess_amount.load(Ordering::Relaxed)),
            dynamic_volume_enabled: flags & FLAG_DYN_VOL != 0,
            dynamic_volume_amount: f32::from_bits(self.dynamic_volume_amount.load(Ordering::Relaxed)),
            dynamic_volume_target_lufs: f32::from_bits(
                self.dynamic_volume_target_lufs.load(Ordering::Relaxed),
            ),
            dynamic_volume_max_boost_db: f32::from_bits(
                self.dynamic_volume_max_boost_db.load(Ordering::Relaxed),
            ),
            normalize_enabled: flags & FLAG_NORMALIZE != 0,
            normalize_strength: f32::from_bits(self.normalize_strength.load(Ordering::Relaxed)),
            power_utilization_pct: f32::from_bits(
                self.power_utilization_pct.load(Ordering::Relaxed),
            ),
            band_peak_guard: flags & FLAG_BAND_PEAK_GUARD != 0,
            membrane_guard: flags & FLAG_MEMBRANE_GUARD != 0,
            spl_cap_db: self.spl_cap_db.load(Ordering::Relaxed) as u8,
            stereo_width: f32::from_bits(self.stereo_width.load(Ordering::Relaxed)),
            crossfeed_amount: f32::from_bits(self.crossfeed_amount.load(Ordering::Relaxed)),
            channel_balance: f32::from_bits(self.channel_balance.load(Ordering::Relaxed)),
            tube_warmth: f32::from_bits(self.tube_warmth.load(Ordering::Relaxed)),
            spatial_mode: u32_to_spatial_mode(self.spatial_mode.load(Ordering::Relaxed)),
            spatial_channels: SpatialChannelsMode::from_channels(
                self.spatial_channels.load(Ordering::Relaxed) as u8,
            ),
            spatial_intensity: f32::from_bits(self.spatial_intensity.load(Ordering::Relaxed)),
            sub_bass_depth: f32::from_bits(self.sub_bass_depth.load(Ordering::Relaxed)),
            limiter_enabled: flags & FLAG_LIMITER != 0,
            limiter_ceiling_db: f32::from_bits(self.limiter_ceiling_db.load(Ordering::Relaxed)),
            limiter_release_ms: f32::from_bits(self.limiter_release_ms.load(Ordering::Relaxed)),
            soft_clip_enabled: flags & FLAG_SOFT_CLIP != 0,
            eq_bands_db: eq,
        }
        .sanitized()
    }

    pub fn write_telemetry(&self, t: &DspLiveTelemetry) {
        self.sample_rate_hz.store(t.sample_rate_hz, Ordering::Relaxed);
        self.in_peak_l_db
            .store(t.in_peak_l_db.to_bits(), Ordering::Relaxed);
        self.in_peak_r_db
            .store(t.in_peak_r_db.to_bits(), Ordering::Relaxed);
        self.out_peak_l_db
            .store(t.out_peak_l_db.to_bits(), Ordering::Relaxed);
        self.out_peak_r_db
            .store(t.out_peak_r_db.to_bits(), Ordering::Relaxed);
        self.limiter_gr_db
            .store(t.limiter_gr_db.to_bits(), Ordering::Relaxed);
        self.dyn_bass_active_db
            .store(t.dyn_bass_active_db.to_bits(), Ordering::Relaxed);
        self.dyn_vol_gain_db
            .store(t.dyn_vol_gain_db.to_bits(), Ordering::Relaxed);
        self.de_ess_gr_db
            .store(t.de_ess_gr_db.to_bits(), Ordering::Relaxed);
        self.active_power_pct
            .store(t.active_power_pct.to_bits(), Ordering::Relaxed);
        for (dst, &v) in self.band_gr_db.iter().zip(t.band_gr_db.iter()) {
            dst.store(v.to_bits(), Ordering::Relaxed);
        }
        for (dst, &v) in self.band_level_db.iter().zip(t.band_level_db.iter()) {
            dst.store(v.to_bits(), Ordering::Relaxed);
        }
        self.membrane_load_pct
            .store(t.membrane_load_pct.to_bits(), Ordering::Relaxed);
        self.active_frames.store(t.active_frames, Ordering::Relaxed);
        self.clipped_peaks_saved
            .store(t.clipped_peaks_saved, Ordering::Relaxed);
        fence(Ordering::Release);
        self.telem_seq.fetch_add(1, Ordering::Release);
    }

    pub fn read_telemetry(&self) -> DspLiveTelemetry {
        let seq = self.telem_seq.load(Ordering::Acquire);
        let mut band_gr_db = [0.0f32; 4];
        for (dst, src) in band_gr_db.iter_mut().zip(self.band_gr_db.iter()) {
            *dst = f32::from_bits(src.load(Ordering::Relaxed));
        }
        let mut band_level_db = [-96.0f32; 4];
        for (dst, src) in band_level_db.iter_mut().zip(self.band_level_db.iter()) {
            *dst = f32::from_bits(src.load(Ordering::Relaxed));
        }
        DspLiveTelemetry {
            seq,
            sample_rate_hz: self.sample_rate_hz.load(Ordering::Relaxed),
            active_frames: self.active_frames.load(Ordering::Relaxed),
            in_peak_l_db: f32::from_bits(self.in_peak_l_db.load(Ordering::Relaxed)),
            in_peak_r_db: f32::from_bits(self.in_peak_r_db.load(Ordering::Relaxed)),
            out_peak_l_db: f32::from_bits(self.out_peak_l_db.load(Ordering::Relaxed)),
            out_peak_r_db: f32::from_bits(self.out_peak_r_db.load(Ordering::Relaxed)),
            limiter_gr_db: f32::from_bits(self.limiter_gr_db.load(Ordering::Relaxed)),
            dyn_bass_active_db: f32::from_bits(self.dyn_bass_active_db.load(Ordering::Relaxed)),
            dyn_vol_gain_db: f32::from_bits(self.dyn_vol_gain_db.load(Ordering::Relaxed)),
            de_ess_gr_db: f32::from_bits(self.de_ess_gr_db.load(Ordering::Relaxed)),
            clipped_peaks_saved: self.clipped_peaks_saved.load(Ordering::Relaxed),
            active_power_pct: f32::from_bits(self.active_power_pct.load(Ordering::Relaxed)),
            band_gr_db,
            band_level_db,
            membrane_load_pct: f32::from_bits(self.membrane_load_pct.load(Ordering::Relaxed)),
        }
    }
}

fn is_valid_private_dir(dir: &Path, euid: u32) -> bool {
    fs::symlink_metadata(dir)
        .map(|m| {
            !m.file_type().is_symlink()
                && m.is_dir()
                && m.uid() == euid
                && (m.mode() & 0o077) == 0
        })
        .unwrap_or(false)
}

fn ensure_private_dir(dir: &Path, euid: u32) -> bool {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != euid {
            return false;
        }
        if (meta.mode() & 0o077) != 0 {
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
        }
        return is_valid_private_dir(dir, euid);
    }
    if fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .is_err()
    {
        return false;
    }
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    is_valid_private_dir(dir, euid)
}

fn private_shm_dirs(euid: u32) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(rt));
    }
    if let Some(state_home) = std::env::var_os("XDG_STATE_HOME").filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(state_home).join("velox-wm/run"));
    } else if let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) {
        dirs.push(PathBuf::from(home).join(".local/state/velox-wm/run"));
    }
    dirs.push(PathBuf::from(format!("/tmp/velox-dsp-runtime-{euid}")));
    dirs
}

pub fn default_shm_path() -> PathBuf {
    if let Some(p) = std::env::var_os("VELOX_DSP_SHM_PATH").filter(|s| !s.is_empty()) {
        return PathBuf::from(p);
    }
    let euid = unsafe { libc::geteuid() };
    let filename = format!("velox-dsp-shm-{euid}.bin");
    let dirs = private_shm_dirs(euid);
    for dir in &dirs {
        if ensure_private_dir(dir, euid) {
            return dir.join(&filename);
        }
    }
    dirs.into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/velox-dsp-runtime-{euid}")))
        .join(filename)
}

pub struct ShmMapping {
    ptr: NonNull<VeloxDspShm>,
    len: usize,
}

unsafe impl Send for ShmMapping {}
unsafe impl Sync for ShmMapping {}

impl ShmMapping {
    pub fn open_or_create_default() -> Option<Self> {
        if let Some(p) = std::env::var_os("VELOX_DSP_SHM_PATH").filter(|s| !s.is_empty()) {
            return Self::open_or_create_at(&PathBuf::from(p));
        }
        let euid = unsafe { libc::geteuid() };
        let filename = format!("velox-dsp-shm-{euid}.bin");
        for dir in private_shm_dirs(euid) {
            if ensure_private_dir(&dir, euid)
                && let Some(mapping) = Self::open_or_create_at(&dir.join(&filename))
            {
                return Some(mapping);
            }
        }
        None
    }

    pub fn open_or_create_at(path: &Path) -> Option<Self> {
        let euid = unsafe { libc::geteuid() };
        let parent = path.parent()?;
        if !parent.as_os_str().is_empty() && !ensure_private_dir(parent, euid) {
            return None;
        }
        if let Ok(existing_meta) = fs::symlink_metadata(path)
            && (existing_meta.file_type().is_symlink() || !existing_meta.is_file())
        {
            return None;
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
            .ok()?;
        let fd = file.as_raw_fd();
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.uid() != euid {
            return None;
        }
        if (meta.mode() & 0o077) != 0 {
            if unsafe { libc::fchmod(fd, 0o600) } != 0 {
                return None;
            }
            let recheck = file.metadata().ok()?;
            if (recheck.mode() & 0o077) != 0 {
                return None;
            }
        }
        let len = std::mem::size_of::<VeloxDspShm>().max(4096);
        let meta_len = file.metadata().ok()?.len();
        if meta_len < len as u64 {
            let rc = unsafe { libc::ftruncate(fd, len as libc::off_t) };
            if rc != 0 {
                return None;
            }
            let verified_len = file.metadata().ok()?.len();
            if verified_len < len as u64 {
                return None;
            }
        }
        let raw = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            )
        };
        if raw == libc::MAP_FAILED {
            return None;
        }
        let ptr = NonNull::new(raw as *mut VeloxDspShm)?;
        let shm = unsafe { ptr.as_ref() };
        if shm.magic.load(Ordering::Acquire) != SHM_MAGIC {
            shm.init_defaults();
        }
        Some(Self { ptr, len })
    }
}

impl AsRef<VeloxDspShm> for ShmMapping {
    fn as_ref(&self) -> &VeloxDspShm {
        unsafe { self.ptr.as_ref() }
    }
}

impl Drop for ShmMapping {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr.as_ptr() as *mut libc::c_void, self.len);
        }
    }
}
