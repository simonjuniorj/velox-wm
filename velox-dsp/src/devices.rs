#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceCategory {
    GenericSafe,
    Desktop21Sub,
    Desktop20Speakers,
    LaptopSpeakers,
    StudioHeadphones,
    AncWirelessHeadphones,
    WirelessEarbuds,
    KidsSafeHeadphones,
    GamingHeadset,
    SoundbarTv,
    UsbDacInterface,
}

impl DeviceCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::GenericSafe => "Auto Safe Generic",
            Self::Desktop21Sub => "2.1 Subwoofer System",
            Self::Desktop20Speakers => "2.0 Desktop Speakers",
            Self::LaptopSpeakers => "Laptop Speakers (Protected)",
            Self::StudioHeadphones => "Studio / Audiophile Headphones",
            Self::AncWirelessHeadphones => "Wireless ANC Headphones",
            Self::WirelessEarbuds => "Wireless Earbuds / IEM",
            Self::KidsSafeHeadphones => "Kids SPL-Limited ANC",
            Self::GamingHeadset => "Gaming Headset",
            Self::SoundbarTv => "Soundbar / Monitor / TV",
            Self::UsbDacInterface => "USB DAC / Audio Interface",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::GenericSafe => "Safe Auto",
            Self::Desktop21Sub => "2.1 Sub",
            Self::Desktop20Speakers => "2.0 Spk",
            Self::LaptopSpeakers => "Laptop Safe",
            Self::StudioHeadphones => "Studio HP",
            Self::AncWirelessHeadphones => "BT ANC",
            Self::WirelessEarbuds => "TWS Buds",
            Self::KidsSafeHeadphones => "Kids SPL",
            Self::GamingHeadset => "Headset",
            Self::SoundbarTv => "TV/Monitor",
            Self::UsbDacInterface => "Hi-Res DAC",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AcousticDeviceProfile {
    pub id: &'static str,
    pub brand: &'static str,
    pub model: &'static str,
    pub short_name: &'static str,
    pub category: DeviceCategory,
    pub keywords: &'static str,
    pub notes: &'static str,
    pub subsonic_hpf_hz: f32,
    pub dynamic_bass_db: f32,
    pub dynamic_bass_freq_hz: f32,
    pub dynamic_bass_punch: f32,
    pub mud_cut_db: f32,
    pub vocal_presence_db: f32,
    pub clear_treble_db: f32,
    pub treble_freq_hz: f32,
    pub air_shimmer_db: f32,
    pub de_ess_amount: f32,
    pub crossfeed_amount: f32,
    pub stereo_width: f32,
    pub eq_bands_db: [f32; 10],
    pub power_utilization_pct: f32,
    pub max_safe_power_pct: f32,
    pub spl_cap_db: u8,
    pub limiter_ceiling_db: f32,
    pub membrane_guard: bool,
    pub max_hw_volume_pct: u8,
}

impl AcousticDeviceProfile {
    pub fn display_title(&self) -> String {
        if self.brand == "Generic" {
            self.model.to_string()
        } else {
            format!("{} {}", self.brand, self.model)
        }
    }

    pub fn is_headphone_like(&self) -> bool {
        matches!(
            self.category,
            DeviceCategory::StudioHeadphones
                | DeviceCategory::AncWirelessHeadphones
                | DeviceCategory::WirelessEarbuds
                | DeviceCategory::KidsSafeHeadphones
                | DeviceCategory::GamingHeadset
        )
    }
}

pub const BRAND_FILTER_TABS: &[&str] = &[
    "All",
    "Generic",
    "Logitech",
    "Philips",
    "Sony",
    "Sennheiser",
    "JBL",
    "OnePlus",
    "UGREEN",
    "Xiaomi",
    "More",
];

macro_rules! dev {
    (
        id: $id:expr,
        brand: $brand:expr,
        model: $model:expr,
        short: $short:expr,
        cat: $cat:expr,
        kw: $kw:expr,
        notes: $notes:expr,
        hpf: $hpf:expr,
        bass: ($bdb:expr, $bfreq:expr, $bpunch:expr),
        tone: ($mud:expr, $voc:expr, $treb:expr, $tfreq:expr, $air:expr, $deess:expr),
        stage: ($cross:expr, $width:expr),
        eq: $eq:expr,
        power: ($pwr:expr, $max_pwr:expr),
        safe: ($spl:expr, $ceil:expr, $mem:expr, $hw_cap:expr)
    ) => {
        AcousticDeviceProfile {
            id: $id,
            brand: $brand,
            model: $model,
            short_name: $short,
            category: $cat,
            keywords: $kw,
            notes: $notes,
            subsonic_hpf_hz: $hpf,
            dynamic_bass_db: $bdb,
            dynamic_bass_freq_hz: $bfreq,
            dynamic_bass_punch: $bpunch,
            mud_cut_db: $mud,
            vocal_presence_db: $voc,
            clear_treble_db: $treb,
            treble_freq_hz: $tfreq,
            air_shimmer_db: $air,
            de_ess_amount: $deess,
            crossfeed_amount: $cross,
            stereo_width: $width,
            eq_bands_db: $eq,
            power_utilization_pct: $pwr,
            max_safe_power_pct: $max_pwr,
            spl_cap_db: $spl,
            limiter_ceiling_db: $ceil,
            membrane_guard: $mem,
            max_hw_volume_pct: $hw_cap,
        }
    };
}

pub const DEVICE_PROFILES: &[AcousticDeviceProfile] = &[
    // --- Generic Safe / Auto Fallbacks ---
    dev! {
        id: "auto_safe",
        brand: "Generic",
        model: "Auto-Detect Safe Universal Profile",
        short: "Auto Safe",
        cat: DeviceCategory::GenericSafe,
        kw: "auto default universal fallback safe any device",
        notes: "Detects laptop, desktop 2.0/2.1, BT headphones, USB DAC, or HDMI and protects every driver safely",
        hpf: 34.0,
        bass: (2.8, 75.0, 0.68),
        tone: (-1.0, 0.8, 2.0, 8200.0, 1.0, 0.35),
        stage: (0.0, 1.04),
        eq: [0.0, 0.5, 0.0, -0.5, 0.0, 0.0, 0.5, 0.8, 0.8, 0.5],
        power: (140.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "generic_laptop_speakers",
        brand: "Generic",
        model: "Generic Laptop Internal Speakers (Membrane Guard)",
        short: "Laptop Safe",
        cat: DeviceCategory::LaptopSpeakers,
        kw: "laptop notebook built-in speaker internal thinkpad xps macbook spectre zenbook legion ideapad framework",
        notes: "125 Hz subsonic protection prevents micro-speaker coil bottoming while psychoacoustic upper-bass & vocals add loudness",
        hpf: 125.0,
        bass: (2.2, 138.0, 0.85),
        tone: (-1.8, 2.4, 2.6, 6800.0, 1.2, 0.45),
        stage: (0.0, 1.08),
        eq: [-6.0, -3.5, 1.5, 2.0, -1.0, 0.5, 1.5, 2.2, 1.8, 0.5],
        power: (145.0, 175.0),
        safe: (0, -0.8, true, 96)
    },
    dev! {
        id: "generic_desktop_21",
        brand: "Generic",
        model: "Generic 2.1 Desktop Speakers + Subwoofer",
        short: "Generic 2.1",
        cat: DeviceCategory::Desktop21Sub,
        kw: "2.1 subwoofer speakers desktop pc lineout stereo sub",
        notes: "Full-range 34 Hz subwoofer punch with per-Hz peak riding & 200% safe dynamic utilization",
        hpf: 34.0,
        bass: (3.8, 62.0, 0.76),
        tone: (-1.6, 1.2, 2.2, 8200.0, 1.2, 0.32),
        stage: (0.0, 1.08),
        eq: [0.5, 1.5, 0.5, -1.2, 0.0, 0.5, 1.0, 1.5, 1.2, 0.8],
        power: (170.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "generic_desktop_20",
        brand: "Generic",
        model: "Generic 2.0 Bookshelf / Stereo Monitors",
        short: "Generic 2.0",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "2.0 bookshelf speakers studio monitors stereo desk",
        notes: "48 Hz woofer port guard avoids distortion while preserving natural stereo midrange",
        hpf: 48.0,
        bass: (3.0, 74.0, 0.74),
        tone: (-1.2, 1.0, 1.8, 8400.0, 1.0, 0.30),
        stage: (0.0, 1.05),
        eq: [-1.5, 1.0, 1.2, -0.8, 0.0, 0.0, 0.8, 1.2, 1.0, 0.6],
        power: (160.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "generic_headphones_studio",
        brand: "Generic",
        model: "Generic Over-Ear / Studio Headphones",
        short: "Studio HP",
        cat: DeviceCategory::StudioHeadphones,
        kw: "headphones over-ear open-back closed-back audiophile wired studio",
        notes: "Extended 22 Hz linear sub-bass, natural crossfeed stage, crisp treble without ear fatigue",
        hpf: 22.0,
        bass: (2.6, 68.0, 0.62),
        tone: (-0.8, 0.8, 1.8, 8600.0, 1.2, 0.35),
        stage: (0.14, 1.06),
        eq: [0.5, 1.0, 0.5, -0.5, 0.0, 0.0, 0.5, 1.0, 1.2, 0.8],
        power: (150.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "generic_anc_bt_headphones",
        brand: "Generic",
        model: "Generic Bluetooth ANC Headphones",
        short: "BT ANC",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "bluetooth wireless anc over-ear noise cancelling headphones",
        notes: "Compensates sealed ANC cup resonance around 250 Hz while opening air sparkle",
        hpf: 28.0,
        bass: (2.5, 68.0, 0.70),
        tone: (-2.0, 1.4, 2.4, 7800.0, 1.5, 0.40),
        stage: (0.16, 1.08),
        eq: [0.5, 0.5, -1.0, -1.5, 0.0, 0.5, 1.2, 1.6, 1.5, 1.0],
        power: (145.0, 185.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "generic_wireless_earbuds",
        brand: "Generic",
        model: "Generic Wireless Earbuds / In-Ear (TWS/IEM)",
        short: "TWS Buds",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "earbuds tws in-ear iem bluetooth buds pro",
        notes: "Micro-driver 35 Hz guard, smooth 6.3 kHz ear-canal de-essing, warm vocal clarity",
        hpf: 35.0,
        bass: (2.8, 66.0, 0.72),
        tone: (-1.4, 1.2, 2.0, 8200.0, 1.4, 0.48),
        stage: (0.18, 1.06),
        eq: [0.0, 1.0, 0.5, -0.8, 0.0, 0.4, 0.8, 1.0, 1.2, 1.2],
        power: (135.0, 175.0),
        safe: (0, -0.4, true, 100)
    },
    dev! {
        id: "generic_kids_safe_75db",
        brand: "Generic",
        model: "Generic Kids Hearing-Safe Headphones (75 dB Cap)",
        short: "Kids 75dB",
        cat: DeviceCategory::KidsSafeHeadphones,
        kw: "kids children safe 75db hearing protection headphones",
        notes: "Hard 75 dB SPL digital ceiling (-11 dBFS) + adaptive dialogue clarity so kids never crank volume",
        hpf: 38.0,
        bass: (1.5, 85.0, 0.80),
        tone: (-0.8, 2.0, 1.0, 7200.0, 0.0, 0.60),
        stage: (0.12, 1.0),
        eq: [-1.0, 0.5, 0.5, 0.0, 0.5, 1.0, 1.5, 0.8, 0.0, -0.5],
        power: (115.0, 125.0),
        safe: (75, -11.0, true, 85)
    },
    dev! {
        id: "generic_kids_travel_85db",
        brand: "Generic",
        model: "Generic Kids Travel Mode Headphones (85 dB Cap)",
        short: "Travel 85dB",
        cat: DeviceCategory::KidsSafeHeadphones,
        kw: "kids travel 85db airplane car safe anc headphones",
        notes: "85 dB Travel SPL ceiling (-5.5 dBFS) cuts engine drone rumble while keeping speech intelligible",
        hpf: 42.0,
        bass: (2.2, 82.0, 0.78),
        tone: (-1.2, 2.4, 1.6, 7400.0, 0.5, 0.55),
        stage: (0.12, 1.02),
        eq: [-1.5, 0.5, 0.5, -0.5, 0.5, 1.2, 1.8, 1.2, 0.5, 0.0],
        power: (125.0, 140.0),
        safe: (85, -5.5, true, 92)
    },
    dev! {
        id: "generic_soundbar_tv",
        brand: "Generic",
        model: "Generic Soundbar / HDMI Monitor / TV Speakers",
        short: "TV/Monitor",
        cat: DeviceCategory::SoundbarTv,
        kw: "hdmi displayport dp monitor tv soundbar internal speakers",
        notes: "88 Hz enclosure protection + clear vocal dialogue lift for monitor and TV speakers",
        hpf: 88.0,
        bass: (2.6, 105.0, 0.82),
        tone: (-1.6, 2.5, 2.2, 7400.0, 1.0, 0.42),
        stage: (0.0, 1.12),
        eq: [-4.0, -1.5, 1.5, 1.0, -0.5, 0.5, 1.8, 2.0, 1.2, 0.5],
        power: (150.0, 185.0),
        safe: (0, -0.5, true, 100)
    },
    dev! {
        id: "generic_usb_dac",
        brand: "Generic",
        model: "Generic External USB DAC / Hi-Fi Interface",
        short: "Hi-Res DAC",
        cat: DeviceCategory::UsbDacInterface,
        kw: "usb dac hi-res dongle amplifier interface lineout",
        notes: "Clean ultra-low-distortion hi-res tuning with dynamic peak headroom up to 200%",
        hpf: 20.0,
        bass: (2.4, 60.0, 0.62),
        tone: (-1.0, 1.2, 2.6, 5400.0, 2.0, 0.16),
        stage: (0.04, 1.12),
        eq: [0.2, 0.4, 0.0, -0.8, 0.0, 0.5, 1.2, 1.6, 1.8, 1.6],
        power: (170.0, 200.0),
        safe: (0, -0.20, true, 100)
    },
    dev! {
        id: "mobo_alc_hiend",
        brand: "Generic",
        model: "Motherboard Built-In DAC (Realtek ALC897 / ALC1220 / ALC4080 Max)",
        short: "Mobo DAC Max",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "realtek alc897 alc1220 alc4080 mobo motherboard onboard built-in dac analog lineout pch",
        notes: "Unlocks onboard DAC full 200% headroom, removes 260 Hz op-amp boxiness, opens 5-16 kHz air & 1.36x holographic imaging",
        hpf: 24.0,
        bass: (3.6, 56.0, 0.72),
        tone: (-2.2, 2.4, 4.4, 5000.0, 3.2, 0.16),
        stage: (0.02, 1.36),
        eq: [0.8, 1.2, -0.5, -2.0, 0.0, 1.0, 2.4, 3.0, 3.4, 3.2],
        power: (185.0, 200.0),
        safe: (0, -0.15, true, 100)
    },

    // --- LOGITECH (Speakers + Headsets) ---
    dev! {
        id: "logitech_z623",
        brand: "Logitech",
        model: "Z623 2.1 (200W THX Speaker + Subwoofer)",
        short: "Logi Z623 2.1",
        cat: DeviceCategory::Desktop21Sub,
        kw: "logitech z623 z-623 200w 400w thx 2.1 subwoofer speakers analog lineout",
        notes: "Calibrated for Z623 200W RMS 2.1: tight 7\" sub slam, -2.2 dB desk boom cut, crisp open 5 kHz satellite highs & 200% headroom",
        hpf: 30.0,
        bass: (4.4, 56.0, 0.76),
        tone: (-2.2, 2.0, 3.8, 5200.0, 2.8, 0.18),
        stage: (0.0, 1.24),
        eq: [-0.5, 2.0, 0.4, -2.0, -0.2, 0.8, 1.8, 2.6, 2.6, 2.2],
        power: (180.0, 200.0),
        safe: (0, -0.18, true, 100)
    },
    dev! {
        id: "logitech_z625",
        brand: "Logitech",
        model: "Z625 2.1 Optical THX (200W)",
        short: "Logi Z625",
        cat: DeviceCategory::Desktop21Sub,
        kw: "logitech z625 optical thx 2.1 200w subwoofer",
        notes: "THX 2.1 Hi-End tuning: cleans upper-bass transition and opens crisp 2.5\" satellite sparkle & air",
        hpf: 30.0,
        bass: (4.2, 56.0, 0.76),
        tone: (-2.2, 2.0, 4.0, 5000.0, 3.0, 0.18),
        stage: (0.0, 1.28),
        eq: [-0.5, 1.8, 0.4, -2.0, -0.2, 0.8, 1.8, 2.8, 2.8, 2.4],
        power: (185.0, 200.0),
        safe: (0, -0.15, true, 100)
    },
    dev! {
        id: "logitech_z906",
        brand: "Logitech",
        model: "Z906 5.1 THX Surround (500W)",
        short: "Logi Z906",
        cat: DeviceCategory::Desktop21Sub,
        kw: "logitech z906 thx 500w 5.1 surround subwoofer",
        notes: "Deep cinema headroom + crisp dialogue projection for Z906 8\" long-throw sub",
        hpf: 30.0,
        bass: (3.8, 56.0, 0.72),
        tone: (-1.5, 1.6, 2.2, 8200.0, 1.5, 0.32),
        stage: (0.0, 1.12),
        eq: [-0.5, 1.5, 0.5, -1.2, 0.0, 0.6, 1.5, 1.8, 1.5, 1.0],
        power: (180.0, 200.0),
        safe: (0, -0.2, true, 100)
    },
    dev! {
        id: "logitech_z407",
        brand: "Logitech",
        model: "Z407 Bluetooth 2.1 Desktop + Subwoofer",
        short: "Logi Z407",
        cat: DeviceCategory::Desktop21Sub,
        kw: "logitech z407 bluetooth usb 2.1 subwoofer speakers",
        notes: "Controls Z407 down-firing sub port resonance at 45 Hz while brightening wireless satellites",
        hpf: 40.0,
        bass: (3.5, 65.0, 0.76),
        tone: (-1.8, 1.6, 2.6, 7600.0, 1.4, 0.35),
        stage: (0.0, 1.10),
        eq: [-2.0, 1.5, 0.0, -1.5, 0.0, 0.8, 1.5, 2.0, 1.5, 0.8],
        power: (165.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "logitech_z533",
        brand: "Logitech",
        model: "Z533 / Z333 / Z313 2.1 Multimedia Speakers",
        short: "Logi Z533/Z333",
        cat: DeviceCategory::Desktop21Sub,
        kw: "logitech z533 z333 z313 z213 2.1 subwoofer",
        notes: "Tightens compact 2.1 enclosures above 46 Hz & recovers recessed 2-4 kHz satellite vocals",
        hpf: 46.0,
        bass: (3.2, 72.0, 0.80),
        tone: (-2.0, 1.8, 2.4, 7200.0, 1.2, 0.38),
        stage: (0.0, 1.08),
        eq: [-3.0, 1.0, 0.5, -1.5, 0.2, 1.0, 1.6, 1.8, 1.4, 0.6],
        power: (155.0, 190.0),
        safe: (0, -0.4, true, 100)
    },
    dev! {
        id: "logitech_z200",
        brand: "Logitech",
        model: "Z200 / Z150 / Pebble-class 2.0 Desktop Speakers",
        short: "Logi Z200 2.0",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "logitech z200 z150 z120 2.0 compact speakers",
        notes: "78 Hz driver guard prevents buzz while lifting warm mid-bass and clear speech",
        hpf: 78.0,
        bass: (2.8, 110.0, 0.84),
        tone: (-1.4, 2.0, 2.2, 7200.0, 1.0, 0.40),
        stage: (0.0, 1.08),
        eq: [-4.5, -1.5, 1.8, 0.8, -0.5, 0.5, 1.5, 1.8, 1.2, 0.4],
        power: (145.0, 175.0),
        safe: (0, -0.6, true, 100)
    },
    dev! {
        id: "logitech_pro_x_wireless",
        brand: "Logitech",
        model: "PRO X Wireless / Lightspeed (Deep Tactile + 3D Stage)",
        short: "Logi PRO X",
        cat: DeviceCategory::GamingHeadset,
        kw: "logitech g pro x wireless lightspeed 2 gaming headset 046d 0aba 0aaa 0afb wide stage dts",
        notes: "Calibrated for PRO-G 50mm closed drivers: deep 48 Hz sub extension, -2.4 dB cup resonance cut, crisp pinna air & excursion protection",
        hpf: 24.0,
        bass: (5.6, 50.0, 0.82),
        tone: (-2.4, 2.2, 3.8, 5200.0, 2.8, 0.18),
        stage: (0.04, 1.48),
        eq: [1.4, 2.0, 0.0, -2.4, 0.2, 0.8, 1.8, 2.6, 2.6, 2.2],
        power: (176.0, 195.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "logitech_pro_x_dtsx",
        brand: "Logitech",
        model: "PRO X Lightspeed — DTS:X 7.1 + Deep Felt Sub",
        short: "PRO X DTS:X",
        cat: DeviceCategory::GamingHeadset,
        kw: "logitech g pro x lightspeed dts x headphone 7.1 surround 5.1 gaming deep sub",
        notes: "Enables 7.1 DTS:X Headphone X2 + 46 Hz tactile chest sub-bass on PRO-G 50mm drivers with safe excursion servo limiting",
        hpf: 24.0,
        bass: (7.4, 46.0, 0.86),
        tone: (-2.4, 2.4, 4.0, 5000.0, 3.0, 0.18),
        stage: (0.04, 1.52),
        eq: [2.2, 2.8, 0.4, -2.4, 0.2, 0.8, 2.0, 2.8, 2.8, 2.4],
        power: (182.0, 195.0),
        safe: (0, -0.28, true, 100)
    },
    dev! {
        id: "logitech_pro_x_rebass",
        brand: "Logitech",
        model: "PRO X Wireless / Lightspeed — Clean Rebass & Wide Stage",
        short: "PRO X Rebass",
        cat: DeviceCategory::GamingHeadset,
        kw: "logitech g pro x wireless lightspeed rebass deep bass wide 3d headset",
        notes: "Built for deep sub-bass feel on PRO-G 50mm: +8.2 dB sub-48Hz weight + 1.56x open stage + servo excursion ducking so coils & cones stay cool",
        hpf: 24.0,
        bass: (8.2, 46.0, 0.88),
        tone: (-2.6, 2.2, 3.8, 5200.0, 2.8, 0.18),
        stage: (0.03, 1.56),
        eq: [2.4, 3.0, 0.4, -2.4, 0.2, 0.8, 1.8, 2.6, 2.6, 2.2],
        power: (180.0, 195.0),
        safe: (0, -0.30, true, 100)
    },
    dev! {
        id: "logitech_g733_g535",
        brand: "Logitech",
        model: "G733 / G535 / G935 Wireless Gaming Headset",
        short: "Logi G733/535",
        cat: DeviceCategory::GamingHeadset,
        kw: "logitech g733 g535 g935 g635 wireless gaming headset",
        notes: "Smooths peaky 5-7 kHz upper mids while expanding imaging width",
        hpf: 28.0,
        bass: (3.4, 68.0, 0.70),
        tone: (-1.4, 1.2, 1.8, 8400.0, 1.5, 0.46),
        stage: (0.14, 1.12),
        eq: [0.5, 1.4, 0.0, -1.2, 0.2, 0.5, 1.0, 0.5, 1.2, 1.4],
        power: (150.0, 190.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "logitech_g435_85db",
        brand: "Logitech",
        model: "G435 Lightspeed (85 dB Safe Limiter Profile)",
        short: "Logi G435 85dB",
        cat: DeviceCategory::KidsSafeHeadphones,
        kw: "logitech g435 lightspeed bluetooth 85db safe headset",
        notes: "Matches G435 safe 85 dB SPL mode with crisp vocal articulation",
        hpf: 34.0,
        bass: (2.5, 72.0, 0.74),
        tone: (-1.0, 1.8, 2.0, 7800.0, 1.0, 0.45),
        stage: (0.12, 1.06),
        eq: [0.0, 0.8, 0.0, -0.8, 0.2, 0.6, 1.2, 1.4, 1.0, 0.5],
        power: (125.0, 145.0),
        safe: (85, -5.5, true, 92)
    },

    // --- PHILIPS (Including TAK5500AL Kids ANC 75dB & 85dB Travel Mode) ---
    dev! {
        id: "philips_tak5500al_safe75",
        brand: "Philips",
        model: "TAK5500AL Kids ANC (Safe 75 dB Mode)",
        short: "TAK5500 75dB",
        cat: DeviceCategory::KidsSafeHeadphones,
        kw: "philips tak5500 tak5500al tak 5500 kids anc bluetooth 75db safe hearing",
        notes: "Philips TAK5500AL Safe 75 dB mode: hard -11.0 dBFS SPL ceiling protects kids' hearing while vocal lift & adaptive normalizer keep stories crystal clear",
        hpf: 36.0,
        bass: (1.6, 82.0, 0.78),
        tone: (-0.8, 2.0, 1.2, 7400.0, 0.2, 0.58),
        stage: (0.12, 1.02),
        eq: [-1.0, 0.5, 0.5, -0.5, 0.5, 1.0, 1.6, 1.0, 0.2, -0.5],
        power: (115.0, 125.0),
        safe: (75, -11.0, true, 85)
    },
    dev! {
        id: "philips_tak5500al_travel85",
        brand: "Philips",
        model: "TAK5500AL Kids ANC (Travel 85 dB Mode)",
        short: "TAK5500 85dB",
        cat: DeviceCategory::KidsSafeHeadphones,
        kw: "philips tak5500 tak5500al tak 5500 kids anc bluetooth 85db travel flight car",
        notes: "Philips TAK5500AL Travel 85 dB mode: -5.5 dBFS travel ceiling overcomes cabin noise cleanly while preventing sudden audio spikes",
        hpf: 40.0,
        bass: (2.4, 78.0, 0.76),
        tone: (-1.4, 2.4, 1.8, 7600.0, 0.8, 0.50),
        stage: (0.14, 1.04),
        eq: [-1.0, 0.5, 0.5, -1.0, 0.4, 1.0, 1.8, 1.4, 0.8, 0.0],
        power: (125.0, 145.0),
        safe: (85, -5.5, true, 92)
    },
    dev! {
        id: "philips_fidelio_x2hr",
        brand: "Philips",
        model: "Fidelio X2HR / X3 / L3 Open-Back Audiophile",
        short: "Fidelio X2/X3",
        cat: DeviceCategory::StudioHeadphones,
        kw: "philips fidelio x2hr x2 x3 l3 open back audiophile headphones",
        notes: "Controls mid-bass bloom and softens 5.5-8 kHz treble grain on X2HR/X3",
        hpf: 20.0,
        bass: (2.2, 60.0, 0.65),
        tone: (-1.5, 1.4, 0.8, 9200.0, 1.6, 0.52),
        stage: (0.10, 1.04),
        eq: [1.5, 0.8, -1.2, -1.4, 0.2, 0.6, 1.2, 0.4, -1.5, 1.5],
        power: (155.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "philips_shp9500",
        brand: "Philips",
        model: "SHP9500 / SHP9600 HiFi Stereo Headphones",
        short: "Philips SHP9500",
        cat: DeviceCategory::StudioHeadphones,
        kw: "philips shp9500 shp9600 studio headphones",
        notes: "Adds natural sub-bass extension to open SHP9500 drivers while smoothing 6 kHz brightness",
        hpf: 22.0,
        bass: (4.2, 68.0, 0.65),
        tone: (-0.5, 0.8, 0.5, 9500.0, 0.8, 0.55),
        stage: (0.12, 1.04),
        eq: [2.8, 1.8, 0.5, -0.4, 0.0, 0.0, 0.5, -0.8, -1.2, 0.5],
        power: (155.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "philips_tah8506",
        brand: "Philips",
        model: "TAH8506 / TAH6506 / TAT Wireless ANC",
        short: "Philips TAH/TAT",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "philips tah8506 tah6506 tah4205 tat bluetooth anc",
        notes: "Balanced consumer ANC tuning with clean vocal clarity",
        hpf: 28.0,
        bass: (2.6, 68.0, 0.70),
        tone: (-1.6, 1.4, 2.2, 7800.0, 1.2, 0.40),
        stage: (0.16, 1.06),
        eq: [0.5, 0.8, -0.5, -1.2, 0.0, 0.5, 1.0, 1.4, 1.2, 0.8],
        power: (145.0, 185.0),
        safe: (0, -0.3, true, 100)
    },

    // --- SONY ---
    dev! {
        id: "sony_wh1000xm5",
        brand: "Sony",
        model: "WH-1000XM5 / WH-1000XM4 Wireless ANC",
        short: "Sony XM5/XM4",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "sony wh-1000xm5 wh1000xm5 xm4 xm3 wh-1000 bluetooth anc headphones",
        notes: "Tames Sony's warm 125-250 Hz stock bloom and lifts 3-12 kHz Harman sparkle & stage",
        hpf: 24.0,
        bass: (1.5, 58.0, 0.72),
        tone: (-2.8, 1.8, 3.0, 7400.0, 2.0, 0.35),
        stage: (0.16, 1.12),
        eq: [0.8, -1.2, -2.5, -2.2, -0.5, 0.5, 1.6, 2.4, 2.2, 1.6],
        power: (150.0, 190.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "sony_wf1000xm5",
        brand: "Sony",
        model: "WF-1000XM5 / WF-1000XM4 / LinkBuds S TWS",
        short: "Sony WF-XM5",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "sony wf-1000xm5 wf1000xm4 linkbuds s tws earbuds bluetooth",
        notes: "Dynamic Driver X balanced curve: clean sub-bass, relaxed ear gain & airy highs",
        hpf: 30.0,
        bass: (2.2, 62.0, 0.68),
        tone: (-1.8, 1.5, 2.4, 8000.0, 1.8, 0.42),
        stage: (0.18, 1.08),
        eq: [0.5, 0.5, -1.0, -1.5, 0.0, 0.5, 1.4, 1.8, 1.6, 1.2],
        power: (140.0, 180.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "sony_ult_wear",
        brand: "Sony",
        model: "ULT WEAR / WH-XB910N Extra Bass",
        short: "Sony ULT/XB",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "sony ult wear wh-xb910n xb900n extra bass headphones",
        notes: "Prevents extra-bass mud saturation while recovering clear vocals & shimmering hi-hats",
        hpf: 26.0,
        bass: (0.8, 55.0, 0.78),
        tone: (-3.2, 2.2, 3.4, 7200.0, 2.2, 0.36),
        stage: (0.15, 1.12),
        eq: [0.0, -2.2, -3.2, -2.5, -0.5, 0.8, 2.0, 2.8, 2.5, 1.8],
        power: (145.0, 185.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "sony_mdr_7506",
        brand: "Sony",
        model: "MDR-7506 / MDR-CD900ST Studio Monitor",
        short: "Sony MDR-7506",
        cat: DeviceCategory::StudioHeadphones,
        kw: "sony mdr-7506 7506 mdr cd900st studio monitor",
        notes: "Fills sub-bass weight and smooths 3.5 kHz studio edge for long mixing/listening sessions",
        hpf: 20.0,
        bass: (3.2, 65.0, 0.62),
        tone: (-0.4, 0.4, 0.6, 9500.0, 1.0, 0.48),
        stage: (0.14, 1.04),
        eq: [1.8, 1.2, 0.2, -0.5, 0.0, 0.4, -0.5, -1.6, 0.5, 1.0],
        power: (155.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "sony_srs_speaker",
        brand: "Sony",
        model: "SRS-XG / SRS-XB Portable Bluetooth Speakers",
        short: "Sony SRS Spk",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "sony srs xg500 xg300 xb43 xb33 ult field bluetooth speaker",
        notes: "52 Hz passive-radiator excursion control prevents port buzz at high loudness",
        hpf: 52.0,
        bass: (2.8, 72.0, 0.78),
        tone: (-1.6, 1.6, 2.6, 7600.0, 1.8, 0.34),
        stage: (0.0, 1.14),
        eq: [-2.0, 1.0, 0.5, -1.2, 0.0, 0.5, 1.5, 2.2, 2.0, 1.0],
        power: (160.0, 195.0),
        safe: (0, -0.4, true, 100)
    },

    // --- SENNHEISER ---
    dev! {
        id: "sennheiser_hd600",
        brand: "Sennheiser",
        model: "HD 600 / HD 650 / HD 6XX Reference Open-Back",
        short: "Senn HD 600/650",
        cat: DeviceCategory::StudioHeadphones,
        kw: "sennheiser hd600 hd650 hd6xx hd 600 650 reference audiophile",
        notes: "Linear sub-bass extension below 50 Hz + subtle HD6x0 veil lift with zero grain",
        hpf: 18.0,
        bass: (3.6, 58.0, 0.58),
        tone: (-0.6, 0.6, 1.4, 8800.0, 1.6, 0.26),
        stage: (0.14, 1.08),
        eq: [2.8, 1.8, 0.0, -0.8, 0.0, 0.0, 0.4, 1.0, 1.6, 1.8],
        power: (165.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "sennheiser_hd560s",
        brand: "Sennheiser",
        model: "HD 560S / HD 599 / HD 598",
        short: "Senn HD 560S",
        cat: DeviceCategory::StudioHeadphones,
        kw: "sennheiser hd560s hd599 hd598 open audiophile headphones",
        notes: "Adds sub-bass weight and gently smooths 4.5 kHz analytical forwardness",
        hpf: 20.0,
        bass: (3.0, 62.0, 0.62),
        tone: (-0.5, 0.4, 0.8, 9200.0, 1.0, 0.44),
        stage: (0.12, 1.04),
        eq: [2.0, 1.2, 0.0, -0.5, 0.0, 0.2, 0.2, -1.2, 0.4, 1.0],
        power: (160.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "sennheiser_hd800s",
        brand: "Sennheiser",
        model: "HD 800 S Flagship Open-Back",
        short: "Senn HD 800S",
        cat: DeviceCategory::StudioHeadphones,
        kw: "sennheiser hd800 hd800s flagship hi-end audiophile",
        notes: "Low-shelf punch + gentle 6 kHz resonator polish preserving iconic soundstage",
        hpf: 18.0,
        bass: (3.8, 60.0, 0.58),
        tone: (0.0, 0.8, 0.0, 9600.0, 0.6, 0.46),
        stage: (0.08, 1.0),
        eq: [2.5, 2.0, 0.5, 0.0, 0.0, 0.5, 1.2, -1.0, -2.0, 0.5],
        power: (160.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "sennheiser_momentum4",
        brand: "Sennheiser",
        model: "Momentum 4 / Accentum Plus Wireless ANC",
        short: "Senn Momentum 4",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "sennheiser momentum 4 accentum plus bluetooth anc headphones",
        notes: "Cleans V-shaped 60-180 Hz boom while spotlighting vocal texture and airy sparkle",
        hpf: 24.0,
        bass: (1.6, 58.0, 0.70),
        tone: (-2.2, 1.8, 2.0, 8200.0, 1.4, 0.36),
        stage: (0.16, 1.08),
        eq: [0.0, -1.5, -2.0, -1.6, 0.0, 0.6, 1.5, 1.8, 1.4, 1.2],
        power: (150.0, 190.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "sennheiser_ie",
        brand: "Sennheiser",
        model: "IE 200 / IE 600 / IE 300 Audiophile IEM",
        short: "Senn IE IEM",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "sennheiser ie200 ie300 ie600 ie900 iem in-ear",
        notes: "Balances warm single-DD slam while soothing 7 kHz pinna peak",
        hpf: 24.0,
        bass: (2.2, 62.0, 0.64),
        tone: (-1.0, 1.2, 1.0, 8800.0, 1.0, 0.52),
        stage: (0.16, 1.06),
        eq: [0.8, 0.4, -0.8, -1.0, 0.2, 0.8, 1.4, 0.8, -1.0, 1.0],
        power: (140.0, 180.0),
        safe: (0, -0.4, true, 100)
    },

    // --- ONEPLUS ---
    dev! {
        id: "oneplus_buds_pro",
        brand: "OnePlus",
        model: "Buds Pro 3 / Buds Pro 2 (Dynaudio Dual Driver)",
        short: "OnePlus Pro 3/2",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "oneplus buds pro 3 buds pro 2 dynaudio lhdc tws earbuds",
        notes: "Tames elevated stock sub-bass and smooths planar tweeter sibilance",
        hpf: 28.0,
        bass: (1.6, 58.0, 0.72),
        tone: (-1.8, 1.6, 1.4, 8400.0, 1.2, 0.52),
        stage: (0.18, 1.08),
        eq: [0.0, -1.2, -1.6, -1.2, 0.2, 0.8, 1.4, 1.2, -0.6, 1.0],
        power: (138.0, 175.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "oneplus_buds_nord",
        brand: "OnePlus",
        model: "Buds 3 / Nord Buds 3 Pro / Bullets Wireless Z2",
        short: "OnePlus Buds/Nord",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "oneplus buds 3 nord buds 2 3 pro bullets wireless z2 tws",
        notes: "Reduces upper-bass resonance and brings vocal mids cleanly forward",
        hpf: 34.0,
        bass: (2.0, 64.0, 0.74),
        tone: (-2.2, 2.0, 2.2, 7800.0, 1.4, 0.48),
        stage: (0.18, 1.06),
        eq: [-0.5, -1.0, -1.5, -1.6, 0.2, 0.8, 1.6, 1.8, 1.2, 0.8],
        power: (140.0, 175.0),
        safe: (0, -0.4, true, 100)
    },

    // --- JBL ---
    dev! {
        id: "jbl_headphones_anc",
        brand: "JBL",
        model: "Tour One M2 / Tour Pro 2 / Tune 770NC / Live 770NC",
        short: "JBL ANC",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "jbl tour one m2 tour pro 2 tune 770nc 760nc 510bt live 770nc 660nc",
        notes: "Follows JBL Signature curve with controlled Pure Bass and de-sibilance polish",
        hpf: 26.0,
        bass: (2.2, 62.0, 0.72),
        tone: (-1.4, 1.2, 2.0, 8200.0, 1.4, 0.42),
        stage: (0.16, 1.08),
        eq: [0.5, 0.4, -0.8, -1.2, 0.0, 0.4, 1.0, 1.4, 1.2, 1.0],
        power: (150.0, 185.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "jbl_quantum",
        brand: "JBL",
        model: "Quantum ONE / 910 / 810 / 400 Gaming Headset",
        short: "JBL Quantum",
        cat: DeviceCategory::GamingHeadset,
        kw: "jbl quantum one 910 810 610 400 100 gaming headset",
        notes: "QuantumSOUND gaming clarity: sub-bass punch cleanly isolated from tactical vocals",
        hpf: 26.0,
        bass: (3.0, 64.0, 0.74),
        tone: (-1.6, 1.8, 2.2, 7600.0, 1.4, 0.40),
        stage: (0.12, 1.14),
        eq: [0.5, 0.8, -0.6, -1.4, 0.0, 0.6, 1.6, 2.0, 1.4, 1.0],
        power: (155.0, 190.0),
        safe: (0, -0.3, true, 100)
    },
    // --- JBL Portable Go Series ---
    dev! {
        id: "jbl_go_1",
        brand: "JBL",
        model: "Go (1st Gen Micro Bluetooth Speaker)",
        short: "JBL Go",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl go 1 micro mini portable bluetooth speaker",
        notes: "110 Hz micro-driver protection removes cone slap while warming punchy upper-bass & vocals",
        hpf: 110.0,
        bass: (2.2, 128.0, 0.80),
        tone: (-1.4, 2.2, 2.2, 7400.0, 1.2, 0.42),
        stage: (0.0, 1.06),
        eq: [-6.0, -3.5, 1.2, 1.6, -0.8, 0.8, 1.8, 2.0, 1.5, 0.8],
        power: (145.0, 175.0),
        safe: (0, -0.5, true, 98)
    },
    dev! {
        id: "jbl_go_2",
        brand: "JBL",
        model: "Go 2 Waterproof Portable Speaker",
        short: "JBL Go 2",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl go 2 go2 ipx7 waterproof portable bluetooth speaker",
        notes: "105 Hz excursion guard keeps IPX7 membrane clean with fuller low-mid chest",
        hpf: 105.0,
        bass: (2.4, 120.0, 0.80),
        tone: (-1.4, 2.0, 2.2, 7600.0, 1.3, 0.40),
        stage: (0.0, 1.06),
        eq: [-5.5, -3.0, 1.4, 1.5, -0.6, 0.8, 1.7, 1.9, 1.5, 0.8],
        power: (150.0, 180.0),
        safe: (0, -0.5, true, 98)
    },
    dev! {
        id: "jbl_go_3",
        brand: "JBL",
        model: "Go 3 / Go 3 Eco Racetrack Speaker",
        short: "JBL Go 3",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl go 3 go3 eco racetrack ip67 portable bluetooth speaker",
        notes: "92 Hz HPF + 108 Hz bass boost unlocks Go 3 racetrack radiator punch without buzzing",
        hpf: 92.0,
        bass: (2.8, 108.0, 0.82),
        tone: (-1.5, 1.9, 2.3, 7600.0, 1.4, 0.38),
        stage: (0.0, 1.08),
        eq: [-4.8, -1.8, 1.6, 1.2, -0.5, 0.8, 1.6, 2.0, 1.6, 0.9],
        power: (155.0, 185.0),
        safe: (0, -0.45, true, 100)
    },
    dev! {
        id: "jbl_go_4",
        brand: "JBL",
        model: "Go 4 Auracast Ultra-Portable Speaker",
        short: "JBL Go 4",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl go 4 go4 auracast ip67 portable bluetooth speaker",
        notes: "86 Hz HPF tailored for Go 4 extended radiator depth and crisp upper sparkle",
        hpf: 86.0,
        bass: (3.0, 102.0, 0.80),
        tone: (-1.5, 1.8, 2.4, 7800.0, 1.5, 0.36),
        stage: (0.0, 1.10),
        eq: [-4.2, -1.2, 1.8, 1.0, -0.4, 0.7, 1.6, 2.0, 1.7, 1.0],
        power: (160.0, 188.0),
        safe: (0, -0.4, true, 100)
    },

    // --- JBL Clip Series ---
    dev! {
        id: "jbl_clip_1",
        brand: "JBL",
        model: "Clip / Clip+ Ultra-Compact Carabiner Speaker",
        short: "JBL Clip",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl clip clip+ plus 1 micro carabiner bluetooth speaker",
        notes: "108 Hz protection keeps first-gen 40mm Clip clear and articulate outdoors",
        hpf: 108.0,
        bass: (2.2, 124.0, 0.80),
        tone: (-1.4, 2.2, 2.1, 7400.0, 1.1, 0.42),
        stage: (0.0, 1.06),
        eq: [-5.8, -3.2, 1.2, 1.5, -0.6, 0.8, 1.8, 1.9, 1.4, 0.7],
        power: (145.0, 175.0),
        safe: (0, -0.5, true, 98)
    },
    dev! {
        id: "jbl_clip_2",
        brand: "JBL",
        model: "Clip 2 Waterproof Carabiner Speaker",
        short: "JBL Clip 2",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl clip 2 clip2 waterproof ipx7 bluetooth speaker",
        notes: "100 Hz excursion floor balances Clip 2 rugged outdoors response",
        hpf: 100.0,
        bass: (2.4, 118.0, 0.80),
        tone: (-1.4, 2.0, 2.2, 7500.0, 1.2, 0.40),
        stage: (0.0, 1.06),
        eq: [-5.2, -2.6, 1.3, 1.4, -0.5, 0.8, 1.7, 1.9, 1.4, 0.8],
        power: (150.0, 180.0),
        safe: (0, -0.45, true, 98)
    },
    dev! {
        id: "jbl_clip_3",
        brand: "JBL",
        model: "Clip 3 Portable Bluetooth Speaker",
        short: "JBL Clip 3",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl clip 3 clip3 ipx7 portable bluetooth speaker",
        notes: "95 Hz HPF adds punch to Clip 3 enclosed driver without distortion",
        hpf: 95.0,
        bass: (2.6, 112.0, 0.80),
        tone: (-1.5, 1.9, 2.2, 7600.0, 1.3, 0.39),
        stage: (0.0, 1.08),
        eq: [-4.6, -2.0, 1.5, 1.2, -0.4, 0.7, 1.6, 1.9, 1.5, 0.9],
        power: (155.0, 184.0),
        safe: (0, -0.4, true, 100)
    },
    dev! {
        id: "jbl_clip_4",
        brand: "JBL",
        model: "Clip 4 / Clip 4 Eco Racetrack Speaker",
        short: "JBL Clip 4",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl clip 4 clip4 eco racetrack ip67 bluetooth speaker",
        notes: "85 Hz bass guard lets Clip 4 Pro Sound hit hard while protecting the oval radiator",
        hpf: 85.0,
        bass: (2.9, 98.0, 0.80),
        tone: (-1.5, 1.8, 2.4, 7800.0, 1.5, 0.37),
        stage: (0.0, 1.10),
        eq: [-4.0, -1.0, 1.6, 1.0, -0.4, 0.7, 1.6, 2.0, 1.6, 1.0],
        power: (160.0, 188.0),
        safe: (0, -0.4, true, 100)
    },
    dev! {
        id: "jbl_clip_5",
        brand: "JBL",
        model: "Clip 5 Auracast Carabiner Speaker",
        short: "JBL Clip 5",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl clip 5 clip5 auracast ip67 pro sound bluetooth speaker",
        notes: "80 Hz low-end control tailored for Clip 5 larger excursion driver and open treble",
        hpf: 80.0,
        bass: (3.1, 92.0, 0.79),
        tone: (-1.5, 1.8, 2.5, 8000.0, 1.6, 0.35),
        stage: (0.0, 1.12),
        eq: [-3.6, -0.6, 1.6, 0.8, -0.3, 0.7, 1.6, 2.0, 1.7, 1.1],
        power: (164.0, 190.0),
        safe: (0, -0.35, true, 100)
    },

    // --- JBL Flip Series ---
    dev! {
        id: "jbl_flip_1",
        brand: "JBL",
        model: "Flip (1st Gen Dual-Driver BT Speaker)",
        short: "JBL Flip 1",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl flip 1st gen first portable stereo bluetooth speaker",
        notes: "85 Hz HPF gives early dual-40mm Flip crisp mids and fatigue-free stereo headroom",
        hpf: 85.0,
        bass: (2.4, 100.0, 0.78),
        tone: (-1.4, 1.8, 2.1, 7600.0, 1.2, 0.39),
        stage: (0.0, 1.08),
        eq: [-3.8, -1.2, 1.4, 0.8, -0.4, 0.6, 1.5, 1.8, 1.4, 0.8],
        power: (152.0, 182.0),
        safe: (0, -0.4, true, 100)
    },
    dev! {
        id: "jbl_flip_2",
        brand: "JBL",
        model: "Flip 2 Portable Stereo Speaker",
        short: "JBL Flip 2",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl flip 2 flip2 bass port stereo bluetooth speaker",
        notes: "80 Hz guard tames rear port puffing and keeps Flip 2 vocal range warm",
        hpf: 80.0,
        bass: (2.6, 95.0, 0.78),
        tone: (-1.5, 1.8, 2.2, 7600.0, 1.3, 0.38),
        stage: (0.0, 1.09),
        eq: [-3.4, -0.6, 1.4, 0.6, -0.3, 0.6, 1.5, 1.8, 1.5, 0.9],
        power: (155.0, 185.0),
        safe: (0, -0.4, true, 100)
    },
    dev! {
        id: "jbl_flip_3",
        brand: "JBL",
        model: "Flip 3 / Flip 3 SE Stealth Portable Speaker",
        short: "JBL Flip 3",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl flip 3 flip3 stealth radiator stereo bluetooth speaker",
        notes: "74 Hz radiator guard delivers deep portable warmth with zero chuffing",
        hpf: 74.0,
        bass: (2.8, 86.0, 0.78),
        tone: (-1.5, 1.7, 2.2, 7700.0, 1.4, 0.37),
        stage: (0.0, 1.10),
        eq: [-3.0, 0.0, 1.2, -0.2, 0.0, 0.6, 1.5, 1.8, 1.5, 0.9],
        power: (158.0, 188.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "jbl_flip_4",
        brand: "JBL",
        model: "Flip 4 Waterproof Dual-Radiator Speaker",
        short: "JBL Flip 4",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl flip 4 flip4 ipx7 connect+ waterproof bluetooth speaker",
        notes: "68 Hz low-end floor unlocks tight outdoor bass while lifting upper vocal air",
        hpf: 68.0,
        bass: (3.0, 80.0, 0.78),
        tone: (-1.6, 1.7, 2.3, 7800.0, 1.5, 0.36),
        stage: (0.0, 1.12),
        eq: [-2.6, 0.6, 1.2, -0.6, 0.0, 0.6, 1.5, 1.8, 1.6, 1.0],
        power: (162.0, 192.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "jbl_flip_5",
        brand: "JBL",
        model: "Flip 5 Racetrack 20W Portable Speaker",
        short: "JBL Flip 5",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl flip 5 flip5 eco racetrack partyboost 20w bluetooth speaker",
        notes: "62 Hz racetrack tuning focuses power into 65-110 Hz punch with crisp top-end compensation",
        hpf: 62.0,
        bass: (3.2, 74.0, 0.78),
        tone: (-1.6, 1.7, 2.6, 7600.0, 1.7, 0.35),
        stage: (0.0, 1.12),
        eq: [-2.2, 1.0, 1.0, -0.8, 0.0, 0.6, 1.6, 2.0, 1.8, 1.2],
        power: (165.0, 195.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "jbl_flip_6",
        brand: "JBL",
        model: "Flip 6 2-Way Woofer + Tweeter Speaker",
        short: "JBL Flip 6",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl flip 6 flip6 2-way tweeter partyboost bluetooth speaker",
        notes: "58 Hz sub guard balances Flip 6 dedicated tweeter with tight deep racetrack bass",
        hpf: 58.0,
        bass: (3.3, 70.0, 0.77),
        tone: (-1.6, 1.6, 2.3, 8000.0, 1.6, 0.34),
        stage: (0.0, 1.13),
        eq: [-2.0, 1.2, 0.9, -1.0, 0.0, 0.5, 1.4, 1.8, 1.6, 1.1],
        power: (168.0, 196.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "jbl_flip_7",
        brand: "JBL",
        model: "Flip 7 AI Sound Boost Lossless USB-C Speaker",
        short: "JBL Flip 7",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl flip 7 flip7 ai sound boost auracast usb-c lossless bluetooth speaker",
        notes: "56 Hz radiator ceiling preserves clean headroom at max Flip 7 AI Sound Boost levels",
        hpf: 56.0,
        bass: (3.4, 68.0, 0.76),
        tone: (-1.6, 1.6, 2.4, 8200.0, 1.6, 0.33),
        stage: (0.0, 1.14),
        eq: [-1.8, 1.3, 0.8, -1.0, 0.0, 0.5, 1.4, 1.8, 1.7, 1.2],
        power: (170.0, 198.0),
        safe: (0, -0.28, true, 100)
    },

    // --- JBL Charge Series ---
    dev! {
        id: "jbl_charge_1",
        brand: "JBL",
        model: "Charge (1st Gen Dual-Bass Port Speaker)",
        short: "JBL Charge 1",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl charge 1 first gen portable powerbank bluetooth speaker",
        notes: "78 Hz guard tightens early Charge port resonance while keeping full midrange balance",
        hpf: 78.0,
        bass: (2.6, 90.0, 0.78),
        tone: (-1.4, 1.8, 2.1, 7600.0, 1.2, 0.38),
        stage: (0.0, 1.10),
        eq: [-3.2, -0.4, 1.2, 0.2, 0.0, 0.6, 1.5, 1.8, 1.4, 0.8],
        power: (155.0, 185.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "jbl_charge_2",
        brand: "JBL",
        model: "Charge 2 / Charge 2+ Passive Radiator Speaker",
        short: "JBL Charge 2+",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl charge 2 charge2+ plus dual radiator bluetooth speaker",
        notes: "70 Hz excursion lock extracts warm low-end weight cleanly on twin passive cones",
        hpf: 70.0,
        bass: (2.9, 82.0, 0.78),
        tone: (-1.5, 1.7, 2.2, 7700.0, 1.3, 0.37),
        stage: (0.0, 1.11),
        eq: [-2.6, 0.5, 1.2, -0.4, 0.0, 0.6, 1.5, 1.8, 1.5, 0.9],
        power: (160.0, 190.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "jbl_charge_3",
        brand: "JBL",
        model: "Charge 3 Dual-50mm IPX7 Stereo Speaker",
        short: "JBL Charge 3",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl charge 3 charge3 20w dual 50mm ipx7 bluetooth speaker",
        notes: "62 Hz sub guard cleans Charge 3 160 Hz warmth bump and clarifies high-hat sparkle",
        hpf: 62.0,
        bass: (3.1, 74.0, 0.78),
        tone: (-1.7, 1.7, 2.3, 7800.0, 1.5, 0.35),
        stage: (0.0, 1.13),
        eq: [-2.2, 0.9, 0.6, -1.1, 0.0, 0.6, 1.5, 1.9, 1.6, 1.0],
        power: (164.0, 194.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "jbl_charge_4",
        brand: "JBL",
        model: "Charge 4 Racetrack 30W Extended-Bass Speaker",
        short: "JBL Charge 4",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl charge 4 charge4 30w racetrack connect+ bluetooth speaker",
        notes: "56 Hz HPF with wide air treble compensation brings sparkling clarity to Charge 4 single-driver stage",
        hpf: 56.0,
        bass: (3.3, 68.0, 0.77),
        tone: (-1.6, 1.7, 2.8, 7600.0, 1.8, 0.34),
        stage: (0.0, 1.14),
        eq: [-1.8, 1.1, 0.8, -1.0, 0.0, 0.6, 1.7, 2.1, 1.9, 1.3],
        power: (168.0, 196.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "jbl_charge_5",
        brand: "JBL",
        model: "Charge 5 2-Way (30W Woofer + 10W Tweeter)",
        short: "JBL Charge 5",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl charge 5 charge5 2-way tweeter partyboost ip67 bluetooth speaker",
        notes: "52 Hz bass control maximizes Charge 5 slam at 200% dynamics with silky tweeter integration",
        hpf: 52.0,
        bass: (3.5, 64.0, 0.76),
        tone: (-1.6, 1.6, 2.3, 8100.0, 1.6, 0.33),
        stage: (0.0, 1.14),
        eq: [-1.6, 1.3, 0.8, -1.0, 0.0, 0.5, 1.4, 1.8, 1.7, 1.1],
        power: (172.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "jbl_charge_5_wifi",
        brand: "JBL",
        model: "Charge 5 Wi-Fi (24-Bit/96kHz Dual-Stream)",
        short: "Charge 5 Wi-Fi",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl charge 5 wi-fi wifi airplay lossless self-tuning bluetooth speaker",
        notes: "50 Hz extended foundation tuned for Charge 5 Wi-Fi ultra-clean 24-bit staging",
        hpf: 50.0,
        bass: (3.4, 62.0, 0.74),
        tone: (-1.5, 1.5, 2.2, 8300.0, 1.6, 0.31),
        stage: (0.0, 1.16),
        eq: [-1.4, 1.3, 0.7, -1.0, 0.0, 0.5, 1.3, 1.7, 1.7, 1.2],
        power: (174.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "jbl_charge_6",
        brand: "JBL",
        model: "Charge 6 AI Sound Boost 2-Way Speaker",
        short: "JBL Charge 6",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl charge 6 charge6 ai sound boost auracast usb-c bluetooth speaker",
        notes: "50 Hz excursion guard keeps Charge 6 ultra-punchy and transparent at full output",
        hpf: 50.0,
        bass: (3.5, 62.0, 0.75),
        tone: (-1.5, 1.6, 2.4, 8200.0, 1.7, 0.32),
        stage: (0.0, 1.16),
        eq: [-1.4, 1.4, 0.8, -1.0, 0.0, 0.5, 1.4, 1.8, 1.7, 1.2],
        power: (176.0, 200.0),
        safe: (0, -0.25, true, 100)
    },

    // --- JBL Xtreme Series (dedicated Xtreme 3 + full family) ---
    dev! {
        id: "jbl_xtreme_1",
        brand: "JBL",
        model: "Xtreme (1st Gen Dual-63mm + Dual-35mm Tweeters)",
        short: "JBL Xtreme 1",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl xtreme 1 first gen original 40w dual woofer bluetooth speaker",
        notes: "52 Hz subsonic guard opens Xtreme 1st-gen chest impact while removing 250 Hz box mud",
        hpf: 52.0,
        bass: (3.4, 64.0, 0.76),
        tone: (-1.8, 1.6, 2.2, 8000.0, 1.5, 0.34),
        stage: (0.0, 1.14),
        eq: [-1.6, 1.3, 0.7, -1.3, 0.0, 0.5, 1.4, 1.8, 1.5, 1.0],
        power: (170.0, 196.0),
        safe: (0, -0.28, true, 100)
    },
    dev! {
        id: "jbl_xtreme_2",
        brand: "JBL",
        model: "Xtreme 2 IPX7 Dual-Radiator Stereo (40W AC)",
        short: "JBL Xtreme 2",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl xtreme 2 xtreme2 ipx7 40w stereo bluetooth speaker",
        notes: "48 Hz bass guard balances Xtreme 2 weighty radiators with sparkling vocal definition",
        hpf: 48.0,
        bass: (3.6, 60.0, 0.75),
        tone: (-1.7, 1.6, 2.3, 8100.0, 1.6, 0.32),
        stage: (0.0, 1.15),
        eq: [-1.2, 1.4, 0.7, -1.2, 0.0, 0.5, 1.4, 1.8, 1.6, 1.1],
        power: (175.0, 198.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "jbl_xtreme_3",
        brand: "JBL",
        model: "Xtreme 3 (100W AC 4-Driver Pro Sound)",
        short: "JBL Xtreme 3",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl xtreme 3 xtreme3 partyboost 4-driver 70mm 20mm 100w bluetooth speaker",
        notes: "Signature 46 Hz tuned excursion protection unleashes Xtreme 3 twin 70mm woofers & 20mm tweeters at full 200% rich stereo dynamics with zero limiter pumping",
        hpf: 46.0,
        bass: (3.8, 58.0, 0.74),
        tone: (-1.7, 1.6, 2.4, 8200.0, 1.7, 0.30),
        stage: (0.0, 1.18),
        eq: [-0.8, 1.6, 0.8, -1.2, 0.1, 0.6, 1.4, 1.9, 1.8, 1.2],
        power: (182.0, 200.0),
        safe: (0, -0.22, true, 100)
    },
    dev! {
        id: "jbl_xtreme_4",
        brand: "JBL",
        model: "Xtreme 4 AI Sound Boost 4-Driver Speaker",
        short: "JBL Xtreme 4",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "jbl xtreme 4 xtreme4 ai sound boost auracast 100w bluetooth speaker",
        notes: "44 Hz deep slam floor + ultra-clean tweeter air maximizes Xtreme 4 AI Sound Boost headroom",
        hpf: 44.0,
        bass: (3.8, 56.0, 0.73),
        tone: (-1.6, 1.5, 2.3, 8300.0, 1.7, 0.30),
        stage: (0.0, 1.18),
        eq: [-0.6, 1.6, 0.7, -1.1, 0.1, 0.6, 1.3, 1.8, 1.8, 1.3],
        power: (184.0, 200.0),
        safe: (0, -0.22, true, 100)
    },

    // --- JBL Boombox Series ---
    dev! {
        id: "jbl_boombox_1",
        brand: "JBL",
        model: "Boombox (1st Gen Dual-4\" Woofer Monster)",
        short: "JBL Boombox 1",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl boombox 1 first gen 60w dual 4 inch indoor outdoor bluetooth speaker",
        notes: "42 Hz sub-woofer guard delivers tight outdoor chest slam while smoothing 250 Hz indoor boom",
        hpf: 42.0,
        bass: (3.6, 54.0, 0.74),
        tone: (-1.8, 1.5, 2.2, 8200.0, 1.5, 0.32),
        stage: (0.0, 1.16),
        eq: [-0.8, 1.5, 0.6, -1.4, 0.0, 0.5, 1.4, 1.8, 1.6, 1.1],
        power: (180.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "jbl_boombox_2",
        brand: "JBL",
        model: "Boombox 2 (80W AC Dual-4\" Sub Radiators)",
        short: "JBL Boombox 2",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl boombox 2 boombox2 80w partyboost ipx7 bluetooth speaker",
        notes: "38 Hz extended sub ceiling feeds Boombox 2 big side radiators cleanly with crystalline highs",
        hpf: 38.0,
        bass: (3.8, 52.0, 0.73),
        tone: (-1.7, 1.5, 2.3, 8200.0, 1.6, 0.30),
        stage: (0.0, 1.17),
        eq: [-0.4, 1.6, 0.6, -1.2, 0.0, 0.5, 1.4, 1.8, 1.7, 1.2],
        power: (185.0, 200.0),
        safe: (0, -0.2, true, 100)
    },
    dev! {
        id: "jbl_boombox_3",
        brand: "JBL",
        model: "Boombox 3 (3-Way Racetrack Sub + Mids + Tweeters)",
        short: "JBL Boombox 3",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl boombox 3 boombox3 3-way 180w racetrack subwoofer bluetooth speaker",
        notes: "Dedicated 34 Hz 3-way subwoofer contour lets internal racetrack sub dig deep with zero midrange intermodulation",
        hpf: 34.0,
        bass: (3.9, 50.0, 0.72),
        tone: (-1.6, 1.4, 2.3, 8400.0, 1.7, 0.28),
        stage: (0.0, 1.18),
        eq: [0.0, 1.7, 0.5, -1.1, 0.0, 0.5, 1.3, 1.8, 1.8, 1.3],
        power: (188.0, 200.0),
        safe: (0, -0.2, true, 100)
    },
    dev! {
        id: "jbl_boombox_3_wifi",
        brand: "JBL",
        model: "Boombox 3 Wi-Fi (Dolby Atmos & 24-Bit Lossless)",
        short: "Boombox 3 Wi-Fi",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl boombox 3 wi-fi wifi dolby atmos 24bit airplay bluetooth speaker",
        notes: "32 Hz ultra-deep lossless tuning for Boombox 3 Wi-Fi 3-way acoustics & wide Atmos air",
        hpf: 32.0,
        bass: (3.8, 48.0, 0.71),
        tone: (-1.5, 1.4, 2.2, 8500.0, 1.8, 0.27),
        stage: (0.0, 1.20),
        eq: [0.2, 1.7, 0.5, -1.0, 0.0, 0.5, 1.3, 1.7, 1.8, 1.4],
        power: (190.0, 200.0),
        safe: (0, -0.2, true, 100)
    },

    // --- JBL PartyBox Series (every model!) ---
    dev! {
        id: "jbl_partybox_encore",
        brand: "JBL",
        model: "PartyBox Encore (100W 5.25\" Woofer + Wireless Mic)",
        short: "PartyBox Encore",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox encore 100w wireless mic 5.25 karaoke bluetooth speaker",
        notes: "42 Hz excursion safety with rich 55 Hz club kick and clear vocal presence for Encore",
        hpf: 42.0,
        bass: (3.8, 56.0, 0.75),
        tone: (-1.6, 1.7, 2.3, 8000.0, 1.5, 0.32),
        stage: (0.0, 1.14),
        eq: [-0.6, 1.6, 0.8, -1.1, 0.1, 0.6, 1.5, 1.8, 1.6, 1.1],
        power: (182.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "jbl_partybox_encore_essential",
        brand: "JBL",
        model: "PartyBox Encore Essential (100W Compact Party)",
        short: "PB Encore Ess.",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox encore essential 100w compact bluetooth speaker",
        notes: "43 Hz clean bass curve tuned for Encore Essential portable enclosure",
        hpf: 43.0,
        bass: (3.7, 57.0, 0.75),
        tone: (-1.6, 1.7, 2.3, 8000.0, 1.5, 0.32),
        stage: (0.0, 1.14),
        eq: [-0.7, 1.5, 0.8, -1.1, 0.1, 0.6, 1.5, 1.8, 1.6, 1.1],
        power: (182.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "jbl_partybox_onthego",
        brand: "JBL",
        model: "PartyBox On-The-Go / Essential (100W 5.25\")",
        short: "PB On-The-Go",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox on-the-go on the go essential 100w strap mic speaker",
        notes: "44 Hz HPF + balanced vocal shoulder carry clarity for PartyBox On-The-Go series",
        hpf: 44.0,
        bass: (3.6, 58.0, 0.76),
        tone: (-1.7, 1.8, 2.4, 7900.0, 1.5, 0.33),
        stage: (0.0, 1.13),
        eq: [-0.8, 1.5, 0.8, -1.2, 0.1, 0.7, 1.5, 1.9, 1.6, 1.1],
        power: (180.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "jbl_partybox_100",
        brand: "JBL",
        model: "PartyBox 100 (160W Dual 5.25\" + Dual Tweeters)",
        short: "PartyBox 100",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox 100 160w dual 5.25 bass boost bluetooth speaker",
        notes: "38 Hz tuned low-end with crisp high-hat energy on PartyBox 100 twin woofers",
        hpf: 38.0,
        bass: (3.8, 54.0, 0.74),
        tone: (-1.7, 1.6, 2.3, 8100.0, 1.6, 0.31),
        stage: (0.0, 1.16),
        eq: [-0.4, 1.6, 0.7, -1.2, 0.0, 0.5, 1.4, 1.8, 1.6, 1.2],
        power: (185.0, 200.0),
        safe: (0, -0.2, true, 100)
    },
    dev! {
        id: "jbl_partybox_110",
        brand: "JBL",
        model: "PartyBox 110 (160W Dynamic Lightshow Party)",
        short: "PartyBox 110",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox 110 160w ipx4 dual 5.25 bluetooth speaker",
        notes: "36 Hz port-safe foundation with clean high headroom on PartyBox 110",
        hpf: 36.0,
        bass: (3.9, 52.0, 0.73),
        tone: (-1.6, 1.5, 2.3, 8200.0, 1.6, 0.30),
        stage: (0.0, 1.16),
        eq: [-0.2, 1.7, 0.6, -1.1, 0.0, 0.5, 1.4, 1.8, 1.7, 1.2],
        power: (186.0, 200.0),
        safe: (0, -0.2, true, 100)
    },
    dev! {
        id: "jbl_partybox_club_120",
        brand: "JBL",
        model: "PartyBox Club 120 (160W AI Sound Boost)",
        short: "PB Club 120",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox club 120 auracast ai sound boost 160w bluetooth speaker",
        notes: "35 Hz excursion floor complements Club 120 AI Sound Boost for huge distortion-free punch",
        hpf: 35.0,
        bass: (3.9, 50.0, 0.72),
        tone: (-1.6, 1.5, 2.4, 8300.0, 1.7, 0.29),
        stage: (0.0, 1.17),
        eq: [0.0, 1.7, 0.6, -1.0, 0.0, 0.5, 1.3, 1.8, 1.8, 1.3],
        power: (188.0, 200.0),
        safe: (0, -0.2, true, 100)
    },
    dev! {
        id: "jbl_partybox_200",
        brand: "JBL",
        model: "PartyBox 200 (240W AC Dual 6.5\" + 3 Tweeters)",
        short: "PartyBox 200",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox 200 240w dual 6.5 12v dc bluetooth speaker",
        notes: "34 Hz deep bass headroom harnesses dual 6.5\" drivers cleanly without port chuffing",
        hpf: 34.0,
        bass: (3.9, 48.0, 0.72),
        tone: (-1.7, 1.5, 2.2, 8100.0, 1.5, 0.30),
        stage: (0.0, 1.16),
        eq: [0.0, 1.7, 0.6, -1.2, 0.0, 0.5, 1.3, 1.7, 1.6, 1.1],
        power: (188.0, 200.0),
        safe: (0, -0.2, true, 100)
    },
    dev! {
        id: "jbl_partybox_300",
        brand: "JBL",
        model: "PartyBox 300 (240W Battery Dual 6.5\" Tower)",
        short: "PartyBox 300",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox 300 240w battery dual 6.5 bluetooth speaker",
        notes: "34 Hz sub foundation keeps PartyBox 300 punchy outdoors on battery or AC",
        hpf: 34.0,
        bass: (3.9, 48.0, 0.72),
        tone: (-1.7, 1.5, 2.2, 8100.0, 1.5, 0.30),
        stage: (0.0, 1.16),
        eq: [0.0, 1.7, 0.6, -1.2, 0.0, 0.5, 1.3, 1.7, 1.6, 1.1],
        power: (188.0, 200.0),
        safe: (0, -0.2, true, 100)
    },
    dev! {
        id: "jbl_partybox_310",
        brand: "JBL",
        model: "PartyBox 310 (240W Rolling Dual 6.5\" Pro)",
        short: "PartyBox 310",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox 310 240w wheels dual 6.5 ipx4 bluetooth speaker",
        notes: "32 Hz sub foundation + transparent dome tweeters unleash PartyBox 310 stadium projection",
        hpf: 32.0,
        bass: (4.0, 46.0, 0.71),
        tone: (-1.6, 1.5, 2.3, 8300.0, 1.6, 0.29),
        stage: (0.0, 1.18),
        eq: [0.3, 1.8, 0.5, -1.1, 0.0, 0.5, 1.3, 1.7, 1.7, 1.3],
        power: (190.0, 200.0),
        safe: (0, -0.18, true, 100)
    },
    dev! {
        id: "jbl_partybox_stage_320",
        brand: "JBL",
        model: "PartyBox Stage 320 (240W AI Boost Dual 6.5\")",
        short: "PB Stage 320",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox stage 320 auracast ai sound boost 240w bluetooth speaker",
        notes: "30 Hz ultra-clean sub weight pairs with Stage 320 dual dome tweeters for studio-like openness",
        hpf: 30.0,
        bass: (4.0, 44.0, 0.70),
        tone: (-1.5, 1.4, 2.3, 8400.0, 1.7, 0.28),
        stage: (0.0, 1.19),
        eq: [0.4, 1.8, 0.5, -1.0, 0.0, 0.5, 1.3, 1.7, 1.8, 1.4],
        power: (192.0, 200.0),
        safe: (0, -0.18, true, 100)
    },
    dev! {
        id: "jbl_partybox_710",
        brand: "JBL",
        model: "PartyBox 710 (800W RMS Dual 8\" High-Power)",
        short: "PartyBox 710",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox 710 800w rms dual 8 inch tweeter bluetooth speaker",
        notes: "26 Hz deep club HPF lets twin 8\" woofers deliver chest-shaking 35-55 Hz slam without limiter pumping",
        hpf: 26.0,
        bass: (4.1, 42.0, 0.68),
        tone: (-1.5, 1.4, 2.2, 8500.0, 1.7, 0.27),
        stage: (0.0, 1.20),
        eq: [0.6, 1.9, 0.5, -1.0, 0.0, 0.4, 1.3, 1.7, 1.8, 1.4],
        power: (196.0, 200.0),
        safe: (0, -0.15, true, 100)
    },
    dev! {
        id: "jbl_partybox_1000",
        brand: "JBL",
        model: "PartyBox 1000 (1100W 3-Way + 12\" Down Sub)",
        short: "PartyBox 1000",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox 1000 1100w 12 inch down-firing subwoofer dj bluetooth speaker",
        notes: "22 Hz architectural sub contour unleashes PartyBox 1000 dedicated 12\" subwoofer and compression horn cleanly",
        hpf: 22.0,
        bass: (4.2, 40.0, 0.66),
        tone: (-1.4, 1.3, 2.0, 8600.0, 1.6, 0.26),
        stage: (0.0, 1.20),
        eq: [0.8, 2.0, 0.5, -0.9, 0.0, 0.4, 1.2, 1.6, 1.6, 1.3],
        power: (198.0, 200.0),
        safe: (0, -0.15, true, 100)
    },
    dev! {
        id: "jbl_partybox_ultimate",
        brand: "JBL",
        model: "PartyBox Ultimate (1100W Dual 9\" Subs + Dolby Atmos)",
        short: "PB Ultimate",
        cat: DeviceCategory::Desktop21Sub,
        kw: "jbl partybox ultimate 1100w dual 9 inch subwoofer dolby atmos wifi bluetooth",
        notes: "20 Hz flagship sub range + full 3-way midrange/tweeter air gives PartyBox Ultimate true concert slam",
        hpf: 20.0,
        bass: (4.2, 38.0, 0.65),
        tone: (-1.4, 1.3, 2.2, 8800.0, 1.8, 0.25),
        stage: (0.0, 1.22),
        eq: [1.0, 2.0, 0.5, -0.9, 0.0, 0.4, 1.2, 1.6, 1.8, 1.5],
        power: (200.0, 200.0),
        safe: (0, -0.15, true, 100)
    },
    dev! {
        id: "jbl_jr_kids",
        brand: "JBL",
        model: "JR310BT / JR460NC Kids Safe (85 dB)",
        short: "JBL Kids 85dB",
        cat: DeviceCategory::KidsSafeHeadphones,
        kw: "jbl jr310bt jr460nc jr300 kids safe 85db",
        notes: "Locked 85 dB SPL protection with balanced friendly dialogue curve",
        hpf: 38.0,
        bass: (2.0, 78.0, 0.78),
        tone: (-1.0, 2.0, 1.4, 7400.0, 0.6, 0.52),
        stage: (0.12, 1.02),
        eq: [-1.0, 0.5, 0.2, -0.5, 0.4, 0.8, 1.4, 1.0, 0.4, 0.0],
        power: (120.0, 135.0),
        safe: (85, -5.5, true, 90)
    },

    // --- UGREEN ---
    dev! {
        id: "ugreen_hitune_max",
        brand: "UGREEN",
        model: "HiTune Max5 / Max5c / Studio Pro ANC Headphones",
        short: "UGREEN Max5",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "ugreen hitune max5 max5c studio pro ldac anc bluetooth",
        notes: "Tightens sub-bass weight and opens upper mids cleanly over LDAC/AAC",
        hpf: 28.0,
        bass: (2.4, 66.0, 0.72),
        tone: (-1.8, 1.6, 2.4, 7800.0, 1.5, 0.40),
        stage: (0.16, 1.08),
        eq: [0.0, 0.5, -0.8, -1.5, 0.2, 0.6, 1.5, 1.8, 1.5, 1.0],
        power: (145.0, 185.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "ugreen_hitune_buds",
        brand: "UGREEN",
        model: "HiTune T6 / X6 / H5 / S3 Wireless Earbuds",
        short: "UGREEN T6/X6",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "ugreen hitune t6 x6 h5 s3 t3 wireless earbuds",
        notes: "Sub-bass control and 6.3 kHz sibilance smoothing for UGREEN TWS drivers",
        hpf: 34.0,
        bass: (2.6, 68.0, 0.74),
        tone: (-1.6, 1.5, 2.0, 8000.0, 1.2, 0.46),
        stage: (0.16, 1.06),
        eq: [0.0, 0.8, -0.4, -1.2, 0.2, 0.6, 1.2, 1.4, 1.2, 0.8],
        power: (140.0, 175.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "ugreen_usbc_dac",
        brand: "UGREEN",
        model: "UGREEN USB-C Hi-Res DAC Adapter (384kHz/32bit)",
        short: "UGREEN DAC",
        cat: DeviceCategory::UsbDacInterface,
        kw: "ugreen usb usb-c dac cm239 kt0210 cx31993 audio adapter",
        notes: "Clean bit-transparent preamp & adaptive true-peak safety for USB-C DAC dongles",
        hpf: 20.0,
        bass: (2.2, 65.0, 0.62),
        tone: (-0.6, 0.6, 1.6, 8800.0, 1.2, 0.30),
        stage: (0.06, 1.04),
        eq: [0.0; 10],
        power: (155.0, 200.0),
        safe: (0, -0.25, true, 100)
    },

    // --- XIAOMI / REDMI / POCO ---
    dev! {
        id: "xiaomi_buds_pro",
        brand: "Xiaomi",
        model: "Xiaomi Buds 5 / Buds 4 Pro / FlipBuds Pro",
        short: "Xiaomi Buds",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "xiaomi buds 5 4 pro 3t pro flipbuds tws",
        notes: "Balances dual-magnetic TWS slam with silky air & natural voice texture",
        hpf: 30.0,
        bass: (2.2, 64.0, 0.72),
        tone: (-1.6, 1.6, 2.0, 8200.0, 1.5, 0.42),
        stage: (0.16, 1.08),
        eq: [0.5, 0.5, -0.8, -1.4, 0.2, 0.6, 1.4, 1.6, 1.4, 1.0],
        power: (142.0, 180.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "redmi_buds",
        brand: "Xiaomi",
        model: "Redmi Buds 5 Pro / 5 / 4 Pro / 6 Play TWS",
        short: "Redmi Buds",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "xiaomi redmi buds 5 pro 4 pro 6 active play poco tws",
        notes: "Calms bass resonance and lifts recessed upper-mid acoustic detail",
        hpf: 34.0,
        bass: (2.4, 66.0, 0.74),
        tone: (-2.0, 1.8, 2.2, 7800.0, 1.4, 0.45),
        stage: (0.18, 1.06),
        eq: [0.0, 0.4, -1.0, -1.6, 0.2, 0.8, 1.5, 1.8, 1.2, 0.8],
        power: (140.0, 175.0),
        safe: (0, -0.4, true, 100)
    },
    dev! {
        id: "xiaomi_sound_speaker",
        brand: "Xiaomi",
        model: "Xiaomi Sound Outdoor / Mi Portable Bluetooth Speaker",
        short: "Xiaomi Spk",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "xiaomi mi sound pocket outdoor portable bluetooth speaker",
        notes: "62 Hz excursion ceiling prevents cone flutter while pushing outdoor vocal fullness",
        hpf: 62.0,
        bass: (3.0, 86.0, 0.80),
        tone: (-1.4, 2.0, 2.4, 7400.0, 1.4, 0.36),
        stage: (0.0, 1.12),
        eq: [-3.0, 0.5, 1.2, -0.8, 0.0, 0.6, 1.6, 2.0, 1.6, 0.8],
        power: (155.0, 190.0),
        safe: (0, -0.4, true, 100)
    },

    // --- MORE MAJOR GLOBAL AUDIO BRANDS ---
    dev! {
        id: "focusrite_scarlett",
        brand: "More",
        model: "Focusrite Scarlett 2i2 / Solo Studio Monitor Output",
        short: "Focusrite 2i2",
        cat: DeviceCategory::UsbDacInterface,
        kw: "focusrite scarlett 2i2 solo 4i4 3rd 4th gen audio interface studio 1235",
        notes: "Ultra-transparent low-noise studio path with peak & transient membrane guard",
        hpf: 24.0,
        bass: (2.0, 62.0, 0.58),
        tone: (-0.5, 0.5, 1.4, 9000.0, 1.0, 0.25),
        stage: (0.0, 1.02),
        eq: [0.0; 10],
        power: (150.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "apple_airpods_pro",
        brand: "More",
        model: "Apple AirPods Pro 2 / AirPods Max / AirPods 4",
        short: "AirPods Pro/Max",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "apple airpods pro 2 max 3 4 anc wireless",
        notes: "Smooths adaptive contour with organic bass weight & refined treble shimmer",
        hpf: 24.0,
        bass: (2.2, 60.0, 0.66),
        tone: (-1.0, 1.0, 1.6, 8600.0, 1.4, 0.38),
        stage: (0.14, 1.06),
        eq: [0.8, 0.5, -0.4, -0.8, 0.0, 0.4, 0.8, 1.2, 1.2, 1.0],
        power: (145.0, 185.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "bose_qc_ultra",
        brand: "More",
        model: "Bose QuietComfort Ultra / QC45 / QC35 II",
        short: "Bose QC Ultra",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "bose quietcomfort qc ultra qc45 qc35 soundlink anc headphones",
        notes: "Tightens sub-bass & softens 6.5 kHz ANC treble sharpness",
        hpf: 26.0,
        bass: (2.0, 62.0, 0.68),
        tone: (-1.6, 1.4, 1.6, 8200.0, 1.2, 0.48),
        stage: (0.16, 1.06),
        eq: [0.5, -0.5, -1.2, -1.0, 0.0, 0.6, 1.2, 1.0, 0.5, 0.8],
        power: (145.0, 185.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "beyerdynamic_dt",
        brand: "More",
        model: "Beyerdynamic DT 770 / DT 990 / DT 900 Pro X",
        short: "Beyer DT Pro",
        cat: DeviceCategory::StudioHeadphones,
        kw: "beyerdynamic dt770 dt990 dt900 dt1990 pro x studio headphones",
        notes: "Smooths Beyer's famous 8 kHz treble spike & opens deep tight studio bass",
        hpf: 20.0,
        bass: (2.6, 62.0, 0.64),
        tone: (-0.8, 1.2, -0.5, 9200.0, 0.5, 0.62),
        stage: (0.14, 1.04),
        eq: [1.5, 0.5, -0.5, -0.5, 0.0, 0.8, 1.4, -0.5, -3.2, 0.0],
        power: (160.0, 200.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "samsung_galaxy_buds",
        brand: "More",
        model: "Samsung Galaxy Buds3 Pro / Buds2 Pro",
        short: "Galaxy Buds",
        cat: DeviceCategory::WirelessEarbuds,
        kw: "samsung galaxy buds3 buds2 pro akg harman tws",
        notes: "Calms planar/tweeter 7 kHz edge while keeping tight Harman sub-bass",
        hpf: 28.0,
        bass: (2.0, 62.0, 0.68),
        tone: (-1.2, 1.0, 1.2, 8600.0, 1.0, 0.50),
        stage: (0.16, 1.06),
        eq: [0.5, 0.0, -0.5, -0.8, 0.0, 0.4, 0.8, 0.6, -1.0, 0.8],
        power: (142.0, 180.0),
        safe: (0, -0.35, true, 100)
    },
    dev! {
        id: "soundcore_q45_liberty",
        brand: "More",
        model: "Anker Soundcore Space Q45 / Liberty 4 NC / Motion+",
        short: "Soundcore",
        cat: DeviceCategory::AncWirelessHeadphones,
        kw: "anker soundcore space q45 q30 life q35 liberty 4 nc motion plus boom",
        notes: "Balances V-shaped low-end boom and smoothes upper sparkle",
        hpf: 26.0,
        bass: (1.5, 60.0, 0.72),
        tone: (-2.2, 1.8, 1.8, 8000.0, 1.2, 0.44),
        stage: (0.16, 1.08),
        eq: [0.0, -1.2, -1.8, -1.4, 0.2, 0.8, 1.5, 1.6, 0.8, 0.8],
        power: (148.0, 185.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "edifier_bookshelf",
        brand: "More",
        model: "Edifier R1280T / MR4 / S350DB Active Monitors",
        short: "Edifier",
        cat: DeviceCategory::Desktop20Speakers,
        kw: "edifier r1280t r1280db r1700bt r1855db mr4 s350db monitors",
        notes: "Cleans 140-260 Hz ported cabinet warmth & illuminates vocal presence",
        hpf: 44.0,
        bass: (2.8, 68.0, 0.72),
        tone: (-1.6, 1.4, 2.2, 8200.0, 1.4, 0.32),
        stage: (0.0, 1.06),
        eq: [-1.5, 1.0, 0.5, -1.6, 0.0, 0.5, 1.2, 1.6, 1.4, 0.8],
        power: (165.0, 200.0),
        safe: (0, -0.25, true, 100)
    },
    dev! {
        id: "steelseries_hyperx_razer",
        brand: "More",
        model: "SteelSeries Arctis Nova Pro / HyperX Cloud / Razer BlackShark",
        short: "Gaming Headset",
        cat: DeviceCategory::GamingHeadset,
        kw: "steelseries arctis nova pro wireless hyperx cloud ii alpha 3 razer blackshark v2 corsair virtuoso",
        notes: "Balances warm gaming bass with crisp midrange footsteps and zero mic-chat ear fatigue",
        hpf: 26.0,
        bass: (2.8, 66.0, 0.70),
        tone: (-1.6, 1.6, 2.0, 7800.0, 1.4, 0.42),
        stage: (0.12, 1.12),
        eq: [0.5, 0.8, -0.5, -1.4, 0.0, 0.6, 1.5, 1.8, 1.4, 1.0],
        power: (152.0, 190.0),
        safe: (0, -0.3, true, 100)
    },
    dev! {
        id: "laptop_oem_guarded",
        brand: "More",
        model: "ThinkPad / Dell XPS / HP Spectre / Asus ROG / Lenovo Speakers",
        short: "Laptop OEM Safe",
        cat: DeviceCategory::LaptopSpeakers,
        kw: "thinkpad lenovo legion ideapad dell xps latitude hp spectre pavilion envy asus zenbook rog acer swift msi macbook framework laptop",
        notes: "Membrane-safe 120 Hz excursion HPF + psychoacoustic mid-bass & voice gain lets laptops play loud without tearing tiny speakers",
        hpf: 120.0,
        bass: (2.4, 132.0, 0.84),
        tone: (-1.8, 2.4, 2.6, 6800.0, 1.2, 0.45),
        stage: (0.0, 1.10),
        eq: [-6.0, -3.0, 1.5, 2.0, -0.8, 0.5, 1.6, 2.2, 1.8, 0.6],
        power: (150.0, 180.0),
        safe: (0, -0.7, true, 96)
    },
];

pub fn profile_by_id(id: &str) -> &'static AcousticDeviceProfile {
    let key = id.trim().to_ascii_lowercase();
    if key == "jbl_portable_speakers" {
        return profile_by_id("jbl_xtreme_3");
    }
    DEVICE_PROFILES
        .iter()
        .find(|p| p.id == key)
        .unwrap_or(&DEVICE_PROFILES[0])
}

pub fn profile_matches_brand_tab(p: &AcousticDeviceProfile, tab: &str) -> bool {
    match tab {
        "" | "All" => true,
        "More" => !matches!(
            p.brand,
            "Generic" | "Logitech" | "Philips" | "Sony" | "Sennheiser" | "JBL" | "OnePlus" | "UGREEN" | "Xiaomi"
        ),
        other => p.brand.eq_ignore_ascii_case(other),
    }
}

pub fn search_device_profiles(query: &str, brand_tab: &str) -> Vec<&'static AcousticDeviceProfile> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let mut results: Vec<&'static AcousticDeviceProfile> = DEVICE_PROFILES
        .iter()
        .filter(|p| profile_matches_brand_tab(p, brand_tab))
        .filter(|p| {
            if tokens.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {} {} {} {} {}",
                p.id,
                p.brand,
                p.model,
                p.category.label(),
                p.keywords,
                p.notes
            )
            .to_ascii_lowercase();
            tokens.iter().all(|t| hay.contains(t.as_str()))
        })
        .collect();

    // Never return empty when user searches an unlisted niche device; fall back safely to universal generics.
    if results.is_empty() && !tokens.is_empty() && brand_tab == "All" {
        results.push(profile_by_id("auto_safe"));
        results.push(profile_by_id("generic_laptop_speakers"));
        results.push(profile_by_id("generic_desktop_21"));
        results.push(profile_by_id("generic_headphones_studio"));
        results.push(profile_by_id("generic_wireless_earbuds"));
    }
    results
}

#[allow(clippy::too_many_arguments)]
pub fn auto_detect_device_profile(
    sink_name: &str,
    description: &str,
    active_port: &str,
    bus: &str,
    form_factor: &str,
    vendor: &str,
    product: &str,
    is_laptop_chassis: bool,
) -> &'static AcousticDeviceProfile {
    let combined = format!(
        "{sink_name} {description} {active_port} {bus} {form_factor} {vendor} {product}"
    )
    .to_ascii_lowercase();

    // 1. Exact/signature hardware model detection
    if combined.contains("tak5500") || combined.contains("tak 5500") {
        return profile_by_id("philips_tak5500al_safe75");
    }
    if combined.contains("z623") {
        return profile_by_id("logitech_z623");
    }
    if combined.contains("z625") {
        return profile_by_id("logitech_z625");
    }
    if combined.contains("z906") {
        return profile_by_id("logitech_z906");
    }
    if combined.contains("z407") {
        return profile_by_id("logitech_z407");
    }
    if combined.contains("pro x wireless")
        || combined.contains("pro x 2")
        || combined.contains("0aba")
        || combined.contains("0aaa")
        || combined.contains("0afb")
        || ((combined.contains("logitech") || combined.contains("046d"))
            && (combined.contains("pro x") || combined.contains("lightspeed")))
    {
        return profile_by_id("logitech_pro_x_wireless");
    }
    if combined.contains("g733") || combined.contains("g535") || combined.contains("g935") {
        return profile_by_id("logitech_g733_g535");
    }
    if combined.contains("g435") {
        return profile_by_id("logitech_g435_85db");
    }
    if combined.contains("scarlett") || combined.contains("focusrite") || combined.contains("1235") {
        return profile_by_id("focusrite_scarlett");
    }
    if combined.contains("wh-1000xm") || combined.contains("wh1000xm") {
        return profile_by_id("sony_wh1000xm5");
    }
    if combined.contains("wf-1000xm") || combined.contains("wf1000xm") || combined.contains("linkbuds") {
        return profile_by_id("sony_wf1000xm5");
    }
    if combined.contains("ult wear") || combined.contains("xb910") {
        return profile_by_id("sony_ult_wear");
    }
    if combined.contains("mdr-7506") || combined.contains("7506") {
        return profile_by_id("sony_mdr_7506");
    }
    if combined.contains("hd 600") || combined.contains("hd600") || combined.contains("hd 650") || combined.contains("hd 6xx") {
        return profile_by_id("sennheiser_hd600");
    }
    if combined.contains("hd 560") || combined.contains("hd 599") {
        return profile_by_id("sennheiser_hd560s");
    }
    if combined.contains("hd 800") {
        return profile_by_id("sennheiser_hd800s");
    }
    if combined.contains("momentum 4") || combined.contains("accentum") {
        return profile_by_id("sennheiser_momentum4");
    }
    if combined.contains("oneplus") && combined.contains("pro") {
        return profile_by_id("oneplus_buds_pro");
    }
    if combined.contains("oneplus") {
        return profile_by_id("oneplus_buds_nord");
    }
    if combined.contains("jbl") && (combined.contains("jr") || combined.contains("kids")) {
        return profile_by_id("jbl_jr_kids");
    }
    if combined.contains("jbl") && combined.contains("quantum") {
        return profile_by_id("jbl_quantum");
    }
    if combined.contains("partybox") || (combined.contains("jbl") && combined.contains("party")) {
        if combined.contains("ultimate") {
            return profile_by_id("jbl_partybox_ultimate");
        }
        if combined.contains("1000") {
            return profile_by_id("jbl_partybox_1000");
        }
        if combined.contains("710") {
            return profile_by_id("jbl_partybox_710");
        }
        if combined.contains("stage 320") || combined.contains("320") {
            return profile_by_id("jbl_partybox_stage_320");
        }
        if combined.contains("310") {
            return profile_by_id("jbl_partybox_310");
        }
        if combined.contains("300") {
            return profile_by_id("jbl_partybox_300");
        }
        if combined.contains("200") {
            return profile_by_id("jbl_partybox_200");
        }
        if combined.contains("club 120") || combined.contains("120") {
            return profile_by_id("jbl_partybox_club_120");
        }
        if combined.contains("110") {
            return profile_by_id("jbl_partybox_110");
        }
        if combined.contains("100") {
            return profile_by_id("jbl_partybox_100");
        }
        if combined.contains("on-the-go") || combined.contains("on the go") {
            return profile_by_id("jbl_partybox_onthego");
        }
        if combined.contains("encore") {
            if combined.contains("essential") {
                return profile_by_id("jbl_partybox_encore_essential");
            }
            return profile_by_id("jbl_partybox_encore");
        }
        return profile_by_id("jbl_partybox_club_120");
    }
    if combined.contains("jbl") && combined.contains("boombox") {
        if combined.contains("3") && (combined.contains("wi-fi") || combined.contains("wifi")) {
            return profile_by_id("jbl_boombox_3_wifi");
        }
        if combined.contains("3") {
            return profile_by_id("jbl_boombox_3");
        }
        if combined.contains("2") {
            return profile_by_id("jbl_boombox_2");
        }
        return profile_by_id("jbl_boombox_1");
    }
    if combined.contains("jbl") && combined.contains("xtreme") {
        if combined.contains("4") {
            return profile_by_id("jbl_xtreme_4");
        }
        if combined.contains("3") {
            return profile_by_id("jbl_xtreme_3");
        }
        if combined.contains("2") {
            return profile_by_id("jbl_xtreme_2");
        }
        return profile_by_id("jbl_xtreme_1");
    }
    if combined.contains("jbl") && combined.contains("charge") {
        if combined.contains("6") {
            return profile_by_id("jbl_charge_6");
        }
        if combined.contains("5") && (combined.contains("wi-fi") || combined.contains("wifi")) {
            return profile_by_id("jbl_charge_5_wifi");
        }
        if combined.contains("5") {
            return profile_by_id("jbl_charge_5");
        }
        if combined.contains("4") {
            return profile_by_id("jbl_charge_4");
        }
        if combined.contains("3") {
            return profile_by_id("jbl_charge_3");
        }
        if combined.contains("2") {
            return profile_by_id("jbl_charge_2");
        }
        return profile_by_id("jbl_charge_1");
    }
    if combined.contains("jbl") && combined.contains("flip") {
        if combined.contains("7") {
            return profile_by_id("jbl_flip_7");
        }
        if combined.contains("6") {
            return profile_by_id("jbl_flip_6");
        }
        if combined.contains("5") {
            return profile_by_id("jbl_flip_5");
        }
        if combined.contains("4") {
            return profile_by_id("jbl_flip_4");
        }
        if combined.contains("3") {
            return profile_by_id("jbl_flip_3");
        }
        if combined.contains("2") {
            return profile_by_id("jbl_flip_2");
        }
        return profile_by_id("jbl_flip_1");
    }
    if combined.contains("jbl") && combined.contains("clip") {
        if combined.contains("5") {
            return profile_by_id("jbl_clip_5");
        }
        if combined.contains("4") {
            return profile_by_id("jbl_clip_4");
        }
        if combined.contains("3") {
            return profile_by_id("jbl_clip_3");
        }
        if combined.contains("2") {
            return profile_by_id("jbl_clip_2");
        }
        return profile_by_id("jbl_clip_1");
    }
    if combined.contains("jbl")
        && (combined.contains("go 4")
            || combined.contains("go4")
            || combined.contains("go 3")
            || combined.contains("go3")
            || combined.contains("go 2")
            || combined.contains("go2")
            || combined.contains("jbl go"))
    {
        if combined.contains("4") {
            return profile_by_id("jbl_go_4");
        }
        if combined.contains("3") {
            return profile_by_id("jbl_go_3");
        }
        if combined.contains("2") {
            return profile_by_id("jbl_go_2");
        }
        return profile_by_id("jbl_go_1");
    }
    if combined.contains("jbl") {
        return profile_by_id("jbl_headphones_anc");
    }
    if combined.contains("ugreen") && (combined.contains("max") || combined.contains("studio")) {
        return profile_by_id("ugreen_hitune_max");
    }
    if combined.contains("ugreen") && (combined.contains("dac") || bus.eq_ignore_ascii_case("usb")) {
        return profile_by_id("ugreen_usbc_dac");
    }
    if combined.contains("ugreen") {
        return profile_by_id("ugreen_hitune_buds");
    }
    if combined.contains("redmi buds") {
        return profile_by_id("redmi_buds");
    }
    if combined.contains("xiaomi") && combined.contains("sound") {
        return profile_by_id("xiaomi_sound_speaker");
    }
    if combined.contains("xiaomi") {
        return profile_by_id("xiaomi_buds_pro");
    }
    if combined.contains("airpods") {
        return profile_by_id("apple_airpods_pro");
    }
    if combined.contains("bose") && combined.contains("quietcomfort") {
        return profile_by_id("bose_qc_ultra");
    }
    if combined.contains("dt 770") || combined.contains("dt 990") || combined.contains("dt 900") || combined.contains("beyerdynamic") {
        return profile_by_id("beyerdynamic_dt");
    }
    if combined.contains("galaxy buds") {
        return profile_by_id("samsung_galaxy_buds");
    }
    if combined.contains("soundcore") {
        return profile_by_id("soundcore_q45_liberty");
    }
    if combined.contains("edifier") {
        return profile_by_id("edifier_bookshelf");
    }
    if combined.contains("arctis") || combined.contains("hyperx") || combined.contains("blackshark") {
        return profile_by_id("steelseries_hyperx_razer");
    }
    if combined.contains("philips") && (combined.contains("fidelio") || combined.contains("x2")) {
        return profile_by_id("philips_fidelio_x2hr");
    }
    if combined.contains("philips") && combined.contains("shp") {
        return profile_by_id("philips_shp9500");
    }
    if combined.contains("philips") {
        return profile_by_id("philips_tah8506");
    }

    // 2. Class & membrane safety fallbacks for any unlisted device on earth
    let port_low = active_port.to_ascii_lowercase();
    if sink_name.contains("hdmi") || sink_name.contains("displayport") || port_low.contains("hdmi") || port_low.contains("displayport") {
        return profile_by_id("generic_soundbar_tv");
    }
    if bus.eq_ignore_ascii_case("bluetooth") || sink_name.starts_with("bluez_") {
        if combined.contains("buds") || combined.contains("earbud") || combined.contains("airpod") || form_factor.eq_ignore_ascii_case("earphone") {
            return profile_by_id("generic_wireless_earbuds");
        }
        return profile_by_id("generic_anc_bt_headphones");
    }
    if port_low.contains("headphone") || form_factor.eq_ignore_ascii_case("headphone") || form_factor.eq_ignore_ascii_case("headset") {
        return profile_by_id("generic_headphones_studio");
    }
    if bus.eq_ignore_ascii_case("usb") && !combined.contains("headset") && !combined.contains("headphone") {
        return profile_by_id("generic_usb_dac");
    }
    // Critical protection: protect laptop built-in speakers against sub-bass membrane damage!
    if is_laptop_chassis
        && (form_factor.eq_ignore_ascii_case("internal")
            || port_low.contains("speaker")
            || sink_name.starts_with("alsa_output.pci-"))
    {
        return profile_by_id("generic_laptop_speakers");
    }
    if combined.contains("alc897")
        || combined.contains("alc1220")
        || combined.contains("alc4080")
        || form_factor.eq_ignore_ascii_case("internal")
        || port_low.contains("lineout")
    {
        return profile_by_id("mobo_alc_hiend");
    }

    profile_by_id("auto_safe")
}
