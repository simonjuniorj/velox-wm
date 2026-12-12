pub mod devices;
pub mod engine;
pub mod ladspa;
pub mod params;
pub mod shm;

pub use devices::{
    AcousticDeviceProfile, BRAND_FILTER_TABS, DEVICE_PROFILES, DeviceCategory,
    auto_detect_device_profile, profile_by_id, search_device_profiles,
};
pub use engine::AudiophileEngine;
pub use ladspa::ladspa_descriptor;
pub use params::{
    DspParams, DspPreset, EQ_BAND_FREQS, EQ_BAND_LABELS, SpatialChannelsMode, SpatialMode,
};
pub use shm::{DspLiveTelemetry, ShmMapping, VeloxDspShm, default_shm_path};

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;
    use std::ffi::c_void;

    #[test]
    fn brickwall_lookahead_limiter_prevents_distortion_on_hot_transients() {
        let sr = 48000;
        let mut engine = AudiophileEngine::new(sr);
        let mut params = DspPreset::DeepDynamicBass.params();
        params.preamp_db = 6.0;
        params.auto_headroom = false;
        params.limiter_enabled = true;
        params.limiter_ceiling_db = -0.3;
        engine.update_params(params);

        // Drive an extreme +10 dB sine + sudden transient spike
        let n = 4800;
        let mut l: Vec<f32> = (0..n)
            .map(|i| {
                let base = 2.4 * (2.0 * PI * 60.0 * i as f32 / sr as f32).sin();
                if i == 1500 { 4.5 } else { base }
            })
            .collect();
        let mut r = l.clone();
        engine.process_block(&mut l, &mut r);

        let ceil = 10.0_f32.powf(-0.3 / 20.0);
        let max_out = l
            .iter()
            .chain(r.iter())
            .fold(0.0_f32, |m, &s| m.max(s.abs()));
        assert!(
            max_out <= ceil + 1e-4,
            "lookahead limiter exceeded ceiling ({max_out} > {ceil})"
        );
        assert!(engine.telemetry().limiter_gr_db < -2.0);
        assert!(engine.telemetry().clipped_peaks_saved > 0);
    }

    #[test]
    fn clean_loud_music_below_ceiling_has_near_zero_harmonic_distortion() {
        let sr = 48000;
        let mut engine = AudiophileEngine::new(sr);
        let mut params = DspPreset::AudiophileStudio.params();
        params.dynamic_bass_enabled = false;
        params.tube_warmth = 0.0;
        params.limiter_enabled = true;
        params.soft_clip_enabled = true;
        params.limiter_ceiling_db = -0.3;
        engine.update_params(params);
        engine.snap_smoothing_and_coeffs();

        // Feed a hot -0.8 dBFS pure 1 kHz sine wave (would hit old -1.8 dBFS waveshaper!)
        // After steady-state settling, 2nd + 3rd harmonic energy must remain <-75 dBc (<0.02% THD).
        let n = 8192usize;
        let amp = 0.91f32;
        let freq = 1000.0f32;
        let mut l: Vec<f32> = (0..n)
            .map(|i| amp * (2.0 * PI * freq * i as f32 / sr as f32).sin())
            .collect();
        let mut r = l.clone();
        engine.process_block(&mut l, &mut r);

        let goertzel_mag = |sig: &[f32], f: f64| -> f64 {
            let m = sig.len() as f64;
            let w = 2.0 * std::f64::consts::PI * f / (sr as f64);
            let mut s_re = 0.0_f64;
            let mut s_im = 0.0_f64;
            for (idx, &x) in sig.iter().enumerate() {
                let win = 0.5 * (1.0 - (2.0 * std::f64::consts::PI * idx as f64 / m).cos());
                let v = (x as f64) * win;
                s_re += v * (w * idx as f64).cos();
                s_im -= v * (w * idx as f64).sin();
            }
            (s_re * s_re + s_im * s_im).sqrt()
        };
        let tail = &l[n / 2..];
        let f1 = goertzel_mag(tail, 1000.0);
        let f2 = goertzel_mag(tail, 2000.0);
        let f3 = goertzel_mag(tail, 3000.0);
        let thd_db = 20.0 * ((f2 + f3) / f1.max(1e-12)).log10();
        assert!(
            thd_db < -70.0,
            "expected linear clean output for -0.8 dBFS sine (THD < -70 dBc), got {thd_db:.1} dBc"
        );
    }

    #[test]
    fn dynamic_bass_boosts_quiet_lows_and_ducks_heavy_bass_peaks() {
        let sr = 48000;
        let mut quiet_eng = AudiophileEngine::new(sr);
        let mut params = DspPreset::DeepDynamicBass.params();
        params.preamp_db = 0.0;
        params.auto_headroom = false;
        params.dynamic_bass_db = 9.0;
        params.dynamic_bass_punch = 0.85;
        params.limiter_enabled = false;
        quiet_eng.update_params(params);

        let mut hot_eng = AudiophileEngine::new(sr);
        hot_eng.update_params(params);

        let n = 12000;
        let mut ql: Vec<f32> = (0..n)
            .map(|i| 0.02 * (2.0 * PI * 60.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut qr = ql.clone();
        quiet_eng.process_block(&mut ql, &mut qr);

        let mut hl: Vec<f32> = (0..n)
            .map(|i| 0.80 * (2.0 * PI * 60.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut hr = hl.clone();
        hot_eng.process_block(&mut hl, &mut hr);

        let quiet_boost = quiet_eng.telemetry().dyn_bass_active_db;
        let hot_boost = hot_eng.telemetry().dyn_bass_active_db;
        assert!(
            quiet_boost > 7.5 && quiet_boost > hot_boost + 2.5,
            "expected dynamic bass boost {quiet_boost} dB (quiet) > {hot_boost} dB (loud)"
        );
    }

    #[test]
    fn clear_treble_boosts_high_frequencies_while_dynamic_volume_levels_quiet_audio() {
        let sr = 48000;
        let mut eng = AudiophileEngine::new(sr);
        let mut params = DspPreset::CrystalCinema.params();
        params.auto_headroom = false;
        params.preamp_db = 0.0;
        params.dynamic_bass_enabled = false;
        params.dynamic_volume_enabled = false;
        params.de_ess_amount = 0.0;
        params.clear_treble_db = 6.0;
        params.eq_bands_db = [0.0; 10];
        eng.update_params(params);

        let n = 4800;
        let mut l: Vec<f32> = (0..n)
            .map(|i| 0.25 * (2.0 * PI * 14000.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut r = l.clone();
        eng.process_block(&mut l, &mut r);
        let tail_rms = (l[n / 2..].iter().map(|s| s * s).sum::<f32>() / (n / 2) as f32).sqrt();
        assert!(tail_rms > 0.36, "expected boosted 14 kHz treble RMS > 0.36, got {tail_rms}");

        // Dynamic volume boosts quiet dialogue cleanly while ignoring near-silence noise floor
        let mut dv_eng = AudiophileEngine::new(sr);
        let mut dv_params = DspPreset::LateNight.params();
        dv_params.dynamic_volume_enabled = true;
        dv_params.dynamic_volume_amount = 1.0;
        dv_params.dynamic_volume_target_lufs = -14.0;
        dv_params.dynamic_volume_max_boost_db = 9.0;
        dv_eng.update_params(dv_params);

        let mut speech_l: Vec<f32> = (0..48000)
            .map(|i| 0.04 * (2.0 * PI * 1000.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut speech_r = speech_l.clone();
        dv_eng.process_block(&mut speech_l, &mut speech_r);
        assert!(
            dv_eng.telemetry().dyn_vol_gain_db > 3.5,
            "expected adaptive loudness boost > 3.5 dB, got {}",
            dv_eng.telemetry().dyn_vol_gain_db
        );

        let mut silence_eng = AudiophileEngine::new(sr);
        silence_eng.update_params(dv_params);
        let mut noise_l: Vec<f32> = (0..24000)
            .map(|i| 0.0001 * (2.0 * PI * 1000.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut noise_r = noise_l.clone();
        silence_eng.process_block(&mut noise_l, &mut noise_r);
        assert!(
            silence_eng.telemetry().dyn_vol_gain_db.abs() < 0.2,
            "noise floor gate must prevent boosting silence ({} dB)",
            silence_eng.telemetry().dyn_vol_gain_db
        );
    }

    #[test]
    fn non_finite_inputs_and_ladspa_c_abi_run_cleanly() {
        let mut eng = AudiophileEngine::new(48000);
        let mut l = vec![f32::NAN, f32::INFINITY, 0.4, -0.3];
        let mut r = vec![f32::NEG_INFINITY, 0.1, f32::NAN, 0.2];
        eng.process_block(&mut l, &mut r);
        assert!(l.iter().all(|s| s.is_finite()));
        assert!(r.iter().all(|s| s.is_finite()));

        unsafe {
            let desc = ladspa_descriptor(0);
            assert!(!desc.is_null());
            assert!(!ladspa_descriptor(1).is_null());
            assert!(!ladspa_descriptor(2).is_null());
            assert!(ladspa_descriptor(3).is_null());
            let d = &*desc;
            assert_eq!(d.port_count, 11);
            let inst = (d.instantiate.unwrap())(desc, 48000);
            assert!(!inst.is_null());
            let mut in_l = [0.5f32; 256];
            let mut in_r = [-0.5f32; 256];
            let mut out_l = [0.0f32; 256];
            let mut out_r = [0.0f32; 256];
            let connect = d.connect_port.unwrap();
            connect(inst, 0, in_l.as_mut_ptr());
            connect(inst, 1, in_r.as_mut_ptr());
            connect(inst, 2, out_l.as_mut_ptr());
            connect(inst, 3, out_r.as_mut_ptr());
            if let Some(act) = d.activate {
                act(inst);
            }
            (d.run.unwrap())(inst, 256);
            assert!(out_l.iter().any(|&v| v.abs() > 0.01));
            assert!(out_r.iter().any(|&v| v.abs() > 0.01));
            (d.cleanup.unwrap())(inst as *mut c_void);
        }
    }

    #[test]
    fn shm_roundtrip_writes_params_and_telemetry_lock_free() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("velox_dsp_shm_test_{nanos}"));
        let path = dir.join("shm.bin");
        let map = ShmMapping::open_or_create_at(&path).expect("open test shm");
        let shm = map.as_ref();
        let mut p = DspPreset::LateNight.params();
        p.eq_bands_db[0] = 4.5;
        p.eq_bands_db[9] = -2.0;
        shm.write_params(&p);
        let read_back = shm.read_params();
        assert_eq!(read_back.preset, DspPreset::LateNight);
        assert_eq!(read_back.eq_bands_db[0], 4.5);
        assert_eq!(read_back.eq_bands_db[9], -2.0);
        assert!(read_back.dynamic_volume_enabled);

        let tel = DspLiveTelemetry {
            seq: 7,
            sample_rate_hz: 96000,
            active_frames: 4096,
            in_peak_l_db: -4.2,
            in_peak_r_db: -4.5,
            out_peak_l_db: -0.3,
            out_peak_r_db: -0.4,
            limiter_gr_db: -3.1,
            dyn_bass_active_db: 5.2,
            dyn_vol_gain_db: 2.1,
            de_ess_gr_db: -0.8,
            clipped_peaks_saved: 12,
            active_power_pct: 164.0,
            band_gr_db: [-3.2, -0.4, 0.0, 0.0],
            band_level_db: [-12.0, -14.0, -16.0, -22.0],
            membrane_load_pct: 74.0,
        };
        shm.write_telemetry(&tel);
        let tel_back = shm.read_telemetry();
        assert_eq!(tel_back.sample_rate_hz, 96000);
        assert_eq!(tel_back.clipped_peaks_saved, 12);
        assert!((tel_back.limiter_gr_db - (-3.1)).abs() < 1e-5);
        assert!((tel_back.active_power_pct - 164.0).abs() < 1e-5);
        assert!((tel_back.band_gr_db[0] - (-3.2)).abs() < 1e-5);
        assert!((tel_back.band_level_db[0] - (-12.0)).abs() < 1e-5);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shm_open_or_create_enforces_private_modes_and_rejects_symlinks() {
        use std::os::unix::fs::PermissionsExt;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("velox_dsp_shm_sec_{nanos}"));
        let _ = std::fs::remove_dir_all(&dir);

        // Private parent is created 0700 and SHM file is created 0600.
        let shm_path = dir.join("dsp.bin");
        let mapping = ShmMapping::open_or_create_at(&shm_path).expect("open private shm");
        drop(mapping);
        let dir_mode = std::fs::symlink_metadata(&dir).unwrap().permissions().mode() & 0o777;
        let file_mode = std::fs::symlink_metadata(&shm_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(file_mode, 0o600);

        // Symlink SHM target must be refused cleanly.
        let target = dir.join("real.bin");
        std::fs::write(&target, vec![0u8; 8192]).unwrap();
        let sym_path = dir.join("sym.bin");
        std::os::unix::fs::symlink(&target, &sym_path).unwrap();
        assert!(ShmMapping::open_or_create_at(&sym_path).is_none());

        // Symlink parent directory must be refused cleanly.
        let sym_dir = dir.join("sym_parent");
        std::os::unix::fs::symlink(&dir, &sym_dir).unwrap();
        assert!(ShmMapping::open_or_create_at(&sym_dir.join("child.bin")).is_none());

        // Bare world-writable sticky /tmp parent without a private subdir must be refused.
        let bare_tmp_file = std::env::temp_dir().join(format!("velox_dsp_bare_{nanos}.bin"));
        assert!(ShmMapping::open_or_create_at(&bare_tmp_file).is_none());
        assert!(!bare_tmp_file.exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn selective_per_band_peak_guard_preserves_mid_vocal_harmony_under_heavy_bass_peak() {
        let sr = 48000;
        let mut eng = AudiophileEngine::new(sr);
        let mut p = DspPreset::AudiophileStudio.params();
        p.apply_device_profile(profile_by_id("logitech_z623"));
        p.normalize_enabled = false;
        p.dynamic_volume_enabled = false;
        p.dynamic_bass_enabled = false;
        p.clarity_enabled = false;
        p.eq_bands_db = [0.0; 10];
        p.subsonic_hpf_hz = 28.0;
        p.power_utilization_pct = 100.0;
        p.limiter_enabled = true;
        p.band_peak_guard = true;
        p.membrane_guard = true;
        eng.update_params(p);
        eng.snap_smoothing_and_coeffs();

        // Booming 90 Hz bass peak (excursion Band 0 <140Hz) + clean 2000 Hz vocal harmony (Band 2)
        let n = 12000;
        let mut l: Vec<f32> = (0..n)
            .map(|i| {
                let bass = 1.45 * (2.0 * PI * 90.0 * i as f32 / sr as f32).sin();
                let vocal = 0.25 * (2.0 * PI * 2000.0 * i as f32 / sr as f32).sin();
                bass + vocal
            })
            .collect();
        let mut r = l.clone();
        eng.process_block(&mut l, &mut r);

        let telem = eng.telemetry();
        assert!(
            telem.band_gr_db[0] < -2.0,
            "expected Band 0 (<140Hz) membrane peak reduction < -2 dB, got {:?}",
            telem.band_gr_db
        );
        assert!(
            telem.band_gr_db[2] > -0.25,
            "expected Band 2 (650..3600Hz) vocal harmony untouched (> -0.25 dB), got {:?}",
            telem.band_gr_db
        );

        // Laptop internal speaker protection: 24 dB/oct 125 Hz HPF removes destructive 50 Hz excursion
        let mut laptop_eng = AudiophileEngine::new(sr);
        let mut lp = DspPreset::AudiophileStudio.params();
        lp.apply_device_profile(profile_by_id("generic_laptop_speakers"));
        laptop_eng.update_params(lp);
        laptop_eng.snap_smoothing_and_coeffs();
        let mut sub_l: Vec<f32> = (0..12000)
            .map(|i| 0.90 * (2.0 * PI * 50.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut sub_r = sub_l.clone();
        laptop_eng.process_block(&mut sub_l, &mut sub_r);
        let sub_rms =
            (sub_l[6000..].iter().map(|s| s * s).sum::<f32>() / 6000.0).sqrt();
        assert!(
            sub_rms < 0.25,
            "expected laptop speaker membrane guard to attenuate 50 Hz excursion < 0.25 RMS, got {sub_rms}"
        );
    }

    #[test]
    fn power_utilization_200_pct_and_spl_caps_for_tak5500al_and_z623_work() {
        let sr = 48000;
        // 1. Quiet track + Logitech Z623 200% headroom utilization lifts level substantially cleanly
        let mut z623_eng = AudiophileEngine::new(sr);
        let mut zp = DspPreset::AudiophileStudio.params();
        zp.apply_device_profile(profile_by_id("logitech_z623"));
        zp.power_utilization_pct = 200.0;
        z623_eng.update_params(zp);
        z623_eng.snap_smoothing_and_coeffs();

        let n = 48000;
        let mut quiet_l: Vec<f32> = (0..n)
            .map(|i| 0.06 * (2.0 * PI * 440.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut quiet_r = quiet_l.clone();
        z623_eng.process_block(&mut quiet_l, &mut quiet_r);
        let out_rms = (quiet_l[n / 2..].iter().map(|s| s * s).sum::<f32>() / (n / 2) as f32).sqrt();
        assert!(
            out_rms > 0.10,
            "expected Z623 200% utilization + normalize to boost quiet 0.06 peak signal > 0.10 RMS, got {out_rms}"
        );
        assert!(z623_eng.telemetry().active_power_pct > 150.0);

        // 2. Philips TAK5500AL 75 dB Kids Safe & 85 dB Travel SPL hard safety ceilings
        let mut safe_eng = AudiophileEngine::new(sr);
        let mut sp75 = DspPreset::AudiophileStudio.params();
        sp75.apply_device_profile(profile_by_id("philips_tak5500al_safe75"));
        safe_eng.update_params(sp75);
        safe_eng.snap_smoothing_and_coeffs();

        let mut hot_l: Vec<f32> = (0..8192)
            .map(|i| 0.98 * (2.0 * PI * 1000.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut hot_r = hot_l.clone();
        safe_eng.process_block(&mut hot_l, &mut hot_r);
        let max_75 = hot_l[4096..].iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        let cap_75 = 10.0f32.powf(-11.0 / 20.0);
        assert!(
            max_75 <= cap_75 + 0.015,
            "TAK5500AL 75dB safe ceiling exceeded ({max_75} > {cap_75})"
        );

        let mut trv_eng = AudiophileEngine::new(sr);
        let mut sp85 = DspPreset::AudiophileStudio.params();
        sp85.apply_device_profile(profile_by_id("philips_tak5500al_travel85"));
        trv_eng.update_params(sp85);
        trv_eng.snap_smoothing_and_coeffs();
        let mut hot85_l: Vec<f32> = (0..8192)
            .map(|i| 0.98 * (2.0 * PI * 1000.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut hot85_r = hot85_l.clone();
        trv_eng.process_block(&mut hot85_l, &mut hot85_r);
        let max_85 = hot85_l[4096..].iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        let cap_85 = 10.0f32.powf(-5.5 / 20.0);
        assert!(max_85 > max_75 * 1.4 && max_85 <= cap_85 + 0.015);

        // 3. Universal searchable catalog covers all requested brands + auto laptop membrane protection
        for q in [
            "logitech z623",
            "philips tak5500al",
            "sony wh1000xm5",
            "sennheiser hd600",
            "oneplus buds",
            "jbl quantum",
            "ugreen dac",
            "xiaomi buds",
            "laptop",
        ] {
            assert!(
                !search_device_profiles(q, "All").is_empty(),
                "search query '{q}' must find a safe profile"
            );
        }
        let laptop_auto = auto_detect_device_profile(
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
            "Built-in Audio Analog Stereo",
            "analog-output-speaker",
            "pci",
            "internal",
            "Intel",
            "HDA",
            true,
        );
        assert_eq!(laptop_auto.id, "generic_laptop_speakers");
        assert!(laptop_auto.subsonic_hpf_hz >= 115.0);
    }

    #[test]
    fn rebass_sub35hz_plays_cleanly_with_coil_protection_and_wide_holographic_stage() {
        let sr = 48000;
        let n = 24000;

        // 1. CleanRebass + PRO X Rebass profile plays hot 32 Hz sub-bass smoothly:
        //    lowers excessive sub gain automatically so coil/membrane stays unclipped (< -50 dBc THD).
        let mut p = DspPreset::CleanRebass.params();
        p.apply_device_profile(profile_by_id("logitech_pro_x_rebass"));
        let mut eng = AudiophileEngine::new(sr);
        eng.update_params(p);
        eng.snap_smoothing_and_coeffs();

        let mut l = vec![0.0f32; n];
        let mut r = vec![0.0f32; n];
        for i in 0..n {
            let s = 0.72 * (2.0 * std::f32::consts::PI * 32.0 * i as f32 / sr as f32).sin();
            l[i] = s;
            r[i] = s;
        }
        eng.process_block(&mut l, &mut r);

        // 9000 samples at 48 kHz = 0.1875 s = exact 6 full periods of 32 Hz (zero DFT leakage).
        let eval = &l[15000..];
        let max_amp = eval.iter().fold(0.0f32, |m, &x| m.max(x.abs()));
        assert!(max_amp > 0.2 && max_amp <= 0.99, "rebass amp={max_amp}");
        let m = eval.len() as f64;
        let (mut fund_c, mut fund_s, mut h2_c, mut h2_s, mut h3_c, mut h3_s) =
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        for (idx, &v) in eval.iter().enumerate() {
            let t = idx as f64 / sr as f64;
            let s = v as f64;
            let p1 = 2.0 * std::f64::consts::PI * 32.0 * t;
            let p2 = p1 * 2.0;
            let p3 = p1 * 3.0;
            fund_c += s * p1.cos();
            fund_s += s * p1.sin();
            h2_c += s * p2.cos();
            h2_s += s * p2.sin();
            h3_c += s * p3.cos();
            h3_s += s * p3.sin();
        }
        let f1 = (fund_c.hypot(fund_s) / m).max(1e-12);
        let h2 = (h2_c.hypot(h2_s) / m) / f1;
        let h3 = (h3_c.hypot(h3_s) / m) / f1;
        let thd_db = 20.0 * (h2.hypot(h3)).max(1e-9).log10();
        assert!(
            thd_db < -50.0,
            "32 Hz rebass must be ultra-clean without harmonic buzz, got {thd_db:.2} dB"
        );
        let tel = eng.telemetry();
        assert!(
            tel.band_gr_db[0] < -0.5,
            "coil/membrane protector should gently duck hot sub-bass peak: {:?}",
            tel.band_gr_db
        );
        assert!(
            tel.band_level_db[0] > -24.0,
            "live band 0 telemetry level should report sub energy: {:?}",
            tel.band_level_db
        );

        // 2. Wide 1.90x holographic soundstage: pure centered mono signal stays perfectly centered (L==R),
        //    while stereo mid/treble side signal expands much wider than centered <120Hz sub-bass.
        let mut p_stage = DspPreset::AudiophileHiEnd.params();
        p_stage.dynamic_volume_enabled = false;
        p_stage.normalize_enabled = false;
        p_stage.dynamic_bass_enabled = false;
        p_stage.clarity_enabled = false;
        p_stage.eq_bands_db = [0.0; 10];
        p_stage.crossfeed_amount = 0.0;
        p_stage.stereo_width = 1.90;

        let mut eng_mono = AudiophileEngine::new(sr);
        eng_mono.update_params(p_stage.clone());
        eng_mono.snap_smoothing_and_coeffs();
        let mut ml: Vec<f32> = (0..n)
            .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 2400.0 * i as f32 / sr as f32).sin())
            .collect();
        let mut mr = ml.clone();
        eng_mono.process_block(&mut ml, &mut mr);
        let max_lr_diff = ml[8000..]
            .iter()
            .zip(&mr[8000..])
            .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
        assert!(
            max_lr_diff < 1e-5,
            "wide stage must keep symmetric center balance, diff={max_lr_diff}"
        );

        let mut eng_sub = AudiophileEngine::new(sr);
        eng_sub.update_params(p_stage.clone());
        eng_sub.snap_smoothing_and_coeffs();
        let mut sl = vec![0.0f32; n];
        let mut s_r = vec![0.0f32; n];
        for i in 0..n {
            let phase = 2.0 * std::f32::consts::PI * 48.0 * i as f32 / sr as f32;
            sl[i] = 0.22 * phase.sin();
            s_r[i] = -0.22 * phase.sin();
        }
        eng_sub.process_block(&mut sl, &mut s_r);
        let sub_side = (sl[12000..].iter().zip(&s_r[12000..]).map(|(&a, &b)| ((a - b) * 0.5).powi(2)).sum::<f32>()
            / (n - 12000) as f32)
            .sqrt();

        let mut eng_hi = AudiophileEngine::new(sr);
        eng_hi.update_params(p_stage);
        eng_hi.snap_smoothing_and_coeffs();
        let mut hl = vec![0.0f32; n];
        let mut hr = vec![0.0f32; n];
        for i in 0..n {
            let phase = 2.0 * std::f32::consts::PI * 4200.0 * i as f32 / sr as f32;
            hl[i] = 0.22 * phase.sin();
            hr[i] = -0.22 * phase.sin();
        }
        eng_hi.process_block(&mut hl, &mut hr);
        let hi_side = (hl[12000..].iter().zip(&hr[12000..]).map(|(&a, &b)| ((a - b) * 0.5).powi(2)).sum::<f32>()
            / (n - 12000) as f32)
            .sqrt();
        assert!(
            hi_side > sub_side * 1.45,
            "holographic stage widens highs ({hi_side:.4}) while keeping sub centered ({sub_side:.4})"
        );
        assert!(DspPreset::SELECTABLE.len() == 8);

        // 3. Raising Clear Treble on crisp 5.8 kHz music under full Hi-End preset must audibly lift
        //    output treble rather than being muted by de-esser/comb-filtering/limiter stacking,
        //    and ALC897 motherboard profile must be directly searchable & auto-detected on desktop lineout.
        let mut p_base = DspPreset::AudiophileHiEnd.params();
        p_base.apply_device_profile(profile_by_id("mobo_alc_hiend"));
        p_base.clear_treble_db = 0.0;
        let mut p_bright = p_base;
        p_bright.clear_treble_db = 6.5;

        let mut e_base = AudiophileEngine::new(sr);
        e_base.update_params(p_base);
        e_base.snap_smoothing_and_coeffs();
        let mut e_bright = AudiophileEngine::new(sr);
        e_bright.update_params(p_bright);
        e_bright.snap_smoothing_and_coeffs();

        let make_tone = |amp: f32, freq: f32| -> (Vec<f32>, Vec<f32>) {
            let v: Vec<f32> = (0..12000)
                .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / sr as f32).sin())
                .collect();
            (v.clone(), v)
        };
        let (mut bl, mut br) = make_tone(0.18, 6200.0);
        e_base.process_block(&mut bl, &mut br);
        let (mut hl2, mut hr2) = make_tone(0.18, 6200.0);
        e_bright.process_block(&mut hl2, &mut hr2);
        let rms_base = (bl[6000..].iter().map(|v| v * v).sum::<f32>() / 6000.0).sqrt();
        let rms_bright = (hl2[6000..].iter().map(|v| v * v).sum::<f32>() / 6000.0).sqrt();
        assert!(
            rms_bright > rms_base * 1.35,
            "raising Clear Treble (+6.5 dB) must audibly boost 6.2 kHz ({rms_bright:.4} vs {rms_base:.4})"
        );
        assert!(
            e_base.telemetry().de_ess_gr_db > -0.1,
            "normal -15 dBFS 6.2 kHz audio must not be dulled by de-esser: {}",
            e_base.telemetry().de_ess_gr_db
        );
        assert!(!search_device_profiles("alc897", "All").is_empty());
        let mobo_auto = auto_detect_device_profile(
            "alsa_output.pci-0000_00_1f.3.analog-stereo",
            "Built-in Audio Analog Stereo",
            "analog-output-lineout",
            "pci",
            "internal",
            "Realtek",
            "ALC897",
            false,
        );
        assert_eq!(mobo_auto.id, "mobo_alc_hiend");
    }

    #[test]
    fn jbl_full_speaker_lineup_profiles_search_and_autodetect() {
        let required_ids = [
            "jbl_go_1",
            "jbl_go_2",
            "jbl_go_3",
            "jbl_go_4",
            "jbl_clip_1",
            "jbl_clip_2",
            "jbl_clip_3",
            "jbl_clip_4",
            "jbl_clip_5",
            "jbl_flip_1",
            "jbl_flip_2",
            "jbl_flip_3",
            "jbl_flip_4",
            "jbl_flip_5",
            "jbl_flip_6",
            "jbl_flip_7",
            "jbl_charge_1",
            "jbl_charge_2",
            "jbl_charge_3",
            "jbl_charge_4",
            "jbl_charge_5",
            "jbl_charge_5_wifi",
            "jbl_charge_6",
            "jbl_xtreme_1",
            "jbl_xtreme_2",
            "jbl_xtreme_3",
            "jbl_xtreme_4",
            "jbl_boombox_1",
            "jbl_boombox_2",
            "jbl_boombox_3",
            "jbl_boombox_3_wifi",
            "jbl_partybox_encore",
            "jbl_partybox_encore_essential",
            "jbl_partybox_onthego",
            "jbl_partybox_100",
            "jbl_partybox_110",
            "jbl_partybox_club_120",
            "jbl_partybox_200",
            "jbl_partybox_300",
            "jbl_partybox_310",
            "jbl_partybox_stage_320",
            "jbl_partybox_710",
            "jbl_partybox_1000",
            "jbl_partybox_ultimate",
        ];
        for id in required_ids {
            assert_eq!(profile_by_id(id).id, id, "missing JBL profile {id}");
        }
        assert!(search_device_profiles("xtreme 3", "JBL").iter().any(|p| p.id == "jbl_xtreme_3"));
        assert_eq!(
            auto_detect_device_profile(
                "bluez_output.AA_BB_CC.a2dp-sink",
                "JBL Xtreme 3",
                "headphone-output",
                "bluetooth",
                "speaker",
                "",
                "",
                false,
            )
            .id,
            "jbl_xtreme_3"
        );
        assert_eq!(
            auto_detect_device_profile(
                "bluez_output.AA_BB_CC.a2dp-sink",
                "JBL PartyBox Stage 320",
                "",
                "bluetooth",
                "speaker",
                "",
                "",
                false,
            )
            .id,
            "jbl_partybox_stage_320"
        );
        assert_eq!(
            auto_detect_device_profile(
                "bluez_output.AA_BB_CC.a2dp-sink",
                "JBL Boombox 3 Wi-Fi",
                "",
                "bluetooth",
                "speaker",
                "",
                "",
                false,
            )
            .id,
            "jbl_boombox_3_wifi"
        );
        assert_eq!(
            auto_detect_device_profile(
                "bluez_output.AA_BB_CC.a2dp-sink",
                "JBL Go 4",
                "",
                "bluetooth",
                "speaker",
                "",
                "",
                false,
            )
            .id,
            "jbl_go_4"
        );
    }

    #[test]
    fn ladspa_exports_stereo_51_and_71_descriptors() {
        let d0 = ladspa_descriptor(0);
        let d1 = ladspa_descriptor(1);
        let d2 = ladspa_descriptor(2);
        let d3 = ladspa_descriptor(3);
        assert!(!d0.is_null() && !d1.is_null() && !d2.is_null() && d3.is_null());
        unsafe {
            assert_eq!(std::ffi::CStr::from_ptr((*d0).label).to_str().unwrap(), "velox_audiophile_dsp");
            assert_eq!((*d0).port_count, 11);
            assert_eq!(std::ffi::CStr::from_ptr((*d1).label).to_str().unwrap(), "velox_spatial_51");
            assert_eq!((*d1).port_count, 15);
            assert_eq!(std::ffi::CStr::from_ptr((*d2).label).to_str().unwrap(), "velox_spatial_71");
            assert_eq!((*d2).port_count, 17);

            let inst = ((*d2).instantiate.unwrap())(d2, 48000);
            assert!(!inst.is_null());
            let mut ch_in = [[0.25f32; 256]; 8];
            let mut out_l = [0.0f32; 256];
            let mut out_r = [0.0f32; 256];
            let mut ctrl = [0.0f32, 4.0, 2.0, 0.0, 1.15, -0.5, 0.0];
            let connect = (*d2).connect_port.unwrap();
            for (idx, buf) in ch_in.iter_mut().enumerate() {
                connect(inst, idx as u64, buf.as_mut_ptr());
            }
            connect(inst, 8, out_l.as_mut_ptr());
            connect(inst, 9, out_r.as_mut_ptr());
            for (idx, val) in ctrl.iter_mut().enumerate() {
                connect(inst, (10 + idx) as u64, val as *mut f32);
            }
            if let Some(act) = (*d2).activate {
                act(inst);
            }
            ((*d2).run.unwrap())(inst, 256);
            assert!(out_l.iter().all(|v| v.is_finite()));
            assert!(out_r.iter().all(|v| v.is_finite()));
            assert!(out_l.iter().any(|v| v.abs() > 0.01));
            ((*d2).cleanup.unwrap())(inst as *mut c_void);
        }
    }

    #[test]
    fn spatial_51_71_dtsx_thx_atmos_virtualizer_lateralizes_and_protects_sub_bass() {
        let sr = 48000;
        let n = 4096;
        let silence = vec![0.0f32; n];
        let side_left: Vec<f32> = (0..n)
            .map(|i| 0.35 * (2.0 * PI * 1200.0 * i as f32 / sr as f32).sin())
            .collect();

        for mode in [
            SpatialMode::DtsXHeadphone,
            SpatialMode::ThxSpatial,
            SpatialMode::DolbyAtmos,
        ] {
            let mut p = DspPreset::CleanRebass.params();
            p.apply_device_profile(profile_by_id("logitech_pro_x_dtsx"));
            p.spatial_mode = mode;
            p.spatial_channels = SpatialChannelsMode::Surround71;
            p.spatial_intensity = 0.85;

            let mut eng = AudiophileEngine::new(sr);
            eng.update_params(p);
            eng.snap_smoothing_and_coeffs();

            let mut out_l = vec![0.0f32; n];
            let mut out_r = vec![0.0f32; n];
            let inputs: [&[f32]; 8] = [
                &silence,
                &silence,
                &silence,
                &silence,
                &silence,
                &silence,
                &side_left, // SL channel (index 6 in 7.1)
                &silence,
            ];
            eng.process_surround_block(inputs, 8, &mut out_l, &mut out_r);
            let rms_l = (out_l[512..].iter().map(|v| v * v).sum::<f32>() / (n - 512) as f32).sqrt();
            let rms_r = (out_r[512..].iter().map(|v| v * v).sum::<f32>() / (n - 512) as f32).sqrt();
            assert!(
                rms_l > rms_r * 1.4 && out_l.iter().chain(&out_r).all(|v| v.is_finite()),
                "{mode:?}: expected clear left-ear HRTF separation (L={rms_l:.4}, R={rms_r:.4})"
            );
        }

        // Logitech PRO X Lightspeed auto-detection + DTS:X profile check
        let detected = auto_detect_device_profile(
            "alsa_output.usb-Logitech_PRO_X_Wireless_Gaming_Headset-00.analog-stereo",
            "PRO X Wireless Gaming Headset",
            "046d",
            "usb",
            "headset",
            "046d",
            "0aba",
            false,
        );
        assert_eq!(detected.id, "logitech_pro_x_wireless");

        let dtsx_prof = profile_by_id("logitech_pro_x_dtsx");
        assert_eq!(dtsx_prof.id, "logitech_pro_x_dtsx");
        let mut dp = DspParams::default();
        dp.apply_device_profile(dtsx_prof);
        assert_eq!(dp.spatial_mode, SpatialMode::DtsXHeadphone);
        assert_eq!(dp.spatial_channels, SpatialChannelsMode::Surround71);
        assert!(dp.sub_bass_depth >= 0.70);
    }
}
