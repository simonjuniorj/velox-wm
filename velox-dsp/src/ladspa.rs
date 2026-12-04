use std::{
    ffi::{CStr, c_char, c_int, c_ulong, c_void},
    ptr,
    sync::atomic::Ordering,
};

use crate::{
    engine::AudiophileEngine,
    params::{DspParams, SpatialChannelsMode, SpatialMode},
    shm::ShmMapping,
};

pub type LadspaData = f32;
pub type LadspaHandle = *mut c_void;
pub type LadspaProperties = c_int;
pub type LadspaPortDescriptor = c_int;
pub type LadspaPortRangeHintDescriptor = c_int;

const LADSPA_PROPERTY_HARD_RT_CAPABLE: LadspaProperties = 0x4;

const LADSPA_PORT_INPUT: LadspaPortDescriptor = 0x1;
const LADSPA_PORT_OUTPUT: LadspaPortDescriptor = 0x2;
const LADSPA_PORT_CONTROL: LadspaPortDescriptor = 0x4;
const LADSPA_PORT_AUDIO: LadspaPortDescriptor = 0x8;

const LADSPA_HINT_BOUNDED_BELOW: LadspaPortRangeHintDescriptor = 0x1;
const LADSPA_HINT_BOUNDED_ABOVE: LadspaPortRangeHintDescriptor = 0x2;
const LADSPA_HINT_TOGGLED: LadspaPortRangeHintDescriptor = 0x4;
const LADSPA_HINT_DEFAULT_0: LadspaPortRangeHintDescriptor = 0x40;
const LADSPA_HINT_DEFAULT_1: LadspaPortRangeHintDescriptor = 0x80;
const LADSPA_HINT_DEFAULT_MIDDLE: LadspaPortRangeHintDescriptor = 0x200;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct LadspaPortRangeHint {
    pub hint_descriptor: LadspaPortRangeHintDescriptor,
    pub lower_bound: LadspaData,
    pub upper_bound: LadspaData,
}

#[repr(C)]
pub struct LadspaDescriptor {
    pub unique_id: c_ulong,
    pub label: *const c_char,
    pub properties: LadspaProperties,
    pub name: *const c_char,
    pub maker: *const c_char,
    pub copyright: *const c_char,
    pub port_count: c_ulong,
    pub port_descriptors: *const LadspaPortDescriptor,
    pub port_names: *const *const c_char,
    pub port_range_hints: *const LadspaPortRangeHint,
    pub implementation_data: *mut c_void,
    pub instantiate: Option<unsafe extern "C" fn(*const LadspaDescriptor, c_ulong) -> LadspaHandle>,
    pub connect_port: Option<unsafe extern "C" fn(LadspaHandle, c_ulong, *mut LadspaData)>,
    pub activate: Option<unsafe extern "C" fn(LadspaHandle)>,
    pub run: Option<unsafe extern "C" fn(LadspaHandle, c_ulong)>,
    pub run_adding: Option<unsafe extern "C" fn(LadspaHandle, c_ulong)>,
    pub set_run_adding_gain: Option<unsafe extern "C" fn(LadspaHandle, LadspaData)>,
    pub deactivate: Option<unsafe extern "C" fn(LadspaHandle)>,
    pub cleanup: Option<unsafe extern "C" fn(LadspaHandle)>,
}

unsafe impl Sync for LadspaDescriptor {}
unsafe impl Sync for LadspaPortRangeHint {}

#[repr(transparent)]
struct PortNameTable<const N: usize>([*const c_char; N]);
unsafe impl<const N: usize> Sync for PortNameTable<N> {}

const UID_STEREO: c_ulong = 0x0056_4C58;
const UID_SURROUND_51: c_ulong = 0x0056_4C59;
const UID_SURROUND_71: c_ulong = 0x0056_4C5A;

struct PluginInstance {
    engine: AudiophileEngine,
    shm: Option<ShmMapping>,
    last_ctrl_seq: u64,
    frames_since_meter_flush: usize,
    channel_count: usize,
    in_ptrs: [*const LadspaData; 8],
    out_l: *mut LadspaData,
    out_r: *mut LadspaData,
    ctrl_preamp: *const LadspaData,
    ctrl_dyn_bass: *const LadspaData,
    ctrl_treble: *const LadspaData,
    ctrl_dyn_vol: *const LadspaData,
    ctrl_width: *const LadspaData,
    ctrl_ceiling: *const LadspaData,
    ctrl_bypass: *const LadspaData,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
    scratch_zero: Vec<f32>,
}

const PORT_COUNT_2CH: usize = 11;
const PORT_COUNT_51: usize = 15;
const PORT_COUNT_71: usize = 17;

const AUDIO_IN_HINT: LadspaPortRangeHint =
    LadspaPortRangeHint { hint_descriptor: 0, lower_bound: 0.0, upper_bound: 0.0 };

const CTRL_HINTS: [LadspaPortRangeHint; 7] = [
    LadspaPortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW | LADSPA_HINT_BOUNDED_ABOVE | LADSPA_HINT_DEFAULT_0,
        lower_bound: -18.0,
        upper_bound: 6.0,
    },
    LadspaPortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW | LADSPA_HINT_BOUNDED_ABOVE | LADSPA_HINT_DEFAULT_MIDDLE,
        lower_bound: 0.0,
        upper_bound: 14.0,
    },
    LadspaPortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW | LADSPA_HINT_BOUNDED_ABOVE | LADSPA_HINT_DEFAULT_0,
        lower_bound: -6.0,
        upper_bound: 10.0,
    },
    LadspaPortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW | LADSPA_HINT_BOUNDED_ABOVE | LADSPA_HINT_DEFAULT_0,
        lower_bound: 0.0,
        upper_bound: 1.0,
    },
    LadspaPortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW | LADSPA_HINT_BOUNDED_ABOVE | LADSPA_HINT_DEFAULT_1,
        lower_bound: 0.5,
        upper_bound: 2.2,
    },
    LadspaPortRangeHint {
        hint_descriptor: LADSPA_HINT_BOUNDED_BELOW | LADSPA_HINT_BOUNDED_ABOVE | LADSPA_HINT_DEFAULT_0,
        lower_bound: -16.0,
        upper_bound: -0.1,
    },
    LadspaPortRangeHint {
        hint_descriptor: LADSPA_HINT_TOGGLED | LADSPA_HINT_DEFAULT_0,
        lower_bound: 0.0,
        upper_bound: 1.0,
    },
];

const fn build_port_descriptors<const N: usize>(in_ch: usize) -> [LadspaPortDescriptor; N] {
    let mut arr = [LADSPA_PORT_INPUT | LADSPA_PORT_CONTROL; N];
    let mut i = 0;
    while i < in_ch {
        arr[i] = LADSPA_PORT_INPUT | LADSPA_PORT_AUDIO;
        i += 1;
    }
    arr[in_ch] = LADSPA_PORT_OUTPUT | LADSPA_PORT_AUDIO;
    arr[in_ch + 1] = LADSPA_PORT_OUTPUT | LADSPA_PORT_AUDIO;
    arr
}

const fn build_port_hints<const N: usize>(in_ch: usize) -> [LadspaPortRangeHint; N] {
    let mut arr = [AUDIO_IN_HINT; N];
    let mut c = 0;
    while c < 7 {
        arr[in_ch + 2 + c] = CTRL_HINTS[c];
        c += 1;
    }
    arr
}

static PORT_DESCRIPTORS_2CH: [LadspaPortDescriptor; PORT_COUNT_2CH] = build_port_descriptors(2);
static PORT_DESCRIPTORS_51: [LadspaPortDescriptor; PORT_COUNT_51] = build_port_descriptors(6);
static PORT_DESCRIPTORS_71: [LadspaPortDescriptor; PORT_COUNT_71] = build_port_descriptors(8);

static PORT_HINTS_2CH: [LadspaPortRangeHint; PORT_COUNT_2CH] = build_port_hints(2);
static PORT_HINTS_51: [LadspaPortRangeHint; PORT_COUNT_51] = build_port_hints(6);
static PORT_HINTS_71: [LadspaPortRangeHint; PORT_COUNT_71] = build_port_hints(8);

const PN_L: &CStr = c"Input L";
const PN_R: &CStr = c"Input R";
const PN_FL: &CStr = c"Input FL";
const PN_FR: &CStr = c"Input FR";
const PN_FC: &CStr = c"Input FC";
const PN_LFE: &CStr = c"Input LFE";
const PN_RL: &CStr = c"Input RL";
const PN_RR: &CStr = c"Input RR";
const PN_SL: &CStr = c"Input SL";
const PN_SR: &CStr = c"Input SR";
const PN_OUT_L: &CStr = c"Output L";
const PN_OUT_R: &CStr = c"Output R";
const PN_PREAMP: &CStr = c"Preamp dB";
const PN_DYN_BASS: &CStr = c"Dynamic Bass dB";
const PN_TREBLE: &CStr = c"Clear Treble dB";
const PN_DYN_VOL: &CStr = c"Dynamic Volume";
const PN_WIDTH: &CStr = c"Stereo Width";
const PN_CEILING: &CStr = c"Ceiling dBFS";
const PN_BYPASS: &CStr = c"Bypass";

static PORT_NAME_TABLE_2CH: PortNameTable<PORT_COUNT_2CH> = PortNameTable([
    PN_L.as_ptr(),
    PN_R.as_ptr(),
    PN_OUT_L.as_ptr(),
    PN_OUT_R.as_ptr(),
    PN_PREAMP.as_ptr(),
    PN_DYN_BASS.as_ptr(),
    PN_TREBLE.as_ptr(),
    PN_DYN_VOL.as_ptr(),
    PN_WIDTH.as_ptr(),
    PN_CEILING.as_ptr(),
    PN_BYPASS.as_ptr(),
]);

static PORT_NAME_TABLE_51: PortNameTable<PORT_COUNT_51> = PortNameTable([
    PN_FL.as_ptr(),
    PN_FR.as_ptr(),
    PN_FC.as_ptr(),
    PN_LFE.as_ptr(),
    PN_RL.as_ptr(),
    PN_RR.as_ptr(),
    PN_OUT_L.as_ptr(),
    PN_OUT_R.as_ptr(),
    PN_PREAMP.as_ptr(),
    PN_DYN_BASS.as_ptr(),
    PN_TREBLE.as_ptr(),
    PN_DYN_VOL.as_ptr(),
    PN_WIDTH.as_ptr(),
    PN_CEILING.as_ptr(),
    PN_BYPASS.as_ptr(),
]);

static PORT_NAME_TABLE_71: PortNameTable<PORT_COUNT_71> = PortNameTable([
    PN_FL.as_ptr(),
    PN_FR.as_ptr(),
    PN_FC.as_ptr(),
    PN_LFE.as_ptr(),
    PN_RL.as_ptr(),
    PN_RR.as_ptr(),
    PN_SL.as_ptr(),
    PN_SR.as_ptr(),
    PN_OUT_L.as_ptr(),
    PN_OUT_R.as_ptr(),
    PN_PREAMP.as_ptr(),
    PN_DYN_BASS.as_ptr(),
    PN_TREBLE.as_ptr(),
    PN_DYN_VOL.as_ptr(),
    PN_WIDTH.as_ptr(),
    PN_CEILING.as_ptr(),
    PN_BYPASS.as_ptr(),
]);

static PLUGIN_LABEL_2CH: &CStr = c"velox_audiophile_dsp";
static PLUGIN_NAME_2CH: &CStr = c"Velox Audiophile DSP Engine";
static PLUGIN_LABEL_51: &CStr = c"velox_spatial_51";
static PLUGIN_NAME_51: &CStr = c"Velox Audiophile Spatial 5.1 DSP Engine";
static PLUGIN_LABEL_71: &CStr = c"velox_spatial_71";
static PLUGIN_NAME_71: &CStr = c"Velox Audiophile Spatial 7.1 DSP Engine";
static PLUGIN_MAKER: &CStr = c"Velox WM";
static PLUGIN_COPYRIGHT: &CStr = c"GPL-3.0-or-later";

const fn make_descriptor(
    unique_id: c_ulong,
    label: &'static CStr,
    name: &'static CStr,
    port_count: usize,
    port_descriptors: *const LadspaPortDescriptor,
    port_names: *const *const c_char,
    port_range_hints: *const LadspaPortRangeHint,
) -> LadspaDescriptor {
    LadspaDescriptor {
        unique_id,
        label: label.as_ptr(),
        properties: LADSPA_PROPERTY_HARD_RT_CAPABLE,
        name: name.as_ptr(),
        maker: PLUGIN_MAKER.as_ptr(),
        copyright: PLUGIN_COPYRIGHT.as_ptr(),
        port_count: port_count as c_ulong,
        port_descriptors,
        port_names,
        port_range_hints,
        implementation_data: ptr::null_mut(),
        instantiate: Some(instantiate_cb),
        connect_port: Some(connect_port_cb),
        activate: Some(activate_cb),
        run: Some(run_cb),
        run_adding: None,
        set_run_adding_gain: None,
        deactivate: Some(deactivate_cb),
        cleanup: Some(cleanup_cb),
    }
}

static DESCRIPTOR_2CH: LadspaDescriptor = make_descriptor(
    UID_STEREO,
    PLUGIN_LABEL_2CH,
    PLUGIN_NAME_2CH,
    PORT_COUNT_2CH,
    PORT_DESCRIPTORS_2CH.as_ptr(),
    PORT_NAME_TABLE_2CH.0.as_ptr(),
    PORT_HINTS_2CH.as_ptr(),
);

static DESCRIPTOR_51: LadspaDescriptor = make_descriptor(
    UID_SURROUND_51,
    PLUGIN_LABEL_51,
    PLUGIN_NAME_51,
    PORT_COUNT_51,
    PORT_DESCRIPTORS_51.as_ptr(),
    PORT_NAME_TABLE_51.0.as_ptr(),
    PORT_HINTS_51.as_ptr(),
);

static DESCRIPTOR_71: LadspaDescriptor = make_descriptor(
    UID_SURROUND_71,
    PLUGIN_LABEL_71,
    PLUGIN_NAME_71,
    PORT_COUNT_71,
    PORT_DESCRIPTORS_71.as_ptr(),
    PORT_NAME_TABLE_71.0.as_ptr(),
    PORT_HINTS_71.as_ptr(),
);

#[unsafe(no_mangle)]
pub extern "C" fn ladspa_descriptor(index: c_ulong) -> *const LadspaDescriptor {
    match index {
        0 => &DESCRIPTOR_2CH as *const LadspaDescriptor,
        1 => &DESCRIPTOR_51 as *const LadspaDescriptor,
        2 => &DESCRIPTOR_71 as *const LadspaDescriptor,
        _ => ptr::null(),
    }
}

unsafe extern "C" fn instantiate_cb(
    descriptor: *const LadspaDescriptor,
    sample_rate: c_ulong,
) -> LadspaHandle {
    let channel_count = if descriptor.is_null() {
        2
    } else {
        match unsafe { (*descriptor).unique_id } {
            UID_SURROUND_51 => 6,
            UID_SURROUND_71 => 8,
            _ => 2,
        }
    };
    let shm = ShmMapping::open_or_create_default();
    let mut engine = AudiophileEngine::new((sample_rate as u32).clamp(22050, 384000));
    let mut last_seq = 0u64;
    if let Some(ref map) = shm {
        let s = map.as_ref();
        last_seq = s.ctrl_seq.load(Ordering::Acquire);
        if last_seq > 0 {
            engine.update_params(s.read_params());
            engine.snap_smoothing_and_coeffs();
        }
    }
    let inst = Box::new(PluginInstance {
        engine,
        shm,
        last_ctrl_seq: last_seq,
        frames_since_meter_flush: 0,
        channel_count,
        in_ptrs: [ptr::null(); 8],
        out_l: ptr::null_mut(),
        out_r: ptr::null_mut(),
        ctrl_preamp: ptr::null(),
        ctrl_dyn_bass: ptr::null(),
        ctrl_treble: ptr::null(),
        ctrl_dyn_vol: ptr::null(),
        ctrl_width: ptr::null(),
        ctrl_ceiling: ptr::null(),
        ctrl_bypass: ptr::null(),
        scratch_l: vec![0.0; 8192],
        scratch_r: vec![0.0; 8192],
        scratch_zero: vec![0.0; 8192],
    });
    Box::into_raw(inst) as LadspaHandle
}

unsafe extern "C" fn connect_port_cb(
    instance: LadspaHandle,
    port: c_ulong,
    data_location: *mut LadspaData,
) {
    if instance.is_null() {
        return;
    }
    let inst = unsafe { &mut *(instance as *mut PluginInstance) };
    let p = port as usize;
    let ch = inst.channel_count;
    if p < ch {
        inst.in_ptrs[p] = data_location as *const LadspaData;
    } else if p == ch {
        inst.out_l = data_location;
    } else if p == ch + 1 {
        inst.out_r = data_location;
    } else {
        match p - (ch + 2) {
            0 => inst.ctrl_preamp = data_location as *const LadspaData,
            1 => inst.ctrl_dyn_bass = data_location as *const LadspaData,
            2 => inst.ctrl_treble = data_location as *const LadspaData,
            3 => inst.ctrl_dyn_vol = data_location as *const LadspaData,
            4 => inst.ctrl_width = data_location as *const LadspaData,
            5 => inst.ctrl_ceiling = data_location as *const LadspaData,
            6 => inst.ctrl_bypass = data_location as *const LadspaData,
            _ => {}
        }
    }
}

unsafe extern "C" fn activate_cb(instance: LadspaHandle) {
    if instance.is_null() {
        return;
    }
    let inst = unsafe { &mut *(instance as *mut PluginInstance) };
    inst.engine.reset_state();
}

unsafe extern "C" fn run_cb(instance: LadspaHandle, sample_count: c_ulong) {
    if instance.is_null() {
        return;
    }
    let inst = unsafe { &mut *(instance as *mut PluginInstance) };
    let n = sample_count as usize;
    let ch = inst.channel_count.clamp(2, 8);
    if n == 0
        || inst.in_ptrs[0].is_null()
        || inst.in_ptrs[1].is_null()
        || inst.out_l.is_null()
        || inst.out_r.is_null()
    {
        return;
    }

    if let Some(ref map) = inst.shm {
        let shm = map.as_ref();
        let seq = shm.ctrl_seq.load(Ordering::Acquire);
        if seq != inst.last_ctrl_seq {
            inst.last_ctrl_seq = seq;
            inst.engine.update_params(shm.read_params());
        }
    } else {
        // Standalone LADSPA control port fallback when SHM is unavailable
        let mut p = DspParams {
            spatial_channels: SpatialChannelsMode::from_channels(ch as u8),
            spatial_mode: if ch > 2 {
                SpatialMode::DtsXHeadphone
            } else {
                SpatialMode::Off
            },
            ..DspParams::default()
        };
        unsafe {
            if !inst.ctrl_preamp.is_null() { p.preamp_db = *inst.ctrl_preamp; }
            if !inst.ctrl_dyn_bass.is_null() { p.dynamic_bass_db = *inst.ctrl_dyn_bass; }
            if !inst.ctrl_treble.is_null() { p.clear_treble_db = *inst.ctrl_treble; }
            if !inst.ctrl_dyn_vol.is_null() {
                let dv = *inst.ctrl_dyn_vol;
                p.dynamic_volume_enabled = dv > 0.01;
                p.dynamic_volume_amount = dv;
            }
            if !inst.ctrl_width.is_null() { p.stereo_width = *inst.ctrl_width; }
            if !inst.ctrl_ceiling.is_null() { p.limiter_ceiling_db = *inst.ctrl_ceiling; }
            if !inst.ctrl_bypass.is_null() { p.enabled = *inst.ctrl_bypass < 0.5; }
        }
        inst.engine.update_params(p);
    }

    // Process in chunks bounded by pre-allocated scratch buffers so run_cb never allocates in RT
    let chunk_cap = inst.scratch_l.len();
    let mut offset = 0;
    while offset < n {
        let chunk = (n - offset).min(chunk_cap);
        if ch == 2 {
            let in_l = unsafe { std::slice::from_raw_parts(inst.in_ptrs[0].add(offset), chunk) };
            let in_r = unsafe { std::slice::from_raw_parts(inst.in_ptrs[1].add(offset), chunk) };
            inst.scratch_l[..chunk].copy_from_slice(in_l);
            inst.scratch_r[..chunk].copy_from_slice(in_r);
            inst.engine
                .process_block(&mut inst.scratch_l[..chunk], &mut inst.scratch_r[..chunk]);
        } else {
            let z = &inst.scratch_zero[..chunk];
            let mut in_slices: [&[f32]; 8] = [z; 8];
            for (k, slot) in in_slices.iter_mut().enumerate().take(ch) {
                if !inst.in_ptrs[k].is_null() {
                    *slot = unsafe { std::slice::from_raw_parts(inst.in_ptrs[k].add(offset), chunk) };
                }
            }
            inst.engine.process_surround_block(
                in_slices,
                ch,
                &mut inst.scratch_l[..chunk],
                &mut inst.scratch_r[..chunk],
            );
        }
        let out_l = unsafe { std::slice::from_raw_parts_mut(inst.out_l.add(offset), chunk) };
        let out_r = unsafe { std::slice::from_raw_parts_mut(inst.out_r.add(offset), chunk) };
        out_l.copy_from_slice(&inst.scratch_l[..chunk]);
        out_r.copy_from_slice(&inst.scratch_r[..chunk]);
        offset += chunk;
    }

    inst.frames_since_meter_flush += n;
    let meter_interval = (inst.engine.sample_rate() as usize / 60).max(256);
    if inst.frames_since_meter_flush >= meter_interval {
        inst.frames_since_meter_flush = 0;
        if let Some(ref map) = inst.shm {
            map.as_ref().write_telemetry(&inst.engine.telemetry());
        }
    }
}

unsafe extern "C" fn deactivate_cb(_instance: LadspaHandle) {}

unsafe extern "C" fn cleanup_cb(instance: LadspaHandle) {
    if !instance.is_null() {
        unsafe {
            drop(Box::from_raw(instance as *mut PluginInstance));
        }
    }
}
