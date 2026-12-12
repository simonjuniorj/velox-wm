# Changelog

All notable changes to **Velox WM** are documented in this file.

## [0.7.2] — 2026-12-12

**Full Changelog**: https://github.com/simonjuniorj/velox-wm/compare/v0.7.0...v0.7.2

---

### Added

**Precision Mouse Input, Direct Sensor Telemetry & Low Latency Mode**
*(`backend/udev.rs`, `handlers/input.rs`, `config.rs`, `system_ctrl.rs`, `shell_ui.rs`, `velox_settings.rs`)*
- Toggleable **1:1 Flat Mouse Acceleration** (`AccelProfile::Flat` vs `Adaptive`) and pointer sensitivity applied live to external pointers via `libinput` on device hotplug (`DeviceAdded`/`DeviceRemoved`) and config reload.
- **Direct Raw Sensor Reading** (`mouse_raw_input`) consuming unaccelerated optical sensor deltas (`event.delta_unaccel()`) directly.
- Physics-aware **Anti-Jump Spike Guard** (`filter_relative_mouse_delta`, configurable threshold `60–400 px/pkt`) blocking optical reverse spinouts, wireless RF teleport spikes, non-finite packets, and `60 ms` post-VT-resume spikes while keeping fast flicks unthrottled.
- Live hardware sensor & power telemetry in `velox-settings`: measured microsecond polling rate (`Hz`), connected pointer device name(s), blocked spike counter, and direct HID/UPower/`sysfs` wireless mouse battery (`%` and charging state).
- **Low Latency Mode** (`low_latency_mode`) in Velox Settings, Quick Settings, Control Center, and Quick Panel tiles (`low_latency`) locking native scanout refresh without idle/video downclocking and bypassing FBO post-processing passes.

**Advanced Bluetooth Popup, Codec Switcher & Whole-Device Battery**
*(`shell_ui.rs`, `system_ctrl.rs`, `state.rs`)*
- Direct PipeWire Bluetooth audio codec selector pills (**LDAC**, **aptX HD/Adaptive**, **AAC**, **SBC**, **HFP/HSP**) inside the taskbar Bluetooth popup with a pre-switch confirmation prompt warning about quality/latency/microphone trade-offs.
- Whole-device multi-part battery reporting merging BlueZ `Battery1`, `upower -d`, and `/sys/class/power_supply` (Left/Right earbuds, Charging Case, headsets, and mice).
- Right-click Bluetooth tile quick power toggle directly on the taskbar.

**GitHub Releases, GitHub Page & Verified Self-Updater**
*(`updates.rs`, `shell_ui.rs`, `velox_settings.rs`, `.github/workflows/`, `docs/`)*
- Added `.github/workflows/ci-release.yml` to run workspace CI tests and build tagged `.tar.gz` archives + `.sha256` / `SHA256SUMS.txt` checksums with extracted changelog notes.
- Added `.github/workflows/pages.yml` and static GitHub Page ([docs/index.html](docs/index.html)) publishing live releases, asset links, and changelogs to `simonjuniorj.github.io/velox-wm`.
- Upgraded in-WM **Update Available** modal and **Velox Settings → Apps & Updates** with architecture-aware tarball & `.sha256` selection, multi-line **What Was Changed** release notes, atomic `velox-update-status.json` sync, and direct download/install controls.
- Bumped project version from `0.6.0` to `0.7.2` across manifests and D-Bus `GetServerInformation`.

---

### Changed

- Eliminated idle-wake cursor delays (`Duration::ZERO` epoll wake on cursor updates, keeping `cursor_only` commits from rescheduling throttled frame timers, `8 ms` snapshot throttling during `1000 Hz+` bursts, and unified `2.2 s` active cursor wake sustain across `config.rs` and `udev.rs`).
- Deferred initial Wayland surface placement (`pending_initial_placement`) cleanly for size-locked windows and centered utility/transfer/chooser dialogs without triggering auto-tiling or multitasking overlays.
- Configured `GTK_USE_PORTAL=1` and `velox-portals.conf` routing to prefer the default file manager or fall back to Dolphin (`kde`) before `gtk`.
- Translated remaining Polish taskbar context menu and XKB catalog labels cleanly to English (`shell_ui.rs`, `keyboard.rs`, `config.rs`, `velox_settings.rs`).

---

### Fixed

**Hardware Persistence & Window Sizing**
- Persisted `saved_bluetooth_enabled` across logins/reboots and fixed startup brightness polling (`reconcile_polled_brightness`, multi-display `parse_ddcutil_detect_displays`) so saved brightness (such as `5%`) no longer resets to `80%`.
- Fixed Steam maximization and double-click resize shrinking unexpectedly into Minimal View (`window_max_size`, `meta_is_minimal_active`).
- Woke battery-saver refresh pacing immediately on sub-2px unlocked cursor motion and locked FPS pointer movement.

---

### Security

**Runtime State Isolation, Updater Safety & Wi-Fi/Lock Hardening**
*(`updates.rs`, `system_ctrl.rs`, `main.rs`, `mem_cache.rs`, `apps.rs`, `velox-dsp/src/shm.rs`, `state.rs`, `install.sh`)*
- Moved runtime commands, reload snapshots, telemetry, crash logs, app index caches, and `VeloxDspShm` shared memory out of world-writable `/tmp` into `0700` `O_NOFOLLOW` private directories enforcing `0600` modes and rejecting symlinks or weak permissions.
- Enforced HTTPS-only trusted GitHub URLs, sanitized release filenames, mandatory SHA-256 verification, tar path-traversal/symlink/hardlink rejection, and refusal of source-tarball auto-builds.
- Switched `nmcli` Wi-Fi password provisioning from CLI arguments to ephemeral `0600` `O_NOFOLLOW` files with strict SSID/password validation.
- Preserved active lock state across VT/LightDM session switches (`lock_state_on_vt_activate`) and blocked unprivileged external IPC commands while locked (`external_cmd_allowed_while_locked`).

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
