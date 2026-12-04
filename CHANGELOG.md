# Changelog

All notable changes to **Velox WM** are documented in this file.

## [Unreleased] — Development Since `dee4c0c` (2026-11-27 → 2026-12-05)

### Added
- **Audiophile DSP & 3D Spatial Audio Engine (`velox-dsp`, `libvelox_dsp.so`):**
  - Added dedicated real-time Rust DSP workspace crate (`velox-dsp`) compiled as a multi-descriptor LADSPA C-ABI plugin (`/usr/local/lib/ladspa/libvelox_dsp.so`) with lock-free shared-memory parameters & 60 Hz spectral telemetry (`VeloxDspShm`).
  - Added selectable **`2.0 Stereo`**, **`5.1 Surround` (`velox_spatial_51`, 6ch→2ch)**, and **`7.1 Surround` (`velox_spatial_71`, 8ch→2ch)** virtual sinks via native PipeWire `libpipewire-module-filter-chain` and `velox_playback_out` loopbacks.
  - Added binaural HRTF virtualizer supporting **`DTS:X Headphone`**, **`THX Spatial`**, **`Dolby Atmos`**, and **`Standard Stereo`** (`SpatialMode`, `Spatial Immersion` slider).
  - Added deep tactile sub-bass engine (`sub_bass_depth`, dynamic bass corner down to `28 Hz` and up to `+14 dB`, 32 ms peak-held servo excursion guard & `membrane_guard` Xmax limiting) plus 4-band Linkwitz-Riley selective peak guard, 10-band parametric EQ, Bauer crossfeed, tube even-harmonic warmth, dynamic de-esser, and 5 ms lookahead true-peak limiter.
  - Added **102 calibrated device acoustic profiles** (`velox-dsp/src/devices.rs`) with automatic hardware detection (`auto_detect_device_profile`), per-device saved tuning overrides/revert, and dedicated **Logitech PRO X Lightspeed (`logitech_pro_x_dtsx`, `logitech_pro_x_rebass`, `logitech_pro_x_wireless`)**, **Logitech Z623**, and **Philips TAK5500AL** profiles.
- **Content-Adaptive OLED/VA Dynamic Brightness & Burn-In Guard (`src/dynamic_display.rs`, `src/backend/post_process.rs`):**
  - Added GLES post-process shader modes (`Off`, `Eco Power Saver`, `Samsung Dynamic`, `True OLED Contrast`) with 8×4 luma zone analysis for rich contrast and deep black floors on LCD/VA/OLED monitors.
  - Added automatic hardware backlight sync (`/sys/class/backlight` + `ddcutil` VCP `0x10` brightness control) and multi-stage inactivity dimming with VA/OLED pixel shift and highlight capping (`va_burnin_guard`).
- **6 Adaptive Window Layouts, Shortcut Remapper & XKB Catalog (`src/config.rs`, `src/keyboard.rs`, `src/grabs.rs`):**
  - Expanded layout modes to **`Master-Stack`**, **`Columns`**, **`Smart Grid`**, **`Focus Center (3-Col)`**, **`Focus Stack (Monocle)`**, and **`Floating`**, plus live layout advisor recommendations and asymmetrical companion split resizing.
  - Added graphical **Custom Shortcut Remapper** in `velox-settings` (`SHORTCUT_CATALOG`) and dynamic system OS XKB keyboard catalog parsing (`evdev.lst`/`evdev.xml`) with Polish programmer `AltGr` diacritics fallback.
- **Wireless, Bluetooth PTY Agent & Self-Updater Safety (`src/system_ctrl.rs`, `src/updates.rs`):**
  - Added full Wi-Fi scan/connect/disconnect/forget UI (`nmcli`) and interactive Bluetooth PTY pairing agent (`bluetoothctl` PIN, passkey, numeric confirmation, RSSI proximity pruning, and A2DP/HFP audio mode switching).
  - Added verified pre-update rollback manifests, reload preflight checks (detecting unsaved editors, running terminals/builds, and active games), and GitHub release asset/SHA-256 verification.

### Changed
- Replaced PulseAudio `module-null-sink` / `module-loopback` audio role scripts with unified native PipeWire `filter-chain` + `libpipewire-module-loopback` graphs supporting hot channel reconfiguration (`2`/`6`/`8` channels).
- Replaced fractional-scale blur-prone offscreen scaling in `OledPostProcessElement` with exact 1:1 physical-pixel damage mapping (`OutputDamageTracker`), preserving text sharpness even when Eco/OLED dynamic modes are active.
- Upgraded shelf and popup visuals across multi-monitor setups (`IndependentAll` right-tray isolation, smooth top-to-bottom flip animation, unresponsive app Wait/Kill prompt).
- Updated `install.sh` and `uninstall.sh` to install and cleanly remove `/usr/local/lib/ladspa/libvelox_dsp.so` alongside `velox-wm`, `velox-settings`, and `velox-session`.

### Fixed
- **Gaming & XWayland Focus/Input:** Fixed cursor escaping fullscreen games across dual monitors, preserved `Alt+Tab` modifier release flushing (`forwarded_down_keys`), adapted cleanly to snapped/multitasking layouts alongside games, and fixed keyboard input restoration after switching windows on XWayland/Proton verification overlays (e.g., `zfbrowser` / `hoyopass` / Wine dialogs).
- **Audio Clarity & Sub-Bass Stability:** Eliminated 32 Hz rebass harmonic buzz using 32 ms peak-held servo excursion envelopes (`< -50 dB` THD verified by unit tests) while preserving mid/vocal headroom under heavy bass peaks.
- **Display Clarity:** Resolved pixelated/blurry text degradation caused by dynamic brightness offscreen rendering under fractional/native display scales.

### Security
- **Fail-Closed Built-In Lock Screen Verification (`src/state.rs`, `src/handlers/input.rs`):**
  - Fixed [`verify_user_password_with_checker`](src/state.rs) so missing user resolution or missing `unix_chkpwd` fails closed (`Err`/locked) instead of returning `true`.
  - Resolved active user via `libc::getpwuid_r(libc::geteuid())` first, switched `unix_chkpwd` invocation from `"nullok"` to `"nonull"`, and rejected empty or NUL-containing passwords.
  - Added volatile full-capacity (`0..capacity()`) buffer zeroization (`zeroize_string` / `zeroize_bytes`) across lock-screen backspace, escape, submission, and auth completion paths.

---

## [0.6.0] — 2026-11-27 (`dee4c0c`)

### Added
- Initial public release of **Velox WM** Rust/Smithay Wayland compositor + integrated shell (`velox-wm`, `velox-settings`, `velox-session`).
- Minimal View compact window cards, customizable Quick Access shelf tile order, `wp_fractional_scale_manager_v1`, Nerd/Powerline/CJK fallback fonts, and `24/60fps` commit-cadence Video Battery Saver.
- On-device Notification Center with category organizer, burst Cooldown ducking, snooze, replies, and JSON history.
- Editable App Library (`app_library.toml`), idle DPMS/dimming timers, LightDM seamless snapshot reload (`exit 42`), and GitHub repository update checking (`simonjuniorj/velox-wm`).
