# Changelog

All notable changes to **Velox WM** are documented in this file.

## [0.7.2] — 2026-12-12

### Added
- **Mouse Precision, Direct Sensor Reading & Low Latency Mode (`src/backend/udev.rs`, `src/handlers/input.rs`, `src/config.rs`, `src/system_ctrl.rs`):**
  - Added toggleable **1:1 Flat Mouse Acceleration** (`AccelProfile::Flat` vs `Adaptive`) and pointer speed (`mouse_accel_enabled`, `mouse_sensitivity`) applied dynamically via `libinput` on device hotplug (`DeviceAdded`/`DeviceRemoved`) and live config reload.
  - Added **Direct Raw Sensor Input** (`mouse_raw_input`) reading unaccelerated optical sensor counts (`event.delta_unaccel()`) directly.
  - Added physics-aware **Anti-Jump Spike Guard** (`filter_relative_mouse_delta`, `mouse_anti_jump`, configurable `mouse_jump_threshold_px`) to reject optical reverse spinouts, wireless teleport spikes, non-finite packets, and `60ms` post-VT-resume kernel spikes while preserving fast flicks.
  - Added live hardware telemetry directly from connected pointer devices: measured microsecond polling rate (`Hz`), connected mouse device name(s), blocked spike count, and HID/UPower/`sysfs` mouse battery (`%` & charging state) shown in `velox-settings`.
  - Added **Low Latency Mode** (`low_latency_mode`) across Velox Settings, Quick Settings, Control Center, and Quick Panel tiles to lock native display scanout with zero refresh downclocking and bypass post-processing FBO shader passes.
- **Advanced Taskbar Bluetooth Popup & Whole-Device Battery (`src/shell_ui.rs`, `src/system_ctrl.rs`, `src/state.rs`):**
  - Upgraded the taskbar Bluetooth popup with direct PipeWire audio codec selector pills (**LDAC**, **aptX HD/Adaptive**, **AAC**, **SBC**, **HFP/HSP**) plus a pre-switch confirmation prompt warning about audio-quality / latency / headset-mic effects before switching.
  - Added whole-device multi-part battery display (merging BlueZ `Battery1`, `upower -d`, and `/sys/class/power_supply` for Left/Right earbuds, Charging Case, headsets, and wireless mice) and right-click quick Bluetooth toggle on the taskbar Bluetooth tile.
- **GitHub Releases, GitHub Page & Verified Self-Updater (`src/updates.rs`, `.github/workflows/`, `docs/`):**
  - Added `.github/workflows/ci-release.yml` (automated CI workspace tests + tagged release `.tar.gz`, `.tar.gz.sha256`, `SHA256SUMS.txt`, and changelog release notes publishing) and `.github/workflows/pages.yml` + `docs/index.html` for the **Velox WM** GitHub Page (`simonjuniorj.github.io/velox-wm`).
  - Upgraded `src/updates.rs`, `src/shell_ui.rs`, and `src/bin/velox_settings.rs` with architecture-aware release asset & SHA-256 selection, structured multi-line **What Was Changed** release notes in both the update modal and Settings, atomic `velox-update-status.json` sync, and direct `Download & Install` / `Just Download` / `Open GitHub Releases` actions.
  - Bumped workspace version from `0.6.0` to `0.7.2` (and linked D-Bus `GetServerInformation` version dynamically to `CARGO_PKG_VERSION`).

### Changed
- **Reliable Battery-Saver Cursor & Main-Loop Pacing:** Eliminated `next_frame_due` epoll sleeps during `cursor_dirty` updates, kept `cursor_only` commits from rescheduling throttled frame timers, unified the active cursor wake window (`2.2s` sustain) across `config.rs` and `udev.rs`, rate-limited background snapshot polling (`8ms`) on `1000Hz+` mice, and woke display pacing cleanly on micro-precision unlocked motion and locked FPS mouse movement.
- **File Pickers, Portal Routing & Steam Minimal View (`src/state.rs`, `src/apps.rs`, `src/handlers/`, `src/xwayland.rs`, `assets/velox-session`):**
  - Deferred initial Wayland surface placement (`pending_initial_placement`), centered utility/transfer dialogs (`Copying`, `Moving`, `Deleting`) and FileChooser dialogs without triggering auto-tiling/multitasking suggestions, and configured `GTK_USE_PORTAL=1` + `velox-portals.conf` to prefer the configured default file manager or fall back to Dolphin (`kde`) before `gtk`.
  - Fixed Steam window maximization/double-click shrinking into Minimal View unintentionally (`window_max_size`, `meta_is_minimal_active`, `clear_minimal_view_state`).
- **Complete English Taskbar & Keyboard Localization (`src/shell_ui.rs`, `src/keyboard.rs`, `src/config.rs`, `src/bin/velox_settings.rs`):** Translated remaining Polish taskbar context menu and XKB option labels to clean English.

### Fixed
- **Persistent Login Bluetooth & Display Brightness State (`src/system_ctrl.rs`, `src/state.rs`, `src/config.rs`):** Persisted `saved_bluetooth_enabled` reliably across logouts/reboots and fixed `reconcile_polled_brightness` / multi-monitor `ddcutil` ID detection (`parse_ddcutil_detect_displays`) so saved `5%` brightness no longer resets to `80%` on startup.

### Security
- **Private Runtime State, Archive Verification & Auth/IPC Hardening (`src/updates.rs`, `src/system_ctrl.rs`, `src/main.rs`, `src/mem_cache.rs`, `src/apps.rs`, `velox-dsp/src/shm.rs`, `install.sh`):**
  - Moved runtime command/reload/telemetry/cache/crash/SHM files into `0700` `O_NOFOLLOW` private directories rejecting symlinks and group/world-readable modes (`0600`).
  - Added mandatory `.sha256` / `SHA256SUMS` verification, HTTPS-only trusted GitHub URL enforcement, tar traversal/symlink rejection, filename sanitization, ephemeral `0600` `nmcli` Wi-Fi password files, and VT lock state preservation (`lock_state_on_vt_activate`, `external_cmd_allowed_while_locked`).

---

## [0.7.0] — 2026-12-05 (`400f16f`)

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
