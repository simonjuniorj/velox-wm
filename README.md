<p align="center">
  <b>English</b> | <a href="#wersja-polska">Polski</a>
</p>

<h1 align="center">⚡ Velox WM</h1>

<p align="center">
  <b>A smooth, adaptive Wayland compositor and integrated desktop shell written in Rust with Smithay.</b><br/>
  <sub>Lightweight on VRAM &bull; Works across any display refresh rate (60Hz–240Hz+ &amp; VRR) &bull; Built to unify bar, launcher, settings &amp; notifications in one stack</sub>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-2024%20Edition-DEA584?style=flat&logo=rust&logoColor=white" alt="Rust 2024">
  <img src="https://img.shields.io/badge/Compositor-Smithay%200.7-5C6BC0?style=flat&logo=linux&logoColor=white" alt="Smithay 0.7">
  <img src="https://img.shields.io/badge/Protocol-Wayland%20%2B%20XWayland-FFBC00?style=flat&logo=wayland&logoColor=black" alt="Wayland + XWayland">
  <img src="https://img.shields.io/badge/License-GPL--3.0-blue?style=flat" alt="License: GPL-3.0">
  <img src="https://img.shields.io/badge/Version-v0.7.2-2ea44f?style=flat" alt="Version: v0.7.2">
  <a href="https://simonjuniorj.github.io/velox-wm/"><img src="https://img.shields.io/badge/Docs-GitHub%20Page-4d8dff?style=flat&logo=github&logoColor=white" alt="Velox WM GitHub Page"></a>
  <a href="https://github.com/simonjuniorj/velox-wm/releases"><img src="https://img.shields.io/badge/Releases-GitHub%20Releases-53e2ae?style=flat&logo=github&logoColor=white" alt="GitHub Releases"></a>
  <a href="https://github.com/simonjuniorj/velox-wm/actions"><img src="https://img.shields.io/badge/CI-Build%20%26%20Release-blue?style=flat&logo=githubactions&logoColor=white" alt="GitHub CI & Releases"></a>
  <a href="https://github.com/simonjuniorj"><img src="https://img.shields.io/badge/Author-simonjuniorj-181717?style=flat&logo=github&logoColor=white" alt="GitHub simonjuniorj"></a>
</p>

<p align="center">
  <a href="https://simonjuniorj.github.io/velox-wm/"><strong>GitHub Page</strong></a> &nbsp;&middot;&nbsp;
  <a href="https://github.com/simonjuniorj/velox-wm/releases">Releases</a> &nbsp;&middot;&nbsp;
  <a href="CHANGELOG.md">Changelog</a> &nbsp;&middot;&nbsp;
  <a href="#-news--updates-aktualno%C5%9Bci">News &amp; Updates</a> &nbsp;&middot;&nbsp;
  <a href="#-known-bugs--current-limitations">Known Bugs</a> &nbsp;&middot;&nbsp;
  <a href="#-resource-usage-ram-vs-vram">RAM &amp; VRAM</a> &nbsp;&middot;&nbsp;
  <a href="#-key-features">Features</a> &nbsp;&middot;&nbsp;
  <a href="#-keyboard-shortcuts">Shortcuts</a> &nbsp;&middot;&nbsp;
  <a href="#-installation">Install</a> &nbsp;&middot;&nbsp;
  <a href="#-uninstallation">Uninstall</a> &nbsp;&middot;&nbsp;
  <a href="#-roadmap--to-do">To-Do</a> &nbsp;&middot;&nbsp;
  <a href="#-contributing--bug-reporting">Contribute</a>
</p>

---

> [!NOTE]
> **Active Development Notice (`v0.7.2`)**
> **Velox WM** is **under active rapid development** (started **2026-11-26**). Expect frequent updates and improvements — check the live [GitHub Page](https://simonjuniorj.github.io/velox-wm/) or [GitHub Releases](https://github.com/simonjuniorj/velox-wm/releases) for release downloads, SHA-256 verification sums, and detailed changelogs.
> Please **report any bugs, visual glitches, memory spikes, XWayland issues, or frame stutters** in [GitHub Issues](../../issues) using the [Bug / Glitch / Stutter Report template](.github/ISSUE_TEMPLATE/bug_report.md) and attach `~/.local/state/velox-wm/velox.log`.

---

## 📰 News & Updates (Aktualności)

- **2026-12-12** ⚡ **Precision Cursor, Low Latency Mode, Bluetooth Codec Switcher & GitHub Releases (`v0.7.2`)**:
  - Eliminated battery-saver cursor stalls (`Duration::ZERO` wakeup on cursor commits, unified `2.2s` sustain, 8ms rate-limited snapshot checks under `1000Hz+` mice), added optical/RF **Anti-Jump Spike Guard**, **1:1 Flat Mouse Acceleration** toggle, **Direct Raw Sensor Input** (`delta_unaccel`), live **Polling Rate (Hz)** + **Mouse Battery** telemetry, and **Low Latency Mode** (unthrottled native refresh + shader bypass).
  - Upgraded taskbar **Bluetooth Popup** with PipeWire **Codec Switcher** + pre-switch prompt, **Multi-Part L/R/Case Battery UI**, right-click Bluetooth tile quick toggle, and persistent login **Bluetooth / Brightness** state.
  - Added English UI cleanup, **Dolphin (`kde`) FileChooser portal fallback**, Steam Minimal View fixes, hardened `0700`/`0600` updater/SHM/Wi-Fi/lock isolation, **GitHub Pages** site ([simonjuniorj.github.io/velox-wm](https://simonjuniorj.github.io/velox-wm/)), and automated **GitHub Releases + SHA-256 CI** (with multi-line **"What Was Changed"** notes in Velox WM & Settings).

- **2026-12-05** 🎧 **Audiophile DSP Crate, 5.1/7.1 Spatial Audio (DTS:X / THX / Atmos) & Security Hardening**:
  - Built [`velox-dsp`](velox-dsp) (`libvelox_dsp.so` LADSPA plugin + lock-free SHM telemetry) integrated directly into native PipeWire `libpipewire-module-filter-chain` graphs.
  - Added **2.0 / 5.1 / 7.1 virtual surround** with **DTS:X Headphone**, **THX Spatial**, and **Dolby Atmos** binaural virtualization, **deep tactile sub-bass** (`28 Hz` shelf + 32 ms peak-held servo membrane excursion guard), and **102 calibrated device profiles** (including **Logitech PRO X Lightspeed DTS:X 7.1**, **Z623**, and **Philips TAK5500AL**).
  - Hardened the built-in lock screen fallback in `src/state.rs` to fail closed on missing account/helper resolution, resolve UID via `getpwuid_r`, disallow empty/`"nullok"` verification, and volatile-zeroize password buffers (full details in [CHANGELOG.md](CHANGELOG.md)).
- **2026-12-04** 🖥️ **OLED/VA Dynamic Brightness, 1:1 Sharp Shaders & XWayland/Proton Focus Fixes**:
  - Added content-adaptive GLES post-processing (**Eco Save**, **Samsung Dynamic**, **True OLED Contrast**) with 1:1 physical damage tracking (no blurry fractional-scale text), hardware backlight/`ddcutil` VCP sync, and multi-stage VA/OLED burn-in protection.
  - Expanded tiling to **6 layouts**, added system XKB keyboard layout + **Custom Shortcut Remapper**, interactive Bluetooth PTY pairing, Wi-Fi manager, and fixed fullscreen game cursor lock + XWayland/Proton WebView focus restoration on `Alt+Tab`.
- **2026-11-27** 🚀 **First Public GitHub Push Prep, Transparency Pass & Shell Polish (`v0.6.0`)**:
  - Shipped **Minimal View** cards, customizable Quick Access tile ordering, `wp_fractional_scale_manager_v1`, Nerd/Powerline/CJK (`︱`) fallback fonts, `>_` terminal badges, and `24/60fps` Video Battery Saver cadence detection.
  - Added Pixel-inspired Notification Organizer, App Library right-click editor, idle sleep/lock screen (`Super+L`), and LightDM reload snapshots (`exit 42`).

See the complete history in **[CHANGELOG.md](CHANGELOG.md)**.

---

## ⚠️ Known Bugs & Current Limitations

We believe in being completely upfront about what works cleanly and what still needs fixing:

1. **System RAM Growth Over Time (`~280–350 MB` typical → up to `~800 MB` spike):**
   On a real multi-app desktop session, `velox-wm` typically sits around **280–350 MB RSS**, and under prolonged usage or certain workloads has been observed climbing toward **~800 MB** for a still-unidentified reason (likely retained pixel/surface buffers or XWayland state accumulation). Investigation and heap profiling are high priority.
2. **Pre-1.0 Visual Glitches & Occasional Stutters:**
   Rapid fullscreen transitions, monitor hotplug/refresh changes, or fast drag-resizing on mixed refresh-rate monitors can occasionally stutter or misalign a frame depending on your GPU driver and client toolkit.
3. **XWayland App & Game Focus Quirks:**
   Some X11/Proton fullscreen windows aggressively fight `ConfigureRequest` sizing or Alt+Tab stacking; report specific titles so focus/geometry rules can be refined.
4. **No `xdg-desktop-portal` Screen Capture Yet:**
   PipeWire screen sharing (OBS, Discord, browser screen share) and native screenshot/recording portals are planned on the roadmap and not implemented yet.
5. **External Notification Bridge Process:**
   The integrated `org.freedesktop.Notifications` D-Bus listener currently spawns a small `python3` + PyGObject (`gi.repository.Gio`) bridge until a pure-Rust `zbus` daemon replaces it.

---

## 🪶 Resource Usage (RAM vs VRAM)

Instead of pretending Velox uses an unrealistic 20 MB while bundling a full desktop shell, launcher, notifications, lock screen, and settings GUI in-process, here is the real footprint observed on actual hardware:

- **Lightweight on VRAM:** No heavy blur passes, reflection shaders, Chromium/Electron renderers, or bloated toolkit GPU textures—compositing sticks to lean DRM/KMS/EGL buffers and direct surface composition, keeping **VRAM usage minimal** across high-res and multi-monitor setups (great for gaming and integrated GPUs).
- **Unified Process Footprint (No Daemon Soup):** Replaces separate compositor + panel (`waybar`/`eww`) + launcher (`rofi`/`fuzzel`) + notification daemon (`dunst`/`mako`) + lock screen + standalone EQ/DSP + GTK/Qt settings apps with compact native artifacts (`velox-wm`, on-demand `velox-settings`, and `libvelox_dsp.so`).
- **Active Memory Hygiene (`src/mem_cache.rs`):** Built-in `/proc/self/status` `VmRSS` tracking, automatic glyph/pixel cache trimming, `libc::malloc_trim(0)` heap release, and commit throttling for minimized/hidden/occluded windows (`freeze_hidden_windows`).

| Component | Target Artifact | Purpose & Footprint |
| --- | --- | --- |
| `velox-wm` (Compositor + Shell + XWayland) | `/usr/local/bin/velox-wm` | **VRAM:** Lightweight DRM/KMS/GLES pipeline (`OledPostProcessElement` + direct surface composition) &bull; **RAM:** `~280–350 MB` RSS typical (active `mem_cache` trimming; known long-session growth tracked in [Known Bugs](#-known-bugs--current-limitations)) |
| `velox-settings` (Zero-Toolkit GUI) | `/usr/local/bin/velox-settings` | On-demand software `wl_shm` UI linking just `libc`, `libgcc_s`, and `libxkbcommon` (zero GTK/Qt/Electron) |
| `velox-dsp` (Real-Time Audio Engine) | `/usr/local/lib/ladspa/libvelox_dsp.so` | Zero-allocation RT C-ABI LADSPA plugin (`velox_audiophile_dsp`, `velox_spatial_51`, `velox_spatial_71`) hosted in PipeWire with lock-free SHM telemetry |
| `velox-session` (Reload supervisor) | `/usr/local/bin/velox-session` | POSIX shell wrapper supervising LightDM seamless reload (`exit 42`) |

---

## 🚀 Key Features

### Window Management, Dynamic OLED/VA Contrast & Refresh
- **Six Adaptive Layout Modes:** Switch live between **Master-Stack (`Tile`)**, **Columns (`Cols`)**, **Smart Grid (`Grid`)**, **Focus Center (`3-Col`)**, **Focus Stack (`Stack`)**, and **Floating (`Float`)** across 9 virtual workspaces (`Super+1..9`), guided by live layout recommendations.
- **Content-Adaptive OLED/VA Dynamic Brightness (`Samsung Dynamic` / `True OLED Contrast` / `Eco Save`):** Custom 1:1 physical GLES post-process shader (`OledPostProcessElement`) + 8×4 zone luma analysis deepens black floors without text blur, syncs hardware backlights (`/sys/class/backlight` + `ddcutil`), and runs multi-stage pixel-shift VA/OLED burn-in protection (`va_burnin_guard`).
- **Any Refresh Rate + VRR (`60Hz`–`240Hz+`):** Not locked to a single rate—configure resolution, exact target Hz (`60`, `75`, `120`, `144`, `165`, etc.), fractional scaling (`0.75`–`3.0`), primary output, and VRR (`Auto` / `AlwaysOn` / `Off`) per monitor with a 15-second keep-or-revert safety modal.
- **Zero-Black-Screen Video & Idle Battery Saver:** Multi-surface `CommitCadenceTracker` detects `24/25/30/50/60 fps` video playback (including `60fps` streams on higher-refresh panels while excluding games) alongside idle refresh reduction and an optional pass-through Refresh & Battery Saver HUD overlay.
- **Minimal View for Compact / Underscaled Windows:** Cramped windows (`< 340×220` or smaller than client `min_size`, or toggled via taskbar context menu) cleanly switch into an interactive Minimal Card instead of breaking client layouts; double-click or right-click to expand back.
- **Fractional Scaling & XWayland:** Supports `wp_fractional_scale_manager_v1`, `wl_viewport`, `wlr`/`ext` data-control clipboards, Wayland/X11 selection sync, and full `X11Wm` XWayland support.
- **Aero Snap, Deterministic Unfullscreen & Inactive Dimming:** Edge/corner drag-snap zones, preserved pre-fullscreen floating bounds, deterministic workspace tiling order, and focus dimming (excluding fullscreen games and video).

### ChromeOS-Style Shelf & Customizable Quick Access Panel
- **Customizable Shelf & Visuals:** Top or bottom position, floating pill or full-width bar, customizable height/opacity/corner radius, 8 accent presets, and procedural or custom wallpapers (`~/.config/velox-wm/wallpaper.jpg`/`.png`).
- **Reorderable & Toggleable Tray Pills:** Move or hide Quick Access pills (`notif`, `bg_processes`, `control`, `wifi`, `bright`, `vol`, `float`) from **Quick Settings → Customize Tiles** or **Velox Settings → Personalize** with popups dynamically anchored to moved tiles.
- **Unicode, Nerd Font, Emoji & Terminal Recognition:** Fallback font stack supporting Nerd Fonts, Powerline glyphs, CJK vertical bars (`︱`), and emoji; terminal emulators (`alacritty`, `foot`, `kitty`, `wezterm`, `ghostty`, etc.) show a `>_` taskbar badge and `"Term"` classification even when `.desktop` sets `Terminal=false`, plus built-in right-click Copy/Paste/Open Another Window controls.

### Start Menu & Editable App Library
- **Smart Category Switching:** Automatic or one-click **"Search in All Categories"** fallback when a query yields zero matches in the selected category.
- **Right-Click Context Menus & Custom Rules:** Right-click any app in the Start Menu or **Velox Settings → Apps & Startup** to launch, change categories, toggle **Run in Terminal**, cycle **Game Detection (`Auto` / `Force ON` / `Force OFF`)**, hide/unhide, or jump directly to full metadata editing saved live in `~/.config/velox-wm/app_library.toml` (including custom apps and keyword detection rules).

### Pixel-OS-Inspired Notifications
- **Built-in D-Bus Notification Center:** Toast alerts + Notification Drawer (`Super+U`) with inline reply drafts, suggested actions (OTP copy, URL launch), snooze, burst **Cooldown** audio ducking (up to 1 minute), priority conversations, per-app Mute/Disable toggles, and persistent history (`~/.local/share/velox-wm/notification-history.json`).
- **On-Device Organizer & Recaps:** Local keyword bundling and quick conversation recaps processed completely on-device without external telemetry.

### Gaming Focus, Audiophile Spatial DSP, Wireless, Power & Seamless Reload
- **Game Focus Mode & XWayland/Proton Polish:** Automatically confines pointers inside focused games across multi-monitor setups (`Alt+Tab` cleanly flushes forwarded modifiers), adapts smoothly to snapped multitasking layouts, and preserves keyboard focus across Wine/Proton web verification overlays.
- **Audiophile DSP Studio & 5.1 / 7.1 Spatial Audio (`velox-dsp` + PipeWire):** Multi-descriptor LADSPA engine (`2.0 Stereo`, `5.1 Surround`, `7.1 Surround`) featuring **DTS:X Headphone**, **THX Spatial**, and **Dolby Atmos** binaural HRTF virtualization, **tactile deep sub-bass (`28 Hz` shelf + 32 ms servo excursion guard)**, 10-band EQ, Bauer crossfeed, lookahead true-peak limiter, Comms vs Playback role routing, and **102 calibrated device profiles** (including **Logitech PRO X Lightspeed DTS:X 7.1**).
- **Custom Shortcuts, Dynamic XKB, Wi-Fi & Bluetooth Pairing:** Graphical keybind remapper in `velox-settings`, OS XKB layout catalog (`Ctrl+Super+Space` cycling), `nmcli` Wi-Fi switcher, and interactive `bluetoothctl` PTY pairing prompts (PIN/passkey/numeric confirm + A2DP/HFP switching).
- **Idle Screen Dim, Sleep & Lock Screen:** Automatic inactivity dimming and DPMS/display sleep timers (with video-playback inhibit & lock-on-sleep) plus built-in PAM/`unix_chkpwd` Lock Screen (`Super+L` / `Ctrl+Alt+L`).
- **Seamless Reload Without Losing Layout Placement:** `install.sh --reload` or `Super+Ctrl+Shift+R` opens an informative confirmation dialog, saves a workspace/window/notification snapshot, re-execs `velox-wm` cleanly (`exit 42`), and notifies on resume.

---

## ⌨️ Keyboard Shortcuts

Default bindings (`windows_shortcuts = true`; toggleable in **Velox Settings → Multitasking & Keys**):

| Shortcut | Action |
| --- | --- |
| `Super` (tap) / `Super+S` / `Super+Space` | Toggle Start Menu & App Library |
| `Super+Return` / `Alt+Return` | Launch Terminal (`terminal_cmd`, default `alacritty`) |
| `Super+E` | Launch File Manager (`files_cmd`, default `thunar`) |
| `Super+I` | Open **Velox Settings** (`velox-settings`) |
| `Super+A` | Toggle Quick Settings |
| `Super+V` / `Alt+V` | Toggle Audio Mixer |
| `Super+U` | Toggle Notification Center |
| `Super+N` | Toggle Calendar & Focus Timer |
| `Super+B` / `Ctrl+Shift+Esc` | Active Windows & Background Process Manager |
| `Super+Tab` | Task View (All Workspaces Overview) |
| `Alt+Tab` / `Alt+Shift+Tab` | Window Switcher (Cross-Monitor Aware) |
| `Super+Left` / `Super+Right` | Snap Left / Right Half |
| `Super+Up` / `Super+Down` | Expand / Maximize or Shrink / Minimize |
| `Super+M` / `Alt+M` | Toggle Fullscreen |
| `Super+F` / `Alt+F` | Toggle Floating |
| `Super+T` | Pin Window on Top (Keep Above) |
| `Super+Q` / `Alt+F4` | Close Focused Window |
| `Super+D` | Show Desktop |
| `Super+1..9` / `Ctrl+Super+Left/Right` | Switch Workspace (`1–9` / Prev & Next) |
| `Super+Shift+1..9` | Move Focused Window to Workspace `1–9` |
| `Super+Shift+M` | Move Focused Window to Next Monitor |
| `Super+Shift+Arrow` / `Super+Shift+HJKL` | Swap Tiled Window in Direction |
| `Alt+Arrow` / `Alt+HJKL` | Focus Window in Direction (`Super+Arrow` when `windows_shortcuts = false`) |
| `Super+L` / `Ctrl+Alt+L` | Lock Screen |
| `Super+X` | Power Menu (Lock, Suspend, Reboot, Power Off, Exit) |
| `Super+Ctrl+Shift+R` | Prompt Snapshot & Seamless WM Reload |
| `Super+Shift+E` / `Alt+Shift+E` | Exit Velox Session to Display Manager |
| `Super + Left Drag` / `Super + Right Drag` | Move Window / Resize Window |

---

## 📦 Dependencies & Prerequisites

### Build Requirements
- Rust toolchain (`cargo` / `rustc` supporting **Rust 2024 edition**)
- System libraries & headers: `libseat`, `libinput`, `libudev`, `libdrm`, `libgbm`, `mesa` (EGL / GLES), `libxkbcommon`

On Arch Linux:
```bash
sudo pacman -S --needed rust mesa libdrm libinput libseat libxkbcommon systemd-libs
```

### Runtime Companions (Optional / Recommended)
- **XWayland apps & Steam/Proton games:** `xorg-xwayland`
- **Audio DSP, spatial surround & Comms/Playback routing:** `pipewire` (`libpipewire-module-filter-chain` + `pipewire-pulse` / `pactl`)
- **Wi-Fi & Bluetooth toggles:** `networkmanager` (`nmcli`), `bluez-utils` (`bluetoothctl`)
- **D-Bus notifications & clipboard:** `python`, `python-gobject`, `wl-clipboard` (`wl-copy`)
- **Brightness & power:** built-in `/sys/class/backlight` + optional `ddcutil`, `power-profiles-daemon` (`powerprofilesctl`), `polkit-gnome`, `xdg-utils`, `curl`
- **Display manager:** LightDM (or any DM reading `/usr/share/wayland-sessions/`)

---

## ⚙️ Installation

1. Clone the repository:
   ```bash
   git clone https://github.com/simonjuniorj/velox-wm.git
   cd velox-wm
   ```

2. Build and install using [`install.sh`](install.sh):
   ```bash
   ./install.sh
   ```
   This builds release binaries (`--offline` first with automatic online fallback) and installs:
   - `/usr/local/bin/velox-wm`
   - `/usr/local/bin/velox-settings`
   - `/usr/local/lib/ladspa/libvelox_dsp.so`
   - `/usr/local/bin/velox-session`
   - `/usr/share/wayland-sessions/velox-wm.desktop`
   - `/usr/share/applications/velox-settings.desktop`

3. **Start Using Velox WM:** Log out to LightDM and select **Velox WM**, or test nested safely inside an existing Wayland/X11 session:
   ```bash
   cargo run --release --bin velox-wm -- --nested
   ```

4. **Hot-Reload After Rebuilding:**
   ```bash
   ./install.sh --reload      # Opens pre-reload confirmation dialog & creates snapshot
   ./install.sh --reload-now  # Immediate snapshot + reload without modal
   ```
   *(Optional: set `github_update_repo = "simonjuniorj/velox-wm"` in `~/.config/velox-wm/config.toml` so Velox's built-in updater checks GitHub releases.)*

---

## 🗑️ Uninstallation

Run the included [`uninstall.sh`](uninstall.sh) script:
```bash
./uninstall.sh
```
User configs under `~/.config/velox-wm` are kept intact by default. Pass `--purge-data` to remove user configs, logs, caches, and notification history as well:
```bash
./uninstall.sh --purge-data
```

Or remove manually:
```bash
sudo rm -f \
  /usr/local/bin/velox-wm \
  /usr/local/bin/velox-settings \
  /usr/local/lib/ladspa/libvelox_dsp.so \
  /usr/local/bin/velox-session \
  /usr/share/wayland-sessions/velox-wm.desktop \
  /usr/share/applications/velox-settings.desktop
```

---

## 📁 Configuration & Data Files

| Path | Purpose |
| --- | --- |
| `~/.config/velox-wm/config.toml` | Appearance, tiling, per-monitor refresh/scale/VRR, quick-tile order, notifications, audio roles, shortcuts |
| `~/.config/velox-wm/app_library.toml` | Custom apps, per-app overrides (category, badge, terminal, hidden, game detection), category rules |
| `~/.config/velox-wm/wallpaper.jpg` / `.png` | Custom wallpaper when `use_custom_wallpaper = true` |
| `~/.local/share/velox-wm/notification-history.json` | Persisted notification history & seen-app notification settings |
| `~/.local/state/velox-wm/velox.log` | Compositor runtime logs (attach when reporting bugs, glitches, or stutters) |

---

## 🗺️ Roadmap & To-Do

- [x] **Graphical Keybind Remapper:** Custom shortcut editor implemented inside **Velox Settings → Multitasking & Keys**.
- [ ] **Trackpad Gestures:** 3/4-finger libinput swipe gestures for Task View, workspaces, and Show Desktop.
- [ ] **Fix RAM Creep Bug (`~350 MB` → `~800 MB`):** Profile buffer/texture/XWayland retention over long sessions and lock idle memory strictly down.
- [ ] **Per-Monitor Independent Workspaces & Hotplug Profiles:** Switch workspaces per physical monitor independently and save docked/undocked display profiles.
- [ ] **`xdg-desktop-portal-velox` & Screen Sharing / Screenshots:** PipeWire screen capture for OBS, Discord, and browsers plus built-in region screenshots/recording.
- [ ] **Pure-Rust Notification D-Bus Bridge (`zbus`):** Replace the `python3`/PyGObject helper with an in-process Rust D-Bus server to shave memory & startup overhead.
- [ ] **System Tray (`StatusNotifierItem` / AppIndicator):** Native third-party app tray icons inside the Quick Access panel.
- [ ] **Lightweight GPU Shaders & Night Light:** Opt-in subtle panel blur, workspace slide transitions, and Night Light color temperature schedules.
- [x] **CI & Release Tarballs + GitHub Page:** Automated GitHub Actions build/test checks, `.tar.gz` + `.sha256` GitHub Releases with changelog notes, and live GitHub Pages site (`docs/`). _(Distro AUR/Debian/Fedora packages planned.)_
- [ ] **Gaming & Scaling Polish:** Per-app XWayland DPI controls, HDR display reporting, and custom cursor theme/size pickers in `velox-settings`.

---

## 🔗 More Projects by [simonjuniorj](https://github.com/simonjuniorj)

Other public repositories available on my GitHub profile:

| Project | Stack | Description |
| --- | --- | --- |
| 🤖 **[Cloudi](https://github.com/simonjuniorj/Cloudi)** *(Discontinued)* | JavaScript &bull; Discord.js v14 &bull; MongoDB | Official advanced moderation, SFW media safety scanning, anti-phishing, ticketing & logging Discord bot created for the Szkoła w Chmurze server network |
| 🐾 **[Yukki-Bot](https://github.com/simonjuniorj/Yukki-Bot)** *(Open Source)* | JavaScript &bull; Discord.js v13 | Multipurpose Discord bot with rich commands and zero database setup required |
| 🎵 **[SheepBot](https://github.com/simonjuniorj/SheepBot)** | JavaScript &bull; Discord.js v12 | Music bot for Discord servers |
| 🧮 **[srednia](https://github.com/simonjuniorj/srednia)** | C# | Lightweight utility application for calculating arithmetic means |

👉 Browse everything at **[github.com/simonjuniorj](https://github.com/simonjuniorj?tab=repositories)**

---

## 🤝 Contributing & Bug Reporting

PRs, memory-leak traces, frame-pacing diagnostics, and UI fixes are warmly appreciated:
- See [CONTRIBUTING.md](CONTRIBUTING.md) for the full module architecture map, `--nested` testing guide, and `cargo test --offline` checks.
- Hit a bug, memory spike, visual glitch, or frame stutter? Open an issue via [Bug / Glitch / Stutter Report](.github/ISSUE_TEMPLATE/bug_report.md) or propose features via [Feature Request](.github/ISSUE_TEMPLATE/feature_request.md).

---

## 📄 License

Licensed under the **GNU General Public License v3.0** — see the [LICENSE](LICENSE) file for full details.

---

<div id="wersja-polska"></div>

## 🇵🇱 Wersja Polska — Velox WM

**Velox WM** to płynny, adaptacyjny kompozytor **Wayland** oraz zintegrowane środowisko pulpitu napisane w języku **Rust** (`smithay`), działające na dowolnym odświeżaniu monitora (**60Hz, 75Hz, 120Hz, 144Hz, 240Hz+** oraz **VRR**). Zamiast łączyć kilkanaście osobnych programów, łączy pasek, launcher, powiadomienia, ekran blokady i ustawienia w jednej spójnej całości przy bardzo niskim zużyciu pamięci **VRAM**.

> ⚠️ **Wczesny etap rozwoju / Produkt nieukończony:**  
> Projekt powstał **2026-11-26** i znajduje się w aktywnym rozwoju (`v0.7.2`). Strona projektu i lista zmian: **[simonjuniorj.github.io/velox-wm](https://simonjuniorj.github.io/velox-wm/)** &bull; Jeśli coś nie działa jak należy — **zgłoś błąd, glitch lub stutter w zakładce [Issues](../../issues)** i dołącz log `~/.local/state/velox-wm/velox.log`.

### 📰 Aktualności
- **2026-12-12** ⚡ **Precyzja Myszy, Tryb Low Latency, Kodeki Bluetooth i Wydania GitHub (`v0.7.2`)**: Poprawiono opóźnienia kursora w oszczędzaniu baterii, dodano ochronę przed skokami sensora (**Anti-Jump**), wyłączenie akceleracji (**1:1 Flat**), bezpośredni odczyt surowy (`delta_unaccel`), pomiar odświeżania (`Hz`) i baterii myszy, **Low Latency Mode**, przełącznik kodeków BT + wieloczęściową baterię L/R/Etui, pamiętanie stanu Bluetooth i jasności po restarcie, portal **Dolphin** dla okien wyboru plików oraz automatyczne wydania GitHub + stronę **GitHub Page**.
- **2026-12-05** 🎧 **Silnik Audio DSP (`velox-dsp`), Dźwięk Przestrzenny 5.1/7.1 (DTS:X / THX / Atmos) i Bezpieczeństwo**: Dodano plugin LADSPA `libvelox_dsp.so` w PipeWire z trybami **2.0 / 5.1 / 7.1**, wirtualizacją **DTS:X Headphone**, **THX Spatial** i **Dolby Atmos**, głębokim basem dotykowym z ochroną membran (od `28 Hz`), **102 profilami urządzeń** (w tym **Logitech PRO X Lightspeed DTS:X 7.1**, **Z623**, **Philips TAK5500AL**) oraz utwardzoną weryfikacją hasła ekranu blokady (pełna historia w [CHANGELOG.md](CHANGELOG.md)).
- **2026-12-04** 🖥️ **Dynamiczna Jasność OLED/VA, Ostry Shader 1:1 i Gry XWayland/Proton**: Dodano adaptacyjny shader kontrastu (**Eco**, **Samsung Dynamic**, **True OLED Contrast**) z mapowaniem 1:1 bez rozmycia tekstu, synchronizację podświetlenia/`ddcutil`, ochronę VA przed wypaleniem, **6 układów okien**, remapper skrótów, pełną obsługę układów klawiatury XKB, parowanie Bluetooth PTY, menedżer Wi-Fi oraz poprawki fokusu i wpisywania kodów w oknach Proton/Wine.
- **2026-11-27** 🚀 **Publikacja i rozbudowa dokumentacji (`v0.6.0`)**: Dodano **Minimal View**, powiadomienia Pixel, personalizację kafelków, `wp_fractional_scale_manager_v1`, wykrywanie wideo 24/60fps w Video Battery Saver oraz automatyczne przeładowanie przez LightDM (`exit 42`).
- **2026-11-26** 🌱 **Narodziny projektu (`v0.6.0`)**: Start **Velox WM** jako zupełnie nowego projektu systemowego uzupełniającego dotychczasowe repozytoria na moim GitHubie ([Cloudi](https://github.com/simonjuniorj/Cloudi), [Yukki-Bot](https://github.com/simonjuniorj/Yukki-Bot), [SheepBot](https://github.com/simonjuniorj/SheepBot), [srednia](https://github.com/simonjuniorj/srednia)).

### ⚠️ Znane błędy i zużycie zasobów
- **Realne zużycie RAM (~280–350 MB, znany błąd wzrostu do ~800 MB):** Na ten moment podczas normalnej pracy `velox-wm` zajmuje zazwyczaj **280–350 MB RAM**, jednak przy dłuższej sesji występuje **znany problem wzrostu pamięci nawet do ~800 MB** z nieustalonej jeszcze przyczyny (w trakcie diagnozy).
- **Bardzo lekkie zużycie VRAM:** Kompozytor nie używa ciężkich shaderów rozmycia ani procesów Chromium/Electron/GTK/Qt, więc obciążenie pamięci karty graficznej (**VRAM**) pozostaje minimalne.
- **Brak jeszcze portalu udostępniania ekranu (`xdg-desktop-portal`):** Nagrywanie / udostępnianie ekranu w Discord/OBS na Waylandzie jest na liście **To-Do**.

### 🔗 Inne moje projekty na GitHubie
- 🤖 **[Cloudi](https://github.com/simonjuniorj/Cloudi)** *(Zarchiwizowany)* — Zaawansowany bot Discord dla Szkoły w Chmurze (`Discord.js v14`, `MongoDB`)
- 🐾 **[Yukki-Bot](https://github.com/simonjuniorj/Yukki-Bot)** *(Open Source)* — Wielofunkcyjny bot Discord niewymagający bazy danych (`Discord.js v13`)
- 🎵 **[SheepBot](https://github.com/simonjuniorj/SheepBot)** — Muzyczny bot Discord (`Discord.js v12`)
- 🧮 **[srednia](https://github.com/simonjuniorj/srednia)** — Prosta aplikacja w C# do obliczania średniej arytmetycznej

Licencja: **GNU GPL v3.0** ([LICENSE](LICENSE)).
