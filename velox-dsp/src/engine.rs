use crate::{
    params::{BiquadCoeffs, DspParams, SpatialMode, EQ_BAND_FREQS},
    shm::DspLiveTelemetry,
};

#[derive(Debug, Clone)]
struct DelayLine {
    buf: Vec<f64>,
    idx: usize,
}

impl DelayLine {
    fn new(cap: usize) -> Self {
        Self {
            buf: vec![0.0; cap.max(8)],
            idx: 0,
        }
    }

    #[inline(always)]
    fn push(&mut self, x: f64) {
        self.buf[self.idx] = x;
        self.idx = (self.idx + 1) % self.buf.len();
    }

    #[inline(always)]
    fn read(&self, delay_samples: usize) -> f64 {
        let len = self.buf.len();
        let d = delay_samples.clamp(1, len - 1);
        let pos = (self.idx + len - d) % len;
        self.buf[pos]
    }

    fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadState {
    z1: f64,
    z2: f64,
}

impl BiquadState {
    #[inline(always)]
    fn process(&mut self, x: f64, c: &BiquadCoeffs) -> f64 {
        let y = c.b0 * x + self.z1;
        let z1 = c.b1 * x - c.a1 * y + self.z2;
        let z2 = c.b2 * x - c.a2 * y;
        self.z1 = if z1.abs() < 1e-20 || !z1.is_finite() { 0.0 } else { z1 };
        self.z2 = if z2.abs() < 1e-20 || !z2.is_finite() { 0.0 } else { z2 };
        if y.is_finite() { y } else { 0.0 }
    }

    fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct StereoBiquad {
    coeffs: BiquadCoeffs,
    l: BiquadState,
    r: BiquadState,
}

impl StereoBiquad {
    #[inline(always)]
    fn process(&mut self, xl: f64, xr: f64) -> (f64, f64) {
        (
            self.l.process(xl, &self.coeffs),
            self.r.process(xr, &self.coeffs),
        )
    }

    fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct StereoLr4Split {
    lp1: StereoBiquad,
    lp2: StereoBiquad,
    hp1: StereoBiquad,
    hp2: StereoBiquad,
}

impl StereoLr4Split {
    fn set_freq(&mut self, sr: f64, freq: f64) {
        let lp = BiquadCoeffs::lowpass(sr, freq, std::f64::consts::FRAC_1_SQRT_2);
        let hp = BiquadCoeffs::highpass(sr, freq, std::f64::consts::FRAC_1_SQRT_2);
        self.lp1.coeffs = lp;
        self.lp2.coeffs = lp;
        self.hp1.coeffs = hp;
        self.hp2.coeffs = hp;
    }

    #[inline(always)]
    fn split(&mut self, xl: f64, xr: f64) -> ((f64, f64), (f64, f64)) {
        let (ll1, lr1) = self.lp1.process(xl, xr);
        let low = self.lp2.process(ll1, lr1);
        let (hl1, hr1) = self.hp1.process(xl, xr);
        let high = self.hp2.process(hl1, hr1);
        (low, high)
    }

    fn reset(&mut self) {
        self.lp1.reset();
        self.lp2.reset();
        self.hp1.reset();
        self.hp2.reset();
    }
}

pub struct AudiophileEngine {
    sample_rate: f64,
    params: DspParams,

    // Subsonic + DC / Membrane Excursion HPF (cascadable up to 180 Hz)
    subsonic: StereoBiquad,
    subsonic_stage2: StereoBiquad,

    // Preamp & Smart Headroom Power Utilization (100%..200%)
    cur_preamp_lin: f64,
    program_pk_hold: f64,
    program_hold_left: usize,
    cur_power_gain_lin: f64,

    // Dynamic Bass detector & shelf + tactile sub-harmonic servo excursion guard
    bass_det_filt: StereoBiquad,
    bass_shelf: StereoBiquad,
    bass_env: f64,
    bass_hold_left: usize,
    cur_bass_gain_db: f64,
    smoothed_bass_ctrl_db: f64,
    sub_harm_lp: StereoBiquad,
    sub_harm_bp: StereoBiquad,
    sub_excursion_env: f64,
    sub_excursion_hold_left: usize,
    sub_excursion_duck: f64,

    // Clarity & Parametric tone filters
    mud_cut: StereoBiquad,
    vocal_pres: StereoBiquad,
    treble_shelf: StereoBiquad,
    air_shelf: StereoBiquad,
    eq_bands: [StereoBiquad; 10],

    // Dynamic De-Sibilance
    de_ess_det_filt: StereoBiquad,
    de_ess_cut_filt: StereoBiquad,
    de_ess_env: f64,
    cur_de_ess_gr_db: f64,

    // 4-Band Phase-Coherent Crossover (<140, 140..650, 650..3600, >3600 Hz)
    xover1: StereoLr4Split,
    xover2: StereoLr4Split,
    xover3: StereoLr4Split,
    align_b0_f2: StereoBiquad,
    align_b0_f3: StereoBiquad,
    align_b1_f3: StereoBiquad,
    band_rms_sq: [f64; 4],
    band_pk_hold: [f64; 4],
    band_hold_left: [usize; 4],
    band_gain_lin: [f64; 4],
    min_band_gr_block_db: [f64; 4],
    band_vis_level: [f64; 4],
    membrane_load_block: f64,
    band_hold_samples: usize,
    sub_hold_samples: usize,

    // Binaural 5.1/7.1 & 2.0 Spatializer (DTS:X Headphone / THX Spatial / Dolby Atmos)
    sp_ch_delay: [DelayLine; 8],
    sp_room_l: DelayLine,
    sp_room_r: DelayLine,
    sp_itd_front: usize,
    sp_itd_rear: usize,
    sp_itd_side: usize,
    sp_front_shadow: StereoBiquad,
    sp_rear_shadow: StereoBiquad,
    sp_rear_notch: StereoBiquad,
    sp_side_shadow: StereoBiquad,
    sp_lfe_lp: BiquadState,
    sp_lfe_c: BiquadCoeffs,
    sp_height_eq: StereoBiquad,
    sp_room_lp: StereoBiquad,
    sp_center_pres: BiquadState,
    sp_center_c: BiquadCoeffs,
    sp_sub_lp_l: f64,
    sp_sub_lp_r: f64,
    sp_last_mode: SpatialMode,

    // Soundstage + Holographic Wide Early-Reflections + Crossfeed
    cur_width: f64,
    cur_balance_l: f64,
    cur_balance_r: f64,
    side_sub_lp: f64,
    space_delay_l: Vec<f64>,
    space_delay_r: Vec<f64>,
    space_idx: usize,
    space_delay_samples: usize,
    space_lp_l: f64,
    space_lp_r: f64,
    cross_delay_l: Vec<f64>,
    cross_delay_r: Vec<f64>,
    cross_idx: usize,
    cross_delay_samples: usize,
    cross_lp_l: f64,
    cross_lp_r: f64,
    cross_lp_alpha: f64,
    tube_dc_l: f64,
    tube_dc_r: f64,

    // Dynamic Volume
    dyn_vol_rms_sq: f64,
    dyn_vol_gain_db: f64,

    // Lookahead True-Peak Limiter
    look_len: usize,
    look_l: Vec<f64>,
    look_r: Vec<f64>,
    look_pk: Vec<f64>,
    look_idx: usize,
    prev_in_l: [f64; 3],
    prev_in_r: [f64; 3],
    lim_gain: f64,
    min_lim_gain_block: f64,

    // Control smoothing step counter
    samples_since_coeff_update: usize,

    // Metering accumulators
    meter_in_peak_l: f64,
    meter_in_peak_r: f64,
    meter_out_peak_l: f64,
    meter_out_peak_r: f64,
    total_frames: u64,
    clipped_peaks_saved: u64,
    last_telemetry: DspLiveTelemetry,
}

impl AudiophileEngine {
    pub fn new(sample_rate: u32) -> Self {
        let sr = (sample_rate as f64).clamp(22050.0, 384000.0);
        let max_cross = ((0.001 * sr).ceil() as usize).clamp(8, 512);
        let max_space = ((0.0025 * sr).ceil() as usize).clamp(16, 1024);
        let look_len = ((0.005 * sr).round() as usize).clamp(32, 2048);
        let band_hold_samples = ((0.016 * sr).round() as usize).clamp(128, 8192);
        let sub_hold_samples = ((0.032 * sr).round() as usize).clamp(256, 16384);
        let max_sp_itd = ((0.0025 * sr).ceil() as usize).clamp(32, 2048);
        let max_sp_room = ((0.045 * sr).ceil() as usize).clamp(256, 20480);
        let mut engine = Self {
            sample_rate: sr,
            params: DspParams::default(),
            subsonic: StereoBiquad::default(),
            subsonic_stage2: StereoBiquad::default(),
            cur_preamp_lin: 1.0,
            program_pk_hold: 0.0,
            program_hold_left: 0,
            cur_power_gain_lin: 1.0,
            bass_det_filt: StereoBiquad::default(),
            bass_shelf: StereoBiquad::default(),
            bass_env: 0.0,
            bass_hold_left: 0,
            cur_bass_gain_db: 0.0,
            smoothed_bass_ctrl_db: 0.0,
            sub_harm_lp: StereoBiquad::default(),
            sub_harm_bp: StereoBiquad::default(),
            sub_excursion_env: 0.0,
            sub_excursion_hold_left: 0,
            sub_excursion_duck: 1.0,
            mud_cut: StereoBiquad::default(),
            vocal_pres: StereoBiquad::default(),
            treble_shelf: StereoBiquad::default(),
            air_shelf: StereoBiquad::default(),
            eq_bands: [StereoBiquad::default(); 10],
            de_ess_det_filt: StereoBiquad::default(),
            de_ess_cut_filt: StereoBiquad::default(),
            de_ess_env: 0.0,
            cur_de_ess_gr_db: 0.0,
            xover1: StereoLr4Split::default(),
            xover2: StereoLr4Split::default(),
            xover3: StereoLr4Split::default(),
            align_b0_f2: StereoBiquad::default(),
            align_b0_f3: StereoBiquad::default(),
            align_b1_f3: StereoBiquad::default(),
            band_rms_sq: [1e-6; 4],
            band_pk_hold: [0.0; 4],
            band_hold_left: [0; 4],
            band_gain_lin: [1.0; 4],
            min_band_gr_block_db: [0.0; 4],
            band_vis_level: [0.0; 4],
            membrane_load_block: 0.0,
            band_hold_samples,
            sub_hold_samples,
            sp_ch_delay: std::array::from_fn(|_| DelayLine::new(max_sp_itd)),
            sp_room_l: DelayLine::new(max_sp_room),
            sp_room_r: DelayLine::new(max_sp_room),
            sp_itd_front: ((0.00026 * sr).round() as usize).clamp(2, max_sp_itd - 1),
            sp_itd_rear: ((0.00060 * sr).round() as usize).clamp(4, max_sp_itd - 1),
            sp_itd_side: ((0.00068 * sr).round() as usize).clamp(4, max_sp_itd - 1),
            sp_front_shadow: StereoBiquad::default(),
            sp_rear_shadow: StereoBiquad::default(),
            sp_rear_notch: StereoBiquad::default(),
            sp_side_shadow: StereoBiquad::default(),
            sp_lfe_lp: BiquadState::default(),
            sp_lfe_c: BiquadCoeffs::lowpass(sr, 115.0, std::f64::consts::FRAC_1_SQRT_2),
            sp_height_eq: StereoBiquad::default(),
            sp_room_lp: StereoBiquad::default(),
            sp_center_pres: BiquadState::default(),
            sp_center_c: BiquadCoeffs::peaking(sr, 2200.0, 0.9, 1.4),
            sp_sub_lp_l: 0.0,
            sp_sub_lp_r: 0.0,
            sp_last_mode: SpatialMode::Off,
            cur_width: 1.0,
            cur_balance_l: 1.0,
            cur_balance_r: 1.0,
            side_sub_lp: 0.0,
            space_delay_l: vec![0.0; max_space],
            space_delay_r: vec![0.0; max_space],
            space_idx: 0,
            space_delay_samples: ((0.00068 * sr).round() as usize).clamp(2, max_space - 1),
            space_lp_l: 0.0,
            space_lp_r: 0.0,
            cross_delay_l: vec![0.0; max_cross],
            cross_delay_r: vec![0.0; max_cross],
            cross_idx: 0,
            cross_delay_samples: ((0.00028 * sr).round() as usize).clamp(1, max_cross - 1),
            cross_lp_l: 0.0,
            cross_lp_r: 0.0,
            cross_lp_alpha: (-2.0 * std::f64::consts::PI * 720.0 / sr).exp(),
            tube_dc_l: 0.0,
            tube_dc_r: 0.0,
            dyn_vol_rms_sq: 1e-6,
            dyn_vol_gain_db: 0.0,
            look_len,
            look_l: vec![0.0; look_len],
            look_r: vec![0.0; look_len],
            look_pk: vec![0.0; look_len],
            look_idx: 0,
            prev_in_l: [0.0; 3],
            prev_in_r: [0.0; 3],
            lim_gain: 1.0,
            min_lim_gain_block: 1.0,
            samples_since_coeff_update: 0,
            meter_in_peak_l: 0.0,
            meter_in_peak_r: 0.0,
            meter_out_peak_l: 0.0,
            meter_out_peak_r: 0.0,
            total_frames: 0,
            clipped_peaks_saved: 0,
            last_telemetry: DspLiveTelemetry {
                sample_rate_hz: sr as u32,
                ..DspLiveTelemetry::default()
            },
        };
        engine.update_params(DspParams::default());
        engine.snap_smoothing_and_coeffs();
        engine
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate as u32
    }

    pub fn params(&self) -> DspParams {
        self.params
    }

    pub fn reset_state(&mut self) {
        self.subsonic.reset();
        self.subsonic_stage2.reset();
        self.bass_det_filt.reset();
        self.bass_shelf.reset();
        self.mud_cut.reset();
        self.vocal_pres.reset();
        self.treble_shelf.reset();
        self.air_shelf.reset();
        for b in &mut self.eq_bands {
            b.reset();
        }
        self.de_ess_det_filt.reset();
        self.de_ess_cut_filt.reset();
        self.xover1.reset();
        self.xover2.reset();
        self.xover3.reset();
        self.align_b0_f2.reset();
        self.align_b0_f3.reset();
        self.align_b1_f3.reset();
        self.band_rms_sq = [1e-6; 4];
        self.band_pk_hold = [0.0; 4];
        self.band_hold_left = [0; 4];
        self.band_gain_lin = [1.0; 4];
        self.min_band_gr_block_db = [0.0; 4];
        self.band_vis_level = [0.0; 4];
        self.membrane_load_block = 0.0;
        self.program_pk_hold = 0.0;
        self.program_hold_left = 0;
        self.cur_power_gain_lin = 1.0;
        self.sub_harm_lp.reset();
        self.sub_harm_bp.reset();
        self.sub_excursion_env = 0.0;
        self.sub_excursion_hold_left = 0;
        self.sub_excursion_duck = 1.0;
        for d in &mut self.sp_ch_delay {
            d.reset();
        }
        self.sp_room_l.reset();
        self.sp_room_r.reset();
        self.sp_front_shadow.reset();
        self.sp_rear_shadow.reset();
        self.sp_rear_notch.reset();
        self.sp_side_shadow.reset();
        self.sp_lfe_lp.reset();
        self.sp_height_eq.reset();
        self.sp_room_lp.reset();
        self.sp_center_pres.reset();
        self.sp_sub_lp_l = 0.0;
        self.sp_sub_lp_r = 0.0;
        self.side_sub_lp = 0.0;
        self.space_delay_l.fill(0.0);
        self.space_delay_r.fill(0.0);
        self.space_idx = 0;
        self.space_lp_l = 0.0;
        self.space_lp_r = 0.0;
        self.cross_delay_l.fill(0.0);
        self.cross_delay_r.fill(0.0);
        self.cross_idx = 0;
        self.cross_lp_l = 0.0;
        self.cross_lp_r = 0.0;
        self.tube_dc_l = 0.0;
        self.tube_dc_r = 0.0;
        self.look_l.fill(0.0);
        self.look_r.fill(0.0);
        self.look_pk.fill(0.0);
        self.look_idx = 0;
        self.prev_in_l = [0.0; 3];
        self.prev_in_r = [0.0; 3];
        self.bass_env = 0.0;
        self.bass_hold_left = 0;
        self.de_ess_env = 0.0;
        self.dyn_vol_rms_sq = 1e-6;
        self.dyn_vol_gain_db = 0.0;
        self.lim_gain = 1.0;
        self.snap_smoothing_and_coeffs();
    }

    pub fn update_params(&mut self, params: DspParams) {
        self.params = params.sanitized();
    }

    pub fn snap_smoothing_and_coeffs(&mut self) {
        let p = self.params;
        let preamp_total = (p.preamp_db as f64) + p.computed_headroom_trim_db();
        self.cur_preamp_lin = 10.0_f64.powf(preamp_total / 20.0);
        self.smoothed_bass_ctrl_db = if p.dynamic_bass_enabled {
            p.dynamic_bass_db as f64
        } else {
            0.0
        };
        self.cur_bass_gain_db = self.smoothed_bass_ctrl_db;
        self.cur_width = p.stereo_width as f64;
        self.cur_balance_l = if p.channel_balance > 0.0 {
            1.0 - p.channel_balance as f64 * 0.85
        } else {
            1.0
        };
        self.cur_balance_r = if p.channel_balance < 0.0 {
            1.0 + p.channel_balance as f64 * 0.85
        } else {
            1.0
        };
        self.refresh_filter_coeffs();
    }

    fn refresh_filter_coeffs(&mut self) {
        let sr = self.sample_rate;
        let p = self.params;
        self.subsonic.coeffs = if p.subsonic_hpf_hz > 1.0 {
            BiquadCoeffs::highpass(sr, p.subsonic_hpf_hz as f64, std::f64::consts::FRAC_1_SQRT_2)
        } else {
            BiquadCoeffs::identity()
        };
        // Steep 24 dB/oct Linkwitz-Riley subsonic excursion block when guarding laptop/compact drivers (> 70 Hz)
        self.subsonic_stage2.coeffs = if p.membrane_guard && p.subsonic_hpf_hz > 70.0 {
            BiquadCoeffs::highpass(sr, p.subsonic_hpf_hz as f64, std::f64::consts::FRAC_1_SQRT_2)
        } else {
            BiquadCoeffs::identity()
        };
        self.xover1.set_freq(sr, 140.0);
        self.xover2.set_freq(sr, 650.0);
        self.xover3.set_freq(sr, 3600.0);
        let ap_650 = BiquadCoeffs::allpass(sr, 650.0, std::f64::consts::FRAC_1_SQRT_2);
        let ap_3600 = BiquadCoeffs::allpass(sr, 3600.0, std::f64::consts::FRAC_1_SQRT_2);
        self.align_b0_f2.coeffs = ap_650;
        self.align_b0_f3.coeffs = ap_3600;
        self.align_b1_f3.coeffs = ap_3600;
        self.bass_det_filt.coeffs = BiquadCoeffs::lowpass(
            sr,
            (p.dynamic_bass_freq_hz as f64 * 1.25).clamp(55.0, 210.0),
            std::f64::consts::FRAC_1_SQRT_2,
        );
        self.bass_shelf.coeffs = if p.dynamic_bass_enabled && self.cur_bass_gain_db.abs() > 0.01 {
            BiquadCoeffs::lowshelf(sr, p.dynamic_bass_freq_hz as f64, 0.72, self.cur_bass_gain_db)
        } else {
            BiquadCoeffs::identity()
        };
        self.sub_harm_lp.coeffs =
            BiquadCoeffs::lowpass(sr, 58.0, std::f64::consts::FRAC_1_SQRT_2);
        self.sub_harm_bp.coeffs = BiquadCoeffs::bandpass(sr, 86.0, 1.05);

        self.sp_front_shadow.coeffs =
            BiquadCoeffs::lowpass(sr, 6400.0, std::f64::consts::FRAC_1_SQRT_2);
        self.sp_rear_shadow.coeffs =
            BiquadCoeffs::lowpass(sr, 4200.0, std::f64::consts::FRAC_1_SQRT_2);
        self.sp_rear_notch.coeffs = BiquadCoeffs::peaking(sr, 6400.0, 1.6, -3.8);
        self.sp_side_shadow.coeffs =
            BiquadCoeffs::lowpass(sr, 3200.0, std::f64::consts::FRAC_1_SQRT_2);
        self.sp_lfe_c = BiquadCoeffs::lowpass(sr, 115.0, std::f64::consts::FRAC_1_SQRT_2);
        match p.spatial_mode {
            SpatialMode::DtsXHeadphone => {
                self.sp_height_eq.coeffs = BiquadCoeffs::peaking(sr, 5800.0, 1.15, 2.0);
                self.sp_room_lp.coeffs =
                    BiquadCoeffs::lowpass(sr, 5600.0, std::f64::consts::FRAC_1_SQRT_2);
                self.sp_center_c = BiquadCoeffs::peaking(sr, 2100.0, 0.9, 1.2);
            }
            SpatialMode::ThxSpatial => {
                self.sp_height_eq.coeffs = BiquadCoeffs::peaking(sr, 3200.0, 0.85, 1.6);
                self.sp_room_lp.coeffs =
                    BiquadCoeffs::lowpass(sr, 4400.0, std::f64::consts::FRAC_1_SQRT_2);
                self.sp_center_c = BiquadCoeffs::peaking(sr, 1800.0, 0.8, 1.6);
            }
            SpatialMode::DolbyAtmos => {
                // Overhead height elevation cue around 7.8 kHz pinna notch/lift
                self.sp_height_eq.coeffs = BiquadCoeffs::peaking(sr, 7800.0, 1.35, 2.8);
                self.sp_room_lp.coeffs =
                    BiquadCoeffs::lowpass(sr, 7200.0, std::f64::consts::FRAC_1_SQRT_2);
                self.sp_center_c = BiquadCoeffs::peaking(sr, 2400.0, 0.9, 1.5);
            }
            SpatialMode::Off => {
                self.sp_height_eq.coeffs = BiquadCoeffs::identity();
                self.sp_room_lp.coeffs = BiquadCoeffs::identity();
                self.sp_center_c = BiquadCoeffs::identity();
            }
        }
        if self.sp_last_mode != p.spatial_mode {
            self.sp_last_mode = p.spatial_mode;
            self.sp_room_l.reset();
            self.sp_room_r.reset();
        }
        if p.clarity_enabled {
            self.mud_cut.coeffs = BiquadCoeffs::peaking(sr, 260.0, 1.1, p.warmth_mud_cut_db as f64);
            self.vocal_pres.coeffs =
                BiquadCoeffs::peaking(sr, 2650.0, 0.85, p.vocal_presence_db as f64);
            self.treble_shelf.coeffs =
                BiquadCoeffs::highshelf(sr, p.treble_freq_hz as f64, 0.71, p.clear_treble_db as f64);
            self.air_shelf.coeffs =
                BiquadCoeffs::highshelf(sr, 13500.0, 0.75, p.air_shimmer_db as f64);
            self.de_ess_det_filt.coeffs = BiquadCoeffs::bandpass(sr, 7200.0, 2.8);
            self.de_ess_cut_filt.coeffs = if p.de_ess_amount > 0.01 && self.cur_de_ess_gr_db < -0.05 {
                BiquadCoeffs::peaking(sr, 7200.0, 2.8, self.cur_de_ess_gr_db)
            } else {
                BiquadCoeffs::identity()
            };
        } else {
            self.mud_cut.coeffs = BiquadCoeffs::identity();
            self.vocal_pres.coeffs = BiquadCoeffs::identity();
            self.treble_shelf.coeffs = BiquadCoeffs::identity();
            self.air_shelf.coeffs = BiquadCoeffs::identity();
            self.de_ess_cut_filt.coeffs = BiquadCoeffs::identity();
        }
        for (i, &freq) in EQ_BAND_FREQS.iter().enumerate() {
            let g = p.eq_bands_db[i] as f64;
            self.eq_bands[i].coeffs = if g.abs() > 0.01 {
                BiquadCoeffs::peaking(sr, freq as f64, 1.41, g)
            } else {
                BiquadCoeffs::identity()
            };
        }
    }

    pub fn telemetry(&self) -> DspLiveTelemetry {
        self.last_telemetry
    }

    #[inline(always)]
    fn lin_to_db(v: f64) -> f32 {
        if v <= 1e-5 {
            -96.0
        } else {
            (20.0 * v.log10()).clamp(-96.0, 12.0) as f32
        }
    }

    #[inline(always)]
    fn spatial_room_profile(&self, mode: SpatialMode) -> ([usize; 3], f64, f64, f64) {
        let sr = self.sample_rate;
        let ms = |t_ms: f64| ((t_ms * 0.001 * sr).round() as usize).clamp(8, self.sp_room_l.buf.len() - 1);
        match mode {
            // Precision DTS:X: fast tight out-of-head taps, crisp positional separation
            SpatialMode::DtsXHeadphone => ([ms(6.8), ms(11.4), ms(16.9)], 0.13, 0.24, 1.18),
            // THX Spatial: expansive wide cinema dome & rich ambient body
            SpatialMode::ThxSpatial => ([ms(11.2), ms(18.6), ms(26.4)], 0.20, 0.30, 1.24),
            // Dolby Atmos: elevated ceiling reflections + spacious height envelope
            SpatialMode::DolbyAtmos => ([ms(14.1), ms(22.8), ms(32.5)], 0.23, 0.32, 1.28),
            SpatialMode::Off => ([ms(8.0), ms(12.0), ms(16.0)], 0.0, 0.0, 1.0),
        }
    }

    #[inline(always)]
    fn spatialize_8ch_sample(&mut self, ch: [f64; 8], ch_count: usize, mode: SpatialMode, intensity: f64) -> (f64, f64) {
        let fl = ch[0];
        let fr = ch[1];
        let fc = if ch_count >= 6 { ch[2] } else { 0.0 };
        let lfe = if ch_count >= 6 { ch[3] } else { 0.0 };
        let rl = if ch_count >= 6 { ch[4] } else { 0.0 };
        let rr = if ch_count >= 6 { ch[5] } else { 0.0 };
        let sl = if ch_count >= 8 { ch[6] } else { 0.0 };
        let sr_ch = if ch_count >= 8 { ch[7] } else { 0.0 };

        if mode == SpatialMode::Off {
            // Clean ITU/SMPTE stereo folddown + dedicated LFE weight
            let c_mix = 0.707 * fc + 0.62 * lfe;
            let surr_l = 0.707 * rl + 0.707 * sl;
            let surr_r = 0.707 * rr + 0.707 * sr_ch;
            return (fl + c_mix + surr_l, fr + c_mix + surr_r);
        }

        let eff_int = intensity.clamp(0.0, 1.0);
        let (taps, room_mix, contra_bleed, surr_presence) = self.spatial_room_profile(mode);

        // Push direct signals into ITD delay lines & filter contralateral head shadows
        self.sp_ch_delay[0].push(fl);
        self.sp_ch_delay[1].push(fr);
        self.sp_ch_delay[4].push(rl);
        self.sp_ch_delay[5].push(rr);
        self.sp_ch_delay[6].push(sl);
        self.sp_ch_delay[7].push(sr_ch);

        let fl_d = self.sp_ch_delay[0].read(self.sp_itd_front);
        let fr_d = self.sp_ch_delay[1].read(self.sp_itd_front);
        let rl_d = self.sp_ch_delay[4].read(self.sp_itd_rear);
        let rr_d = self.sp_ch_delay[5].read(self.sp_itd_rear);
        let sl_d = self.sp_ch_delay[6].read(self.sp_itd_side);
        let sr_d = self.sp_ch_delay[7].read(self.sp_itd_side);

        let (f_sh_l, f_sh_r) = self.sp_front_shadow.process(fl_d, fr_d);
        let (r_notch_l, r_notch_r) = self.sp_rear_notch.process(rl, rr);
        let (r_sh_l, r_sh_r) = self.sp_rear_shadow.process(rl_d, rr_d);
        let (s_sh_l, s_sh_r) = self.sp_side_shadow.process(sl_d, sr_d);

        let lfe_sub = self.sp_lfe_lp.process(lfe, &self.sp_lfe_c);
        let fc_focused = self.sp_center_pres.process(fc, &self.sp_center_c);
        let c_mix = 0.72 * fc_focused + 0.74 * lfe_sub;

        let front_cross = (0.14 + 0.10 * contra_bleed) * eff_int;
        let rear_gain = (0.76 + 0.22 * eff_int) * surr_presence;
        let side_gain = (0.82 + 0.24 * eff_int) * surr_presence;
        let rear_cross = 0.28 * eff_int;
        let side_cross = 0.16 * eff_int;

        let direct_l = fl
            + front_cross * f_sh_r
            + c_mix
            + rear_gain * (0.86 * r_notch_l + rear_cross * r_sh_r)
            + side_gain * (0.94 * sl + side_cross * s_sh_r);
        let direct_r = fr
            + front_cross * f_sh_l
            + c_mix
            + rear_gain * (0.86 * r_notch_r + rear_cross * r_sh_l)
            + side_gain * (0.94 * sr_ch + side_cross * s_sh_l);

        // Decorrelated early reflections + height cue tank
        let amb_in_l = 0.35 * fl + 0.45 * fc + 0.75 * rl + 0.85 * sl;
        let amb_in_r = 0.35 * fr + 0.45 * fc + 0.75 * rr + 0.85 * sr_ch;
        let (h_l, h_r) = self.sp_height_eq.process(amb_in_l, amb_in_r);
        let (f_room_l, f_room_r) = self.sp_room_lp.process(h_l, h_r);
        self.sp_room_l.push(f_room_l);
        self.sp_room_r.push(f_room_r);

        let tap_l = 0.48 * self.sp_room_l.read(taps[0])
            + 0.34 * self.sp_room_r.read(taps[1])
            - 0.22 * self.sp_room_l.read(taps[2]);
        let tap_r = 0.48 * self.sp_room_r.read(taps[0])
            + 0.34 * self.sp_room_l.read(taps[1])
            - 0.22 * self.sp_room_r.read(taps[2]);

        let rm = room_mix * eff_int;
        (direct_l + rm * tap_l, direct_r + rm * tap_r)
    }

    #[inline(always)]
    fn spatialize_stereo_sample(&mut self, xl: f64, xr: f64, mode: SpatialMode, intensity: f64) -> (f64, f64) {
        let lp_a = 1.0 - (-2.0 * std::f64::consts::PI * 150.0 / self.sample_rate).exp();
        self.sp_sub_lp_l += (xl - self.sp_sub_lp_l) * lp_a;
        self.sp_sub_lp_r += (xr - self.sp_sub_lp_r) * lp_a;
        let hi_l = xl - self.sp_sub_lp_l;
        let hi_r = xr - self.sp_sub_lp_r;
        let mid_hi = 0.5 * (hi_l + hi_r);
        let side_hi = 0.5 * (hi_l - hi_r);
        let eff_int = intensity.clamp(0.0, 1.0);
        let s_inj = 0.48 * eff_int;
        let synth = [
            xl,
            xr,
            0.30 * mid_hi * eff_int,
            0.0,
            s_inj * side_hi,
            -s_inj * side_hi,
            0.65 * s_inj * side_hi,
            -0.65 * s_inj * side_hi,
        ];
        self.spatialize_8ch_sample(synth, 8, mode, eff_int)
    }

    /// Processes stereo audio buffers in-place with zero heap allocation and zero non-finite leakage.
    pub fn process_block(&mut self, left: &mut [f32], right: &mut [f32]) {
        let len = left.len().min(right.len());
        if len == 0 {
            return;
        }
        let p = self.params;
        if p.enabled && p.spatial_mode != SpatialMode::Off {
            let eff_int = p.spatial_intensity as f64;
            let sp_mode = p.spatial_mode;
            for i in 0..len {
                let raw_l = if left[i].is_finite() { left[i] as f64 } else { 0.0 };
                let raw_r = if right[i].is_finite() { right[i] as f64 } else { 0.0 };
                let (sl, sr) = self.spatialize_stereo_sample(raw_l, raw_r, sp_mode, eff_int);
                left[i] = sl as f32;
                right[i] = sr as f32;
            }
        }
        self.process_stereo_core(left, right);
    }

    /// Spatializes 2.0 / 5.1 / 7.1 surround inputs into binaural stereo headphones (`out_l`, `out_r`),
    /// then runs the complete audiophile sub-bass, EQ, excursion guard, and true-peak limiter chain.
    pub fn process_surround_block(
        &mut self,
        inputs: [&[f32]; 8],
        channel_count: usize,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) {
        let mut len = out_l.len().min(out_r.len());
        let active_ch = channel_count.clamp(2, 8);
        for ch in &inputs[..active_ch] {
            len = len.min(ch.len());
        }
        if len == 0 {
            return;
        }
        let p = self.params;
        if active_ch == 2 {
            out_l[..len].copy_from_slice(&inputs[0][..len]);
            out_r[..len].copy_from_slice(&inputs[1][..len]);
            self.process_block(&mut out_l[..len], &mut out_r[..len]);
            return;
        }
        let eff_int = p.spatial_intensity as f64;
        let sp_mode = if p.enabled { p.spatial_mode } else { SpatialMode::Off };
        for i in 0..len {
            let mut ch = [0.0_f64; 8];
            for k in 0..active_ch {
                let v = inputs[k][i];
                ch[k] = if v.is_finite() { v as f64 } else { 0.0 };
            }
            let (bl, br) = self.spatialize_8ch_sample(ch, active_ch, sp_mode, eff_int);
            out_l[i] = bl as f32;
            out_r[i] = br as f32;
        }
        self.process_stereo_core(&mut out_l[..len], &mut out_r[..len]);
    }

    fn process_stereo_core(&mut self, left: &mut [f32], right: &mut [f32]) {
        let len = left.len().min(right.len());
        if len == 0 {
            return;
        }
        let p = self.params;
        if !p.enabled {
            for i in 0..len {
                let xl = if left[i].is_finite() { left[i] } else { 0.0 };
                let xr = if right[i].is_finite() { right[i] } else { 0.0 };
                let pk_l = (xl as f64).abs();
                let pk_r = (xr as f64).abs();
                self.meter_in_peak_l = self.meter_in_peak_l.max(pk_l);
                self.meter_in_peak_r = self.meter_in_peak_r.max(pk_r);
                self.meter_out_peak_l = self.meter_out_peak_l.max(pk_l);
                self.meter_out_peak_r = self.meter_out_peak_r.max(pk_r);
                left[i] = xl;
                right[i] = xr;
            }
            self.total_frames += len as u64;
            self.update_telemetry_snapshot();
            return;
        }

        let sr = self.sample_rate;
        let smooth_alpha = 1.0 - (-1.0 / (0.004 * sr)).exp();
        let target_preamp = 10.0_f64.powf(((p.preamp_db as f64) + p.computed_headroom_trim_db()) / 20.0);
        let target_width = p.stereo_width as f64;
        let target_bal_l = if p.channel_balance > 0.0 {
            1.0 - p.channel_balance as f64 * 0.85
        } else {
            1.0
        };
        let target_bal_r = if p.channel_balance < 0.0 {
            1.0 + p.channel_balance as f64 * 0.85
        } else {
            1.0
        };

        let bass_atk = 1.0 - (-1.0 / (0.004 * sr)).exp();
        let bass_rel = 1.0 - (-1.0 / (0.110 * sr)).exp();
        let ess_atk = 1.0 - (-1.0 / (0.0015 * sr)).exp();
        let ess_rel = 1.0 - (-1.0 / (0.035 * sr)).exp();
        let rms_alpha = 1.0 - (-1.0 / (0.300 * sr)).exp();
        let band_rms_alpha = 1.0 - (-1.0 / (0.280 * sr)).exp();
        let pwr_rel = 1.0 - (-1.0 / (0.550 * sr)).exp();
        let pwr_atk = 1.0 - (-1.0 / (0.025 * sr)).exp();
        let pwr_idle = 1.0 - (-1.0 / (0.750 * sr)).exp();
        let band_pk_rel = 1.0 - (-1.0 / (0.140 * sr)).exp();
        let band_gain_atk = 1.0 - (-1.0 / (0.0025 * sr)).exp();
        let band_gain_rel = 1.0 - (-1.0 / (0.120 * sr)).exp();
        let vol_atk = 1.0 - (-1.0 / (0.045 * sr)).exp();
        let vol_rel = 1.0 - (-1.0 / (0.480 * sr)).exp();
        let lim_rel_alpha = 1.0 - (-1.0 / ((p.limiter_release_ms as f64 * 0.001) * sr)).exp();
        let lim_atk_alpha = 1.0 - (-4.8 / (self.look_len as f64)).exp();

        let eff_ceil_db = p.effective_ceiling_db() as f64;
        let ceiling_lin = 10.0_f64.powf(eff_ceil_db / 20.0).clamp(0.12, 0.992);
        let spl_offset_db = (eff_ceil_db - (-0.3)).min(0.0);
        let target_anchor_db = (p.dynamic_volume_target_lufs as f64) + spl_offset_db;
        let max_power_ratio = if p.spl_cap_db == 75 {
            1.18
        } else if p.spl_cap_db == 85 {
            1.40
        } else {
            (p.power_utilization_pct as f64 / 100.0).clamp(1.0, 2.0)
        };
        let mut boost_headroom_db = 0.0_f64;
        if p.clarity_enabled {
            boost_headroom_db = boost_headroom_db
                .max(
                    p.clear_treble_db.max(0.0) as f64 * 0.45
                        + p.air_shimmer_db.max(0.0) as f64 * 0.30,
                )
                .max(p.vocal_presence_db.max(0.0) as f64 * 0.40);
        }
        if p.dynamic_bass_enabled {
            boost_headroom_db = boost_headroom_db.max(p.dynamic_bass_db.max(0.0) as f64 * 0.35);
        }
        let max_pos_eq = p.eq_bands_db.iter().copied().fold(0.0_f32, f32::max).max(0.0) as f64;
        let boost_reserve_lin =
            10.0_f64.powf(((boost_headroom_db + max_pos_eq * 0.35).clamp(0.0, 6.0)) / 20.0);
        let tube_dc_alpha = 1.0 - (-2.0 * std::f64::consts::PI * 18.0 / sr).exp();
        let side_lp_alpha = 1.0 - (-2.0 * std::f64::consts::PI * 120.0 / sr).exp();
        let space_hp_alpha = 1.0 - (-2.0 * std::f64::consts::PI * 650.0 / sr).exp();
        let cross_mix = (p.crossfeed_amount as f64) * 0.36;
        let cross_norm = 1.0 / (1.0 + cross_mix);

        self.min_lim_gain_block = 1.0;
        self.min_band_gr_block_db = [0.0; 4];
        self.membrane_load_block = 0.0;
        let mut block_saved_peak = false;

        for i in 0..len {
            let raw_l = if left[i].is_finite() { left[i] as f64 } else { 0.0 };
            let raw_r = if right[i].is_finite() { right[i] as f64 } else { 0.0 };
            self.meter_in_peak_l = self.meter_in_peak_l.max(raw_l.abs());
            self.meter_in_peak_r = self.meter_in_peak_r.max(raw_r.abs());

            // 1. Subsonic Rumble / Membrane Excursion High-Pass
            let (mut l, mut r) = if p.subsonic_hpf_hz > 1.0 {
                let s1 = self.subsonic.process(raw_l, raw_r);
                if p.membrane_guard && p.subsonic_hpf_hz > 70.0 {
                    self.subsonic_stage2.process(s1.0, s1.1)
                } else {
                    s1
                }
            } else {
                (raw_l, raw_r)
            };

            // 2. Smooth Preamp + Smart Headroom Power Utilization (100%..200%)
            self.cur_preamp_lin += (target_preamp - self.cur_preamp_lin) * smooth_alpha;
            l *= self.cur_preamp_lin;
            r *= self.cur_preamp_lin;

            let post_pre_pk = l.abs().max(r.abs());
            if post_pre_pk >= self.program_pk_hold {
                self.program_pk_hold = post_pre_pk;
                self.program_hold_left = self.sub_hold_samples;
            } else if self.program_hold_left > 0 {
                self.program_hold_left -= 1;
            } else {
                self.program_pk_hold += (post_pre_pk - self.program_pk_hold) * pwr_rel;
            }

            let inst_sq_in = 0.5 * (l * l + r * r);
            self.dyn_vol_rms_sq += (inst_sq_in - self.dyn_vol_rms_sq) * rms_alpha;
            let prog_rms_db = if self.dyn_vol_rms_sq > 1e-10 {
                10.0 * self.dyn_vol_rms_sq.log10()
            } else {
                -96.0
            };

            // Noise-floor gated dynamic power utilization: expands up to 200% when headroom exists,
            // while reserving headroom for positive EQ/bass/treble boosts so loud tracks never squash into the limiter.
            let wanted_pwr_lin = if max_power_ratio > 1.01 && prog_rms_db > -56.0 {
                ((ceiling_lin * 0.85) / (self.program_pk_hold * boost_reserve_lin).max(0.04))
                    .clamp(1.0, max_power_ratio)
            } else {
                1.0
            };
            let pa = if wanted_pwr_lin < self.cur_power_gain_lin {
                pwr_atk
            } else {
                pwr_idle
            };
            self.cur_power_gain_lin += (wanted_pwr_lin - self.cur_power_gain_lin) * pa;
            l *= self.cur_power_gain_lin;
            r *= self.cur_power_gain_lin;

            // 3. Dynamic Bass Detector (32ms sub-bass peak hold prevents rebass ripple buzz; smoothly tames heavy hits)
            if p.dynamic_bass_enabled {
                let (bl, br) = self.bass_det_filt.process(l, r);
                let b_det = bl.abs().max(br.abs());
                if b_det >= self.bass_env {
                    self.bass_env += (b_det - self.bass_env) * bass_atk;
                    self.bass_hold_left = self.sub_hold_samples;
                } else if self.bass_hold_left > 0 {
                    self.bass_hold_left -= 1;
                } else {
                    self.bass_env += (b_det - self.bass_env) * bass_rel;
                }
                let target_bass_ctrl = p.dynamic_bass_db as f64;
                self.smoothed_bass_ctrl_db += (target_bass_ctrl - self.smoothed_bass_ctrl_db) * smooth_alpha;

                // Program-dependent compression: full sub-bass warmth below -18 dBFS; controls heavy peaks smoothly
                let env_db = if self.bass_env > 1e-5 {
                    20.0 * self.bass_env.log10()
                } else {
                    -96.0
                };
                let excess = ((env_db + 18.0) / 18.0).clamp(0.0, 1.0);
                let duck_ratio = 1.0 - (p.dynamic_bass_punch as f64) * 0.78 * excess;
                self.cur_bass_gain_db = (self.smoothed_bass_ctrl_db * duck_ratio).clamp(0.0, 14.0);
                (l, r) = self.bass_shelf.process(l, r);

                // Tactile Deep Sub-Bass Sustain + 32 ms Peak-Held Servo Excursion Membrane Guard
                if p.sub_bass_depth > 0.01 {
                    let (sub_l, sub_r) = self.sub_harm_lp.process(l, r);
                    let sub_abs = sub_l.abs().max(sub_r.abs());
                    let exc_atk = 1.0 - (-1.0 / (0.002 * sr)).exp();
                    let exc_rel = 1.0 - (-1.0 / (0.110 * sr)).exp();
                    if sub_abs >= self.sub_excursion_env {
                        self.sub_excursion_env += (sub_abs - self.sub_excursion_env) * exc_atk;
                        self.sub_excursion_hold_left = self.sub_hold_samples;
                    } else if self.sub_excursion_hold_left > 0 {
                        self.sub_excursion_hold_left -= 1;
                    } else {
                        self.sub_excursion_env += (sub_abs - self.sub_excursion_env) * exc_rel;
                    }

                    let safe_xmax = if !p.membrane_guard {
                        1.35
                    } else if p.subsonic_hpf_hz > 70.0 {
                        0.18
                    } else {
                        ceiling_lin * 0.80
                    };
                    let target_duck = if self.sub_excursion_env > safe_xmax {
                        (safe_xmax / self.sub_excursion_env).clamp(0.24, 1.0)
                    } else {
                        1.0
                    };
                    let duck_coef = if target_duck < self.sub_excursion_duck { exc_atk } else { exc_rel };
                    self.sub_excursion_duck += (target_duck - self.sub_excursion_duck) * duck_coef;

                    let depth = p.sub_bass_depth as f64;
                    // Linear tactile sub-bass weight preserves audiophile purity (< -55 dB THD) on full-range headphones,
                    // while servo ducking gently reins in over-excursion near mechanical Xmax.
                    let sustain_gain = 0.34 * depth * self.sub_excursion_duck;
                    l += sub_l * sustain_gain;
                    r += sub_r * sustain_gain;
                    if p.subsonic_hpf_hz > 58.0 {
                        // Small speakers that roll off <60 Hz get psychoacoustic 2nd/3rd octave punch (62..118 Hz).
                        let sub_m = 0.5 * (sub_l + sub_r);
                        let drv = (sub_m * (1.6 + 1.4 * depth)).tanh();
                        let warm2 = (sub_m * sub_m).min(0.65) - 0.5 * sub_abs * sub_abs;
                        let raw_harm = 0.38 * drv + 0.24 * warm2;
                        let (hl, hr) = self.sub_harm_bp.process(raw_harm, raw_harm);
                        let harm_gain = 0.32 * depth;
                        l += hl * harm_gain;
                        r += hr * harm_gain;
                    }
                    if p.membrane_guard && self.sub_excursion_duck < 0.995 {
                        let excess_sub = (1.0 - self.sub_excursion_duck) * 0.70;
                        l -= sub_l * excess_sub;
                        r -= sub_r * excess_sub;
                    }
                }
            } else {
                self.cur_bass_gain_db = 0.0;
            }

            // 4. Parametric Tone & Clear Treble
            if p.clarity_enabled {
                (l, r) = self.mud_cut.process(l, r);
                (l, r) = self.vocal_pres.process(l, r);
                (l, r) = self.treble_shelf.process(l, r);
                (l, r) = self.air_shelf.process(l, r);
            }

            // 5. 10-Band Audiophile Parametric EQ
            for band in &mut self.eq_bands {
                (l, r) = band.process(l, r);
            }

            // 6. Surgical Dynamic De-Sibilance Guard (only catches extreme >7.2 kHz harsh vocal spikes above -10.5 dBFS; leaves crisp air untouched)
            if p.clarity_enabled && p.de_ess_amount > 0.01 {
                let (sl, sr_sib) = self.de_ess_det_filt.process(l, r);
                let sib_det = sl.abs().max(sr_sib.abs());
                let sa = if sib_det > self.de_ess_env { ess_atk } else { ess_rel };
                self.de_ess_env += (sib_det - self.de_ess_env) * sa;
                let sib_db = if self.de_ess_env > 1e-5 {
                    20.0 * self.de_ess_env.log10()
                } else {
                    -96.0
                };
                let over = (sib_db + 10.5).max(0.0);
                let target_gr = -(over * 0.42 * (p.de_ess_amount as f64)).clamp(0.0, 4.5);
                self.cur_de_ess_gr_db += (target_gr - self.cur_de_ess_gr_db) * ess_atk;
                if self.cur_de_ess_gr_db < -0.05 {
                    (l, r) = self.de_ess_cut_filt.process(l, r);
                }
            } else {
                self.cur_de_ess_gr_db = 0.0;
            }

            // Refresh filter coefficients smoothly every 16 samples (~0.33 ms @ 48 kHz)
            self.samples_since_coeff_update += 1;
            if self.samples_since_coeff_update >= 16 {
                self.samples_since_coeff_update = 0;
                self.refresh_filter_coeffs();
            }

            // 7. Phase-Linear Mono-Anchored Wide Holographic 3D Soundstage (0.5x..2.2x), Balance & Crossfeed
            self.cur_width += (target_width - self.cur_width) * smooth_alpha;
            self.cur_balance_l += (target_bal_l - self.cur_balance_l) * smooth_alpha;
            self.cur_balance_r += (target_bal_r - self.cur_balance_r) * smooth_alpha;

            if (self.cur_width - 1.0).abs() > 0.002 {
                let mid = 0.5 * (l + r);
                let side_raw = 0.5 * (l - r);
                self.side_sub_lp += (side_raw - self.side_sub_lp) * side_lp_alpha;
                let side_lo = self.side_sub_lp;
                let side_hi = side_raw - side_lo;
                // Keep sub-bass (<120 Hz) tightly centered while widening upper harmonics cleanly up to 2.20x.
                let lo_width = if self.cur_width < 1.0 {
                    self.cur_width
                } else {
                    1.0 + (self.cur_width - 1.0).min(0.25) * 0.20
                };
                let mut side_out = side_lo * lo_width + side_hi * self.cur_width;

                // Bloom early-reflection air strictly on stereo `side_hi` so centered vocals/presence suffer zero comb filtering.
                if self.cur_width > 1.10 {
                    let slen = self.space_delay_r.len();
                    let r_idx = (self.space_idx + slen - self.space_delay_samples) % slen;
                    let sd_s = self.space_delay_r[r_idx];
                    self.space_delay_r[self.space_idx] = side_hi;
                    self.space_idx = (self.space_idx + 1) % slen;

                    self.space_lp_l += (sd_s - self.space_lp_l) * space_hp_alpha;
                    let side_air = sd_s - self.space_lp_l;
                    let depth = (self.cur_width - 1.10).clamp(0.0, 1.10) * 0.18;
                    side_out += depth * side_air;
                }
                l = mid + side_out;
                r = mid - side_out;
            }
            l *= self.cur_balance_l;
            r *= self.cur_balance_r;

            if cross_mix > 0.002 {
                let dlen = self.cross_delay_l.len();
                let read_idx = (self.cross_idx + dlen - self.cross_delay_samples) % dlen;
                let dl = self.cross_delay_l[read_idx];
                let dr = self.cross_delay_r[read_idx];
                self.cross_delay_l[self.cross_idx] = l;
                self.cross_delay_r[self.cross_idx] = r;
                self.cross_idx = (self.cross_idx + 1) % dlen;

                self.cross_lp_l = (1.0 - self.cross_lp_alpha) * dl + self.cross_lp_alpha * self.cross_lp_l;
                self.cross_lp_r = (1.0 - self.cross_lp_alpha) * dr + self.cross_lp_alpha * self.cross_lp_r;
                l = (l + cross_mix * self.cross_lp_r) * cross_norm;
                r = (r + cross_mix * self.cross_lp_l) * cross_norm;
            }

            // 8. Balanced Full-Fidelity 4-Band Spectral Normalizer, Per-Hz Peak Guard & Adaptive Volume
            if p.dynamic_volume_enabled && p.dynamic_volume_amount > 0.01 {
                let rms_db = if self.dyn_vol_rms_sq > 1e-10 {
                    10.0 * self.dyn_vol_rms_sq.log10()
                } else {
                    -96.0
                };
                let max_boost = p.dynamic_volume_max_boost_db as f64;
                // Gentle program leveler: raises quiet dialogue/music smoothly while avoiding harsh Spotify-style gain crushing
                let wanted_gain_db = if rms_db > -56.0 {
                    ((target_anchor_db - rms_db) * (p.dynamic_volume_amount as f64))
                        .clamp(-1.2, max_boost)
                } else {
                    0.0
                };
                let va = if wanted_gain_db < self.dyn_vol_gain_db {
                    vol_atk
                } else {
                    vol_rel
                };
                self.dyn_vol_gain_db += (wanted_gain_db - self.dyn_vol_gain_db) * va;
                let dv_lin = 10.0_f64.powf(self.dyn_vol_gain_db / 20.0);
                l *= dv_lin;
                r *= dv_lin;
            } else {
                self.dyn_vol_gain_db = 0.0;
            }

            if p.normalize_enabled || p.band_peak_guard {
                let (b0_raw, hi1) = self.xover1.split(l, r);
                let (b1_raw, hi2) = self.xover2.split(hi1.0, hi1.1);
                let (b2, b3) = self.xover3.split(hi2.0, hi2.1);
                let b0_a = self.align_b0_f2.process(b0_raw.0, b0_raw.1);
                let b0 = self.align_b0_f3.process(b0_a.0, b0_a.1);
                let b1 = self.align_b1_f3.process(b1_raw.0, b1_raw.1);

                let bands = [b0, b1, b2, b3];
                const BAND_REF_OFFSETS_DB: [f64; 4] = [-5.5, -6.5, -5.5, -6.8];
                let sub_ceil_mult = if p.membrane_guard && p.subsonic_hpf_hz > 90.0 {
                    0.48
                } else if p.membrane_guard {
                    0.86
                } else {
                    0.94
                };
                let band_ceils = [
                    ceiling_lin * sub_ceil_mult,
                    ceiling_lin * 0.94,
                    ceiling_lin * 0.96,
                    ceiling_lin * 0.95,
                ];

                let mut total_sq = 0.0_f64;
                for (k, &(bl, br)) in bands.iter().enumerate() {
                    let sq = 0.5 * (bl * bl + br * br);
                    self.band_rms_sq[k] += (sq - self.band_rms_sq[k]) * band_rms_alpha;
                    total_sq += self.band_rms_sq[k];
                    let pk = bl.abs().max(br.abs());
                    let hold_len = if k == 0 {
                        self.sub_hold_samples
                    } else {
                        self.band_hold_samples
                    };
                    if pk >= self.band_pk_hold[k] {
                        self.band_pk_hold[k] = pk;
                        self.band_hold_left[k] = hold_len;
                    } else if self.band_hold_left[k] > 0 {
                        self.band_hold_left[k] -= 1;
                    } else {
                        self.band_pk_hold[k] += (pk - self.band_pk_hold[k]) * band_pk_rel;
                    }
                    self.band_vis_level[k] = self.band_vis_level[k].max(pk);
                }
                let bands_rms_db = if total_sq > 1e-10 {
                    10.0 * total_sq.log10()
                } else {
                    -96.0
                };
                let norm_str = if p.normalize_enabled && bands_rms_db > -56.0 {
                    p.normalize_strength as f64
                } else {
                    0.0
                };
                let mem_load = (self.band_pk_hold[0] / band_ceils[0].max(0.05) * 100.0).clamp(0.0, 100.0);
                self.membrane_load_block = self.membrane_load_block.max(mem_load);

                let mut sum_l = 0.0_f64;
                let mut sum_r = 0.0_f64;
                for (k, &(bl, br)) in bands.iter().enumerate() {
                    let b_rms_db = if self.band_rms_sq[k] > 1e-10 {
                        10.0 * self.band_rms_sq[k].log10()
                    } else {
                        -96.0
                    };
                    let norm_db = if norm_str > 0.01 && b_rms_db > -64.0 {
                        let ref_db = (target_anchor_db + BAND_REF_OFFSETS_DB[k]).clamp(-36.0, -8.0);
                        ((ref_db - b_rms_db) * 0.36 * norm_str).clamp(-1.2, 6.0)
                    } else {
                        0.0
                    };
                    let mut target_lin = 10.0_f64.powf(norm_db / 20.0);
                    let mut peak_cut_db = 0.0_f64;
                    if p.band_peak_guard {
                        let projected = self.band_pk_hold[k] * target_lin;
                        if projected > band_ceils[k] {
                            let guard_lin = (band_ceils[k] / projected).clamp(0.18, 1.0);
                            target_lin *= guard_lin;
                            peak_cut_db = (20.0 * guard_lin.log10()).min(0.0);
                        }
                    }
                    let ga = if target_lin < self.band_gain_lin[k] {
                        band_gain_atk
                    } else {
                        band_gain_rel
                    };
                    self.band_gain_lin[k] += (target_lin - self.band_gain_lin[k]) * ga;
                    let net_db = peak_cut_db.min(20.0 * self.band_gain_lin[k].max(1e-4).log10());
                    if peak_cut_db < -0.05 {
                        self.min_band_gr_block_db[k] = self.min_band_gr_block_db[k].min(net_db);
                    }
                    sum_l += bl * self.band_gain_lin[k];
                    sum_r += br * self.band_gain_lin[k];
                }
                l = sum_l;
                r = sum_r;
            } else {
                self.band_gain_lin = [1.0; 4];
            }

            // Subtle Analog Harmonic Warmth runs post-band-guard so heavy sub excursions never hit hard clamp
            if p.tube_warmth > 0.01 {
                let w = p.tube_warmth as f64;
                let sat = |x: f64, dc_state: &mut f64| -> f64 {
                    let xc = x.clamp(-1.5, 1.5);
                    let shaped = xc + w * 0.12 * xc * xc - w * 0.045 * xc * xc * xc;
                    *dc_state += (shaped - *dc_state) * tube_dc_alpha;
                    x * (1.0 - w * 0.35) + (shaped - *dc_state) * (w * 0.35)
                };
                l = sat(l, &mut self.tube_dc_l);
                r = sat(r, &mut self.tube_dc_r);
            }

            // 9. 5 ms Lookahead True-Peak Brickwall Limiter (100% linear below ceiling; overshoot guard only)
            let (out_l, out_r) = if p.limiter_enabled {
                // True-peak 4-point cubic inter-sample midpoint detector
                let mid_l = (-self.prev_in_l[0] + 9.0 * self.prev_in_l[1] + 9.0 * self.prev_in_l[2] - l) / 16.0;
                let mid_r = (-self.prev_in_r[0] + 9.0 * self.prev_in_r[1] + 9.0 * self.prev_in_r[2] - r) / 16.0;
                self.prev_in_l = [self.prev_in_l[1], self.prev_in_l[2], l];
                self.prev_in_r = [self.prev_in_r[1], self.prev_in_r[2], r];

                let tp = l.abs().max(r.abs()).max(mid_l.abs()).max(mid_r.abs());
                let delayed_l = self.look_l[self.look_idx];
                let delayed_r = self.look_r[self.look_idx];
                self.look_l[self.look_idx] = l;
                self.look_r[self.look_idx] = r;
                self.look_pk[self.look_idx] = tp;
                self.look_idx = (self.look_idx + 1) % self.look_len;

                let mut win_max = 0.0_f64;
                for &pk in &self.look_pk {
                    if pk > win_max {
                        win_max = pk;
                    }
                }
                let needed_gain = if win_max > ceiling_lin {
                    (ceiling_lin / win_max).clamp(0.05, 1.0)
                } else {
                    1.0
                };
                if needed_gain < self.lim_gain {
                    self.lim_gain += (needed_gain - self.lim_gain) * lim_atk_alpha;
                } else {
                    self.lim_gain += (needed_gain - self.lim_gain) * lim_rel_alpha;
                }
                self.min_lim_gain_block = self.min_lim_gain_block.min(self.lim_gain);

                let mut ol = delayed_l * self.lim_gain;
                let mut or_v = delayed_r * self.lim_gain;
                if p.soft_clip_enabled && (ol.abs() > ceiling_lin * 0.992 || or_v.abs() > ceiling_lin * 0.992) {
                    let knee = ceiling_lin * 0.992;
                    let span = (ceiling_lin - knee).max(0.004);
                    let guard = |x: f64| -> f64 {
                        let ax = x.abs();
                        if ax <= knee {
                            x
                        } else {
                            let excess = ax - knee;
                            let shaped = knee + span * (excess / (span + excess));
                            shaped.min(ceiling_lin).copysign(x)
                        }
                    };
                    ol = guard(ol);
                    or_v = guard(or_v);
                    block_saved_peak = true;
                } else if ol.abs() > ceiling_lin || or_v.abs() > ceiling_lin {
                    block_saved_peak = true;
                    ol = ol.clamp(-ceiling_lin, ceiling_lin);
                    or_v = or_v.clamp(-ceiling_lin, ceiling_lin);
                } else if self.lim_gain < 0.992 && tp >= ceiling_lin {
                    block_saved_peak = true;
                }
                (ol, or_v)
            } else {
                self.lim_gain = 1.0;
                (l, r)
            };

            let fl = out_l as f32;
            let fr = out_r as f32;
            self.meter_out_peak_l = self.meter_out_peak_l.max(out_l.abs());
            self.meter_out_peak_r = self.meter_out_peak_r.max(out_r.abs());
            left[i] = if fl.is_finite() { fl } else { 0.0 };
            right[i] = if fr.is_finite() { fr } else { 0.0 };
        }

        if block_saved_peak {
            self.clipped_peaks_saved = self.clipped_peaks_saved.saturating_add(1);
        }
        self.total_frames += len as u64;
        self.update_telemetry_snapshot();
    }

    fn update_telemetry_snapshot(&mut self) {
        self.last_telemetry = DspLiveTelemetry {
            seq: self.last_telemetry.seq.saturating_add(1),
            sample_rate_hz: self.sample_rate as u32,
            active_frames: self.total_frames,
            in_peak_l_db: Self::lin_to_db(self.meter_in_peak_l),
            in_peak_r_db: Self::lin_to_db(self.meter_in_peak_r),
            out_peak_l_db: Self::lin_to_db(self.meter_out_peak_l),
            out_peak_r_db: Self::lin_to_db(self.meter_out_peak_r),
            limiter_gr_db: Self::lin_to_db(self.min_lim_gain_block).min(0.0),
            dyn_bass_active_db: self.cur_bass_gain_db as f32,
            dyn_vol_gain_db: self.dyn_vol_gain_db as f32,
            de_ess_gr_db: self.cur_de_ess_gr_db as f32,
            clipped_peaks_saved: self.clipped_peaks_saved,
            active_power_pct: (self.cur_power_gain_lin * 100.0).clamp(100.0, 200.0) as f32,
            band_gr_db: [
                self.min_band_gr_block_db[0] as f32,
                self.min_band_gr_block_db[1] as f32,
                self.min_band_gr_block_db[2] as f32,
                self.min_band_gr_block_db[3] as f32,
            ],
            band_level_db: [
                Self::lin_to_db(self.band_vis_level[0]),
                Self::lin_to_db(self.band_vis_level[1]),
                Self::lin_to_db(self.band_vis_level[2]),
                Self::lin_to_db(self.band_vis_level[3]),
            ],
            membrane_load_pct: self.membrane_load_block.clamp(0.0, 100.0) as f32,
        };
        // Decay visual peak & band meter bars snappily across telemetry snapshots
        self.meter_in_peak_l *= 0.72;
        self.meter_in_peak_r *= 0.72;
        self.meter_out_peak_l *= 0.72;
        self.meter_out_peak_r *= 0.72;
        for b in &mut self.band_vis_level {
            *b *= 0.72;
        }
    }
}
