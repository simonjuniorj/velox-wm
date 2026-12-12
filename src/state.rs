use std::{
    borrow::Cow,
    cell::RefCell,
    os::unix::io::{FromRawFd, OwnedFd},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::{dmabuf::Dmabuf, Buffer, Format, Modifier},
        input::{ButtonState, KeyState},
        renderer::{
            element::{memory::MemoryRenderBuffer, solid::SolidColorBuffer},
            Color32F,
        },
    },
    delegate_dmabuf, delegate_drm_syncobj, delegate_fractional_scale, delegate_pointer_constraints,
    delegate_relative_pointer, delegate_viewporter,
    desktop::{layer_map_for_output, PopupManager, Space, Window, WindowSurfaceType},
    input::{
        keyboard::{KeyboardHandle, KeyboardTarget, KeysymHandle, ModifiersState, XkbConfig},
        pointer::{
            AxisFrame, ButtonEvent, CursorImageStatus, GestureHoldBeginEvent, GestureHoldEndEvent,
            GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
            GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent, MotionEvent,
            PointerHandle, PointerTarget, RelativeMotionEvent,
        },
        Seat, SeatState,
    },
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            backend::{ClientData, ClientId, DisconnectReason, ObjectId},
            protocol::wl_surface::WlSurface,
            Client, DisplayHandle, Resource,
        },
    },
    utils::{IsAlive, Logical, Point, Rectangle, Serial, Size, SERIAL_COUNTER},
    wayland::{
        compositor::{get_parent, with_states, CompositorClientState, CompositorState},
        dmabuf::{DmabufFeedback, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        drm_syncobj::{DrmSyncPointSource, DrmSyncobjHandler, DrmSyncobjState},
        fractional_scale::{
            with_fractional_scale, FractionalScaleHandler, FractionalScaleManagerState,
        },
        output::OutputManagerState,
        pointer_constraints::{
            with_pointer_constraint, PointerConstraint, PointerConstraintsHandler,
            PointerConstraintsState,
        },
        relative_pointer::RelativePointerManagerState,
        seat::WaylandFocus,
        selection::{
            data_device::{
                current_data_device_selection_userdata, request_data_device_client_selection,
                set_data_device_selection, DataDeviceState,
                SelectionRequestError as DataRequestError,
            },
            ext_data_control::DataControlState as ExtDataControlState,
            primary_selection::{
                current_primary_selection_userdata, request_primary_client_selection,
                set_primary_selection, PrimarySelectionState,
                SelectionRequestError as PrimaryRequestError,
            },
            wlr_data_control::DataControlState as WlrDataControlState,
            SelectionTarget,
        },
        shell::{
            wlr_layer::WlrLayerShellState,
            xdg::{SurfaceCachedState, XdgShellState, XdgToplevelSurfaceData},
        },
        shm::ShmState,
        viewporter::ViewporterState,
        xwayland_shell::XWaylandShellState,
    },
    xwayland::{xwm::WmWindowType, X11Surface, X11Wm},
};

use crate::{
    animation::WindowAnimator,
    apps::{
        desktop_dirs_signature, diff_new_app_ids, executable_exists, is_terminal_emulator_id,
        scan_desktop_apps, AppCategory, AppLibraryStore, AppOverrideEntry, DesktopApp,
    },
    config::{
        Config, DisplayTelemetry, LayoutMode, MultiMonitorTaskbarMode, PanelPosition, ShelfStyle,
        TaskbarAppTileStyle, WALLPAPER_PRESETS, WindowTelemetrySummary, WorkspaceTelemetry,
    },
    grabs::{complementary_rect_for_snap, rect_for_snap_zone, rect_for_snap_zone_with_min, SnapZone},
    handlers::input::spawn_detached,
    mem_cache::trim_process_heaps,
    notifications::{
        copy_text_to_clipboard, normalize_app_key, NotificationService, NotificationSnapshot,
        NotificationUrgency, SuggestedActionKind,
    },
    shell_ui::{
        ActivePopup, GlobalWindowInfo, PanelSpanRole, ShellUi, SliderTarget, TaskWindowInfo,
        UiAction,
    },
    system_ctrl::{collect_process_tree, SysCommand, SystemController, SystemSnapshot},
    updates::{
        has_persisted_lock_state_marker, persist_lock_state_marker, pop_secret_char,
        proc_ancestors_include, read_proc_cmdline, save_reload_snapshot, send_settings_cmd,
        take_external_cmd, take_fresh_reload_snapshot, zeroize_bytes, zeroize_string,
        ReloadSessionSnapshot, ReloadWindowEntry, UpdateStatus, UpdateWatcher,
    },
};

pub const NUM_WORKSPACES: usize = 9;

/// Seat focus target routing Wayland surfaces directly and XWayland surfaces through `X11Surface`
/// so X11 games/apps receive `XSetInputFocus`, `WM_TAKE_FOCUS`, and keyboard events cleanly.
#[derive(Debug, Clone, PartialEq)]
pub enum FocusTarget {
    Wayland(WlSurface),
    X11(X11Surface),
}

impl From<WlSurface> for FocusTarget {
    fn from(surface: WlSurface) -> Self {
        Self::Wayland(surface)
    }
}

impl From<smithay::desktop::PopupKind> for FocusTarget {
    fn from(popup: smithay::desktop::PopupKind) -> Self {
        Self::Wayland(popup.wl_surface().clone())
    }
}

impl IsAlive for FocusTarget {
    fn alive(&self) -> bool {
        match self {
            Self::Wayland(s) => s.alive(),
            Self::X11(x) => x.alive(),
        }
    }
}

impl WaylandFocus for FocusTarget {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            Self::Wayland(s) => Some(Cow::Borrowed(s)),
            Self::X11(x) => x.wl_surface().map(Cow::Owned),
        }
    }

    fn same_client_as(&self, object_id: &ObjectId) -> bool {
        match self {
            Self::Wayland(s) => s.id().same_client_as(object_id),
            Self::X11(x) => x.wl_surface().is_some_and(|s| s.id().same_client_as(object_id)),
        }
    }
}

impl KeyboardTarget<VeloxState> for FocusTarget {
    fn enter(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, keys: Vec<KeysymHandle<'_>>, serial: Serial) {
        match self {
            Self::Wayland(s) => KeyboardTarget::enter(s, seat, data, keys, serial),
            Self::X11(x) => KeyboardTarget::enter(x, seat, data, keys, serial),
        }
    }

    fn leave(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, serial: Serial) {
        match self {
            Self::Wayland(s) => KeyboardTarget::leave(s, seat, data, serial),
            Self::X11(x) => KeyboardTarget::leave(x, seat, data, serial),
        }
    }

    fn key(
        &self,
        seat: &Seat<VeloxState>,
        data: &mut VeloxState,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: u32,
    ) {
        match self {
            Self::Wayland(s) => KeyboardTarget::key(s, seat, data, key, state, serial, time),
            Self::X11(x) => KeyboardTarget::key(x, seat, data, key, state, serial, time),
        }
    }

    fn modifiers(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, modifiers: ModifiersState, serial: Serial) {
        match self {
            Self::Wayland(s) => KeyboardTarget::modifiers(s, seat, data, modifiers, serial),
            Self::X11(x) => KeyboardTarget::modifiers(x, seat, data, modifiers, serial),
        }
    }
}

impl PointerTarget<VeloxState> for FocusTarget {
    fn enter(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &MotionEvent) {
        data.last_pointer_focus_wl = self.wl_surface().map(Cow::into_owned);
        match self {
            Self::Wayland(s) => PointerTarget::enter(s, seat, data, event),
            Self::X11(x) => PointerTarget::enter(x, seat, data, event),
        }
    }

    fn motion(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &MotionEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::motion(s, seat, data, event),
            Self::X11(x) => PointerTarget::motion(x, seat, data, event),
        }
    }

    fn relative_motion(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &RelativeMotionEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::relative_motion(s, seat, data, event),
            Self::X11(x) => PointerTarget::relative_motion(x, seat, data, event),
        }
    }

    fn button(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &ButtonEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::button(s, seat, data, event),
            Self::X11(x) => PointerTarget::button(x, seat, data, event),
        }
    }

    fn axis(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, frame: AxisFrame) {
        match self {
            Self::Wayland(s) => PointerTarget::axis(s, seat, data, frame),
            Self::X11(x) => PointerTarget::axis(x, seat, data, frame),
        }
    }

    fn frame(&self, seat: &Seat<VeloxState>, data: &mut VeloxState) {
        match self {
            Self::Wayland(s) => PointerTarget::frame(s, seat, data),
            Self::X11(x) => PointerTarget::frame(x, seat, data),
        }
    }

    fn gesture_swipe_begin(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &GestureSwipeBeginEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::gesture_swipe_begin(s, seat, data, event),
            Self::X11(x) => PointerTarget::gesture_swipe_begin(x, seat, data, event),
        }
    }

    fn gesture_swipe_update(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &GestureSwipeUpdateEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::gesture_swipe_update(s, seat, data, event),
            Self::X11(x) => PointerTarget::gesture_swipe_update(x, seat, data, event),
        }
    }

    fn gesture_swipe_end(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &GestureSwipeEndEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::gesture_swipe_end(s, seat, data, event),
            Self::X11(x) => PointerTarget::gesture_swipe_end(x, seat, data, event),
        }
    }

    fn gesture_pinch_begin(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &GesturePinchBeginEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::gesture_pinch_begin(s, seat, data, event),
            Self::X11(x) => PointerTarget::gesture_pinch_begin(x, seat, data, event),
        }
    }

    fn gesture_pinch_update(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &GesturePinchUpdateEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::gesture_pinch_update(s, seat, data, event),
            Self::X11(x) => PointerTarget::gesture_pinch_update(x, seat, data, event),
        }
    }

    fn gesture_pinch_end(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &GesturePinchEndEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::gesture_pinch_end(s, seat, data, event),
            Self::X11(x) => PointerTarget::gesture_pinch_end(x, seat, data, event),
        }
    }

    fn gesture_hold_begin(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &GestureHoldBeginEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::gesture_hold_begin(s, seat, data, event),
            Self::X11(x) => PointerTarget::gesture_hold_begin(x, seat, data, event),
        }
    }

    fn gesture_hold_end(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, event: &GestureHoldEndEvent) {
        match self {
            Self::Wayland(s) => PointerTarget::gesture_hold_end(s, seat, data, event),
            Self::X11(x) => PointerTarget::gesture_hold_end(x, seat, data, event),
        }
    }

    fn leave(&self, seat: &Seat<VeloxState>, data: &mut VeloxState, serial: Serial, time: u32) {
        data.last_pointer_focus_wl = None;
        match self {
            Self::Wayland(s) => PointerTarget::leave(s, seat, data, serial, time),
            Self::X11(x) => PointerTarget::leave(x, seat, data, serial, time),
        }
    }
}

#[derive(Debug)]
pub struct WindowMeta {
    pub floating: bool,
    pub always_on_top: bool,
    pub fullscreen: bool,
    pub maximized: bool,
    pub minimized: bool,
    pub show_desktop_hidden: bool,
    pub snapped: Option<SnapZone>,
    pub restore_rect: Option<Rectangle<i32, Logical>>,
    pub override_redirect: bool,
    pub last_configured_rect: Option<Rectangle<i32, Logical>>,
    pub order_hint: Option<usize>,
    pub taskbar_order: u64,
    pub taskbar_manual_order: Option<usize>,
    pub is_game: Option<bool>,
    pub game_probe_sig: String,
    pub is_dialog_utility: bool,
    pub pending_initial_placement: bool,
    pub dialog_centered: bool,
    pub multitask_checked: bool,
    pub restore_fallback_checks: u8,
    pub restore_clamp_commits: u8,
    pub minimal_view: bool,
    pub minimal_slot_size: Size<i32, Logical>,
    pub minimal_card_buf: Option<MemoryRenderBuffer>,
    pub minimal_card_size: (i32, i32),
    pub minimal_card_sig: String,
    pub unfullscreen_hold_until: Option<Instant>,
    pub last_minimal_click_at: Option<Instant>,
    pub border_bufs: [SolidColorBuffer; 4],
    pub border_color: [f32; 4],
    pub border_geom: (i32, i32, i32),
    pub dim_buf: SolidColorBuffer,
    pub dim_size: Size<i32, Logical>,
    pub dim_color: [f32; 4],
    pub last_bg_frame_at: Instant,
    pub last_alive_at: Instant,
    pub ping_sent_at: Option<Instant>,
    pub last_input_at: Option<Instant>,
    pub last_commit_at: Instant,
    pub last_video_commit_at: Option<Instant>,
    pub detected_video_fps: u32,
    pub freeze_snoozed_until: Option<Instant>,
    pub frozen_input_since: Option<Instant>,
    pub unresponsive_since: Option<Instant>,
    pub close_requested_at: Option<Instant>,
}

impl Default for WindowMeta {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            floating: false,
            always_on_top: false,
            fullscreen: false,
            maximized: false,
            minimized: false,
            show_desktop_hidden: false,
            snapped: None,
            restore_rect: None,
            override_redirect: false,
            last_configured_rect: None,
            order_hint: None,
            taskbar_order: 0,
            taskbar_manual_order: None,
            is_game: None,
            game_probe_sig: String::new(),
            is_dialog_utility: false,
            pending_initial_placement: false,
            dialog_centered: false,
            multitask_checked: false,
            restore_fallback_checks: 0,
            restore_clamp_commits: 0,
            minimal_view: false,
            minimal_slot_size: (0, 0).into(),
            minimal_card_buf: None,
            minimal_card_size: (0, 0),
            minimal_card_sig: String::new(),
            unfullscreen_hold_until: None,
            last_minimal_click_at: None,
            border_bufs: std::array::from_fn(|_| SolidColorBuffer::default()),
            border_color: [0.0, 0.0, 0.0, 0.0],
            border_geom: (0, 0, 0),
            dim_buf: SolidColorBuffer::default(),
            dim_size: (0, 0).into(),
            dim_color: [0.0, 0.0, 0.0, 0.0],
            last_bg_frame_at: now,
            last_alive_at: now,
            ping_sent_at: None,
            last_input_at: None,
            last_commit_at: now,
            last_video_commit_at: None,
            detected_video_fps: 0,
            freeze_snoozed_until: None,
            frozen_input_since: None,
            unresponsive_since: None,
            close_requested_at: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PendingWindowRestore {
    pub entry: ReloadWindowEntry,
    pub spawned_pid: Option<u32>,
    pub applied: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum PointerLockMode {
    Free,
    Locked,
    Confined(Rectangle<i32, Logical>),
}

#[derive(Debug, Clone, Copy)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone)]
pub struct SurfaceCadenceSlot {
    pub surf_id: u64,
    pub last_commit_at: Instant,
    pub ema_dt_ms: f32,
    pub steady_count: u32,
    pub detected_video_fps: u32,
    pub area: i32,
}

#[derive(Debug, Default)]
pub struct CommitCadenceTracker {
    pub last_surface_id: u64,
    pub last_commit_at: Option<Instant>,
    pub ema_dt_ms: f32,
    pub steady_count: u32,
    pub detected_video_fps: u32,
    pub slots: Vec<SurfaceCadenceSlot>,
}

impl CommitCadenceTracker {
    pub fn classify_dt_ms(ema_dt_ms: f32) -> u32 {
        match ema_dt_ms {
            d if (37.5..=46.5).contains(&d) => {
                if d < 40.9 { 25 } else { 24 }
            }
            d if (28.5..37.5).contains(&d) => 30,
            d if (19.6..=23.5).contains(&d) => 50,
            // Include 13.5..=19.6ms so 60fps video quantized to 144Hz vsync (2 ticks = 13.89ms,
            // avg 16.67ms) is cleanly detected without false-triggering on 72-144Hz UI animations.
            d if (13.5..19.6).contains(&d) => 60,
            _ => 0,
        }
    }

    pub fn record_commit_at(
        &mut self,
        surf_id: u64,
        area: i32,
        animating: bool,
        is_game: bool,
        now: Instant,
    ) {
        if is_game {
            self.slots.retain(|s| s.surf_id != surf_id);
            if self.slots.is_empty() {
                self.detected_video_fps = 0;
                self.steady_count = 0;
            }
            return;
        }
        if animating || area < 320 * 180 {
            return;
        }

        // Track up to 8 independent visible surfaces so UI chrome/subtitle commits do not wipe
        // the steady frame-rate cadence of an active video surface.
        if let Some(pos) = self.slots.iter().position(|s| s.surf_id == surf_id) {
            let dt_ms = now
                .saturating_duration_since(self.slots[pos].last_commit_at)
                .as_secs_f32()
                * 1000.0;
            // Ignore duplicate back-to-back damage/sync commits within the same frame window.
            if dt_ms < 5.5 {
                return;
            }
            let slot = &mut self.slots[pos];
            slot.last_commit_at = now;
            slot.area = area;
            if (13.0..=55.0).contains(&dt_ms) {
                if slot.steady_count == 0 {
                    slot.ema_dt_ms = dt_ms;
                    slot.steady_count = 1;
                } else {
                    slot.ema_dt_ms = slot.ema_dt_ms * 0.80 + dt_ms * 0.20;
                    if (dt_ms - slot.ema_dt_ms).abs() <= 13.5 {
                        slot.steady_count = slot.steady_count.saturating_add(1);
                    } else {
                        slot.steady_count /= 2;
                    }
                }
                if slot.steady_count >= 20 {
                    slot.detected_video_fps = Self::classify_dt_ms(slot.ema_dt_ms);
                }
            } else if dt_ms > 220.0 {
                slot.steady_count = 0;
                slot.detected_video_fps = 0;
            }
        } else {
            if self.slots.len() >= 8 {
                if let Some((oldest_idx, _)) = self
                    .slots
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, s)| s.last_commit_at)
                {
                    self.slots.swap_remove(oldest_idx);
                }
            }
            self.slots.push(SurfaceCadenceSlot {
                surf_id,
                last_commit_at: now,
                ema_dt_ms: 0.0,
                steady_count: 0,
                detected_video_fps: 0,
                area,
            });
        }

        self.refresh_summary(surf_id, now);
    }

    pub fn record_commit(&mut self, surf_id: u64, area: i32, animating: bool, is_game: bool) {
        self.record_commit_at(surf_id, area, animating, is_game, Instant::now());
    }

    fn refresh_summary(&mut self, active_surf_id: u64, now: Instant) {
        self.slots
            .retain(|s| now.saturating_duration_since(s.last_commit_at).as_secs_f32() <= 3.5);
        if let Some(best) = self
            .slots
            .iter()
            .filter(|s| s.detected_video_fps > 0)
            .max_by_key(|s| (s.area, s.steady_count))
        {
            self.last_surface_id = best.surf_id;
            self.last_commit_at = Some(best.last_commit_at);
            self.ema_dt_ms = best.ema_dt_ms;
            self.steady_count = best.steady_count;
            self.detected_video_fps = best.detected_video_fps;
        } else if let Some(cur) = self.slots.iter().find(|s| s.surf_id == active_surf_id) {
            self.last_surface_id = cur.surf_id;
            self.last_commit_at = Some(cur.last_commit_at);
            self.ema_dt_ms = cur.ema_dt_ms;
            self.steady_count = cur.steady_count;
            self.detected_video_fps = 0;
        }
    }

    pub fn expire_if_idle(&mut self) -> bool {
        let now = Instant::now();
        let prev = self.detected_video_fps;
        self.slots
            .retain(|s| now.saturating_duration_since(s.last_commit_at).as_secs_f32() <= 3.5);
        self.detected_video_fps = self
            .slots
            .iter()
            .filter(|s| s.detected_video_fps > 0)
            .max_by_key(|s| (s.area, s.steady_count))
            .map(|s| {
                self.last_surface_id = s.surf_id;
                self.last_commit_at = Some(s.last_commit_at);
                self.ema_dt_ms = s.ema_dt_ms;
                self.steady_count = s.steady_count;
                s.detected_video_fps
            })
            .unwrap_or(0);
        if self.detected_video_fps == 0 {
            self.steady_count = 0;
        }
        prev != 0 && self.detected_video_fps == 0
    }

    pub fn window_video_fps_for_surface(&self, surf_id: u64, commit_area: i32) -> u32 {
        if commit_area < 180 * 100 {
            return 0;
        }
        self.slots
            .iter()
            .find(|s| s.surf_id == surf_id && s.detected_video_fps > 0)
            .map(|s| s.detected_video_fps)
            .unwrap_or(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum VeloxSelectionData {
    #[default]
    X11,
    ServerBuffer(u64),
}

#[derive(Debug, Default)]
pub struct ServerSelectionSlot {
    pub seq: AtomicU64,
    pub data: Mutex<Option<(u64, Vec<u8>)>>,
    pub ready: Condvar,
}

impl ServerSelectionSlot {
    pub fn next_id(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn store(&self, id: u64, bytes: Vec<u8>) {
        *self.data.lock().unwrap() = Some((id, bytes));
        self.ready.notify_all();
    }

    pub fn cached_bytes(&self, expected_id: u64) -> Option<Vec<u8>> {
        let guard = self.data.lock().unwrap();
        match guard.as_ref() {
            Some((id, buf)) if *id == expected_id => Some(buf.clone()),
            _ => None,
        }
    }

    pub fn write_to_fd_async(self: &Arc<Self>, expected_id: u64, fd: OwnedFd) {
        let slot = Arc::clone(self);
        std::thread::spawn(move || {
            use std::io::Write;
            let mut guard = slot.data.lock().unwrap();
            let deadline = Instant::now() + Duration::from_millis(450);
            while guard.as_ref().is_none_or(|(id, _)| *id != expected_id) {
                let now = Instant::now();
                if now >= deadline {
                    return;
                }
                let (g, _) = slot.ready.wait_timeout(guard, deadline - now).unwrap();
                guard = g;
            }
            let bytes = match guard.as_ref() {
                Some((id, buf)) if *id == expected_id => buf.clone(),
                _ => return,
            };
            drop(guard);
            let mut file = std::fs::File::from(fd);
            let _ = file.write_all(&bytes);
        });
    }
}

fn create_pipe_pair() -> Option<(OwnedFd, OwnedFd)> {
    let mut fds = [0i32; 2];
    // SAFETY: fds is a 2-element output array and O_CLOEXEC avoids leaking descriptors into children.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    // SAFETY: pipe2 succeeded so both file descriptors are valid open descriptors.
    unsafe { Some((OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapPreviewRole {
    Primary,
    Companion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapPreviewBox {
    pub rect: Rectangle<i32, Logical>,
    pub role: SnapPreviewRole,
}

#[derive(Debug, Clone)]
pub struct MoveGrabBackup {
    pub window: Window,
    pub initial_rect: Rectangle<i32, Logical>,
    pub was_floating: bool,
    pub was_maximized: bool,
    pub was_fullscreen: bool,
    pub was_snapped: Option<SnapZone>,
}

pub struct VeloxState {
    pub display_handle: DisplayHandle,
    pub config: Config,
    pub should_quit: bool,
    pub reload_requested: bool,
    pub wallpaper_dirty: bool,
    pub needs_redraw: bool,
    pub cursor_dirty: bool,
    pub display_config_dirty: bool,
    pub last_input_at: Instant,
    pub last_visible_commit_at: Instant,
    pub cadence: CommitCadenceTracker,
    pub display_telemetry: DisplayTelemetry,
    pub last_workspace_telemetry_sig: String,

    pub wayland_display: Option<String>,
    pub x11_display: Option<String>,

    pub workspaces: [Space<Window>; NUM_WORKSPACES],
    pub active_workspace: usize,
    pub outputs: Vec<Output>,
    pub popups: PopupManager,

    pub apps: Vec<DesktopApp>,
    pub ui: ShellUi,
    pub animator: WindowAnimator,
    pub sys: SystemController,
    pub sys_snap: SystemSnapshot,
    pub last_bt_connect_seq: u64,
    pub last_bt_pairing_prompt_id: u64,
    pub last_device_restore_seq: u64,
    pub notif_svc: Arc<NotificationService>,
    pub notif_snap: NotificationSnapshot,
    pub cooldown_saved_volume: Option<u8>,
    pub update_watcher: UpdateWatcher,
    pub update_status: UpdateStatus,
    pub update_seen_ver: u64,
    pub last_update_prompt_seq: u64,
    pub manual_update_check_requested: bool,
    pub pending_restores: Vec<PendingWindowRestore>,
    pub restore_deadline: Option<Instant>,
    pub restored_windows_spawned: bool,
    pub next_window_seq: u64,
    pub snap_previews: Vec<SnapPreviewBox>,
    pub snap_preview_fill_bufs: Vec<SolidColorBuffer>,
    pub snap_preview_edge_bufs: Vec<SolidColorBuffer>,
    pub active_move_backup: Option<MoveGrabBackup>,
    pub last_multitask_suggest_at: Option<Instant>,
    pub dismissed_multitask_pairs: std::collections::HashSet<(u64, u64)>,
    pub forwarded_down_keys: std::collections::HashSet<u32>,
    pub ignore_reload_mtime: u128,
    pub last_app_library_mtime: u128,
    pub last_apps_dir_sig: String,
    pub last_apps_dir_check: Instant,
    pub last_mem_hygiene_at: Instant,
    pub last_freeze_check_at: Instant,
    pub hardware_dirty: bool,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub layer_shell_state: WlrLayerShellState,
    pub xwayland_shell_state: XWaylandShellState,
    pub xwm: Option<X11Wm>,
    pub shm_state: ShmState,
    #[allow(dead_code)]
    pub viewporter_state: ViewporterState,
    #[allow(dead_code)]
    pub fractional_scale_manager_state: FractionalScaleManagerState,
    #[allow(dead_code)]
    pub pointer_constraints_state: PointerConstraintsState,
    #[allow(dead_code)]
    pub relative_pointer_manager_state: RelativePointerManagerState,
    pub dmabuf_state: DmabufState,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub dmabuf_formats: Vec<Format>,
    pub syncobj_state: Option<DrmSyncobjState>,
    pub pending_sync_sources: Vec<(Client, DrmSyncPointSource)>,
    #[allow(dead_code)]
    pub output_manager_state: OutputManagerState,
    pub seat_state: SeatState<Self>,
    pub data_device_state: DataDeviceState,
    pub primary_selection_state: PrimarySelectionState,
    pub data_control_state: WlrDataControlState,
    pub ext_data_control_state: ExtDataControlState,
    pub pending_x11_selections: Vec<(SelectionTarget, String, OwnedFd)>,
    pub server_clipboard: Arc<ServerSelectionSlot>,
    pub server_primary: Arc<ServerSelectionSlot>,
    pub last_terminal_right_click: Option<(Window, Point<f64, Logical>)>,

    #[allow(dead_code)]
    pub seat: Seat<Self>,
    pub pointer: PointerHandle<Self>,
    pub pointer_mutex_depth: u32,
    pub active_wm_grab: bool,
    pub last_pointer_focus_wl: Option<WlSurface>,
    pub keyboard: KeyboardHandle<Self>,
    pub pointer_location: Point<f64, Logical>,
    pub pointer_button_down: bool,
    pub mouse_config_dirty: bool,
    pub mouse_devices: Vec<String>,
    pub mouse_filter: MouseMotionFilterState,
    pub ignore_pointer_until: Option<Instant>,
    pub cursor_status: CursorImageStatus,
    pub super_only_pressed: bool,
    pub screen_locked: bool,
    pub lock_password_input: String,
    pub lock_error_msg: String,
    pub lock_auth_pending: Option<Arc<std::sync::Mutex<Option<Result<bool, &'static str>>>>>,
    pub idle_dimmed: bool,
    pub theater_dimmed: bool,
    pub taskbar_dimmed: bool,
    pub idle_asleep: bool,
    pub idle_dim_stage: crate::dynamic_display::IdleDimStage,
    pub idle_dim_alpha: f32,
    pub idle_dim_target: f32,
    pub idle_highlight_cap: f32,
    pub idle_highlight_cap_target: f32,
    pub idle_shift_px: (f32, f32),
    pub theater_dim_alpha: f32,
    pub theater_dim_target: f32,
    pub taskbar_dim_alpha: f32,
    pub taskbar_dim_target: f32,
    pub post_process_shader_failed: bool,
    pub live_dyn_apl_pct: u8,
    pub live_dyn_gain_pct: u8,
    pub live_dyn_power_saved_pct: u8,
    pub live_dyn_hw_backlight_pct: u8,
    pub last_sent_dyn_backlight_pct: Option<u8>,
    pub last_dim_step: Instant,
    pub idle_dim_buf: SolidColorBuffer,
    pub idle_sleep_buf: SolidColorBuffer,
    pub theater_bg_dim_buf: SolidColorBuffer,
    pub fs_scrim_bufs: std::collections::BTreeMap<String, SolidColorBuffer>,
}

/// Live hardware polling-rate tracker and physics-aware optical/RF jump guard state.
#[derive(Debug, Clone, Default)]
pub struct MouseMotionFilterState {
    pub last_utime_us: Option<u64>,
    pub dt_ema_us: f64,
    pub polling_hz: u32,
    pub sustained_mag: f64,
    pub last_vec: (f64, f64),
    pub jumps_blocked: u64,
}

impl MouseMotionFilterState {
    pub fn reset_motion(&mut self) {
        self.sustained_mag = 0.0;
        self.last_vec = (0.0, 0.0);
        self.last_utime_us = None;
        self.dt_ema_us = 0.0;
    }
}

impl VeloxState {
    pub fn new(display_handle: DisplayHandle, config: Config) -> Self {
        let compositor_state = CompositorState::new::<Self>(&display_handle);
        let xdg_shell_state = XdgShellState::new::<Self>(&display_handle);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&display_handle);
        let xwayland_shell_state = XWaylandShellState::new::<Self>(&display_handle);
        let shm_state = ShmState::new::<Self>(&display_handle, vec![]);
        let viewporter_state = ViewporterState::new::<Self>(&display_handle);
        let fractional_scale_manager_state =
            FractionalScaleManagerState::new::<Self>(&display_handle);
        let pointer_constraints_state = PointerConstraintsState::new::<Self>(&display_handle);
        let relative_pointer_manager_state = RelativePointerManagerState::new::<Self>(&display_handle);
        let dmabuf_state = DmabufState::new();
        let output_manager_state = OutputManagerState::new_with_xdg_output::<Self>(&display_handle);
        let mut seat_state = SeatState::new();
        let data_device_state = DataDeviceState::new::<Self>(&display_handle);
        let primary_selection_state = PrimarySelectionState::new::<Self>(&display_handle);
        let data_control_state = WlrDataControlState::new::<Self, _>(
            &display_handle,
            Some(&primary_selection_state),
            |_| true,
        );
        let ext_data_control_state = ExtDataControlState::new::<Self, _>(
            &display_handle,
            Some(&primary_selection_state),
            |_| true,
        );

        let mut seat = seat_state.new_wl_seat(&display_handle, "velox-seat");
        let kb_layouts = config.effective_kb_layouts_csv();
        let kb_variants = config.effective_kb_variants_csv();
        let kb_model = if config.kb_model.trim().is_empty() {
            "pc105"
        } else {
            config.kb_model.trim()
        };
        let kb_opts = if config.kb_options.trim().is_empty() {
            None
        } else {
            Some(config.kb_options.trim().to_string())
        };
        let xkb_cfg = XkbConfig {
            rules: "",
            model: kb_model,
            layout: &kb_layouts,
            variant: &kb_variants,
            options: kb_opts,
        };
        let keyboard = seat
            .add_keyboard(xkb_cfg, 200, 25)
            .or_else(|_| seat.add_keyboard(Default::default(), 200, 25))
            .expect("Failed to initialize keyboard on seat");
        let pointer = seat.add_pointer();

        let apps = scan_desktop_apps();
        let sys = SystemController::start_with_config(&config);
        sys.send(SysCommand::SetShowSystemProcesses {
            enabled: config.show_system_processes,
        });
        sys.restore_saved_hardware(&config);
        let sys_snap = sys.snapshot();
        let notif_svc = NotificationService::start(true);
        notif_svc.apply_config(&config);
        let mut active_workspace = 0usize;
        let mut restored_locked = false;
        let mut pending_restores = Vec::new();
        let mut restore_deadline = None;
        if let Some(restored) = take_fresh_reload_snapshot() {
            active_workspace = restored.active_workspace.min(NUM_WORKSPACES - 1);
            restored_locked = restored.locked;
            notif_svc.restore_items(restored.notifications);
            let count = restored.windows.len();
            notif_svc.mark_reloaded(env!("CARGO_PKG_VERSION"), count);
            pending_restores = restored
                .windows
                .into_iter()
                .map(|entry| PendingWindowRestore {
                    entry,
                    spawned_pid: None,
                    applied: false,
                })
                .collect();
            if !pending_restores.is_empty() {
                restore_deadline = Some(Instant::now() + Duration::from_secs(30));
            }
        }
        let notif_snap = notif_svc.snapshot();
        let initial_screen_locked = restored_locked || has_persisted_lock_state_marker();
        if initial_screen_locked {
            persist_lock_state_marker(true);
        }
        let update_watcher = UpdateWatcher::start(
            config.github_update_repo.clone(),
            config.check_github_updates,
            notif_svc.clone(),
        );
        let update_status = update_watcher.status();
        let update_seen_ver = update_watcher.version();
        if crate::config::sync_file_picker_portal(&config.files_cmd) {
            Self::restart_xdg_desktop_portal_async();
        }
        tracing::info!(count = apps.len(), "Indexed installed desktop applications");
        let initial_hw_backlight_pct = sys_snap.brightness_pct;

        Self {
            display_handle,
            config,
            should_quit: false,
            reload_requested: false,
            wallpaper_dirty: false,
            needs_redraw: true,
            cursor_dirty: true,
            display_config_dirty: true,
            last_input_at: Instant::now(),
            last_visible_commit_at: Instant::now(),
            cadence: CommitCadenceTracker::default(),
            display_telemetry: DisplayTelemetry::default(),
            last_workspace_telemetry_sig: String::new(),
            wayland_display: None,
            x11_display: None,
            workspaces: std::array::from_fn(|_| Space::default()),
            active_workspace,
            outputs: Vec::new(),
            popups: PopupManager::default(),
            apps,
            ui: ShellUi::new(),
            animator: WindowAnimator::default(),
            sys,
            sys_snap,
            last_bt_connect_seq: 0,
            last_bt_pairing_prompt_id: 0,
            last_device_restore_seq: 0,
            notif_svc,
            notif_snap,
            cooldown_saved_volume: None,
            update_watcher,
            update_status,
            update_seen_ver,
            last_update_prompt_seq: 0,
            manual_update_check_requested: false,
            pending_restores,
            restore_deadline,
            restored_windows_spawned: false,
            next_window_seq: 1,
            snap_previews: Vec::new(),
            snap_preview_fill_bufs: Vec::new(),
            snap_preview_edge_bufs: Vec::new(),
            active_move_backup: None,
            last_multitask_suggest_at: None,
            dismissed_multitask_pairs: std::collections::HashSet::new(),
            forwarded_down_keys: std::collections::HashSet::new(),
            ignore_reload_mtime: Config::config_modified_nanos(),
            last_app_library_mtime: AppLibraryStore::modified_nanos(),
            last_apps_dir_sig: desktop_dirs_signature(),
            last_apps_dir_check: Instant::now(),
            last_mem_hygiene_at: Instant::now(),
            last_freeze_check_at: Instant::now(),
            hardware_dirty: false,
            compositor_state,
            xdg_shell_state,
            layer_shell_state,
            xwayland_shell_state,
            xwm: None,
            shm_state,
            viewporter_state,
            fractional_scale_manager_state,
            pointer_constraints_state,
            relative_pointer_manager_state,
            dmabuf_state,
            dmabuf_global: None,
            dmabuf_formats: Vec::new(),
            syncobj_state: None,
            pending_sync_sources: Vec::new(),
            output_manager_state,
            seat_state,
            data_device_state,
            primary_selection_state,
            data_control_state,
            ext_data_control_state,
            pending_x11_selections: Vec::new(),
            server_clipboard: Arc::new(ServerSelectionSlot::default()),
            server_primary: Arc::new(ServerSelectionSlot::default()),
            last_terminal_right_click: None,
            seat,
            pointer,
            pointer_mutex_depth: 0,
            active_wm_grab: false,
            last_pointer_focus_wl: None,
            keyboard,
            pointer_location: (640.0, 400.0).into(),
            pointer_button_down: false,
            mouse_config_dirty: true,
            mouse_devices: Vec::new(),
            mouse_filter: MouseMotionFilterState::default(),
            ignore_pointer_until: None,
            cursor_status: CursorImageStatus::default_named(),
            super_only_pressed: false,
            screen_locked: initial_screen_locked,
            lock_password_input: String::new(),
            lock_error_msg: String::new(),
            lock_auth_pending: None,
            idle_dimmed: false,
            theater_dimmed: false,
            taskbar_dimmed: false,
            idle_asleep: false,
            idle_dim_stage: crate::dynamic_display::IdleDimStage::Active,
            idle_dim_alpha: 0.0,
            idle_dim_target: 0.0,
            idle_highlight_cap: 1.0,
            idle_highlight_cap_target: 1.0,
            idle_shift_px: (0.0, 0.0),
            theater_dim_alpha: 0.0,
            theater_dim_target: 0.0,
            taskbar_dim_alpha: 0.0,
            taskbar_dim_target: 0.0,
            post_process_shader_failed: false,
            live_dyn_apl_pct: 45,
            live_dyn_gain_pct: 100,
            live_dyn_power_saved_pct: 0,
            live_dyn_hw_backlight_pct: initial_hw_backlight_pct,
            last_sent_dyn_backlight_pct: None,
            last_dim_step: Instant::now(),
            idle_dim_buf: SolidColorBuffer::default(),
            idle_sleep_buf: SolidColorBuffer::default(),
            theater_bg_dim_buf: SolidColorBuffer::default(),
            fs_scrim_bufs: std::collections::BTreeMap::new(),
        }
    }

    pub fn any_window_playing_video(&self) -> bool {
        self.active_space().elements().any(|w| {
            let m = Self::window_meta(w);
            !m.override_redirect
                && !m.minimized
                && !m.show_desktop_hidden
                && self.is_window_playing_video(w)
        })
    }

    pub fn output_has_playing_video(&self, output: &Output) -> bool {
        self.active_space().elements().any(|w| {
            let m = Self::window_meta(w);
            !m.override_redirect
                && !m.minimized
                && !m.show_desktop_hidden
                && self.output_for_window(w).as_ref() == Some(output)
                && self.is_window_playing_video(w)
        })
    }

    pub fn has_fullscreen_game_on_output(&self, output: &Output) -> bool {
        if self.screen_locked || self.ui.is_popup_open() || self.is_pointer_grabbed() {
            return false;
        }
        let Some(win) = self.focused_window() else {
            return false;
        };
        if Self::window_meta(&win).unresponsive_since.is_some() {
            return false;
        }
        self.is_window_fullscreen_or_borderless_game(&win)
            && self.output_for_window(&win).as_ref() == Some(output)
    }

    pub fn should_post_process_output(&self, output: &Output) -> bool {
        if self.config.low_latency_mode
            || self.post_process_shader_failed
            || self.screen_locked
            || self.idle_asleep
        {
            return false;
        }
        if !self.config.dynamic_brightness_in_games
            && !self.idle_dim_stage.is_idle_dimmed()
            && self.has_fullscreen_game_on_output(output)
        {
            return false;
        }
        self.config.dynamic_brightness_mode.is_active()
            || (self.config.va_burnin_guard
                && (self.idle_highlight_cap < 0.995
                    || self.idle_highlight_cap_target < 0.995
                    || self.idle_shift_px.0.abs() > 0.01
                    || self.idle_shift_px.1.abs() > 0.01))
    }

    pub fn wake_from_user_input(&mut self) {
        let was_input_idle = self.config.video_battery_saver
            && !self.config.low_latency_mode
            && self.last_input_at.elapsed().as_secs_f32() >= 1.2;
        self.last_input_at = Instant::now();
        let was_active_idle = self.idle_dimmed
            || self.theater_dimmed
            || self.taskbar_dimmed
            || self.idle_asleep
            || self.idle_dim_stage != crate::dynamic_display::IdleDimStage::Active
            || self.idle_dim_target > 0.001
            || self.idle_highlight_cap_target < 0.995
            || self.idle_shift_px.0.abs() > 0.01
            || self.idle_shift_px.1.abs() > 0.01;
        if was_active_idle {
            self.idle_dimmed = false;
            self.theater_dimmed = false;
            self.taskbar_dimmed = false;
            self.idle_asleep = false;
            self.idle_dim_stage = crate::dynamic_display::IdleDimStage::Active;
            self.idle_dim_target = 0.0;
            self.idle_highlight_cap_target = 1.0;
            self.theater_dim_target = 0.0;
            self.taskbar_dim_target = 0.0;
            self.idle_shift_px = (0.0, 0.0);
            self.sync_dynamic_backlight_target(None);
            self.needs_redraw = true;
            self.display_config_dirty = true;
        } else if was_input_idle {
            self.display_config_dirty = true;
            self.needs_redraw = true;
        }
    }

    pub fn sync_dynamic_backlight_target(&mut self, next_hw_pct: Option<u8>) {
        if next_hw_pct != self.last_sent_dyn_backlight_pct {
            self.last_sent_dyn_backlight_pct = next_hw_pct;
            if self.sys_snap.brightness_supported {
                self.sys
                    .send(SysCommand::SetDynamicBacklight { pct: next_hw_pct });
            }
        }
        self.live_dyn_hw_backlight_pct = next_hw_pct.unwrap_or(self.sys_snap.brightness_pct);
    }

    pub fn apply_dynamic_report(
        &mut self,
        apl_pct: u8,
        gain_pct: u8,
        power_saved_pct: u8,
        hw_backlight_pct: u8,
    ) {
        self.live_dyn_apl_pct = apl_pct;
        self.live_dyn_gain_pct = gain_pct;
        self.live_dyn_power_saved_pct = power_saved_pct;
        if self.config.dynamic_power_backlight_sync && self.sys_snap.brightness_supported {
            let want_opt = if hw_backlight_pct < self.sys_snap.brightness_pct {
                Some(hw_backlight_pct)
            } else {
                None
            };
            self.sync_dynamic_backlight_target(want_opt);
        } else {
            self.sync_dynamic_backlight_target(None);
        }
    }

    pub fn is_dim_animating(&self) -> bool {
        (self.idle_dim_alpha - self.idle_dim_target).abs() > 0.004
            || (self.idle_highlight_cap - self.idle_highlight_cap_target).abs() > 0.004
            || (self.theater_dim_alpha - self.theater_dim_target).abs() > 0.004
            || (self.taskbar_dim_alpha - self.taskbar_dim_target).abs() > 0.004
    }

    pub fn any_compositor_animating(&self) -> bool {
        self.animator.any_active() || self.ui.is_animating() || self.is_dim_animating()
    }

    pub fn step_idle_dim_animations(&mut self, fallback_dt: f32) {
        let elapsed = self.last_dim_step.elapsed().as_secs_f32();
        if elapsed < 0.002
            && (self.idle_dim_alpha > 0.0
                || self.theater_dim_alpha > 0.0
                || self.taskbar_dim_alpha > 0.0
                || (self.idle_highlight_cap - 1.0).abs() > 0.004)
        {
            return;
        }
        let dt = elapsed.clamp(0.004, 0.05).max(fallback_dt.min(0.05));
        self.last_dim_step = Instant::now();

        let step_towards = |cur: &mut f32, target: f32, animations: bool, up_spd: f32, dn_spd: f32, min_v: f32, max_v: f32| {
            if !animations || (*cur - target).abs() <= 0.005 {
                *cur = target.clamp(min_v, max_v);
            } else {
                let speed = if target > *cur { up_spd } else { dn_spd };
                let factor = (dt * speed).clamp(0.02, 0.72);
                *cur = (*cur + (target - *cur) * factor).clamp(min_v, max_v);
            }
        };
        step_towards(
            &mut self.idle_dim_alpha,
            self.idle_dim_target,
            self.config.animations_enabled,
            2.2,
            16.0,
            0.0,
            0.96,
        );
        step_towards(
            &mut self.idle_highlight_cap,
            self.idle_highlight_cap_target,
            self.config.animations_enabled,
            16.0,
            2.4,
            0.20,
            1.0,
        );
        step_towards(
            &mut self.theater_dim_alpha,
            self.theater_dim_target,
            self.config.animations_enabled,
            2.4,
            14.0,
            0.0,
            0.90,
        );
        step_towards(
            &mut self.taskbar_dim_alpha,
            self.taskbar_dim_target,
            self.config.animations_enabled,
            2.4,
            14.0,
            0.0,
            0.92,
        );
    }

    pub fn update_idle_power_states(&mut self) -> bool {
        let raw_idle = self.last_input_at.elapsed().as_secs();
        let video_playing = !self.is_pointer_grabbed() && self.any_window_playing_video();
        let suppress_taskbar_dim = self.ui.is_popup_open()
            || self.ui.taskbar_edit_mode
            || self.ui.panel_hit_at_panel_geo(self.pointer_location).is_some();
        let plan = crate::dynamic_display::compute_progressive_idle_plan(
            raw_idle,
            self.config.idle_dim_secs,
            self.config.idle_sleep_secs,
            self.config.idle_inhibit_on_video,
            video_playing,
            self.config.va_burnin_guard,
            self.config.idle_dim_level,
            suppress_taskbar_dim,
        );
        if plan.sleep_due && self.config.lock_on_sleep && !self.screen_locked {
            self.lock_screen();
        }
        let next_dim = plan.stage.is_idle_dimmed();
        let next_theater = plan.theater_dim_alpha > 0.01;
        let next_taskbar_dim = plan.taskbar_dim_alpha > 0.01;
        let next_sleep = plan.sleep_due;
        let next_shift = crate::dynamic_display::compute_pixel_orbit_offset(
            plan.burnin_elapsed_secs,
            plan.burnin_orbit_active && self.config.va_burnin_guard,
        );
        let shift_changed = (next_shift.0 - self.idle_shift_px.0).abs() > 0.12
            || (next_shift.1 - self.idle_shift_px.1).abs() > 0.12;

        if self.config.dynamic_power_backlight_sync
            && (!self.config.dynamic_brightness_mode.is_active() || self.post_process_shader_failed)
        {
            let target_hw = crate::dynamic_display::compute_backlight_target_pct(
                self.sys_snap.brightness_pct,
                self.config.dynamic_brightness_mode,
                self.config.dynamic_power_backlight_sync,
                0.50,
                0.30,
                plan.stage,
                self.config.va_burnin_guard,
            );
            let want_opt = if target_hw < self.sys_snap.brightness_pct {
                Some(target_hw)
            } else {
                None
            };
            self.sync_dynamic_backlight_target(want_opt);
        } else if !self.config.dynamic_power_backlight_sync {
            self.sync_dynamic_backlight_target(None);
        }

        let targets_changed = plan.stage != self.idle_dim_stage
            || next_dim != self.idle_dimmed
            || next_theater != self.theater_dimmed
            || next_taskbar_dim != self.taskbar_dimmed
            || next_sleep != self.idle_asleep
            || (plan.screen_dim_alpha - self.idle_dim_target).abs() > 0.005
            || (plan.highlight_cap - self.idle_highlight_cap_target).abs() > 0.005
            || (plan.theater_dim_alpha - self.theater_dim_target).abs() > 0.005
            || (plan.taskbar_dim_alpha - self.taskbar_dim_target).abs() > 0.005
            || shift_changed;

        if targets_changed {
            self.idle_dim_stage = plan.stage;
            self.idle_dimmed = next_dim;
            self.theater_dimmed = next_theater;
            self.taskbar_dimmed = next_taskbar_dim;
            self.idle_asleep = next_sleep;
            self.idle_dim_target = plan.screen_dim_alpha;
            self.idle_highlight_cap_target = plan.highlight_cap;
            self.theater_dim_target = plan.theater_dim_alpha;
            self.taskbar_dim_target = plan.taskbar_dim_alpha;
            self.idle_shift_px = next_shift;
            self.needs_redraw = true;
            return true;
        }
        false
    }

    pub fn lock_state_on_vt_activate(currently_locked: bool) -> bool {
        currently_locked
    }

    pub fn external_cmd_allowed_while_locked(cmd: &str) -> bool {
        cmd == "lock-builtin" || cmd.starts_with("lock-builtin-warn:")
    }

    pub fn lock_screen(&mut self) {
        if self.screen_locked {
            persist_lock_state_marker(true);
            self.needs_redraw = true;
            return;
        }
        self.deactivate_focused_pointer_constraint();
        self.ui.close_popup();
        if self.config.lock_screen_mode == crate::config::LockScreenMode::LightDm {
            // Hand the seat to the LightDM greeter (real PAM auth outside the compositor).
            // Try official LightDM CLI + System D-Bus routes with explicit XDG_SEAT_PATH / Seat0 fallback.
            std::thread::Builder::new()
                .name("velox-dm-lock".to_string())
                .spawn(|| {
                    use std::os::unix::process::CommandExt;
                    let dbus_addr = std::env::var("DBUS_SYSTEM_BUS_ADDRESS")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "unix:path=/run/dbus/system_bus_socket".to_string());

                    let seat_path = std::env::var("XDG_SEAT_PATH")
                        .ok()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| {
                            // Attempt dynamic seat discovery on DisplayManager D-Bus object.
                            let out = std::process::Command::new("/usr/bin/gdbus")
                                .args([
                                    "call",
                                    "--system",
                                    "--dest",
                                    "org.freedesktop.DisplayManager",
                                    "--object-path",
                                    "/org/freedesktop/DisplayManager",
                                    "--method",
                                    "org.freedesktop.DBus.Properties.Get",
                                    "org.freedesktop.DisplayManager",
                                    "Seats",
                                ])
                                .env("DBUS_SYSTEM_BUS_ADDRESS", &dbus_addr)
                                .output()
                                .ok();
                            if let Some(o) = out {
                                let txt = String::from_utf8_lossy(&o.stdout);
                                if let Some(idx) = txt.find("/org/freedesktop/DisplayManager/Seat") {
                                    let tail = &txt[idx..];
                                    let end = tail
                                        .find(['\'', '"', ',', ']'])
                                        .unwrap_or(tail.len());
                                    if end > 0 {
                                        return tail[..end].to_string();
                                    }
                                }
                            }
                            "/org/freedesktop/DisplayManager/Seat0".to_string()
                        });

                    let run_cmd = |bin: &str, args: &[&str]| -> Result<(), String> {
                        let mut cmd = std::process::Command::new(bin);
                        cmd.args(args)
                            .env("XDG_SEAT_PATH", &seat_path)
                            .env("DBUS_SYSTEM_BUS_ADDRESS", &dbus_addr);
                        unsafe {
                            cmd.pre_exec(|| {
                                for sig in [
                                    libc::SIGTERM,
                                    libc::SIGHUP,
                                    libc::SIGQUIT,
                                    libc::SIGINT,
                                ] {
                                    libc::signal(sig, libc::SIG_DFL);
                                }
                                Ok(())
                            });
                        }
                        match cmd.output() {
                            Ok(o) if o.status.success() => Ok(()),
                            Ok(o) => {
                                let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
                                let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
                                Err(format!(
                                    "{} ({}): {}",
                                    bin,
                                    o.status.code().unwrap_or(-1),
                                    if !err.is_empty() { err } else { out }
                                ))
                            }
                            Err(e) => Err(format!("{bin}: {e}")),
                        }
                    };

                    let attempts: [(&str, &[&str]); 5] = [
                        ("/usr/bin/dm-tool", &["lock"]),
                        ("/usr/bin/dm-tool", &["switch-to-greeter"]),
                        (
                            "/usr/bin/gdbus",
                            &[
                                "call",
                                "--system",
                                "--dest",
                                "org.freedesktop.DisplayManager",
                                "--object-path",
                                seat_path.as_str(),
                                "--method",
                                "org.freedesktop.DisplayManager.Seat.Lock",
                            ],
                        ),
                        (
                            "/usr/bin/gdbus",
                            &[
                                "call",
                                "--system",
                                "--dest",
                                "org.freedesktop.DisplayManager",
                                "--object-path",
                                seat_path.as_str(),
                                "--method",
                                "org.freedesktop.DisplayManager.Seat.SwitchToGreeter",
                            ],
                        ),
                        (
                            "/usr/bin/dbus-send",
                            &[
                                "--system",
                                "--print-reply",
                                "--dest=org.freedesktop.DisplayManager",
                                seat_path.as_str(),
                                "org.freedesktop.DisplayManager.Seat.SwitchToGreeter",
                            ],
                        ),
                    ];
                    let mut last_err = String::new();
                    for (bin, args) in attempts {
                        match run_cmd(bin, args) {
                            Ok(()) => {
                                tracing::info!(bin, ?args, %seat_path, "Locked/switched to LightDM greeter");
                                return;
                            }
                            Err(err) => {
                                tracing::warn!(bin, ?args, %err, "LightDM lock attempt failed");
                                last_err = err;
                            }
                        }
                    }
                    tracing::error!(%last_err, "All LightDM lock attempts failed; falling back to built-in lock");
                    let short: String = last_err.chars().take(120).collect();
                    crate::updates::send_external_cmd(&format!("lock-builtin-warn:{short}"));
                })
                .ok();
            self.needs_redraw = true;
            return;
        }
        self.lock_screen_builtin();
    }

    pub fn clear_lock_password_input(&mut self) {
        zeroize_string(&mut self.lock_password_input);
    }

    pub fn pop_lock_password_char(&mut self) {
        pop_secret_char(&mut self.lock_password_input);
    }

    pub fn lock_screen_builtin(&mut self) {
        self.deactivate_focused_pointer_constraint();
        self.ui.close_popup();
        self.screen_locked = true;
        persist_lock_state_marker(true);
        self.clear_lock_password_input();
        self.lock_error_msg.clear();
        self.lock_auth_pending = None;
        self.needs_redraw = true;
    }

    pub fn submit_lock_password(&mut self) {
        if !self.screen_locked || self.lock_auth_pending.is_some() {
            return;
        }
        let mut pwd = self.lock_password_input.clone();
        self.lock_error_msg.clear();
        let result_slot = Arc::new(std::sync::Mutex::new(None));
        let slot_bg = Arc::clone(&result_slot);
        self.lock_auth_pending = Some(result_slot);
        self.needs_redraw = true;

        std::thread::Builder::new()
            .name("velox-lock-auth".to_string())
            .spawn(move || {
                let outcome = verify_user_password_unix_chkpwd(&pwd);
                zeroize_string(&mut pwd);
                if let Ok(mut guard) = slot_bg.lock() {
                    *guard = Some(outcome);
                }
            })
            .ok();
    }

    pub fn perform_periodic_memory_hygiene(&mut self, force: bool) {
        let under_pressure = self
            .sys_snap
            .memory
            .is_under_memory_pressure(self.config.ram_cache_threshold_pct);
        let interval = if under_pressure {
            Duration::from_secs(6)
        } else {
            Duration::from_secs(12)
        };
        if !force && self.last_mem_hygiene_at.elapsed() < interval {
            return;
        }
        self.last_mem_hygiene_at = Instant::now();

        self.ui.trim_caches();
        if !self.screen_locked {
            self.ui.release_lock_buffers();
        }
        let output_names: Vec<String> = self.outputs.iter().map(|o| o.name()).collect();
        self.ui.retain_extra_panel_outputs(&output_names);

        let minimal_enabled = self.config.minimal_view_enabled;
        let active_ws = self.active_workspace;
        for (ws_idx, space) in self.workspaces.iter().enumerate() {
            if !minimal_enabled || ws_idx != active_ws || force {
                for win in space.elements() {
                    let mut meta = Self::window_meta_mut(win);
                    if meta.minimal_card_buf.is_some() {
                        meta.minimal_card_buf = None;
                        meta.minimal_card_sig.clear();
                        meta.minimal_card_size = (0, 0);
                    }
                }
            }
        }

        crate::apps::trim_icon_cache(if force || under_pressure { 32 } else { 64 });
        trim_process_heaps();
    }

    pub fn poll_lock_auth(&mut self) {
        let outcome = self
            .lock_auth_pending
            .as_ref()
            .and_then(|slot| slot.lock().ok().and_then(|g| *g));
        if let Some(result) = outcome {
            self.lock_auth_pending = None;
            self.clear_lock_password_input();
            match result {
                Ok(true) => {
                    self.screen_locked = false;
                    persist_lock_state_marker(false);
                    self.lock_error_msg.clear();
                    self.ui.release_lock_buffers();
                    self.wake_from_user_input();
                    self.sync_focused_pointer_constraint();
                }
                Ok(false) => {
                    self.lock_error_msg = "Incorrect password — try again".to_string();
                }
                Err(reason) => {
                    self.lock_error_msg = reason.to_string();
                }
            }
            self.needs_redraw = true;
        }
    }

    pub fn is_window_unresponsive(&self, win: &Window) -> bool {
        Self::window_meta(win).unresponsive_since.is_some()
    }

    pub fn x11_unresponsive_wait_secs(
        close_wait_secs: Option<u64>,
        since_commit_secs: u64,
        unanswered_input_secs: Option<u64>,
        is_stopped_t: bool,
        is_game: bool,
    ) -> Option<u64> {
        if let Some(cw) = close_wait_secs {
            if cw >= 5 {
                return Some(cw);
            }
        }
        let (min_commit, min_input, min_stopped) = if is_game { (30, 25, 25) } else { (10, 8, 12) };
        if let Some(inp_wait) = unanswered_input_secs {
            if since_commit_secs >= min_commit && inp_wait >= min_input {
                return Some(since_commit_secs);
            }
        }
        if is_stopped_t && since_commit_secs >= min_stopped {
            return Some(since_commit_secs);
        }
        None
    }

    pub fn note_window_commit_alive(&mut self, win: &Window, now: Instant) {
        let win_id = (win.user_data() as *const _) as usize as u64;
        let is_x11 = win.x11_surface().is_some();
        let was_unresp = {
            let mut m = Self::window_meta_mut(win);
            m.last_commit_at = now;
            m.frozen_input_since = None;
            if is_x11 {
                m.last_alive_at = now;
            }
            let prev = m.unresponsive_since.take().is_some();
            if is_x11 && prev {
                m.freeze_snoozed_until = None;
            }
            prev
        };
        if was_unresp
            && self.ui.active_popup == ActivePopup::UnresponsiveApp
            && self.ui.unresponsive_app.as_ref().is_some_and(|u| u.win_id == win_id)
        {
            self.ui.unresponsive_app = None;
            self.ui.close_popup();
            self.sync_focused_pointer_constraint();
            self.needs_redraw = true;
        }
    }

    pub fn record_window_pong_for_client(
        &mut self,
        client: &smithay::wayland::shell::xdg::ShellClient,
    ) {
        let now = Instant::now();
        let mut recovered_ids = Vec::new();
        for ws in &self.workspaces {
            for win in ws.elements() {
                if let Some(tl) = win.toplevel() {
                    if &tl.client() == client {
                        let mut m = Self::window_meta_mut(win);
                        m.last_alive_at = now;
                        m.ping_sent_at = None;
                        m.frozen_input_since = None;
                        m.freeze_snoozed_until = None;
                        if m.unresponsive_since.take().is_some() {
                            let wid = (win.user_data() as *const _) as usize as u64;
                            recovered_ids.push(wid);
                        }
                    }
                }
            }
        }
        if self.ui.active_popup == ActivePopup::UnresponsiveApp {
            if let Some(ref u) = self.ui.unresponsive_app {
                if recovered_ids.contains(&u.win_id) {
                    self.ui.unresponsive_app = None;
                    self.ui.close_popup();
                    self.sync_focused_pointer_constraint();
                    self.needs_redraw = true;
                }
            }
        }
    }

    pub fn wait_unresponsive_app(&mut self) {
        if let Some(info) = self.ui.unresponsive_app.take() {
            let snooze = Instant::now() + Duration::from_secs(35);
            for ws in &self.workspaces {
                for win in ws.elements() {
                    let wid = (win.user_data() as *const _) as usize as u64;
                    if wid == info.win_id {
                        let mut m = Self::window_meta_mut(win);
                        m.freeze_snoozed_until = Some(snooze);
                        m.close_requested_at = None;
                        m.frozen_input_since = None;
                        if m.ping_sent_at.is_some() {
                            m.ping_sent_at = Some(Instant::now());
                        }
                        if m.last_input_at.is_some() {
                            m.last_input_at = Some(Instant::now());
                        }
                    }
                }
            }
        }
        if self.ui.active_popup == ActivePopup::UnresponsiveApp {
            self.ui.close_popup();
        }
        self.sync_focused_pointer_constraint();
        self.needs_redraw = true;
    }

    pub fn kill_unresponsive_app(&mut self) {
        let Some(info) = self.ui.unresponsive_app.take() else {
            if self.ui.active_popup == ActivePopup::UnresponsiveApp {
                self.ui.close_popup();
            }
            return;
        };
        if self.ui.active_popup == ActivePopup::UnresponsiveApp {
            self.ui.close_popup();
        }
        let target_win = self
            .workspaces
            .iter()
            .flat_map(|ws| ws.elements())
            .find(|w| ((w.user_data() as *const _) as usize as u64) == info.win_id)
            .cloned();

        let kill_pid = target_win
            .as_ref()
            .and_then(|w| self.safe_host_window_pid(w))
            .or_else(|| {
                info.pid.filter(|&p| {
                    target_win.as_ref().is_some_and(|w| w.toplevel().is_some())
                        || Self::is_verified_host_x11_pid(p, &info.app_id, info.is_fullscreen_game)
                })
            });
        if let Some(pid) = kill_pid {
            self.sys.send(SysCommand::KillProcess {
                pids: vec![pid],
                force: true,
            });
        }
        if let Some(win) = target_win {
            if let Some(x11) = win.x11_surface() {
                let _ = x11.close();
            }
            if let Some(tl) = win.toplevel() {
                let _ = tl.client().unresponsive();
            }
            self.remove_window_elem(&win);
        }
        self.sync_focused_pointer_constraint();
        self.needs_redraw = true;
    }

    pub fn tick_window_freeze_monitor(&mut self) {
        if self.last_freeze_check_at.elapsed() < Duration::from_secs(2) {
            return;
        }
        let now = Instant::now();
        self.last_freeze_check_at = now;

        // Auto-dismiss modal if the tracked window disappeared.
        if self.ui.active_popup == ActivePopup::UnresponsiveApp {
            if let Some(ref info) = self.ui.unresponsive_app {
                let still_exists = self.active_space().elements().any(|w| {
                    ((w.user_data() as *const _) as usize as u64) == info.win_id
                });
                if !still_exists {
                    self.ui.unresponsive_app = None;
                    self.ui.close_popup();
                    self.sync_focused_pointer_constraint();
                    self.needs_redraw = true;
                }
            }
        }

        let focused = self.focused_window();
        let wins: Vec<Window> = self
            .active_space()
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect && !m.minimized && !m.show_desktop_hidden
            })
            .cloned()
            .collect();

        let mut worst_frozen: Option<(u64, Window, u64)> = None;
        for win in wins {
            let wid = (win.user_data() as *const _) as usize as u64;
            let (
                snoozed,
                ping_sent,
                close_req,
                last_input,
                last_commit,
                frozen_input_since,
                unresp_since,
            ) = {
                let m = Self::window_meta(&win);
                (
                    m.freeze_snoozed_until,
                    m.ping_sent_at,
                    m.close_requested_at,
                    m.last_input_at,
                    m.last_commit_at,
                    m.frozen_input_since,
                    m.unresponsive_since,
                )
            };
            if snoozed.is_some_and(|dl| now < dl) {
                continue;
            }
            let win_is_game = self.is_game_window(&win);
            let mut frozen_secs: Option<u64> = None;

            if let Some(tl) = win.toplevel() {
                if ping_sent.is_none() {
                    let serial = SERIAL_COUNTER.next_serial();
                    match tl.client().send_ping(serial) {
                        Ok(())
                        | Err(smithay::wayland::shell::PingError::PingAlreadyPending(_)) => {
                            Self::window_meta_mut(&win).ping_sent_at = Some(now);
                        }
                        Err(_) => {}
                    }
                } else if let Some(sent_at) = ping_sent {
                    let wait = now.saturating_duration_since(sent_at).as_secs();
                    let close_wait = close_req
                        .map(|c| now.saturating_duration_since(c).as_secs())
                        .unwrap_or(0);
                    let min_wait = if win_is_game { 30 } else { 12 };
                    if wait >= min_wait || (close_req.is_some() && close_wait >= 5 && wait >= 4) {
                        frozen_secs = Some(wait.max(close_wait));
                    }
                }
            } else if win.x11_surface().is_some() {
                let close_wait_secs =
                    close_req.map(|c| now.saturating_duration_since(c).as_secs());
                let since_commit = now.saturating_duration_since(last_commit).as_secs();
                let latched_inp = if focused.as_ref() == Some(&win) {
                    if let Some(anchor) = frozen_input_since {
                        Some(anchor)
                    } else if let Some(inp_at) = last_input {
                        if inp_at > last_commit + Duration::from_millis(500) {
                            Self::window_meta_mut(&win).frozen_input_since = Some(inp_at);
                            Some(inp_at)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    frozen_input_since
                };
                let unanswered_input_secs =
                    latched_inp.map(|t| now.saturating_duration_since(t).as_secs());
                let is_stopped_t = self.safe_host_window_pid(&win).is_some_and(|pid| {
                    std::fs::read_to_string(format!("/proc/{pid}/stat"))
                        .ok()
                        .and_then(|stat| {
                            stat.rfind(')').and_then(|rp| {
                                stat[rp + 1..].trim_start().chars().next()
                            })
                        })
                        == Some('T')
                });
                frozen_secs = Self::x11_unresponsive_wait_secs(
                    close_wait_secs,
                    since_commit,
                    unanswered_input_secs,
                    is_stopped_t,
                    win_is_game,
                );
            }

            if let Some(secs) = frozen_secs {
                let first_marked = unresp_since.unwrap_or(now);
                if unresp_since.is_none() {
                    Self::window_meta_mut(&win).unresponsive_since = Some(first_marked);
                }
                if worst_frozen
                    .as_ref()
                    .is_none_or(|(_, _, prev_s)| secs > *prev_s)
                {
                    worst_frozen = Some((wid, win.clone(), secs));
                }
            } else if unresp_since.is_some() {
                Self::window_meta_mut(&win).unresponsive_since = None;
            }
        }

        if let Some((wid, win, secs)) = worst_frozen {
            let can_prompt = matches!(
                self.ui.active_popup,
                ActivePopup::None | ActivePopup::UnresponsiveApp
            );
            if can_prompt && !self.screen_locked {
                let is_fs_game =
                    Self::window_meta(&win).fullscreen && self.is_game_window(&win);
                let out_name = self
                    .output_for_window(&win)
                    .map(|o| o.name())
                    .unwrap_or_default();
                let next_info = crate::shell_ui::UnresponsiveAppInfo {
                    win_id: wid,
                    title: Self::window_title(&win),
                    app_id: Self::window_app_id(&win),
                    pid: self.safe_host_window_pid(&win),
                    frozen_secs: secs,
                    is_fullscreen_game: is_fs_game,
                    output_name: out_name,
                };
                if self.ui.unresponsive_app.as_ref() != Some(&next_info)
                    || self.ui.active_popup != ActivePopup::UnresponsiveApp
                {
                    self.deactivate_focused_pointer_constraint();
                    self.cursor_status = CursorImageStatus::default_named();
                    self.ui.unresponsive_app = Some(next_info);
                    if self.ui.active_popup != ActivePopup::UnresponsiveApp {
                        self.ui.open_popup(ActivePopup::UnresponsiveApp);
                    }
                    self.needs_redraw = true;
                }
            }
        } else if self.ui.active_popup == ActivePopup::UnresponsiveApp {
            let still_exists = self.ui.unresponsive_app.as_ref().is_some_and(|info| {
                self.workspaces
                    .iter()
                    .flat_map(|ws| ws.elements())
                    .any(|w| Self::window_id(w) == info.win_id)
            });
            if !still_exists {
                self.ui.unresponsive_app = None;
                self.ui.close_popup();
                self.sync_focused_pointer_constraint();
                self.needs_redraw = true;
            }
        }
    }

    pub fn refresh_system_snapshot(&mut self) -> bool {
        let mut changed = false;
        let was_cooling = self.notif_snap.cooldown_active;
        self.notif_svc.tick(&self.config);
        self.poll_lock_auth();
        self.tick_window_freeze_monitor();
        self.tick_multitask_suggestion();
        if self.update_idle_power_states() {
            changed = true;
        }
        if let Some(latest) = self.sys.snapshot_if_changed(self.sys_snap.version) {
            if latest.bt_connect_event_seq != self.last_bt_connect_seq {
                self.last_bt_connect_seq = latest.bt_connect_event_seq;
                if let Some(ref bt) = latest.last_bt_connected {
                    let default_key = if bt.active_mode == "mic_audio"
                        || bt.active_mode == "audio_only"
                        || bt.active_mode == "mic_only"
                    {
                        format!("bt:{}:{}", bt.mac, bt.active_mode)
                    } else if bt.has_audio {
                        format!("bt:{}:audio_only", bt.mac)
                    } else if bt.has_mic {
                        format!("bt:{}:mic_only", bt.mac)
                    } else {
                        format!("bt:{}:keep", bt.mac)
                    };
                    let options = vec![
                        crate::notifications::NotificationOption {
                            key: format!("bt:{}:mic_audio", bt.mac),
                            label: "Mic + Audio (Headset)".to_string(),
                            available: bt.has_audio && bt.has_mic,
                            checked: bt.active_mode == "mic_audio",
                        },
                        crate::notifications::NotificationOption {
                            key: format!("bt:{}:audio_only", bt.mac),
                            label: "HD Audio (Stereo)".to_string(),
                            available: bt.has_audio,
                            checked: bt.active_mode == "audio_only",
                        },
                        crate::notifications::NotificationOption {
                            key: format!("bt:{}:mic_only", bt.mac),
                            label: "Mic Only (Keep Speakers)".to_string(),
                            available: bt.has_mic,
                            checked: bt.active_mode == "mic_only",
                        },
                        crate::notifications::NotificationOption {
                            key: format!("bt:{}:keep", bt.mac),
                            label: "Keep Current Audio Source".to_string(),
                            available: true,
                            checked: bt.active_mode.is_empty(),
                        },
                    ];
                    let actions = vec![
                        crate::notifications::NotificationAction {
                            key: default_key,
                            label: "Switch Audio".to_string(),
                        },
                        crate::notifications::NotificationAction {
                            key: format!("bt:{}:keep", bt.mac),
                            label: "Keep Current".to_string(),
                        },
                    ];
                    let body = match bt.active_mode.as_str() {
                        "mic_audio" => "Mic + Audio (Headset) active — Discord/call mic ready",
                        "audio_only" => "HD Stereo audio active with saved profile",
                        "mic_only" => "Bluetooth microphone active with current speakers",
                        _ => "Switch active audio source or expand options",
                    };
                    self.notif_svc.push_internal_with_options(
                        "Bluetooth Audio",
                        &format!("{} connected", bt.name),
                        body,
                        NotificationUrgency::Normal,
                        actions,
                        true,
                        options,
                        14_000,
                    );
                }
            }
            let prompt_id = latest.bt_pairing_prompt.as_ref().map(|p| p.id).unwrap_or(0);
            if prompt_id != self.last_bt_pairing_prompt_id {
                self.last_bt_pairing_prompt_id = prompt_id;
                self.ui.bt_pin_draft.clear();
                if let Some(ref prompt) = latest.bt_pairing_prompt {
                    if matches!(
                        self.ui.active_popup,
                        ActivePopup::None | ActivePopup::QuickSettings
                    ) {
                        self.ui.open_popup(ActivePopup::Bluetooth);
                    }
                    let prompt_desc = match &prompt.kind {
                        crate::system_ctrl::BtPairingPromptKind::ConfirmPasskey(code) => {
                            format!("Confirm passkey {code} in Bluetooth popup to finish pairing.")
                        }
                        crate::system_ctrl::BtPairingPromptKind::EnterPin => {
                            "Enter Bluetooth PIN in the Bluetooth popup (or choose 0000 / 1234)."
                                .to_string()
                        }
                        crate::system_ctrl::BtPairingPromptKind::EnterPasskey => {
                            "Enter Bluetooth passkey in the Bluetooth popup to pair.".to_string()
                        }
                    };
                    self.notif_svc.push_internal(
                        "Bluetooth Pairing",
                        &format!("Pairing required for {}", prompt.device_name),
                        &prompt_desc,
                        NotificationUrgency::Normal,
                        vec![],
                        false,
                        12_000,
                    );
                }
            }
            if latest.device_restore_event_seq != self.last_device_restore_seq {
                self.last_device_restore_seq = latest.device_restore_event_seq;
                if let Some(ref sink) = latest.restored_device_sink {
                    self.config.record_recent_output_device(sink);
                }
                if let Some(ref st) = latest.restored_device_state {
                    self.config.apply_saved_device_audio_state(st);
                    if let Some(v) = st.volume_pct {
                        self.config.saved_volume_pct = Some(v);
                    }
                    if let Some(m) = st.muted {
                        self.config.saved_muted = Some(m);
                    }
                } else if let Some(ref sink) = latest.restored_device_sink {
                    if let Some(prof_id) = latest.device_profiles.get(sink).cloned() {
                        self.config.audio_active_device_profile = prof_id;
                    }
                }
                for (k, v) in &latest.device_states {
                    self.config.audio_device_states.insert(k.clone(), v.clone());
                }
                if !latest.recent_output_devices.is_empty() {
                    self.config.audio_recent_output_devices =
                        latest.recent_output_devices.clone();
                }
                if !latest.device_switch_banner.is_empty() {
                    self.notif_svc.push_internal(
                        "Audio Device Restored",
                        &latest.device_switch_banner,
                        "Per-device DSP profile and volume applied.",
                        NotificationUrgency::Normal,
                        vec![],
                        false,
                        4_500,
                    );
                }
                self.save_config_with_feedback();
            }
            self.sys_snap = latest;
            self.needs_redraw = true;
            changed = true;
        }
        if let Some(latest_notif) = self.notif_svc.snapshot_if_changed(self.notif_snap.version) {
            self.notif_snap = latest_notif;
            self.needs_redraw = true;
            changed = true;
        }
        if !was_cooling && self.notif_snap.cooldown_active {
            let (vol, muted) = self.sys_snap.default_output_vol();
            if !muted && vol > 25 && self.cooldown_saved_volume.is_none() {
                self.cooldown_saved_volume = Some(vol);
                let ducked = (vol / 2).clamp(15, 35);
                self.sys.send(SysCommand::SetSinkVolume {
                    name: "@DEFAULT_SINK@".to_string(),
                    pct: ducked,
                });
            }
        } else if was_cooling && !self.notif_snap.cooldown_active {
            if let Some(orig) = self.cooldown_saved_volume.take() {
                self.sys.send(SysCommand::SetSinkVolume {
                    name: "@DEFAULT_SINK@".to_string(),
                    pct: orig,
                });
            }
        }
        let uver = self.update_watcher.version();
        if uver != self.update_seen_ver {
            self.update_seen_ver = uver;
            self.update_status = self.update_watcher.status();
            let st = &self.update_status;
            if !st.checking {
                let manual_req = std::mem::take(&mut self.manual_update_check_requested);
                if st.new_release_seq != self.last_update_prompt_seq {
                    self.last_update_prompt_seq = st.new_release_seq;
                    let tag = st.github_latest_tag.clone().unwrap_or_default();
                    if !tag.is_empty()
                        && (self.config.dismissed_update_tag != tag || manual_req)
                        && matches!(self.ui.active_popup, ActivePopup::None)
                    {
                        self.deactivate_focused_pointer_constraint();
                        self.ui.open_popup(ActivePopup::UpdateAvailable);
                    }
                }
            }
            self.needs_redraw = true;
            changed = true;
        }
        if self.ui.should_expire_toast(&self.notif_snap, &self.config) {
            self.needs_redraw = true;
            changed = true;
        }
        if let Some(cmd) = take_external_cmd() {
            if self.screen_locked && !Self::external_cmd_allowed_while_locked(&cmd) {
                tracing::warn!(%cmd, "Ignoring external command while lock screen is active");
            } else {
            match cmd.as_str() {
                "confirm-reload" | "reload" => {
                    self.prompt_reload_with_preflight("Update installed or reload requested");
                }
                "reload-now" => self.trigger_seamless_reload(),
                "check-updates" => {
                    self.manual_update_check_requested = true;
                    self.update_watcher.trigger_check();
                }
                "download-update" => self.update_watcher.download_only(),
                "install-update" => self.update_watcher.download_and_install(),
                "lock-screen" => self.lock_screen(),
                "lock-builtin" => self.lock_screen_builtin(),
                "test-notif" => {
                    self.notif_svc.push_internal(
                        "Velox Notifications",
                        "Notification System Active",
                        "D-Bus notifications, toast alerts & update watcher are ready.",
                        NotificationUrgency::Normal,
                        vec![],
                        false,
                        5000,
                    );
                }
                other => {
                    if let Some(reason) = other.strip_prefix("lock-builtin-warn:") {
                        let msg = if reason.trim().is_empty() {
                            "LightDM could not be contacted; using built-in lock fallback.".to_string()
                        } else {
                            format!("LightDM failed ({}); using built-in lock.", reason.trim())
                        };
                        self.notif_svc.push_internal(
                            "LightDM Lock Fallback",
                            "Switched to built-in lock screen",
                            &msg,
                            NotificationUrgency::Critical,
                            vec![],
                            false,
                            8000,
                        );
                        self.lock_screen_builtin();
                    } else if let Some(target) = other.strip_prefix("dsp-target:") {
                        let name = target.trim().to_string();
                        if !name.is_empty() {
                            self.sys.send(SysCommand::SetDefaultSink { name });
                            self.refresh_system_snapshot();
                        }
                    }
                }
            }
            }
            self.needs_redraw = true;
            changed = true;
        }
        self.sync_workspace_telemetry_if_needed();
        changed
    }

    pub fn workspace_telemetry(&self) -> WorkspaceTelemetry {
        let focused_out = self.focused_output();
        let focused_output = focused_out.as_ref().map(|o| o.name()).unwrap_or_default();
        let focused_output_width = focused_out
            .as_ref()
            .and_then(|o| self.active_space().output_geometry(o))
            .map(|g| g.size.w)
            .unwrap_or(1920);
        let windows: Vec<WindowTelemetrySummary> = self
            .active_ws_ordered_windows()
            .into_iter()
            .filter(|win| !self.is_dialog_or_utility_window(win))
            .map(|win| {
                let (floating, snapped, maximized, fullscreen, minimized) = {
                    let meta = Self::window_meta(&win);
                    (
                        meta.floating,
                        meta.snapped.is_some(),
                        meta.maximized,
                        meta.fullscreen,
                        meta.minimized,
                    )
                };
                let app_id = Self::window_app_id(&win);
                let title = Self::window_title(&win);
                let is_comms = crate::system_ctrl::classify_auto_comms_stream(
                    &app_id,
                    &app_id,
                    &title,
                    "",
                );
                let output_name = self
                    .output_for_window(&win)
                    .map(|o| o.name())
                    .unwrap_or_default();
                let is_terminal = self.is_terminal_window(&win);
                let is_game = self.is_game_window(&win);
                WindowTelemetrySummary {
                    app_id,
                    title,
                    is_terminal,
                    is_comms,
                    is_game,
                    floating,
                    snapped,
                    maximized,
                    fullscreen,
                    minimized,
                    output_name,
                }
            })
            .collect();
        let scoped: Vec<WindowTelemetrySummary> = if windows
            .iter()
            .any(|w| w.output_name == focused_output && !w.minimized)
        {
            windows
                .iter()
                .filter(|w| w.output_name == focused_output)
                .cloned()
                .collect()
        } else {
            windows.clone()
        };
        let advice = crate::config::recommend_layout_mode(
            &scoped,
            focused_output_width,
            self.config.layout_mode,
        );
        WorkspaceTelemetry {
            active_workspace: self.active_workspace,
            monitor_count: self.outputs.len().max(1),
            focused_output,
            focused_output_width,
            current_layout: self.config.layout_mode,
            windows,
            advice,
        }
    }

    pub fn sync_workspace_telemetry_if_needed(&mut self) {
        let tel = self.workspace_telemetry();
        let win_sig: Vec<String> = tel
            .windows
            .iter()
            .map(|w| {
                format!(
                    "{}:{}:{}:{}:{}:{}",
                    w.app_id, w.title, w.floating, w.snapped, w.minimized, w.output_name
                )
            })
            .collect();
        let sig = format!(
            "{}:{}:{}:{}:{:?}:{:?}:{}",
            tel.active_workspace,
            tel.monitor_count,
            tel.focused_output,
            tel.focused_output_width,
            tel.current_layout,
            tel.advice.recommended_mode,
            win_sig.join(";")
        );
        if sig != self.last_workspace_telemetry_sig {
            self.last_workspace_telemetry_sig = sig;
            let _ = tel.save();
        }
    }

    pub fn has_pending_focused_restore_missing(&self) -> bool {
        if self.restore_deadline.is_some_and(|dl| Instant::now() > dl) {
            return false;
        }
        self.pending_restores
            .iter()
            .any(|r| !r.applied && r.entry.focused && r.entry.workspace == self.active_workspace)
    }

    pub fn is_taskbar_locked(&self) -> bool {
        self.config.lock_fullscreen_taskbar
            && self.focused_window().is_some_and(|w| {
                let m = Self::window_meta(&w);
                m.fullscreen && m.unresponsive_since.is_none()
            })
    }

    pub fn is_taskbar_locked_for_output(&self, output: &Output) -> bool {
        self.config.lock_fullscreen_taskbar
            && self.has_fullscreen_on_output(output)
            && self.focused_window().is_some_and(|w| {
                let m = Self::window_meta(&w);
                m.fullscreen && m.unresponsive_since.is_none()
            })
    }

    pub fn deactivate_focused_pointer_constraint(&self) {
        let Some(surf) = self
            .focused_window()
            .and_then(|w| Self::window_wl_surface(&w))
        else {
            return;
        };
        with_pointer_constraint(&surf, &self.pointer, |constraint| {
            if let Some(c) = constraint {
                if c.is_active() {
                    c.deactivate();
                }
            }
        });
    }

    pub fn sync_focused_pointer_constraint(&self) {
        if self.ui.is_popup_open() {
            return;
        }
        let Some(surf) = self
            .focused_window()
            .and_then(|w| Self::window_wl_surface(&w))
        else {
            return;
        };
        with_pointer_constraint(&surf, &self.pointer, |constraint| {
            if let Some(c) = constraint {
                if !c.is_active() {
                    c.activate();
                }
            }
        });
    }

    /// Returns true when a pointer grab is active without re-entering Smithay's `PointerHandle` mutex
    /// while inside a `PointerGrab` or `PointerTarget` callback.
    pub fn is_pointer_grabbed(&self) -> bool {
        if self.active_wm_grab {
            return true;
        }
        if self.pointer_mutex_depth > 0 {
            return false;
        }
        self.pointer.is_grabbed()
    }

    /// Runs `f` with `pointer_mutex_depth` incremented while Smithay's `PointerHandle` mutex is held.
    pub fn with_pointer_lock<R>(
        &mut self,
        f: impl FnOnce(&mut Self, PointerHandle<Self>) -> R,
    ) -> R {
        self.pointer_mutex_depth = self.pointer_mutex_depth.saturating_add(1);
        let ptr = self.pointer.clone();
        let res = f(self, ptr);
        self.pointer_mutex_depth = self.pointer_mutex_depth.saturating_sub(1);
        res
    }

    pub fn pointer_motion(
        &mut self,
        under: Option<(FocusTarget, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        self.with_pointer_lock(|state, ptr| {
            ptr.motion(state, under, event);
            ptr.frame(state);
        });
    }

    pub fn pointer_relative_motion(
        &mut self,
        under: Option<(FocusTarget, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        self.with_pointer_lock(|state, ptr| ptr.relative_motion(state, under, event));
    }

    pub fn pointer_button(&mut self, event: &ButtonEvent) {
        self.with_pointer_lock(|state, ptr| {
            ptr.button(state, event);
            ptr.frame(state);
        });
    }

    pub fn pointer_axis(&mut self, frame: AxisFrame) {
        self.with_pointer_lock(|state, ptr| {
            ptr.axis(state, frame);
            ptr.frame(state);
        });
    }

    pub fn pointer_set_grab<G: smithay::input::pointer::PointerGrab<Self> + 'static>(
        &mut self,
        grab: G,
        serial: Serial,
        focus: smithay::input::pointer::Focus,
    ) {
        if matches!(focus, smithay::input::pointer::Focus::Clear) {
            self.last_pointer_focus_wl = None;
        }
        self.with_pointer_lock(|state, ptr| ptr.set_grab(state, grab, serial, focus));
    }

    pub fn pointer_unset_grab(&mut self, serial: Serial, time: u32) {
        self.with_pointer_lock(|state, ptr| ptr.unset_grab(state, serial, time));
    }

    pub fn window_id(win: &Window) -> u64 {
        (win.user_data() as *const _) as usize as u64
    }

    pub fn window_pid(&self, win: &Window) -> Option<u32> {
        win.toplevel()
            .and_then(|tl| self.display_handle.get_client(tl.wl_surface().id()).ok())
            .and_then(|c| c.get_credentials(&self.display_handle).ok())
            .map(|cred| cred.pid as u32)
            .or_else(|| win.x11_surface().and_then(|x| x.pid()))
    }

    pub fn is_verified_host_x11_pid(pid: u32, app_id: &str, is_game: bool) -> bool {
        use std::os::unix::fs::MetadataExt;
        if pid <= 300 {
            return false;
        }
        let my_uid = unsafe { libc::geteuid() };
        let Ok(meta) = std::fs::metadata(format!("/proc/{pid}")) else {
            return false;
        };
        if meta.uid() != my_uid {
            return false;
        }
        let exe_base = std::fs::read_link(format!("/proc/{pid}/exe"))
            .ok()
            .and_then(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
            })
            .unwrap_or_default();
        if exe_base.is_empty() || exe_base == "velox-wm" || exe_base == "xwayland" {
            return false;
        }
        let app_low = app_id.to_ascii_lowercase();
        let expects_game = is_game
            || app_low.contains("proton")
            || app_low.contains("wine")
            || app_low.contains(".exe")
            || app_low.contains("steam_app_");
        if expects_game {
            return Self::pid_or_ancestors_is_game(pid).0;
        }
        true
    }

    pub fn safe_host_window_pid(&self, win: &Window) -> Option<u32> {
        if win.toplevel().is_some() {
            return self.window_pid(win).filter(|&p| p > 1);
        }
        let x11 = win.x11_surface()?;
        let pid = x11.pid()?;
        let app_id = Self::window_app_id(win);
        let is_game = Self::window_meta(win).is_game.unwrap_or(false)
            || Self::app_or_title_matches_game_tokens(
                &app_id.to_ascii_lowercase(),
                &Self::window_title(win).to_ascii_lowercase(),
            );
        Self::is_verified_host_x11_pid(pid, &app_id, is_game).then_some(pid)
    }

    pub fn window_app_id(win: &Window) -> String {
        if let Some(tl) = win.toplevel() {
            if let Some(id) = with_states(tl.wl_surface(), |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|d| d.lock().unwrap().app_id.clone())
            }) {
                if !id.is_empty() {
                    return id;
                }
            }
        }
        if let Some(x11) = win.x11_surface() {
            let class = x11.class();
            if !class.is_empty() {
                return class;
            }
            let inst = x11.instance();
            if !inst.is_empty() {
                return inst;
            }
        }
        String::new()
    }

    fn excluded_non_game_name(name: &str) -> bool {
        const EXCLUDED_NAMES: &[&str] = &[
            "zen-browser",
            "zen",
            "firefox",
            "librewolf",
            "floorp",
            "chromium",
            "google-chrome",
            "brave",
            "vivaldi",
            "opera",
            "discord",
            "vesktop",
            "alacritty",
            "kitty",
            "wezterm",
            "foot",
            "konsole",
            "gnome-terminal",
            "xfce4-terminal",
            "tilix",
            "qterminal",
            "velox-settings",
            "velox-wm",
            "thunar",
            "dolphin",
            "nautilus",
            "btop",
            "htop",
            "steamwebhelper",
            "mpv",
            "vlc",
            "celluloid",
            "totem",
            "haruna",
            "smplayer",
            "showtime",
            "obs",
            "pavucontrol",
            "easyeffects",
            "imv",
            "feh",
            "loupe",
            "gwenview",
            "eog",
            "sxiv",
            "nsxiv",
            "pqiv",
            "zathura",
            "evince",
            "okular",
            "libreoffice",
            "gimp",
            "krita",
            "blender",
            "kdenlive",
            "spotify",
            "thunderbird",
            "slack",
            "telegram-desktop",
            "signal-desktop",
            "code",
            "codium",
            "zed",
            "neovide",
            "emacs",
        ];
        EXCLUDED_NAMES
            .iter()
            .any(|ex| {
                name == *ex
                    || name.ends_with(&format!(".{ex}"))
                    || name.starts_with(&format!("{ex}-"))
            })
    }

    fn proc_matches_game_markers(pid: u32, check_own_exclude: bool) -> (bool, bool, bool) {
        let exe_lower = std::fs::read_link(format!("/proc/{pid}/exe"))
            .ok()
            .map(|pb| pb.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let cmd_lower = read_proc_cmdline(pid)
            .map(|v| v.join(" ").to_ascii_lowercase())
            .unwrap_or_default();
        let comm_lower = std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let cgroup_lower = std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
            .ok()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let readable = !exe_lower.is_empty() || !cmd_lower.is_empty();
        let proc_base = std::path::Path::new(&exe_lower)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");

        if check_own_exclude
            && (Self::excluded_non_game_name(proc_base)
                || Self::excluded_non_game_name(&comm_lower)
                || proc_base == "steam")
        {
            return (false, true, readable);
        }

        const GAME_MARKERS: &[&str] = &[
            "steamapps/common",
            "/steamapps/",
            "steam_app_",
            "pressure-vessel",
            "gamescope",
            "proton",
            ".exe",
            "-win64-shipping",
            "-win32-shipping",
            "win64-shipping",
            "unrealwindow",
            "wine64-preloader",
            "wine-preloader",
            "wine64",
            "umu-run",
            "gamemoderun",
            "retroarch",
            "rpcs3",
            "dolphin-emu",
            "pcsx2",
            "yuzu",
            "ryujinx",
            "cemu",
            "ppsspp",
            "duckstation",
            "cities",
            "transportfever",
            "bussim",
            "eurotrucks2",
            "amtrucks",
            "factorio",
            "minecraft",
            "prismlauncher",
            "modrinth",
            "lutris",
            "heroic",
            "sober",
            "roblox",
            "godot",
            "unityplayer",
            ".x86_64",
            "_linux64",
        ];
        if GAME_MARKERS
            .iter()
            .any(|m| {
                exe_lower.contains(m)
                    || cmd_lower.contains(m)
                    || comm_lower.contains(m)
                    || cgroup_lower.contains(m)
            })
            || cgroup_lower.contains("app-steam")
            || cgroup_lower.contains("gamemode")
            || (!check_own_exclude && proc_base == "reaper" && cmd_lower.contains("steamlaunch"))
        {
            return (true, false, readable);
        }

        if let Ok(env_bytes) = std::fs::read(format!("/proc/{pid}/environ")) {
            for entry in env_bytes.split(|&b| b == 0) {
                let Ok(kv) = std::str::from_utf8(entry) else {
                    continue;
                };
                if let Some(val) = kv.strip_prefix("SteamAppId=") {
                    if !val.is_empty() && val != "0" {
                        return (true, false, true);
                    }
                } else if kv.starts_with("SteamGameId=")
                    || kv.starts_with("PROTON_VERSION=")
                    || kv.starts_with("PROTON_")
                    || kv.starts_with("LUTRIS_GAME_UUID=")
                    || kv.starts_with("HEROIC_APP_NAME=")
                    || kv.starts_with("WINEPREFIX=")
                    || kv.starts_with("WINELOADER=")
                    || kv.starts_with("DXVK_")
                    || kv.starts_with("VKD3D_")
                    || kv.starts_with("GAMEMODERUNEXEC=")
                    || kv.starts_with("PRESSURE_VESSEL_")
                {
                    return (true, false, true);
                }
            }
        }
        (false, false, readable)
    }

    fn pid_or_ancestors_is_game(pid: u32) -> (bool, bool, bool) {
        let mut cur = pid;
        let mut any_readable = false;
        for depth in 0..12 {
            let (is_game, explicit_exclude, readable) = Self::proc_matches_game_markers(cur, depth == 0);
            any_readable |= readable;
            if explicit_exclude {
                return (false, true, any_readable);
            }
            if is_game {
                return (true, false, any_readable);
            }
            let Some(ppid) = crate::updates::read_proc_parent_pid(cur) else {
                break;
            };
            if ppid <= 1 {
                break;
            }
            cur = ppid;
        }
        (false, false, any_readable)
    }

    fn has_active_host_game_process() -> bool {
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return false;
        };
        for entry in entries.flatten().take(512) {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.parse::<u32>().ok())
            else {
                continue;
            };
            if pid <= 300 {
                continue;
            }
            let Ok(env_bytes) = std::fs::read(format!("/proc/{pid}/environ")) else {
                continue;
            };
            for kv_bytes in env_bytes.split(|&b| b == 0) {
                let Ok(kv) = std::str::from_utf8(kv_bytes) else {
                    continue;
                };
                if let Some(val) = kv.strip_prefix("SteamAppId=") {
                    if !val.is_empty() && val != "0" {
                        return true;
                    }
                } else if kv.starts_with("PROTON_VERSION=")
                    || kv.starts_with("LUTRIS_GAME_UUID=")
                    || kv.starts_with("HEROIC_APP_NAME=")
                    || kv.starts_with("GAMESCOPE_")
                {
                    return true;
                }
            }
        }
        false
    }

    pub fn has_pointer_constraint_on_window(&self, win: &Window) -> bool {
        if let Some(surf) = Self::window_wl_surface(win) {
            if with_pointer_constraint(&surf, &self.pointer, |c| c.is_some()) {
                return true;
            }
        }
        if self.focused_window().as_ref() == Some(win) {
            let focus_surf = self.last_pointer_focus_wl.clone().or_else(|| {
                if self.pointer_mutex_depth == 0 {
                    self.pointer
                        .current_focus()
                        .and_then(|f| f.wl_surface().map(|cow| cow.into_owned()))
                } else {
                    None
                }
            });
            if let Some(focus_surf) = focus_surf {
                if with_pointer_constraint(&focus_surf, &self.pointer, |c| c.is_some()) {
                    return true;
                }
            }
        }
        false
    }

    pub fn app_or_title_matches_game_tokens(app_id_lower: &str, title_lower: &str) -> bool {
        const GAME_APP_TOKENS: &[&str] = &[
            "steam_app_",
            "steam_proton",
            "gamescope",
            ".exe",
            "-win64-shipping",
            "-win32-shipping",
            "win64-shipping",
            "unrealwindow",
            "wine",
            "proton",
            "lutris",
            "bottles",
            "heroic",
            "legendary",
            "sober",
            "roblox",
            "minecraft",
            "prismlauncher",
            "modrinth",
            "atlauncher",
            "retroarch",
            "pcsx2",
            "rpcs3",
            "dolphin-emu",
            "duckstation",
            "ppsspp",
            "cemu",
            "yuzu",
            "ryujinx",
            "cs2",
            "dota2",
            "bussim",
            "eurotrucks2",
            "amtrucks",
            "factorio",
            "rimworld",
            "terraria",
            "valheim",
            "hollow_knight",
            "celeste",
            "stardew",
            "supertuxkart",
            "xonotic",
            "genshin",
            "hoyopass",
            "zfbrowser",
            "webview2",
        ];
        GAME_APP_TOKENS.iter().any(|tok| {
            (!app_id_lower.is_empty() && app_id_lower.contains(tok))
                || (!title_lower.is_empty() && title_lower.contains(tok))
        })
    }

    pub fn fullscreen_window_should_confine(
        is_game: bool,
        is_fullscreen: bool,
        covers_borderless: bool,
        game_pointer_lock: bool,
        app_id_lower: &str,
        is_playing_video: bool,
    ) -> bool {
        if is_game {
            return is_fullscreen || (game_pointer_lock && covers_borderless);
        }
        is_fullscreen
            && game_pointer_lock
            && !is_playing_video
            && !Self::excluded_non_game_name(app_id_lower)
            && app_id_lower != "steam"
    }

    pub fn should_block_background_focus_steal_pair(
        active_fs_game_pid: Option<u32>,
        active_fs_game_app: &str,
        incoming_pid: Option<u32>,
        incoming_app: &str,
        incoming_override_redirect: bool,
        incoming_is_game: bool,
        incoming_is_fullscreen: bool,
    ) -> bool {
        if incoming_override_redirect {
            return true;
        }
        let b = incoming_app.to_ascii_lowercase();
        let b_excluded = Self::excluded_non_game_name(&b) || b == "steam";
        if b_excluded {
            return true;
        }
        if incoming_is_game || incoming_is_fullscreen {
            return false;
        }
        if let (Some(ap), Some(ip)) = (active_fs_game_pid, incoming_pid) {
            if ap == ip {
                return false;
            }
        }
        let a = active_fs_game_app.to_ascii_lowercase();
        if !a.is_empty() && a == b {
            return false;
        }
        true
    }

    pub fn should_block_background_focus_steal(&self, incoming: &Window) -> bool {
        if !self.is_focused_fullscreen_game_active() {
            return false;
        }
        let Some(focused) = self.focused_window() else {
            return false;
        };
        if &focused == incoming {
            return false;
        }
        let is_transient_child = incoming.x11_surface().is_some_and(|ix| {
            ix.is_transient_for()
                .is_some_and(|parent| focused.x11_surface().is_some_and(|fx| fx.window_id() == parent))
        });
        if is_transient_child {
            return false;
        }
        let incoming_meta = Self::window_meta(incoming);
        let incoming_or = incoming_meta.override_redirect;
        let incoming_fs = incoming_meta.fullscreen
            || incoming.x11_surface().is_some_and(|x| x.is_fullscreen());
        drop(incoming_meta);
        let incoming_app = Self::window_app_id(incoming);
        let incoming_is_dialog = incoming
            .x11_surface()
            .is_some_and(|x| x.window_type() == Some(WmWindowType::Dialog))
            && focused.x11_surface().is_some()
            && incoming_app.trim().is_empty();
        let incoming_is_game = self.is_game_window(incoming) || incoming_is_dialog;
        Self::should_block_background_focus_steal_pair(
            self.window_pid(&focused),
            &Self::window_app_id(&focused),
            self.window_pid(incoming),
            &incoming_app,
            incoming_or,
            incoming_is_game,
            incoming_fs,
        )
    }

    pub fn is_game_window(&self, win: &Window) -> bool {
        if self.has_pointer_constraint_on_window(win) {
            return true;
        }
        let app_id = Self::window_app_id(win).to_ascii_lowercase();
        let title = Self::window_title(win).to_ascii_lowercase();
        let explicit_exclude_app =
            Self::excluded_non_game_name(&app_id) || app_id == "steam";
        let covers_borderless = self.window_covers_output_borderless(win);
        let (cached, cached_sig, is_fs, is_max, snapped, has_x11) = {
            let m = Self::window_meta(win);
            (
                m.is_game,
                m.game_probe_sig.clone(),
                m.fullscreen,
                m.maximized,
                m.snapped,
                win.x11_surface().is_some(),
            )
        };
        let probe_sig = format!(
            "{}|{}|{}|{}",
            app_id,
            if title == "window" { "" } else { title.as_str() },
            is_fs as u8,
            covers_borderless as u8
        );
        if let Some(c) = cached {
            if c {
                return !explicit_exclude_app;
            }
            if explicit_exclude_app || cached_sig == probe_sig {
                return false;
            }
        }

        let pid = self.window_pid(win);
        let mut is_game = false;
        let mut explicit_exclude = explicit_exclude_app;

        if !explicit_exclude {
            if Self::app_or_title_matches_game_tokens(&app_id, &title) {
                is_game = true;
            } else if let Some(matched) = self.apps.iter().find(|app| {
                !app.hidden && {
                    let name_low = app.name.to_ascii_lowercase();
                    (!app_id.is_empty() && name_low == app_id)
                        || (!title.is_empty() && title != "window" && name_low == title)
                        || (!app_id.is_empty()
                            && app
                                .exec_args
                                .first()
                                .and_then(|e| std::path::Path::new(e).file_name())
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.to_ascii_lowercase() == app_id))
                }
            }) {
                if let Some(forced) = matched.is_game_override {
                    is_game = forced;
                    if !forced {
                        explicit_exclude = true;
                    }
                } else if matched.category == AppCategory::Games {
                    is_game = true;
                }
            }
        }

        let mut proc_readable = false;
        if let Some(p) = pid {
            let safe_pid = if has_x11 {
                use std::os::unix::fs::MetadataExt;
                let my_uid = unsafe { libc::geteuid() };
                p > 300
                    && std::fs::metadata(format!("/proc/{p}"))
                        .ok()
                        .is_some_and(|m| m.uid() == my_uid)
            } else {
                true
            };
            if safe_pid {
                let (pid_game, pid_exclude, readable) = Self::pid_or_ancestors_is_game(p);
                proc_readable = readable;
                if pid_exclude && !(has_x11 && is_game) {
                    explicit_exclude = true;
                }
                if pid_game && !explicit_exclude {
                    is_game = true;
                }
            }
        }

        if explicit_exclude {
            is_game = false;
        } else if !is_game
            && !is_max
            && snapped.is_none()
            && !self.is_window_playing_video(win)
            && (is_fs || covers_borderless)
            && (has_x11 || !proc_readable)
            && Self::has_active_host_game_process()
        {
            is_game = true;
        }

        let mut meta = Self::window_meta_mut(win);
        meta.game_probe_sig = probe_sig;
        if explicit_exclude || is_game || proc_readable || !app_id.is_empty() {
            meta.is_game = Some(is_game);
        }
        is_game
    }

    pub fn window_covers_output_borderless(&self, win: &Window) -> bool {
        let m = Self::window_meta(win);
        if m.maximized || m.snapped.is_some() {
            return false;
        }
        drop(m);
        let Some(out) = self.output_for_window(win) else {
            return false;
        };
        let Some(out_geo) = self.active_space().output_geometry(&out) else {
            return false;
        };
        let Some(win_rect) = self.active_space().element_geometry(win) else {
            return false;
        };
        (win_rect.loc.x - out_geo.loc.x).abs() <= 4
            && (win_rect.loc.y - out_geo.loc.y).abs() <= 4
            && (win_rect.size.w - out_geo.size.w).abs() <= 4
            && (win_rect.size.h - out_geo.size.h).abs() <= 4
    }

    pub fn is_window_fullscreen_or_borderless_game(&self, win: &Window) -> bool {
        let m = Self::window_meta(win);
        if m.minimized || m.show_desktop_hidden || m.override_redirect {
            return false;
        }
        let is_fs = m.fullscreen;
        drop(m);
        let is_game = self.is_game_window(win);
        let app_id = Self::window_app_id(win).to_ascii_lowercase();
        let covers = self.window_covers_output_borderless(win);
        let playing_video = self.is_window_playing_video(win);
        Self::fullscreen_window_should_confine(
            is_game,
            is_fs,
            covers,
            self.config.game_pointer_lock,
            &app_id,
            playing_video,
        )
    }

    pub fn is_focused_fullscreen_game_active(&self) -> bool {
        if self.screen_locked || self.ui.is_popup_open() || self.is_pointer_grabbed() {
            return false;
        }
        let Some(win) = self.focused_window() else {
            return false;
        };
        let unresp = Self::window_meta(&win).unresponsive_since.is_some();
        !unresp && self.is_window_fullscreen_or_borderless_game(&win)
    }

    pub fn active_game_pointer_bounds(&self) -> Option<Rectangle<i32, Logical>> {
        if self.ui.is_popup_open() || self.is_pointer_grabbed() || self.screen_locked {
            return None;
        }
        let win = self.focused_window()?;
        if Self::window_meta(&win).unresponsive_since.is_some() {
            return None;
        }
        if self.is_window_fullscreen_or_borderless_game(&win) {
            // Strict fullscreen / borderless game cursor confinement: never allow pointer to escape monitor.
            return self
                .output_for_window(&win)
                .and_then(|o| self.active_space().output_geometry(&o));
        }
        if !self.config.game_pointer_lock || !self.is_game_window(&win) {
            return None;
        }
        self.active_space()
            .element_geometry(&win)
            .filter(|r| r.size.w > 0 && r.size.h > 0)
    }

    pub fn clamp_pointer_to_active_game_bounds(&mut self) {
        if let Some(bounds) = self.active_game_pointer_bounds() {
            let min_x = bounds.loc.x as f64;
            let min_y = bounds.loc.y as f64;
            let max_x = (bounds.loc.x + bounds.size.w - 1).max(bounds.loc.x) as f64;
            let max_y = (bounds.loc.y + bounds.size.h - 1).max(bounds.loc.y) as f64;
            let cx = self.pointer_location.x.clamp(min_x, max_x);
            let cy = self.pointer_location.y.clamp(min_y, max_y);
            let dx = (self.pointer_location.x - cx).abs();
            let dy = (self.pointer_location.y - cy).abs();
            let next: Point<f64, Logical> = if dx > 32.0 || dy > 32.0 {
                (
                    (bounds.loc.x + bounds.size.w / 2) as f64,
                    (bounds.loc.y + bounds.size.h / 2) as f64,
                )
                    .into()
            } else {
                (cx, cy).into()
            };
            if next != self.pointer_location {
                self.pointer_location = next;
                self.cursor_dirty = true;
            }
        }
    }

    pub fn pointer_lock_mode(&self) -> PointerLockMode {
        if self.ui.is_popup_open() || self.is_pointer_grabbed() || self.screen_locked {
            return PointerLockMode::Free;
        }
        if let Some(win) = self.focused_window() {
            if self.is_window_unresponsive(&win) {
                return PointerLockMode::Free;
            }
            let fs_game_bounds = if self.is_window_fullscreen_or_borderless_game(&win) {
                self.output_for_window(&win)
                    .and_then(|o| self.active_space().output_geometry(&o))
            } else {
                None
            };
            if let Some(surf) = Self::window_wl_surface(&win) {
                let win_rect = self.active_space().element_geometry(&win);
                let out_rect = self
                    .output_for_window(&win)
                    .and_then(|o| self.active_space().output_geometry(&o));
                let mode = with_pointer_constraint(&surf, &self.pointer, |constraint| {
                    let Some(c) = constraint else {
                        return None;
                    };
                    if !c.is_active() {
                        return None;
                    }
                    match &*c {
                        PointerConstraint::Locked(_) => Some(PointerLockMode::Locked),
                        PointerConstraint::Confined(_) => fs_game_bounds
                            .or(win_rect)
                            .or(out_rect)
                            .map(PointerLockMode::Confined),
                    }
                });
                if let Some(m) = mode {
                    return m;
                }
            }
            if let Some(bounds) = fs_game_bounds {
                return PointerLockMode::Confined(bounds);
            }
        }
        if let Some(bounds) = self.active_game_pointer_bounds() {
            return PointerLockMode::Confined(bounds);
        }
        PointerLockMode::Free
    }

    pub fn has_expanded_non_game_on_output(&self, output: &Output) -> bool {
        let Some(out_geo) = self.active_space().output_geometry(output) else {
            return false;
        };
        for w in self.active_space().elements().rev() {
            let meta = Self::window_meta(w);
            if meta.minimized || meta.show_desktop_hidden || meta.override_redirect {
                continue;
            }
            let is_fs = meta.fullscreen;
            let is_max = meta.maximized;
            drop(meta);
            if self
                .active_space()
                .element_geometry(w)
                .is_some_and(|g| g.overlaps(out_geo))
            {
                let is_game = self.is_game_window(w);
                if is_fs {
                    // Fullscreen game keeps overlay behavior; fullscreen non-game gets opaque classic dock.
                    return !is_game;
                }
                if is_max && !is_game {
                    return true;
                }
            }
        }
        false
    }

    pub fn has_fullscreen_on_output(&self, output: &Output) -> bool {
        let Some(out_geo) = self.active_space().output_geometry(output) else {
            return false;
        };
        for w in self.active_space().elements().rev() {
            let meta = Self::window_meta(w);
            if meta.minimized || meta.show_desktop_hidden || meta.override_redirect {
                continue;
            }
            let is_fs = meta.fullscreen;
            drop(meta);
            if self
                .active_space()
                .element_geometry(w)
                .is_some_and(|g| g.overlaps(out_geo))
            {
                return is_fs
                    || (self.focused_window().as_ref() == Some(w)
                        && self.is_window_fullscreen_or_borderless_game(w));
            }
        }
        false
    }

    pub fn prompt_reload_with_preflight(&mut self, reason: impl Into<String>) {
        if self.screen_locked {
            tracing::warn!("Ignoring reload prompt while lock screen is active");
            return;
        }
        self.deactivate_focused_pointer_constraint();
        let mut inspect = Vec::new();
        for ws in self.workspaces.iter() {
            for win in ws.elements() {
                if Self::window_meta(win).override_redirect {
                    continue;
                }
                inspect.push(crate::updates::ReloadInspectWindow {
                    app_id: Self::window_app_id(win),
                    title: Self::window_title(win),
                    pid: self.window_pid(win),
                    is_game_hint: self.is_game_window(win),
                });
            }
        }
        self.ui.reload_report = Some(crate::updates::build_reload_preflight_report(&inspect));
        self.ui.prompt_reload_confirm(reason);
    }

    pub fn trigger_seamless_reload(&mut self) {
        if self.screen_locked {
            tracing::warn!("Ignoring seamless reload request while lock screen is active");
            return;
        }
        let _ = self.config.save();
        let created_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let focused_win = self.focused_window();
        let mut entries = Vec::new();
        for (ws_idx, ws) in self.workspaces.iter().enumerate() {
            let mut order_idx = 0usize;
            for win in ws.elements() {
                let meta = Self::window_meta(win);
                if meta.override_redirect {
                    continue;
                }
                let current_order = order_idx;
                order_idx += 1;

                let pid = self.window_pid(win);
                let Some(p) = pid else {
                    continue;
                };
                let Some(cmdline) = read_proc_cmdline(p) else {
                    continue;
                };
                if cmdline
                    .first()
                    .is_some_and(|b| b.ends_with("Xwayland") || b.ends_with("velox-wm"))
                {
                    continue;
                }
                let loc = ws.element_location(win);
                let sz = win.geometry().size;
                let rect = loc.map(|l| [l.x, l.y, sz.w.max(64), sz.h.max(64)]);
                let restore_rect = meta
                    .restore_rect
                    .map(|r| [r.loc.x, r.loc.y, r.size.w, r.size.h]);
                let output_name = self.output_for_window_in_ws(ws_idx, win).map(|o| o.name());

                entries.push(ReloadWindowEntry {
                    workspace: ws_idx,
                    order_index: current_order,
                    cmdline,
                    app_id: Self::window_app_id(win),
                    title: Self::window_title(win),
                    output_name,
                    rect,
                    restore_rect,
                    floating: meta.floating,
                    always_on_top: meta.always_on_top,
                    fullscreen: meta.fullscreen,
                    maximized: meta.maximized,
                    minimized: meta.minimized,
                    show_desktop_hidden: meta.show_desktop_hidden,
                    snapped: meta.snapped,
                    focused: ws_idx == self.active_workspace && focused_win.as_ref() == Some(win),
                });
            }
        }
        let snapshot = ReloadSessionSnapshot {
            created_epoch,
            active_workspace: self.active_workspace,
            locked: self.screen_locked,
            windows: entries,
            notifications: self.notif_snap.items.clone(),
        };
        // Verified rollback snapshot FIRST (checksummed, read back). Abort the reload if it can't be trusted.
        if let Err(err) = crate::updates::create_verified_rollback_snapshot(&snapshot) {
            tracing::error!(%err, "Reload aborted: rollback snapshot failed verification");
            self.notif_svc.push_internal(
                "Velox Reload Aborted",
                "Safety snapshot could not be verified",
                &format!("{err}. Nothing was restarted."),
                NotificationUrgency::Critical,
                vec![],
                false,
                12_000,
            );
            self.ui.close_popup();
            return;
        }
        self.persist_hardware_if_dirty();
        save_reload_snapshot(&snapshot);
        self.notif_svc.shutdown();
        self.update_watcher.shutdown();
        self.reload_requested = true;
        self.should_quit = true;
    }

    /// Refreshes indexed `.desktop` applications and flags newly discovered apps on the taskbar.
    pub fn refresh_apps_from_disk(&mut self) {
        let next_apps = scan_desktop_apps();
        let added = diff_new_app_ids(&self.apps, &next_apps);
        self.apps = next_apps;
        self.last_app_library_mtime = AppLibraryStore::modified_nanos();
        self.last_apps_dir_sig = desktop_dirs_signature();
        if !added.is_empty() {
            self.ui.mark_apps_updated(&added);
        }
        self.needs_redraw = true;
    }

    /// Hot-reloads `config.toml` and `app_library.toml` (plus newly installed `.desktop` entries) when modified externally.
    pub fn hot_reload_config_if_needed(&mut self, last_mtime: &mut u128) {
        let app_mtime = AppLibraryStore::modified_nanos();
        if app_mtime != self.last_app_library_mtime {
            self.refresh_apps_from_disk();
        } else if self.last_apps_dir_check.elapsed() >= Duration::from_secs(2) {
            self.last_apps_dir_check = Instant::now();
            let dir_sig = desktop_dirs_signature();
            if dir_sig != self.last_apps_dir_sig {
                self.refresh_apps_from_disk();
            }
        }
        let mtime = Config::config_modified_nanos();
        if mtime == 0 || mtime == *last_mtime {
            return;
        }
        *last_mtime = mtime;
        if mtime == self.ignore_reload_mtime {
            return;
        }
        let next = Config::load_or_create();
        let wp_changed = next.wallpaper_preset != self.config.wallpaper_preset
            || next.wallpaper_path != self.config.wallpaper_path
            || next.use_custom_wallpaper != self.config.use_custom_wallpaper;
        let multi_bar_changed = next.multi_monitor_taskbar != self.config.multi_monitor_taskbar
            || next.taskbar_single_tray != self.config.taskbar_single_tray;
        let layout_changed = next.panel_position != self.config.panel_position
            || next.shelf_style != self.config.shelf_style
            || next.panel_height != self.config.panel_height
            || next.gap_px != self.config.gap_px
            || (next.master_ratio - self.config.master_ratio).abs() > 0.005
            || next.layout_mode != self.config.layout_mode
            || next.auto_tile != self.config.auto_tile
            || multi_bar_changed
            || next.taskbar_dynamic_width != self.config.taskbar_dynamic_width
            || next.min_window_size != self.config.min_window_size;

        self.sys.send(SysCommand::SetAutoRouteRoles {
            enabled: next.auto_route_audio_roles,
        });
        self.sys.send(SysCommand::SetShowSystemProcesses {
            enabled: next.show_system_processes,
        });
        self.sys.send(SysCommand::RouteRole {
            is_comms: true,
            target_sink: next.comms_output_device.clone(),
        });
        self.sys.send(SysCommand::RouteRole {
            is_comms: false,
            target_sink: next.media_output_device.clone(),
        });
        self.sys.send(SysCommand::RouteInputRole {
            is_comms: true,
            target_source: next.comms_input_device.clone(),
        });
        self.sys.send(SysCommand::RouteInputRole {
            is_comms: false,
            target_source: next.media_input_device.clone(),
        });
        self.sys.send(SysCommand::SetVirtualRoleDevices {
            enabled: next.enable_virtual_role_devices,
        });
        if next.audio_app_role_overrides != self.config.audio_app_role_overrides {
            self.sys.send(SysCommand::SetAudioRoleOverrides {
                overrides: next.audio_app_role_overrides.clone(),
            });
        }
        if next.disabled_audio_sinks != self.config.disabled_audio_sinks
            || next.disabled_audio_sources != self.config.disabled_audio_sources
        {
            self.sys.send(SysCommand::SetDisabledAudioLists {
                sinks: next.disabled_audio_sinks.clone(),
                sources: next.disabled_audio_sources.clone(),
            });
            for name in &next.disabled_audio_sinks {
                if !self.config.disabled_audio_sinks.contains(name) {
                    self.sys.send(SysCommand::SetAudioDeviceDisabled {
                        is_input: false,
                        name: name.clone(),
                        disabled: true,
                    });
                }
            }
            for name in &self.config.disabled_audio_sinks {
                if !next.disabled_audio_sinks.contains(name) {
                    self.sys.send(SysCommand::SetAudioDeviceDisabled {
                        is_input: false,
                        name: name.clone(),
                        disabled: false,
                    });
                }
            }
            for name in &next.disabled_audio_sources {
                if !self.config.disabled_audio_sources.contains(name) {
                    self.sys.send(SysCommand::SetAudioDeviceDisabled {
                        is_input: true,
                        name: name.clone(),
                        disabled: true,
                    });
                }
            }
            for name in &self.config.disabled_audio_sources {
                if !next.disabled_audio_sources.contains(name) {
                    self.sys.send(SysCommand::SetAudioDeviceDisabled {
                        is_input: true,
                        name: name.clone(),
                        disabled: false,
                    });
                }
            }
        }

        let display_changed = next.output_refresh_hz != self.config.output_refresh_hz
            || next.vrr_mode != self.config.vrr_mode
            || next.video_battery_saver != self.config.video_battery_saver
            || next.low_latency_mode != self.config.low_latency_mode
            || next.idle_refresh_hz != self.config.idle_refresh_hz
            || next.battery_saver_modeset != self.config.battery_saver_modeset
            || next.seamless_refresh_overlay != self.config.seamless_refresh_overlay
            || next.show_refresh_overlay != self.config.show_refresh_overlay
            || next.dynamic_brightness_mode != self.config.dynamic_brightness_mode
            || (next.dynamic_contrast_strength - self.config.dynamic_contrast_strength).abs() > 0.005
            || (next.dynamic_black_floor - self.config.dynamic_black_floor).abs() > 0.005
            || (next.dynamic_visibility_boost - self.config.dynamic_visibility_boost).abs() > 0.005
            || next.dynamic_power_backlight_sync != self.config.dynamic_power_backlight_sync
            || next.dynamic_brightness_in_games != self.config.dynamic_brightness_in_games
            || next.va_burnin_guard != self.config.va_burnin_guard
            || (next.idle_dim_level - self.config.idle_dim_level).abs() > 0.005
            || next.monitors != self.config.monitors;
        let mem_changed = next.auto_clean_ram_cache != self.config.auto_clean_ram_cache
            || next.ram_cache_threshold_pct != self.config.ram_cache_threshold_pct
            || next.app_prewarm_cache != self.config.app_prewarm_cache;

        let freeze_changed = next.freeze_hidden_windows != self.config.freeze_hidden_windows;
        let files_changed = next.files_cmd != self.config.files_cmd;
        let mouse_changed = next.mouse_accel_enabled != self.config.mouse_accel_enabled
            || (next.mouse_sensitivity - self.config.mouse_sensitivity).abs() > 0.005
            || next.mouse_raw_input != self.config.mouse_raw_input
            || next.mouse_anti_jump != self.config.mouse_anti_jump
            || next.mouse_jump_threshold_px != self.config.mouse_jump_threshold_px;
        let saved_bri_changed = next.saved_brightness_pct != self.config.saved_brightness_pct;
        let saved_bt_changed = next.saved_bluetooth_enabled != self.config.saved_bluetooth_enabled;
        let update_changed = next.github_update_repo != self.config.github_update_repo
            || next.check_github_updates != self.config.check_github_updates;
        let kb_changed = next.kb_layout != self.config.kb_layout
            || next.kb_variant != self.config.kb_variant
            || next.kb_model != self.config.kb_model
            || next.kb_options != self.config.kb_options
            || next.kb_extra_layouts != self.config.kb_extra_layouts;
        let dsp_changed = next.audio_prevent_clipping != self.config.audio_prevent_clipping
            || next.audio_dsp_enabled != self.config.audio_dsp_enabled
            || next.audio_dsp_apply_to_comms != self.config.audio_dsp_apply_to_comms
            || next.audio_dsp_quantum != self.config.audio_dsp_quantum
            || next.audio_dsp_sample_rate != self.config.audio_dsp_sample_rate
            || next.audio_active_device_profile != self.config.audio_active_device_profile
            || next.audio_device_profiles != self.config.audio_device_profiles
            || next.audio_device_states != self.config.audio_device_states
            || next.audio_recent_output_devices != self.config.audio_recent_output_devices
            || next.audio_custom_profile_overrides != self.config.audio_custom_profile_overrides
            || next.to_dsp_params() != self.config.to_dsp_params();
        self.config = next;
        if saved_bri_changed {
            if let Some(pct) = self.config.saved_brightness_pct {
                let pct = pct.clamp(5, 100);
                self.live_dyn_hw_backlight_pct = pct;
                self.sys.send(SysCommand::SetBrightness { pct });
                self.refresh_system_snapshot();
            }
        }
        if saved_bt_changed {
            if let Some(enabled) = self.config.saved_bluetooth_enabled {
                self.sys.send(SysCommand::SetBluetoothPower {
                    enabled,
                    startup_enforce: false,
                });
                self.refresh_system_snapshot();
            }
        }
        if dsp_changed {
            self.sys.sync_audio_dsp_from_config(&self.config);
            self.refresh_system_snapshot();
        }
        if multi_bar_changed {
            self.ui.clear_extra_panels();
        }
        if kb_changed {
            self.apply_keyboard_config();
        }
        if files_changed {
            self.sync_portal_file_picker();
        }
        if mouse_changed {
            self.mouse_config_dirty = true;
        }
        self.notif_svc.apply_config(&self.config);
        self.notif_snap = self.notif_svc.snapshot();
        if freeze_changed {
            self.wake_workspace_views();
        }
        if update_changed {
            self.update_watcher.configure(
                self.config.github_update_repo.clone(),
                self.config.check_github_updates,
            );
        }
        if mem_changed {
            self.sys.send(SysCommand::ConfigureMemoryPolicy {
                auto_clean: self.config.auto_clean_ram_cache,
                threshold_pct: self.config.ram_cache_threshold_pct,
                prewarm: self.config.app_prewarm_cache,
                prewarm_bins: vec![
                    self.config.terminal_cmd.clone(),
                    self.config.browser_cmd.clone(),
                    self.config.files_cmd.clone(),
                    self.config.settings_cmd.clone(),
                ],
            });
        }
        if wp_changed {
            self.wallpaper_dirty = true;
        }
        if display_changed {
            if let Some(primary) = self
                .config
                .monitors
                .iter()
                .find(|m| m.primary)
                .map(|m| m.name.clone())
            {
                self.promote_primary_output(&primary);
            }
            if !self.config.dynamic_brightness_mode.is_active()
                || !self.config.dynamic_power_backlight_sync
            {
                self.sync_dynamic_backlight_target(None);
            }
            if !self.config.dynamic_brightness_mode.is_active() {
                self.live_dyn_power_saved_pct = 0;
                self.live_dyn_gain_pct = 100;
            }
            self.display_config_dirty = true;
        }
        if layout_changed {
            for win in self.active_space().elements() {
                Self::window_meta_mut(win).last_configured_rect = None;
            }
            self.relayout_active_workspace();
        }
        self.needs_redraw = true;
    }

    pub fn refresh_notifications_and_ui_flags(&mut self) {
        self.notif_snap = self.notif_svc.snapshot();
        self.update_status = self.update_watcher.status();
        self.needs_redraw = true;
    }

    fn spawn_command_with_env(&self, cmd: &[String]) -> Option<u32> {
        let bin = cmd.first()?;
        let mut command = std::process::Command::new(bin);
        command
            .args(cmd.iter().skip(1))
            .env("XDG_CURRENT_DESKTOP", "velox")
            .env("GTK_USE_PORTAL", "1")
            .env("GDK_BACKEND", "wayland,x11")
            .env("QT_QPA_PLATFORM", "wayland;xcb")
            .env("SDL_VIDEODRIVER", "wayland,x11")
            .env("MOZ_ENABLE_WAYLAND", "1")
            .env("ELECTRON_OZONE_PLATFORM_HINT", "auto")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if let Some(ref wd) = self.wayland_display {
            command.env("WAYLAND_DISPLAY", wd);
        }
        if let Some(ref xd) = self.x11_display {
            command.env("DISPLAY", xd);
        }
        command.spawn().ok().map(|child| child.id())
    }

    pub fn spawn_restored_windows(&mut self) {
        if self.restored_windows_spawned || self.pending_restores.is_empty() {
            return;
        }
        self.restored_windows_spawned = true;
        self.restore_deadline = Some(Instant::now() + Duration::from_secs(35));
        for i in 0..self.pending_restores.len() {
            let cmd = self.pending_restores[i].entry.cmdline.clone();
            if let Some(pid) = self.spawn_command_with_env(&cmd) {
                self.pending_restores[i].spawned_pid = Some(pid);
            }
        }
    }

    pub fn open_new_instance_for_window(&self, win: &Window) -> bool {
        let app_id = Self::window_app_id(win).to_ascii_lowercase();
        let pid = self.window_pid(win);
        let proc_base = pid
            .and_then(|p| std::fs::read_link(format!("/proc/{p}/exe")).ok())
            .and_then(|pb| pb.file_name().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()))
            .unwrap_or_default();

        let is_browser_bin = |bin: &str| {
            let b = std::path::Path::new(bin)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(bin)
                .to_ascii_lowercase();
            matches!(
                b.as_str(),
                "firefox"
                    | "zen"
                    | "zen-browser"
                    | "librewolf"
                    | "chromium"
                    | "chromium-browser"
                    | "google-chrome"
                    | "google-chrome-stable"
                    | "brave"
                    | "brave-browser"
                    | "vivaldi"
                    | "vivaldi-stable"
                    | "microsoft-edge"
            )
        };

        let matched_app = self.apps.iter().find(|app| {
            let desktop_stem = app
                .id
                .strip_suffix(".desktop")
                .unwrap_or(&app.id)
                .to_ascii_lowercase();
            let exec_base = app
                .exec_args
                .first()
                .and_then(|e| std::path::Path::new(e).file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            (!app_id.is_empty()
                && (desktop_stem == app_id
                    || exec_base == app_id
                    || app.name.to_ascii_lowercase() == app_id))
                || (!proc_base.is_empty() && !exec_base.is_empty() && exec_base == proc_base)
        });

        if let Some(app) = matched_app {
            if !app.terminal
                && app
                    .exec_args
                    .first()
                    .is_some_and(|e| is_browser_bin(e))
            {
                let mut args = app.exec_args.clone();
                if !args.iter().any(|a| a == "--new-window") {
                    args.push("--new-window".to_string());
                }
                if self.spawn_command_with_env(&args).is_some() {
                    return true;
                }
            }
            app.launch(
                &self.config.terminal_cmd,
                self.wayland_display.as_deref(),
                self.x11_display.as_deref(),
            );
            return true;
        }

        let mut cmd = pid
            .and_then(read_proc_cmdline)
            .unwrap_or_default();
        if cmd.is_empty() {
            if let Some(p) = pid {
                if let Ok(exe) = std::fs::read_link(format!("/proc/{p}/exe")) {
                    cmd.push(exe.to_string_lossy().to_string());
                }
            }
        }
        if let Some(first) = cmd.first().cloned() {
            if is_browser_bin(&first) && !cmd.iter().any(|a| a == "--new-window") {
                cmd.push("--new-window".to_string());
            }
            if self.spawn_command_with_env(&cmd).is_some() {
                return true;
            }
        }
        if !app_id.is_empty() && executable_exists(&app_id) {
            return self.spawn_command_with_env(&[app_id]).is_some();
        }
        false
    }

    pub fn is_terminal_window(&self, win: &Window) -> bool {
        let app_id = Self::window_app_id(win);
        if is_terminal_emulator_id(&app_id) {
            return true;
        }
        let app_lower = app_id.to_ascii_lowercase();
        let pid = self.window_pid(win);
        let proc_base = pid
            .and_then(|p| std::fs::read_link(format!("/proc/{p}/exe")).ok())
            .and_then(|pb| {
                pb.file_name()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_ascii_lowercase())
            })
            .unwrap_or_default();
        if !proc_base.is_empty() && is_terminal_emulator_id(&proc_base) {
            return true;
        }
        let desktop_stem = app_lower.strip_suffix(".desktop").unwrap_or(&app_lower);
        if let Some(matched) = self.apps.iter().find(|app| {
            let app_stem = app
                .id
                .strip_suffix(".desktop")
                .unwrap_or(&app.id)
                .to_ascii_lowercase();
            let exec_base = app
                .exec_args
                .first()
                .and_then(|e| std::path::Path::new(e).file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            (!desktop_stem.is_empty()
                && (app_stem == desktop_stem
                    || exec_base == desktop_stem
                    || app.name.to_ascii_lowercase() == desktop_stem))
                || (!proc_base.is_empty() && !exec_base.is_empty() && exec_base == proc_base)
        }) {
            return matched.is_terminal_app();
        }
        false
    }

    pub fn is_builtin_menu_terminal(&self, win: &Window) -> bool {
        self.is_terminal_window(win)
    }

    pub fn apply_keyboard_config(&mut self) {
        let kb_layouts = self.config.effective_kb_layouts_csv();
        let kb_variants = self.config.effective_kb_variants_csv();
        let kb_model = if self.config.kb_model.trim().is_empty() {
            "pc105".to_string()
        } else {
            self.config.kb_model.trim().to_string()
        };
        let kb_opts = if self.config.kb_options.trim().is_empty() {
            None
        } else {
            Some(self.config.kb_options.trim().to_string())
        };
        let xkb_cfg = XkbConfig {
            rules: "",
            model: &kb_model,
            layout: &kb_layouts,
            variant: &kb_variants,
            options: kb_opts,
        };
        let kbd = self.keyboard.clone();
        if let Err(err) = kbd.set_xkb_config(self, xkb_cfg) {
            tracing::warn!(
                ?err,
                layout = %kb_layouts,
                variant = %kb_variants,
                "Failed to apply XKB keyboard layout; retaining current keymap"
            );
        } else {
            tracing::info!(
                layout = %kb_layouts,
                variant = %kb_variants,
                "Applied live XKB keyboard layout"
            );
        }
        crate::keyboard::sync_xwayland_keymap(
            self.x11_display.as_deref(),
            &kb_model,
            &kb_layouts,
            &kb_variants,
            &self.config.kb_options,
        );
        self.needs_redraw = true;
    }

    fn read_selection_into_slot(
        &mut self,
        from_primary: bool,
        slot: &Arc<ServerSelectionSlot>,
        target_clipboard: bool,
    ) -> bool {
        let mimes = vec![
            "text/plain;charset=utf-8".to_string(),
            "text/plain".to_string(),
            "UTF8_STRING".to_string(),
            "STRING".to_string(),
            "TEXT".to_string(),
        ];
        let id = slot.next_id();

        let server_data = if from_primary {
            current_primary_selection_userdata(&self.seat)
                .as_deref()
                .cloned()
        } else {
            current_data_device_selection_userdata(&self.seat)
                .as_deref()
                .cloned()
        };

        let mut source_ok = false;
        match server_data {
            Some(VeloxSelectionData::ServerBuffer(src_id)) => {
                let src_slot = if from_primary {
                    &self.server_primary
                } else {
                    &self.server_clipboard
                };
                if let Some(bytes) = src_slot.cached_bytes(src_id) {
                    slot.store(id, bytes);
                    source_ok = true;
                }
            }
            Some(VeloxSelectionData::X11) => {
                if let Some((read_fd, write_fd)) = create_pipe_pair() {
                    let src_ty = if from_primary {
                        SelectionTarget::Primary
                    } else {
                        SelectionTarget::Clipboard
                    };
                    self.pending_x11_selections.push((
                        src_ty,
                        "text/plain;charset=utf-8".to_string(),
                        write_fd,
                    ));
                    spawn_pipe_reader_into_slot(read_fd, Arc::clone(slot), id);
                    source_ok = true;
                }
            }
            None => {
                if let Some((read_fd, write_fd)) = create_pipe_pair() {
                    for mime in &mimes {
                        let Ok(dup_write) = write_fd.try_clone() else {
                            break;
                        };
                        let invalid_mime = if from_primary {
                            match request_primary_client_selection(&self.seat, mime.clone(), dup_write) {
                                Ok(()) => {
                                    source_ok = true;
                                    break;
                                }
                                Err(PrimaryRequestError::InvalidMimetype) => true,
                                Err(_) => false,
                            }
                        } else {
                            match request_data_device_client_selection(&self.seat, mime.clone(), dup_write) {
                                Ok(()) => {
                                    source_ok = true;
                                    break;
                                }
                                Err(DataRequestError::InvalidMimetype) => true,
                                Err(_) => false,
                            }
                        };
                        if !invalid_mime {
                            break;
                        }
                    }
                    drop(write_fd);
                    if source_ok {
                        spawn_pipe_reader_into_slot(read_fd, Arc::clone(slot), id);
                    }
                }
            }
        }

        if !source_ok {
            return false;
        }

        let target_ty = if target_clipboard {
            set_data_device_selection(
                &self.display_handle,
                &self.seat,
                mimes.clone(),
                VeloxSelectionData::ServerBuffer(id),
            );
            SelectionTarget::Clipboard
        } else {
            set_primary_selection(
                &self.display_handle,
                &self.seat,
                mimes.clone(),
                VeloxSelectionData::ServerBuffer(id),
            );
            SelectionTarget::Primary
        };
        if let Some(xwm) = self.xwm.as_mut() {
            let _ = xwm.new_selection(target_ty, Some(mimes));
        }
        true
    }

    pub fn terminal_copy_primary(&mut self) {
        let slot = Arc::clone(&self.server_clipboard);
        let _ = self.read_selection_into_slot(true, &slot, true);
        let _ = self.display_handle.flush_clients();
    }

    fn synthesize_middle_paste(&mut self, win: Window, pos: Point<f64, Logical>) {
        self.focus_window(Some(win));
        self.pointer_location = pos;
        let serial1 = SERIAL_COUNTER.next_serial();
        let serial2 = SERIAL_COUNTER.next_serial();
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u32)
            .unwrap_or(0);
        let under = self.surface_under(pos);
        self.pointer_motion(
            under,
            &MotionEvent {
                location: pos,
                serial: serial1,
                time,
            },
        );
        self.pointer_button(&ButtonEvent {
            button: 0x112,
            state: ButtonState::Pressed,
            serial: serial1,
            time,
        });
        self.pointer_button(&ButtonEvent {
            button: 0x112,
            state: ButtonState::Released,
            serial: serial2,
            time: time.saturating_add(1),
        });
        self.needs_redraw = true;
    }

    pub fn terminal_paste_clipboard(&mut self) {
        let target = self
            .last_terminal_right_click
            .take()
            .or_else(|| self.focused_window().map(|w| (w, self.pointer_location)));
        let slot = Arc::clone(&self.server_primary);
        let _ = self.read_selection_into_slot(false, &slot, false);
        let _ = self.display_handle.flush_clients();
        if let Some((win, pos)) = target {
            self.synthesize_middle_paste(win, pos);
        }
    }

    pub fn terminal_paste_selection(&mut self) {
        if let Some((win, pos)) = self
            .last_terminal_right_click
            .take()
            .or_else(|| self.focused_window().map(|w| (w, self.pointer_location)))
        {
            self.synthesize_middle_paste(win, pos);
        }
    }

    pub fn try_apply_window_restore(&mut self, win: &Window, allow_fallback: bool) -> bool {
        if self.pending_restores.is_empty() {
            return false;
        }
        if self
            .restore_deadline
            .is_some_and(|dl| Instant::now() > dl)
        {
            self.pending_restores.clear();
            self.restore_deadline = None;
            return false;
        }
        if Self::window_meta(win).override_redirect {
            return false;
        }

        let win_pid = self.window_pid(win);
        let mut matched_idx = win_pid.and_then(|wp| {
            self.pending_restores
                .iter()
                .position(|r| !r.applied && r.spawned_pid.is_some_and(|sp| proc_ancestors_include(wp, sp)))
        });

        if matched_idx.is_none() && allow_fallback {
            let app_id = Self::window_app_id(win).to_ascii_lowercase();
            let title = Self::window_title(win).to_ascii_lowercase();
            let has_meta = !app_id.is_empty() || (!title.is_empty() && title != "window");
            if has_meta {
                matched_idx = self.pending_restores.iter().position(|r| {
                    if r.applied {
                        return false;
                    }
                    let e_id = r.entry.app_id.to_ascii_lowercase();
                    let e_bin = r
                        .entry
                        .cmdline
                        .first()
                        .and_then(|c| std::path::Path::new(c).file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let e_title = r.entry.title.to_ascii_lowercase();
                    (!e_id.is_empty() && e_id == app_id)
                        || (!e_bin.is_empty()
                            && (!app_id.is_empty() && (app_id == e_bin || app_id.contains(&e_bin) || e_bin.contains(&app_id))))
                        || (!e_title.is_empty() && !title.is_empty() && title == e_title)
                });
            }
        }

        let Some(idx) = matched_idx else {
            return false;
        };

        self.pending_restores[idx].applied = true;
        let entry = self.pending_restores[idx].entry.clone();
        self.pending_restores.retain(|r| !r.applied);
        if self.pending_restores.is_empty() {
            self.restore_deadline = None;
        }

        let target_ws = entry.workspace.min(NUM_WORKSPACES - 1);
        for ws in &mut self.workspaces {
            ws.unmap_elem(win);
        }

        let target_out = entry
            .output_name
            .as_deref()
            .and_then(|name| self.outputs.iter().find(|o| o.name() == name))
            .cloned()
            .or_else(|| self.outputs.first().cloned());

        let out_geo = target_out
            .as_ref()
            .and_then(|o| self.workspaces[target_ws].output_geometry(o))
            .unwrap_or_else(|| Rectangle::new((0, 0).into(), (1920, 1080).into()));
        let usable = target_out
            .as_ref()
            .map(|o| self.usable_rect_for_output(o))
            .unwrap_or(out_geo);

        let seq = self.alloc_window_seq();
        {
            let mut meta = Self::window_meta_mut(win);
            meta.floating = entry.floating;
            meta.always_on_top = entry.always_on_top;
            meta.fullscreen = entry.fullscreen;
            meta.maximized = entry.maximized;
            meta.minimized = entry.minimized;
            meta.show_desktop_hidden = entry.show_desktop_hidden;
            meta.snapped = entry.snapped;
            meta.restore_rect = entry.restore_rect.map(|[x, y, w, h]| {
                clamp_rect_to_bounds(Rectangle::new((x, y).into(), (w, h).into()), usable)
            });
            meta.order_hint = Some(entry.order_index);
            if meta.taskbar_order == 0 {
                meta.taskbar_order = seq;
            }
            meta.last_configured_rect = None;
            meta.is_game = None;
        }

        let initial_loc = if let Some([rx, ry, _, _]) = entry.rect {
            (rx, ry).into()
        } else {
            (usable.loc.x + 32, usable.loc.y + 32).into()
        };

        Self::reinsert_window_ordered(
            &mut self.workspaces[target_ws],
            win.clone(),
            entry.order_index,
            initial_loc,
        );

        if entry.fullscreen {
            if let Some(tl) = win.toplevel() {
                tl.with_pending_state(|s| s.states.set(xdg_toplevel::State::Fullscreen));
            }
            if let Some(x11) = win.x11_surface() {
                let _ = x11.set_fullscreen(true);
            }
            self.apply_window_bounds_in_ws(
                target_ws,
                win,
                (out_geo.loc.x, out_geo.loc.y),
                (out_geo.size.w, out_geo.size.h),
            );
        } else if entry.maximized {
            if let Some(tl) = win.toplevel() {
                tl.with_pending_state(|s| s.states.set(xdg_toplevel::State::Maximized));
            }
            if let Some(x11) = win.x11_surface() {
                let _ = x11.set_maximized(true);
            }
            let gap = if entry.floating || self.config.layout_mode == LayoutMode::Floating {
                0
            } else {
                self.config.gap_px.clamp(0, 32)
            };
            let rect = rect_for_snap_zone(SnapZone::Maximize, usable, gap);
            self.apply_window_bounds_in_ws(
                target_ws,
                win,
                (rect.loc.x, rect.loc.y),
                (rect.size.w, rect.size.h),
            );
        } else if let Some(zone) = entry.snapped {
            let rect = entry
                .rect
                .filter(|r| r[2] >= 64 && r[3] >= 64)
                .map(|[x, y, w, h]| {
                    clamp_rect_to_bounds(Rectangle::new((x, y).into(), (w, h).into()), usable)
                })
                .unwrap_or_else(|| rect_for_snap_zone(zone, usable, self.config.gap_px.clamp(0, 32)));
            self.apply_window_bounds_in_ws(
                target_ws,
                win,
                (rect.loc.x, rect.loc.y),
                (rect.size.w, rect.size.h),
            );
        } else if entry.floating {
            let rect = entry
                .rect
                .filter(|r| r[2] >= 64 && r[3] >= 64)
                .map(|[x, y, w, h]| {
                    clamp_rect_to_bounds(Rectangle::new((x, y).into(), (w, h).into()), usable)
                })
                .unwrap_or_else(|| fallback_rect_for_usable(usable));
            self.apply_window_bounds_in_ws(
                target_ws,
                win,
                (rect.loc.x, rect.loc.y),
                (rect.size.w, rect.size.h),
            );
        } else {
            self.relayout_workspace(target_ws);
        }

        if target_ws == self.active_workspace && !entry.minimized {
            if entry.focused || self.focused_window().is_none() {
                self.focus_window(Some(win.clone()));
            }
        }
        self.wake_workspace_views();
        self.needs_redraw = true;
        true
    }

    fn reinsert_window_ordered(
        space: &mut Space<Window>,
        win: Window,
        target_order: usize,
        fallback_loc: Point<i32, Logical>,
    ) {
        Self::window_meta_mut(&win).order_hint = Some(target_order);
        if !space.elements().any(|w| w == &win) {
            space.map_element(win.clone(), fallback_loc, false);
        }
        let mut ordered: Vec<(usize, usize, Window, Point<i32, Logical>)> = space
            .elements()
            .enumerate()
            .map(|(seq, w)| {
                let hint = Self::window_meta(w)
                    .order_hint
                    .unwrap_or(usize::MAX.saturating_sub(2048).saturating_add(seq));
                let loc = space.element_location(w).unwrap_or(fallback_loc);
                (hint, seq, w.clone(), loc)
            })
            .collect();
        ordered.sort_by_key(|(hint, seq, _, _)| (*hint, *seq));
        for (_, _, w, _) in &ordered {
            space.unmap_elem(w);
        }
        for (_, _, w, loc) in ordered {
            space.map_element(w, loc, false);
        }
    }

    pub fn remember_current_device_audio_state(&mut self, bt_mode: Option<&str>) {
        let hw_sink = self.sys_snap.effective_hardware_output_sink_name();
        if hw_sink.is_empty() {
            return;
        }
        let (vol, muted) = self.sys_snap.default_output_vol();
        let eff_vol = self.config.saved_volume_pct.or(Some(vol));
        let eff_muted = self.config.saved_muted.or(Some(muted));
        let resolved_bt_mode = bt_mode.map(str::to_string).or_else(|| {
            let key = crate::config::canonical_audio_device_key(&hw_sink);
            self.sys_snap
                .bt_audio_devices
                .iter()
                .find(|b| key.contains(&b.mac.replace(':', "_").to_ascii_lowercase()))
                .map(|b| b.active_mode.clone())
        });
        self.config.record_recent_output_device(&hw_sink);
        self.config.remember_device_audio_state(
            &hw_sink,
            eff_vol,
            eff_muted,
            resolved_bt_mode.as_deref(),
        );
    }

    pub fn persist_hardware_if_dirty(&mut self) {
        if std::mem::take(&mut self.hardware_dirty) {
            self.remember_current_device_audio_state(None);
            self.save_config_with_feedback();
            self.sys.sync_audio_dsp_from_config(&self.config);
        }
    }

    pub fn sync_display_confirm_timeout(&mut self) {
        if let Some((prev_hz, prev_vrr)) = self.ui.tick_display_confirm_expired() {
            self.config.output_refresh_hz = prev_hz;
            self.config.vrr_mode = prev_vrr;
            self.display_config_dirty = true;
            self.save_config_with_feedback();
            self.needs_redraw = true;
        }
    }

    pub fn active_space(&self) -> &Space<Window> {
        &self.workspaces[self.active_workspace]
    }

    pub fn active_space_mut(&mut self) -> &mut Space<Window> {
        &mut self.workspaces[self.active_workspace]
    }

    pub fn add_output(&mut self, output: Output, location: Point<i32, Logical>) {
        if !self.outputs.iter().any(|o| o == &output) {
            self.outputs.push(output.clone());
        }
        for ws in &mut self.workspaces {
            ws.map_output(&output, location);
        }
        self.needs_redraw = true;
    }

    pub fn remove_output(&mut self, output: &Output) {
        self.outputs.retain(|o| o != output);
        for ws in &mut self.workspaces {
            ws.unmap_output(output);
        }
        self.relayout_outputs();
        if let Some(primary) = self.outputs.first().cloned() {
            if let Some(p_usable) = Some(self.usable_rect_for_output(&primary)) {
                for ws in &mut self.workspaces {
                    let wins: Vec<Window> = ws.elements().cloned().collect();
                    for win in wins {
                        let loc = ws.element_location(&win).unwrap_or_default();
                        let still_visible = self.outputs.iter().any(|o| {
                            ws.output_geometry(o)
                                .is_some_and(|g| g.contains(loc))
                        });
                        if !still_visible {
                            Self::window_meta_mut(&win).last_configured_rect = None;
                            ws.map_element(win, (p_usable.loc.x + 24, p_usable.loc.y + 24), false);
                        }
                    }
                }
            }
        }
        self.relayout_active_workspace();
        self.wake_workspace_views();
        self.needs_redraw = true;
    }

    /// Moves the named monitor to primary slot (index 0) and repacks layout when order changes.
    pub fn promote_primary_output(&mut self, name: &str) {
        if let Some(pos) = self.outputs.iter().position(|o| o.name() == name) {
            if pos != 0 {
                let out = self.outputs.remove(pos);
                self.outputs.insert(0, out);
                self.relayout_outputs();
                self.relayout_active_workspace();
                self.wallpaper_dirty = true;
                self.needs_redraw = true;
            }
        }
    }

    /// Re-packs connected outputs horizontally side-by-side cleanly after hotplug or mode change.
    pub fn relayout_outputs(&mut self) {
        let mut next_x = 0i32;
        for out in self.outputs.clone() {
            let loc: Point<i32, Logical> = (next_x, 0).into();
            for ws in &mut self.workspaces {
                ws.map_output(&out, loc);
            }
            let w = out
                .current_mode()
                .map(|m| {
                    let s = out.current_scale().fractional_scale();
                    (m.size.w as f64 / s).round() as i32
                })
                .unwrap_or(1920)
                .max(320);
            next_x += w;
        }
    }

    pub fn output_at_point(&self, pos: Point<f64, Logical>) -> Option<Output> {
        let p = pos.to_i32_round();
        for out in &self.outputs {
            if let Some(geo) = self.active_space().output_geometry(out) {
                if geo.contains(p) {
                    return Some(out.clone());
                }
            }
        }
        self.outputs.first().cloned()
    }

    pub fn output_for_window_in_ws(&self, ws_idx: usize, win: &Window) -> Option<Output> {
        let ws = self.workspaces.get(ws_idx)?;
        let loc = ws.element_location(win)?;
        let size = win.geometry().size;
        let center: Point<f64, Logical> = (
            (loc.x + size.w / 2) as f64,
            (loc.y + size.h / 2) as f64,
        )
            .into();
        self.output_at_point(center)
    }

    pub fn output_for_window(&self, win: &Window) -> Option<Output> {
        self.output_for_window_in_ws(self.active_workspace, win)
    }

    pub fn focused_output(&self) -> Option<Output> {
        self.output_at_point(self.pointer_location)
            .or_else(|| self.focused_window().and_then(|w| self.output_for_window(&w)))
            .or_else(|| self.outputs.first().cloned())
    }

    pub fn taskbar_outputs_and_roles(&self) -> Vec<(Output, PanelSpanRole)> {
        if self.outputs.is_empty() {
            return Vec::new();
        }
        if self.outputs.len() == 1 || self.config.multi_monitor_taskbar == MultiMonitorTaskbarMode::PrimaryOnly {
            return vec![(self.outputs[0].clone(), PanelSpanRole::Full)];
        }
        match self.config.multi_monitor_taskbar {
            MultiMonitorTaskbarMode::PrimaryOnly => {
                vec![(self.outputs[0].clone(), PanelSpanRole::Full)]
            }
            MultiMonitorTaskbarMode::IndependentAll => {
                let mut ordered: Vec<(i32, Output)> = self
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(i, o)| {
                        let x = self
                            .active_space()
                            .output_geometry(o)
                            .map(|g| g.loc.x)
                            .unwrap_or(i as i32 * 1920);
                        (x, o.clone())
                    })
                    .collect();
                ordered.sort_by_key(|(x, _)| *x);
                let len = ordered.len();
                ordered
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (_, out))| {
                        let role = if self.config.taskbar_single_tray && len > 1 && idx + 1 < len {
                            PanelSpanRole::AppsOnlyLeft
                        } else {
                            PanelSpanRole::Full
                        };
                        (out, role)
                    })
                    .collect()
            }
            MultiMonitorTaskbarMode::SpannedAcross => {
                let mut ordered: Vec<(i32, Output)> = self
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(i, o)| {
                        let x = self
                            .active_space()
                            .output_geometry(o)
                            .map(|g| g.loc.x)
                            .unwrap_or(i as i32 * 1920);
                        (x, o.clone())
                    })
                    .collect();
                ordered.sort_by_key(|(x, _)| *x);
                let len = ordered.len();
                ordered
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (_, out))| {
                        let role = if len <= 1 {
                            PanelSpanRole::Full
                        } else if idx == 0 {
                            PanelSpanRole::SpanLeft
                        } else if idx + 1 == len {
                            PanelSpanRole::SpanRight
                        } else {
                            PanelSpanRole::SpanMiddle
                        };
                        (out, role)
                    })
                    .collect()
            }
        }
    }

    pub fn panel_role_for_output(&self, output: &Output) -> Option<PanelSpanRole> {
        self.taskbar_outputs_and_roles()
            .into_iter()
            .find(|(o, _)| o == output)
            .map(|(_, role)| role)
    }

    pub fn output_has_taskbar(&self, output: &Output) -> bool {
        self.panel_role_for_output(output).is_some()
    }

    pub fn panel_output_filter_for_output(&self, output: &Output) -> Option<String> {
        if self.config.taskbar_per_monitor_windows
            && self.outputs.len() > 1
            && self.config.multi_monitor_taskbar != MultiMonitorTaskbarMode::PrimaryOnly
        {
            Some(output.name())
        } else {
            None
        }
    }

    pub fn usable_rect_for_output(&self, output: &Output) -> Rectangle<i32, Logical> {
        let Some(out_geo) = self.active_space().output_geometry(output) else {
            return Rectangle::new((0, 0).into(), (1280, 720).into());
        };
        let non_exclusive = layer_map_for_output(output).non_exclusive_zone();
        let has_panel = self.output_has_taskbar(output);
        let (panel_top, panel_bottom) = if has_panel {
            let dynamic_classic = self.config.dynamic_classic_on_expand
                && self.has_expanded_non_game_on_output(output);
            let effective_style = if dynamic_classic {
                ShelfStyle::Full
            } else {
                self.config.shelf_style
            };
            let extra = if effective_style == ShelfStyle::Floating {
                10
            } else {
                0
            };
            let panel_h = self.config.panel_height.clamp(34, 56) + extra;
            match self.config.panel_position {
                PanelPosition::Top => (panel_h, 0),
                PanelPosition::Bottom => (0, panel_h),
            }
        } else {
            (0, 0)
        };

        let usable_x = out_geo.loc.x + non_exclusive.loc.x;
        let usable_y = out_geo.loc.y + non_exclusive.loc.y.max(panel_top);
        let usable_w = non_exclusive
            .size
            .w
            .min(out_geo.size.w - non_exclusive.loc.x)
            .max(160);
        let usable_h = (out_geo.loc.y + out_geo.size.h - usable_y - panel_bottom)
            .min(
                non_exclusive.size.h - panel_top.max(non_exclusive.loc.y) + non_exclusive.loc.y
                    - panel_bottom,
            )
            .max(160);
        Rectangle::new((usable_x, usable_y).into(), (usable_w, usable_h).into())
    }

    pub fn usable_workspace_rect(&self) -> Rectangle<i32, Logical> {
        let Some(output) = self.focused_output() else {
            return Rectangle::new((0, 0).into(), (1280, 720).into());
        };
        self.usable_rect_for_output(&output)
    }

    pub fn usable_rect_for_window(&self, win: &Window) -> Rectangle<i32, Logical> {
        self.output_for_window(win)
            .map(|o| self.usable_rect_for_output(&o))
            .unwrap_or_else(|| self.usable_workspace_rect())
    }

    pub fn usable_workspace_rect_at(&self, pos: Point<f64, Logical>) -> Rectangle<i32, Logical> {
        self.output_at_point(pos)
            .map(|o| self.usable_rect_for_output(&o))
            .unwrap_or_else(|| self.usable_workspace_rect())
    }

    /// Clamps a target rectangle to whichever connected output contains its center, or else `win`'s output.
    pub fn clamp_rect_to_best_output(
        &self,
        win: &Window,
        rect: Rectangle<i32, Logical>,
        fullscreen: bool,
    ) -> Rectangle<i32, Logical> {
        let center: Point<i32, Logical> = (
            rect.loc.x + rect.size.w / 2,
            rect.loc.y + rect.size.h / 2,
        )
            .into();
        let target_out = self
            .outputs
            .iter()
            .find(|o| {
                self.active_space()
                    .output_geometry(o)
                    .is_some_and(|g| g.contains(center))
            })
            .cloned()
            .or_else(|| self.output_for_window(win))
            .or_else(|| self.focused_output());

        let bounds = match target_out {
            Some(out) if fullscreen => self
                .active_space()
                .output_geometry(&out)
                .unwrap_or_else(|| self.usable_rect_for_output(&out)),
            Some(out) => self.usable_rect_for_output(&out),
            None => self.usable_rect_for_window(win),
        };
        let (min_w, min_h) = if fullscreen {
            (200, 140)
        } else {
            self.config.effective_min_window_size()
        };
        clamp_rect_to_bounds_with_min(rect, bounds, min_w, min_h)
    }

    /// Constrains interactive window drag positions so the titlebar/grab strip stays reachable on outputs.
    pub fn clamp_move_location(
        &self,
        size: Size<i32, Logical>,
        loc: Point<i32, Logical>,
        pointer_pos: Point<f64, Logical>,
    ) -> Point<i32, Logical> {
        let pointer_usable = self.usable_workspace_rect_at(pointer_pos);
        let mut min_x = pointer_usable.loc.x;
        let mut max_x = pointer_usable.loc.x + pointer_usable.size.w;
        let mut min_y = pointer_usable.loc.y;
        let mut max_y = pointer_usable.loc.y + pointer_usable.size.h;
        for out in &self.outputs {
            if let Some(geo) = self.active_space().output_geometry(out) {
                min_x = min_x.min(geo.loc.x);
                max_x = max_x.max(geo.loc.x + geo.size.w);
                min_y = min_y.min(geo.loc.y);
                max_y = max_y.max(geo.loc.y + geo.size.h);
            }
        }
        let w = size.w.max(80);
        let h = size.h.max(40);
        let keep_x = 80.min(w);
        let keep_y = 40.min(h);
        let low_x = min_x - (w - keep_x);
        let high_x = (max_x - keep_x).max(low_x);
        let low_y = pointer_usable.loc.y.max(min_y);
        let p_bottom = pointer_usable.loc.y + pointer_usable.size.h;
        let eff_max_y = if max_y > p_bottom + 80 { max_y } else { p_bottom };
        let high_y = (eff_max_y - keep_y).max(low_y);
        Point::from((loc.x.clamp(low_x, high_x), loc.y.clamp(low_y, high_y)))
    }

    /// Clamps post-unfullscreen/unmaximize Wayland commits back inside display borders if client min_size or lag overflows.
    pub fn clamp_committed_window_after_restore(&mut self, win: &Window) {
        let (clamp_commits, is_fs, is_or, is_max, is_tiled, configured) = {
            let meta = Self::window_meta(win);
            (
                meta.restore_clamp_commits,
                meta.fullscreen,
                meta.override_redirect,
                meta.maximized,
                !meta.floating
                    && self.config.auto_tile
                    && self.config.layout_mode != LayoutMode::Floating,
                meta.last_configured_rect,
            )
        };
        if clamp_commits == 0 || is_fs || is_or {
            return;
        }
        let geom = win.geometry();
        if geom.size.w <= 0 || geom.size.h <= 0 {
            return;
        }
        Self::window_meta_mut(win).restore_clamp_commits = clamp_commits - 1;

        let Some(loc) = self.active_space().element_location(win) else {
            return;
        };
        let usable = self.usable_rect_for_window(win);
        let out_geo = self
            .output_for_window(win)
            .and_then(|o| self.active_space().output_geometry(&o))
            .unwrap_or(usable);

        // Skip pulling origin during an in-flight pre-unfullscreen or snap frame while resize configure is pending.
        let is_snapped = Self::window_meta(win).snapped.is_some();
        let waiting_for_resize_ack = configured.is_some_and(|c| c.size != geom.size)
            && (is_snapped || (geom.size.w >= out_geo.size.w && geom.size.h >= out_geo.size.h));
        if waiting_for_resize_ack {
            Self::window_meta_mut(win).restore_clamp_commits = clamp_commits.max(2);
            return;
        }
        Self::window_meta_mut(win).unfullscreen_hold_until = None;

        let current_rect = Rectangle::new(loc, geom.size);
        let (cfg_min_w, cfg_min_h) = self.config.effective_min_window_size();
        let clamped = clamp_rect_to_bounds_with_min(current_rect, usable, cfg_min_w, cfg_min_h);
        if clamped.loc != loc {
            self.active_space_mut()
                .map_element(win.clone(), clamped.loc, false);
            self.needs_redraw = true;
        }
        if !is_max && !is_tiled && clamped.size != geom.size {
            Self::window_meta_mut(win).last_configured_rect = Some(clamped);
            if let Some(tl) = win.toplevel() {
                tl.with_pending_state(|s| {
                    s.size = Some(clamped.size);
                });
                tl.send_pending_configure();
            }
            if let Some(x11) = win.x11_surface() {
                let _ = x11.configure(clamped);
            }
        }
    }

    pub fn window_meta(window: &Window) -> std::cell::Ref<'_, WindowMeta> {
        window
            .user_data()
            .get_or_insert(|| RefCell::new(WindowMeta::default()))
            .borrow()
    }

    pub fn window_meta_mut(window: &Window) -> std::cell::RefMut<'_, WindowMeta> {
        window
            .user_data()
            .get_or_insert(|| RefCell::new(WindowMeta::default()))
            .borrow_mut()
    }

    pub fn update_border_buffers(
        window: &Window,
        win_size: Size<i32, Logical>,
        bw: i32,
        color: [f32; 4],
    ) -> [SolidColorBuffer; 4] {
        let mut meta = Self::window_meta_mut(window);
        let geom = (win_size.w, win_size.h, bw);
        if meta.border_geom != geom {
            meta.border_geom = geom;
            let specs = [
                (win_size.w + bw * 2, bw),
                (win_size.w + bw * 2, bw),
                (bw, win_size.h),
                (bw, win_size.h),
            ];
            for (i, s) in specs.into_iter().enumerate() {
                meta.border_bufs[i].resize(s);
            }
        }
        if meta.border_color != color {
            meta.border_color = color;
            let c = Color32F::new(color[0], color[1], color[2], color[3]);
            for buf in &mut meta.border_bufs {
                buf.set_color(c);
            }
        }
        meta.border_bufs.clone()
    }

    pub fn update_dim_buffer(
        window: &Window,
        win_size: Size<i32, Logical>,
        color: [f32; 4],
    ) -> SolidColorBuffer {
        let mut meta = Self::window_meta_mut(window);
        if meta.dim_size != win_size {
            meta.dim_size = win_size;
            meta.dim_buf.resize(win_size);
        }
        if meta.dim_color != color {
            meta.dim_color = color;
            meta.dim_buf
                .set_color(Color32F::new(color[0], color[1], color[2], color[3]));
        }
        meta.dim_buf.clone()
    }

    pub fn window_title(window: &Window) -> String {
        if let Some(tl) = window.toplevel() {
            let meta = with_states(tl.wl_surface(), |states| {
                states.data_map.get::<XdgToplevelSurfaceData>().map(|d| {
                    let guard = d.lock().unwrap();
                    (guard.title.clone(), guard.app_id.clone())
                })
            });
            if let Some((title, app_id)) = meta {
                if let Some(t) = title.filter(|s| !s.is_empty()) {
                    return t;
                }
                if let Some(id) = app_id.filter(|s| !s.is_empty()) {
                    return id;
                }
            }
        }
        if let Some(x11) = window.x11_surface() {
            let title = x11.title();
            if !title.is_empty() {
                return title;
            }
            let class = x11.class();
            if !class.is_empty() {
                return class;
            }
        }
        "Window".to_string()
    }

    pub fn window_wl_surface(window: &Window) -> Option<WlSurface> {
        if let Some(tl) = window.toplevel() {
            return Some(tl.wl_surface().clone());
        }
        if let Some(x11) = window.x11_surface() {
            return x11.wl_surface();
        }
        None
    }

    pub fn window_focus_target(window: &Window) -> Option<FocusTarget> {
        if let Some(x11) = window.x11_surface() {
            return Some(FocusTarget::X11(x11.clone()));
        }
        window
            .toplevel()
            .map(|tl| FocusTarget::Wayland(tl.wl_surface().clone()))
    }

    pub fn is_focusable_x11_override_redirect_parts(
        window_type: Option<WmWindowType>,
        w: i32,
        h: i32,
        input_hint: Option<bool>,
    ) -> bool {
        let type_ok = matches!(
            window_type,
            None | Some(WmWindowType::Normal | WmWindowType::Dialog)
        );
        let size_ok = w >= 140 && h >= 80;
        let input_ok = input_hint.unwrap_or(true);
        type_ok && size_ok && input_ok
    }

    pub fn is_focusable_x11_override_redirect_for_output(
        window_type: Option<WmWindowType>,
        w: i32,
        h: i32,
        input_hint: Option<bool>,
        output_size: Option<Size<i32, Logical>>,
    ) -> bool {
        if !Self::is_focusable_x11_override_redirect_parts(window_type, w, h, input_hint) {
            return false;
        }
        // Fullscreen-covering untyped override-redirect layers (e.g. compositor/game overlays or
        // hidden Wine frame proxies) must never capture click/keyboard focus over the game itself.
        if window_type != Some(WmWindowType::Dialog) {
            if let Some(os) = output_size {
                if os.w > 0 && os.h > 0 && w >= os.w - 4 && h >= os.h - 4 {
                    return false;
                }
            }
        }
        true
    }

    pub fn is_focusable_x11_override_redirect(x11: &X11Surface) -> bool {
        let sz = x11.geometry().size;
        let app_low = x11.class().to_ascii_lowercase();
        let inst_low = x11.instance().to_ascii_lowercase();
        if app_low == "steam"
            || app_low == "steamwebhelper"
            || inst_low == "steam"
            || inst_low == "steamwebhelper"
        {
            return false;
        }
        Self::is_focusable_x11_override_redirect_parts(
            x11.window_type(),
            sz.w,
            sz.h,
            x11.hints().and_then(|h| h.input),
        )
    }

    pub fn is_focusable_x11_override_redirect_in_state(&self, x11: &X11Surface) -> bool {
        if !Self::is_focusable_x11_override_redirect(x11) {
            return false;
        }
        let sz = x11.geometry().size;
        let out_sz = self
            .active_space()
            .elements()
            .find(|w| w.x11_surface() == Some(x11))
            .and_then(|w| self.output_for_window(w))
            .or_else(|| self.focused_output())
            .and_then(|o| self.active_space().output_geometry(&o))
            .map(|g| g.size);
        Self::is_focusable_x11_override_redirect_for_output(
            x11.window_type(),
            sz.w,
            sz.h,
            x11.hints().and_then(|h| h.input),
            out_sz,
        )
    }

    fn target_matches_window(win: &Window, target: &FocusTarget) -> bool {
        match target {
            FocusTarget::X11(x) => win.x11_surface() == Some(x),
            FocusTarget::Wayland(s) => {
                Self::window_wl_surface(win).is_some_and(|root| root == Self::root_wl_surface(s))
            }
        }
    }

    /// Returns true if `target` belongs to `game_win`, an `override_redirect` X11 popup,
    /// or a workspace window stacked above `game_win` (such as an in-game verification dialog).
    pub fn target_is_game_or_overlay(&self, game_win: &Window, target: &FocusTarget) -> bool {
        if Self::target_matches_window(game_win, target) {
            return true;
        }
        if let FocusTarget::X11(x) = target {
            if x.is_override_redirect() {
                return true;
            }
        }
        for w in self.active_space().elements().rev() {
            if w == game_win {
                break;
            }
            let m = Self::window_meta(w);
            let hidden = m.minimized || m.show_desktop_hidden;
            drop(m);
            if !hidden && Self::target_matches_window(w, target) {
                return true;
            }
        }
        false
    }

    pub fn focus_override_redirect_x11(&mut self, x11: &X11Surface) {
        if !self.is_focusable_x11_override_redirect_in_state(x11) {
            return;
        }
        if let Some(prev) = self.focused_window() {
            if let Some(old_surf) = Self::window_wl_surface(&prev) {
                with_pointer_constraint(&old_surf, &self.pointer, |constraint| {
                    if let Some(c) = constraint {
                        if c.is_active() {
                            c.deactivate();
                        }
                    }
                });
            }
        }
        let target_win = self
            .active_space()
            .elements()
            .find(|w| w.x11_surface() == Some(x11))
            .cloned();
        if let Some(ref win) = target_win {
            self.active_space_mut().raise_element(win, false);
        }
        if let Some(ref mut xwm) = self.xwm {
            let _ = xwm.raise_window(x11);
        }
        let serial = SERIAL_COUNTER.next_serial();
        let kbd = self.keyboard.clone();
        kbd.set_focus(self, Some(FocusTarget::X11(x11.clone())), serial);
        self.sync_focused_pointer_constraint();
        self.needs_redraw = true;
    }

    pub fn workspace_counts(&self) -> [usize; NUM_WORKSPACES] {
        std::array::from_fn(|i| {
            self.workspaces[i]
                .elements()
                .filter(|w| !Self::window_meta(w).override_redirect)
                .count()
        })
    }

    pub fn alloc_window_seq(&mut self) -> u64 {
        let seq = self.next_window_seq.max(1);
        self.next_window_seq = seq.wrapping_add(1).max(1);
        seq
    }

    pub fn active_ws_ordered_windows(&self) -> Vec<Window> {
        let mut wins: Vec<(usize, usize, u64, usize, Window)> = self
            .active_space()
            .elements()
            .filter(|w| !Self::window_meta(w).override_redirect)
            .enumerate()
            .map(|(idx, win)| {
                let meta = Self::window_meta(win);
                (
                    meta.taskbar_manual_order.unwrap_or(usize::MAX),
                    meta.order_hint.unwrap_or(usize::MAX),
                    meta.taskbar_order,
                    idx,
                    win.clone(),
                )
            })
            .collect();
        wins.sort_by_key(|(manual, hint, seq, idx, _)| (*manual, *hint, *seq, *idx));
        wins.into_iter().map(|(_, _, _, _, w)| w).collect()
    }

    /// Reorders an open window button horizontally on the taskbar without disturbing on-screen layout panes.
    pub fn move_window_taskbar_slot(&mut self, from_ws_idx: usize, to_ws_idx: usize) -> Option<usize> {
        let mut ordered = self.active_ws_ordered_windows();
        if from_ws_idx >= ordered.len() || ordered.len() < 2 {
            return None;
        }
        let target = to_ws_idx.min(ordered.len() - 1);
        if from_ws_idx == target {
            return Some(target);
        }
        let moved = ordered.remove(from_ws_idx);
        ordered.insert(target, moved);
        for (slot, win) in ordered.iter().enumerate() {
            Self::window_meta_mut(win).taskbar_manual_order = Some(slot);
        }
        self.needs_redraw = true;
        Some(target)
    }

    pub fn taskbar_windows(&self) -> Vec<TaskWindowInfo> {
        let focused = self.focused_window();
        self.active_ws_ordered_windows()
            .into_iter()
            .enumerate()
            .map(|(ws_index, win)| {
                let meta = Self::window_meta(&win);
                let is_terminal = self.is_terminal_window(&win);
                let app_id = Self::window_app_id(&win);
                let app_lower = app_id.to_ascii_lowercase();
                let stem = app_lower.strip_suffix(".desktop").unwrap_or(&app_lower);
                let icon_name = self
                    .apps
                    .iter()
                    .find(|a| {
                        let a_stem = a
                            .id
                            .strip_suffix(".desktop")
                            .unwrap_or(&a.id)
                            .to_ascii_lowercase();
                        let exec_base = a
                            .exec_args
                            .first()
                            .and_then(|e| std::path::Path::new(e).file_name())
                            .and_then(|n| n.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        !stem.is_empty()
                            && (a_stem == stem
                                || exec_base == stem
                                || a.name.to_ascii_lowercase() == stem)
                    })
                    .map(|a| a.icon_name.clone())
                    .unwrap_or_default();
                let output_name = self
                    .output_for_window(&win)
                    .map(|o| o.name())
                    .unwrap_or_default();
                TaskWindowInfo {
                    title: Self::window_title(&win),
                    focused: !meta.minimized && focused.as_ref() == Some(&win),
                    floating: meta.floating,
                    always_on_top: meta.always_on_top,
                    minimized: meta.minimized,
                    maximized: meta.maximized || meta.fullscreen,
                    is_terminal,
                    minimal_view: Self::meta_is_minimal_active(&meta, self.config.minimal_view_enabled),
                    app_id,
                    icon_name,
                    ws_index,
                    output_name,
                }
            })
            .collect()
    }

    pub fn global_windows_list(&self) -> Vec<GlobalWindowInfo> {
        let focused = self.focused_window();
        let mut out = Vec::new();
        let mut add_ws = |ws_idx: usize| {
            let elems: Vec<Window> = self.workspaces[ws_idx]
                .elements()
                .filter(|w| !Self::window_meta(w).override_redirect)
                .cloned()
                .collect();
            for (idx_in_ws, win) in elems.iter().enumerate().rev() {
                let meta = Self::window_meta(win);
                let is_terminal = self.is_terminal_window(win);
                let output_name = self
                    .output_for_window_in_ws(ws_idx, win)
                    .map(|o| o.name())
                    .unwrap_or_default();
                out.push(GlobalWindowInfo {
                    workspace: ws_idx,
                    index_in_ws: idx_in_ws,
                    title: Self::window_title(win),
                    focused: !meta.minimized && ws_idx == self.active_workspace && focused.as_ref() == Some(win),
                    floating: meta.floating,
                    always_on_top: meta.always_on_top,
                    minimized: meta.minimized,
                    maximized: meta.maximized || meta.fullscreen,
                    is_terminal,
                    minimal_view: Self::meta_is_minimal_active(&meta, self.config.minimal_view_enabled),
                    output_name,
                });
            }
        };
        add_ws(self.active_workspace);
        for ws in 0..NUM_WORKSPACES {
            if ws != self.active_workspace {
                add_ws(ws);
            }
        }
        out
    }

    pub fn active_alt_tab_output_name(&self) -> Option<String> {
        if !self.ui.active_alt_tab_output_name.is_empty()
            && self
                .outputs
                .iter()
                .any(|o| o.name() == self.ui.active_alt_tab_output_name)
        {
            Some(self.ui.active_alt_tab_output_name.clone())
        } else {
            self.focused_output().map(|o| o.name())
        }
    }

    pub fn alt_tab_windows_list(&self) -> Vec<GlobalWindowInfo> {
        let all = self.global_windows_list();
        if !self.config.alt_tab_current_monitor_only || self.outputs.len() <= 1 {
            return all;
        }
        let Some(target_out) = self.active_alt_tab_output_name() else {
            return all;
        };
        let filtered: Vec<GlobalWindowInfo> = all
            .iter()
            .filter(|w| w.output_name.is_empty() || w.output_name == target_out)
            .cloned()
            .collect();
        if filtered.len() <= 1 && all.len() > 1 {
            all
        } else if filtered.is_empty() {
            all
        } else {
            filtered
        }
    }

    pub fn window_min_size(win: &Window) -> Size<i32, Logical> {
        if let Some(tl) = win.toplevel() {
            with_states(tl.wl_surface(), |states| {
                states
                    .cached_state
                    .get::<SurfaceCachedState>()
                    .current()
                    .min_size
            })
        } else if let Some(x11) = win.x11_surface() {
            x11.min_size().unwrap_or_default()
        } else {
            Size::default()
        }
    }

    pub fn window_max_size(win: &Window) -> Size<i32, Logical> {
        if let Some(tl) = win.toplevel() {
            with_states(tl.wl_surface(), |states| {
                states
                    .cached_state
                    .get::<SurfaceCachedState>()
                    .current()
                    .max_size
            })
        } else if let Some(x11) = win.x11_surface() {
            x11.max_size().unwrap_or_default()
        } else {
            Size::default()
        }
    }

    fn matches_file_picker_chooser_title(title_low: &str) -> bool {
        const CHOOSER_TITLES: &[&str] = &[
            "open file",
            "open files",
            "open folder",
            "open directory",
            "save file",
            "save as",
            "save page",
            "save image",
            "select file",
            "select files",
            "select folder",
            "select a folder",
            "select directory",
            "choose file",
            "choose files",
            "choose a file",
            "choose folder",
            "pick a file",
        ];
        CHOOSER_TITLES.iter().any(|tok| {
            title_low == *tok
                || title_low.starts_with(&format!("{tok} —"))
                || title_low.starts_with(&format!("{tok} -"))
                || title_low.starts_with(&format!("{tok} ("))
                || title_low.ends_with(&format!("— {tok}"))
                || title_low.ends_with(&format!("- {tok}"))
        })
    }

    fn is_file_manager_or_archiver_app(app_low: &str) -> bool {
        if app_low.contains("dolphin-emu") {
            return false;
        }
        const APPS: &[&str] = &[
            "thunar",
            "dolphin",
            "nautilus",
            "nemo",
            "pcmanfm",
            "cosmic-files",
            "krusader",
            "kio",
            "ark",
            "file-roller",
            "engrampa",
            "xarchiver",
        ];
        APPS.iter().any(|name| {
            app_low == *name
                || app_low.ends_with(&format!(".{name}"))
                || app_low.starts_with(&format!("{name}-"))
                || app_low.contains(&format!(".{name}."))
        })
    }

    /// Identifies transient dialogs, X11 utility/dialog windows, portal file pickers,
    /// fixed-size popups, and file-manager operation/progress windows that must float
    /// independently rather than unmaximizing/tiling or triggering multitasking splits.
    pub fn is_dialog_or_utility_window_parts(
        has_wayland_parent: bool,
        has_x11_transient: bool,
        x11_window_type: Option<WmWindowType>,
        app_id: &str,
        title: &str,
        min_size: Size<i32, Logical>,
        max_size: Size<i32, Logical>,
        usable_size: Size<i32, Logical>,
    ) -> bool {
        if has_wayland_parent || has_x11_transient {
            return true;
        }
        if matches!(
            x11_window_type,
            Some(
                WmWindowType::Dialog
                    | WmWindowType::Utility
                    | WmWindowType::Splash
                    | WmWindowType::Notification
                    | WmWindowType::PopupMenu
                    | WmWindowType::DropdownMenu
                    | WmWindowType::Tooltip
            )
        ) {
            return true;
        }
        if max_size.w > 0 && max_size.h > 0 && usable_size.w > 0 && usable_size.h > 0 {
            let bounded_dialog =
                max_size.w <= usable_size.w * 72 / 100 && max_size.h <= usable_size.h * 75 / 100;
            let fixed_non_full =
                min_size.w > 0 && min_size == max_size && max_size.w < usable_size.w - 12 && max_size.h < usable_size.h - 12;
            if bounded_dialog || fixed_non_full {
                return true;
            }
        }
        let app_low = app_id.trim().to_ascii_lowercase();
        let title_low = title.trim().to_ascii_lowercase();
        if [
            "xdg-desktop-portal",
            ".impl.portal.",
            "kdialog",
            "zenity",
            "yad",
            "polkit",
            "gcr-prompter",
            "pinentry",
        ]
        .iter()
        .any(|tok| app_low.contains(tok))
        {
            return true;
        }
        if !title_low.is_empty() && Self::matches_file_picker_chooser_title(&title_low) {
            return true;
        }
        if (app_low.is_empty() || Self::is_file_manager_or_archiver_app(&app_low))
            && !title_low.is_empty()
        {
            const EXACT_OR_PHRASE: &[&str] = &[
                "file operation progress",
                "file operations",
                "job progress",
                "confirm file replace",
                "file already exists",
                "create new folder",
                "emptying trash",
                "— copying",
                "- copying",
                "— moving",
                "- moving",
                "— extracting",
                "- extracting",
                "— properties",
                "- properties",
                "properties for ",
            ];
            const PREFIXES: &[&str] = &[
                "copying",
                "moving",
                "deleting",
                "trashing",
                "extracting",
                "compressing",
                "transferring",
                "preparing",
                "progress",
                "create folder",
                "new folder",
                "rename",
                "properties",
                "permissions",
                "replace ",
            ];
            if EXACT_OR_PHRASE.iter().any(|p| title_low.contains(p))
                || PREFIXES.iter().any(|p| title_low.starts_with(p))
            {
                return true;
            }
        }
        false
    }

    pub fn is_dialog_or_utility_window(&self, win: &Window) -> bool {
        if Self::window_meta(win).is_dialog_utility {
            return true;
        }
        let has_wayland_parent = win.toplevel().is_some_and(|tl| tl.parent().is_some());
        let has_x11_transient = win
            .x11_surface()
            .is_some_and(|x| x.is_transient_for().is_some());
        let x11_window_type = win.x11_surface().and_then(|x| x.window_type());
        let app_id = Self::window_app_id(win);
        let title = Self::window_title(win);
        let min_size = Self::window_min_size(win);
        let max_size = Self::window_max_size(win);
        let usable_size = self.usable_rect_for_window(win).size;
        Self::is_dialog_or_utility_window_parts(
            has_wayland_parent,
            has_x11_transient,
            x11_window_type,
            &app_id,
            &title,
            min_size,
            max_size,
            usable_size,
        )
    }

    fn dialog_anchor_rect(&self, win: &Window) -> Rectangle<i32, Logical> {
        let usable = self.usable_rect_for_window(win);
        if let Some(parent_wl) = win.toplevel().and_then(|tl| tl.parent()) {
            if let Some(pw) = self.window_for_surface(&parent_wl) {
                if let Some(loc) = self.active_space().element_location(&pw) {
                    let sz = pw.geometry().size;
                    if sz.w > 0 && sz.h > 0 {
                        return Rectangle::new(loc, sz);
                    }
                }
            }
        }
        if let Some(parent_xid) = win.x11_surface().and_then(|x| x.is_transient_for()) {
            if let Some(pw) = self
                .active_space()
                .elements()
                .find(|w| w.x11_surface().is_some_and(|x| x.window_id() == parent_xid))
            {
                if let Some(loc) = self.active_space().element_location(pw) {
                    let sz = pw.geometry().size;
                    if sz.w > 0 && sz.h > 0 {
                        return Rectangle::new(loc, sz);
                    }
                }
            }
        }
        usable
    }

    pub fn center_dialog_window(&mut self, win: &Window) {
        let sz = win.geometry().size;
        if sz.w <= 0 || sz.h <= 0 {
            return;
        }
        let usable = self.usable_rect_for_window(win);
        let anchor = self.dialog_anchor_rect(win);
        let cx = anchor.loc.x + (anchor.size.w - sz.w) / 2;
        let cy = anchor.loc.y + (anchor.size.h - sz.h) / 2;
        let clamped = clamp_rect_to_bounds_with_min(
            Rectangle::new((cx, cy).into(), sz),
            usable,
            sz.w.min(usable.size.w),
            sz.h.min(usable.size.h),
        );
        self.active_space_mut()
            .map_element(win.clone(), clamped.loc, false);
        let mut meta = Self::window_meta_mut(win);
        meta.dialog_centered = true;
        meta.last_configured_rect = Some(Rectangle::new(clamped.loc, sz));
    }

    pub fn finalize_wayland_toplevel_placement(&mut self, win: &Window) {
        if !Self::window_meta(win).pending_initial_placement {
            return;
        }
        let is_dialog = self.is_dialog_or_utility_window(win);
        if !is_dialog && self.try_apply_window_restore(win, true) {
            Self::window_meta_mut(win).pending_initial_placement = false;
            return;
        }
        if is_dialog {
            {
                let mut m = Self::window_meta_mut(win);
                m.floating = true;
                m.is_dialog_utility = true;
                m.maximized = false;
                m.snapped = None;
                m.multitask_checked = true;
                m.pending_initial_placement = false;
            }
            self.center_dialog_window(win);
        } else {
            {
                let mut m = Self::window_meta_mut(win);
                m.floating = false;
                m.pending_initial_placement = false;
            }
            let target_out = self.output_for_window(win);
            self.promote_full_sized_windows_for_multitasking(target_out);
            self.smart_place_new_window(win);
            self.relayout_active_workspace();
        }
        if !self.has_pending_focused_restore_missing()
            && !self.should_block_background_focus_steal(win)
        {
            self.focus_window(Some(win.clone()));
        }
        if let Some(tl) = win.toplevel() {
            tl.send_configure();
        }
    }

    pub fn launch_default_files_app(&self) {
        let preferred = self.config.files_cmd.trim();
        if !preferred.is_empty() && crate::apps::executable_exists(preferred) {
            self.spawn_detached_cmd(preferred);
            return;
        }
        for candidate in crate::config::SUPPORTED_FILES_APPS {
            if crate::apps::executable_exists(candidate) {
                self.spawn_detached_cmd(candidate);
                break;
            }
        }
    }

    fn spawn_detached_cmd(&self, cmd: &str) {
        let _ = self.spawn_command_with_env(&[cmd.to_string()]);
    }

    fn restart_xdg_desktop_portal_async() {
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "try-restart", "xdg-desktop-portal"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }

    pub fn sync_portal_file_picker(&self) {
        if crate::config::sync_file_picker_portal(&self.config.files_cmd) {
            Self::restart_xdg_desktop_portal_async();
        }
    }

    pub fn meta_is_minimal_active(meta: &WindowMeta, minimal_enabled: bool) -> bool {
        minimal_enabled
            && !meta.fullscreen
            && !meta.maximized
            && !meta.override_redirect
            && meta.minimal_view
    }

    pub fn clear_minimal_view_state(meta: &mut WindowMeta) {
        meta.minimal_view = false;
        meta.minimal_slot_size = (0, 0).into();
        meta.minimal_card_sig.clear();
        meta.minimal_card_buf = None;
        meta.last_minimal_click_at = None;
    }

    pub fn compute_minimal_expand_rect(
        usable: Rectangle<i32, Logical>,
        cur_loc: Point<i32, Logical>,
        restore_rect: Option<Rectangle<i32, Logical>>,
        min_size: Size<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        let fallback = fallback_rect_for_usable(usable);
        let base_size = restore_rect
            .map(|r| r.size)
            .filter(|s| s.w >= 640 && s.h >= 420)
            .unwrap_or(fallback.size);
        let max_w = usable.size.w.max(360);
        let max_h = usable.size.h.max(260);
        let target_w = base_size.w.max(min_size.w).clamp(640.min(max_w), max_w);
        let target_h = base_size.h.max(min_size.h).clamp(440.min(max_h), max_h);
        let desired_loc = if target_w >= usable.size.w * 70 / 100
            || cur_loc.x + target_w > usable.loc.x + usable.size.w
            || cur_loc.y + target_h > usable.loc.y + usable.size.h
        {
            (
                usable.loc.x + (usable.size.w - target_w).max(0) / 2,
                usable.loc.y + (usable.size.h - target_h).max(0) / 2,
            )
                .into()
        } else {
            cur_loc
        };
        clamp_rect_to_bounds_with_min(
            Rectangle::new(desired_loc, (target_w, target_h).into()),
            usable,
            target_w.min(usable.size.w),
            target_h.min(usable.size.h),
        )
    }

    pub fn should_use_minimal_view(size: Size<i32, Logical>, min_size: Size<i32, Logical>) -> bool {
        if size.w <= 0 || size.h <= 0 {
            return false;
        }
        size.w < 340
            || size.h < 220
            || (min_size.w > 0 && size.w + 4 < min_size.w)
            || (min_size.h > 0 && size.h + 4 < min_size.h)
    }

    pub fn window_effective_rect_in_ws(
        &self,
        ws_idx: usize,
        win: &Window,
    ) -> Option<Rectangle<i32, Logical>> {
        let loc = self.workspaces.get(ws_idx)?.element_location(win)?;
        let meta = Self::window_meta(win);
        let eff_size = if Self::meta_is_minimal_active(&meta, self.config.minimal_view_enabled)
            && meta.minimal_slot_size.w >= 48
            && meta.minimal_slot_size.h >= 36
        {
            meta.minimal_slot_size
        } else {
            win.geometry().size
        };
        Some(Rectangle::new(loc, eff_size))
    }

    pub fn window_under_point(&self, pos: Point<f64, Logical>) -> Option<(Window, Option<usize>)> {
        let ordered = self.active_ws_ordered_windows();
        let pt = pos.to_i32_round();
        let bw = self.config.border_width.clamp(0, 4);
        for win in self.active_space().elements().rev() {
            let meta = Self::window_meta(win);
            if meta.minimized || meta.show_desktop_hidden {
                continue;
            }
            let is_minimal = Self::meta_is_minimal_active(&meta, self.config.minimal_view_enabled);
            let is_fullscreen = meta.fullscreen;
            let is_or = meta.override_redirect;
            drop(meta);
            if is_or
                && !win
                    .x11_surface()
                    .is_some_and(|x| self.is_focusable_x11_override_redirect_in_state(x))
            {
                continue;
            }
            let Some(rect) = self.window_effective_rect_in_ws(self.active_workspace, win) else {
                continue;
            };
            let hit = if is_minimal {
                rect.contains(pt)
            } else {
                let geom = win.geometry();
                let win_loc = rect.loc;
                let render_loc = win_loc - geom.loc;
                // First check exact Wayland/popup surface input region (excludes transparent CSD shadows).
                let surface_hit = win
                    .surface_under(pos - render_loc.to_f64(), WindowSurfaceType::ALL)
                    .is_some();
                if surface_hit {
                    true
                } else if is_or {
                    // Never fall back to raw bounding geometry for transparent/unshaped
                    // override-redirect overlays, so background/game clicks pass through cleanly.
                    false
                } else {
                    // Fallback to visible window geometry (+ SSD border width) for X11 or solid frame edge clicks.
                    let pad = if is_fullscreen { 0 } else { bw };
                    let visible_rect = Rectangle::new(
                        (win_loc.x - pad, win_loc.y - pad).into(),
                        (rect.size.w + pad * 2, rect.size.h + pad * 2).into(),
                    );
                    visible_rect.to_f64().contains(pos)
                }
            };
            if hit {
                let idx = ordered.iter().position(|w| w == win);
                return Some((win.clone(), idx));
            }
        }
        None
    }

    pub fn register_minimal_click_should_expand(&self, win: &Window) -> bool {
        let now = Instant::now();
        let mut meta = Self::window_meta_mut(win);
        if let Some(prev) = meta.last_minimal_click_at {
            if now.saturating_duration_since(prev) <= Duration::from_millis(420) {
                meta.last_minimal_click_at = None;
                return true;
            }
        }
        meta.last_minimal_click_at = Some(now);
        false
    }

    pub fn expand_from_minimal_view(&mut self, win: &Window) {
        let usable = self.usable_rect_for_window(win);
        let cur_loc = self
            .active_space()
            .element_location(win)
            .unwrap_or(usable.loc);
        let min_size = Self::window_min_size(win);
        let restore_rect = {
            let mut meta = Self::window_meta_mut(win);
            Self::clear_minimal_view_state(&mut meta);
            meta.maximized = false;
            meta.fullscreen = false;
            meta.snapped = None;
            meta.last_configured_rect = None;
            // If tiled slots are too cramped to leave Minimal View, float this window cleanly so
            // double-clicking or choosing Expand always reveals a full interactive window.
            let has_cramped_tiling = !meta.floating
                && self.config.auto_tile
                && self.config.layout_mode != LayoutMode::Floating;
            if has_cramped_tiling {
                meta.floating = true;
            }
            meta.restore_rect.take()
        };
        if let Some(tl) = win.toplevel() {
            tl.with_pending_state(|s| {
                s.states.unset(xdg_toplevel::State::Maximized);
                s.states.unset(xdg_toplevel::State::Fullscreen);
            });
        }
        if let Some(x11) = win.x11_surface() {
            let _ = x11.set_maximized(false);
            let _ = x11.set_fullscreen(false);
        }
        let expanded = Self::compute_minimal_expand_rect(usable, cur_loc, restore_rect, min_size);
        self.apply_window_bounds_force(
            win,
            (expanded.loc.x, expanded.loc.y),
            (expanded.size.w, expanded.size.h),
        );
        self.relayout_active_workspace();
        self.focus_window(Some(win.clone()));
        self.wake_window_view(win);
        self.needs_redraw = true;
    }

    pub fn ensure_minimal_card(
        &mut self,
        win: &Window,
        size: Size<i32, Logical>,
        focused: bool,
    ) -> Option<MemoryRenderBuffer> {
        if size.w < 48 || size.h < 36 {
            return None;
        }
        let title = Self::window_title(win);
        let is_term = self.is_terminal_window(win);
        let app_id = Self::window_app_id(win);
        let sig = format!(
            "{}x{}:{}:{}:{}:{}:{}",
            size.w,
            size.h,
            focused,
            is_term,
            self.config.accent_theme,
            title,
            app_id
        );
        let unchanged = {
            let meta = Self::window_meta(win);
            meta.minimal_card_sig == sig && meta.minimal_card_buf.is_some()
        };
        if unchanged {
            return Self::window_meta(win).minimal_card_buf.clone();
        }
        let pixels = self
            .ui
            .render_minimal_card_pixels(size.w, size.h, &title, is_term, focused, &self.config);
        let mut meta = Self::window_meta_mut(win);
        let sz = (size.w, size.h);
        if meta.minimal_card_size != sz || meta.minimal_card_buf.is_none() {
            meta.minimal_card_buf = Some(MemoryRenderBuffer::new(
                smithay::backend::allocator::Fourcc::Abgr8888,
                sz,
                1,
                smithay::utils::Transform::Normal,
                None,
            ));
            meta.minimal_card_size = sz;
        }
        meta.minimal_card_sig = sig;
        if let Some(ref mut buf) = meta.minimal_card_buf {
            let mut ctx = buf.render();
            let _ = ctx.draw(|dst| {
                let len = dst.len().min(pixels.len());
                dst[..len].copy_from_slice(&pixels[..len]);
                Ok::<_, ()>(vec![Rectangle::from_size(sz.into())])
            });
        }
        meta.minimal_card_buf.clone()
    }

    pub fn commit_alt_tab(&mut self) {
        let list = self.alt_tab_windows_list();
        let idx = self.ui.alt_tab_index;
        self.ui.close_popup();
        if let Some(item) = list.get(idx) {
            self.switch_workspace(item.workspace);
            let win = self.workspaces[item.workspace]
                .elements()
                .filter(|w| !Self::window_meta(w).override_redirect)
                .nth(item.index_in_ws)
                .cloned();
            if let Some(w) = win {
                if Self::window_meta(&w).minimized {
                    self.unminimize_window_for(&w);
                } else {
                    self.focus_window(Some(w.clone()));
                }
                // Move pointer onto the switched monitor/window when crossing outputs so cursor
                // does not stay stranded inside a fullscreen game on the previous monitor.
                let ptr_out = self.output_at_point(self.pointer_location);
                let win_out = self.output_for_window(&w);
                if ptr_out.is_some() && win_out.is_some() && ptr_out != win_out {
                    if let Some(rect) = self
                        .active_space()
                        .element_geometry(&w)
                        .filter(|r| r.size.w > 0 && r.size.h > 0)
                        .or_else(|| {
                            win_out
                                .as_ref()
                                .and_then(|o| self.active_space().output_geometry(o))
                        })
                    {
                        self.pointer_location = (
                            (rect.loc.x + rect.size.w / 2) as f64,
                            (rect.loc.y + rect.size.h / 2) as f64,
                        )
                            .into();
                        self.cursor_dirty = true;
                    }
                }
                if self.pointer_mutex_depth == 0 && !self.is_pointer_grabbed() && !self.ui.is_popup_open() {
                    let under = self.surface_under(self.pointer_location);
                    if let Some((target, origin)) = under {
                        if Self::target_matches_window(&w, &target) {
                            self.pointer_motion(
                                Some((target, origin)),
                                &MotionEvent {
                                    location: self.pointer_location,
                                    serial: SERIAL_COUNTER.next_serial(),
                                    time: 0,
                                },
                            );
                        }
                    }
                }
            }
        }
        self.needs_redraw = true;
    }

    pub fn surface_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(FocusTarget, Point<f64, Logical>)> {
        let target_output = self
            .output_at_point(pos)
            .or_else(|| self.outputs.first().cloned());

        if let Some(ref output) = target_output {
            let out_loc = self
                .active_space()
                .output_geometry(output)
                .map(|g| g.loc)
                .unwrap_or_default();
            let rel_pos = pos - out_loc.to_f64();
            let map = layer_map_for_output(output);
            for kind in [
                smithay::wayland::shell::wlr_layer::Layer::Overlay,
                smithay::wayland::shell::wlr_layer::Layer::Top,
            ] {
                if let Some(layer) = map.layer_under(kind, rel_pos) {
                    let loc = map.layer_geometry(layer).map(|g| g.loc).unwrap_or_default();
                    if let Some((s, p)) =
                        layer.surface_under(rel_pos - loc.to_f64(), WindowSurfaceType::ALL)
                    {
                        return Some((FocusTarget::Wayland(s), (p + loc + out_loc).to_f64()));
                    }
                }
            }
        }

        // Hit-test front-to-back skipping minimized/Show-Desktop hidden windows, honoring popups & CSD offsets.
        let pt = pos.to_i32_round();
        for window in self.active_space().elements().rev() {
            let meta = Self::window_meta(window);
            if meta.minimized || meta.show_desktop_hidden {
                continue;
            }
            if Self::meta_is_minimal_active(&meta, self.config.minimal_view_enabled) {
                let slot = meta.minimal_slot_size;
                drop(meta);
                if let Some(loc) = self.active_space().element_location(window) {
                    let card_rect = Rectangle::new(loc, slot);
                    if card_rect.contains(pt) {
                        return None;
                    }
                }
                continue;
            }
            drop(meta);
            let Some(win_loc) = self.active_space().element_location(window) else {
                continue;
            };
            let render_loc = win_loc - window.geometry().loc;
            let mut bbox = window.bbox_with_popups();
            bbox.loc += render_loc;
            if !bbox.to_f64().contains(pos) {
                continue;
            }
            if let Some((s, p)) =
                window.surface_under(pos - render_loc.to_f64(), WindowSurfaceType::ALL)
            {
                let surface_origin = (p + render_loc).to_f64();
                debug_assert!(
                    (pos.x - surface_origin.x).is_finite()
                        && (pos.y - surface_origin.y).is_finite(),
                    "Surface hit-test coordinates must remain finite"
                );
                let target = if let Some(x11) = window.x11_surface() {
                    FocusTarget::X11(x11.clone())
                } else {
                    FocusTarget::Wayland(s)
                };
                return Some((target, surface_origin));
            }
        }

        if let Some(ref output) = target_output {
            let out_loc = self
                .active_space()
                .output_geometry(output)
                .map(|g| g.loc)
                .unwrap_or_default();
            let rel_pos = pos - out_loc.to_f64();
            let map = layer_map_for_output(output);
            for kind in [
                smithay::wayland::shell::wlr_layer::Layer::Bottom,
                smithay::wayland::shell::wlr_layer::Layer::Background,
            ] {
                if let Some(layer) = map.layer_under(kind, rel_pos) {
                    let loc = map.layer_geometry(layer).map(|g| g.loc).unwrap_or_default();
                    if let Some((s, p)) =
                        layer.surface_under(rel_pos - loc.to_f64(), WindowSurfaceType::ALL)
                    {
                        return Some((FocusTarget::Wayland(s), (p + loc + out_loc).to_f64()));
                    }
                }
            }
        }

        None
    }

    pub fn focused_window(&self) -> Option<Window> {
        let focused = self.keyboard.current_focus()?;
        self.active_space()
            .elements()
            .find(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect
                    && !m.minimized
                    && Self::window_focus_target(w).as_ref() == Some(&focused)
            })
            .cloned()
    }

    pub fn raise_window_layered(&mut self, win: &Window, activate_space: bool) {
        let (win_is_fullscreen, win_is_pinned) = {
            let m = Self::window_meta(win);
            (m.fullscreen, m.always_on_top)
        };
        let mut raised_x11: Vec<X11Surface> = Vec::new();
        self.active_space_mut().raise_element(win, activate_space);
        if let Some(x11) = win.x11_surface() {
            raised_x11.push(x11.clone());
        }
        if !win_is_fullscreen {
            let pinned_below: Vec<Window> = self
                .active_space()
                .elements()
                .filter(|w| {
                    let m = Self::window_meta(w);
                    !m.override_redirect
                        && !m.minimized
                        && !m.fullscreen
                        && m.always_on_top
                        && (!win_is_pinned || *w != win)
                })
                .cloned()
                .collect();
            for pw in pinned_below {
                self.active_space_mut().raise_element(&pw, false);
                if let Some(x11) = pw.x11_surface() {
                    raised_x11.push(x11.clone());
                }
            }
            if win_is_pinned {
                self.active_space_mut().raise_element(win, activate_space);
                if let Some(x11) = win.x11_surface() {
                    raised_x11.push(x11.clone());
                }
            }
        }
        if let Some(parent_xid) = win.x11_surface().map(|x| x.window_id()) {
            let transient_children: Vec<Window> = self
                .active_space()
                .elements()
                .filter(|w| {
                    let m = Self::window_meta(w);
                    !m.minimized
                        && !m.override_redirect
                        && w.x11_surface()
                            .is_some_and(|x| x.is_transient_for() == Some(parent_xid))
                })
                .cloned()
                .collect();
            for cw in transient_children {
                self.active_space_mut().raise_element(&cw, false);
                if let Some(x11) = cw.x11_surface() {
                    raised_x11.push(x11.clone());
                }
            }
        }
        // Keep only override-redirect popups/tooltips above normal windows; do not force unfocused
        // fullscreen windows back on top so Alt+Tab and taskbar switching uncover background apps.
        let top_popups: Vec<Window> = self
            .active_space()
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.minimized && m.override_redirect
            })
            .cloned()
            .collect();
        for pw in top_popups {
            self.active_space_mut().raise_element(&pw, false);
            if let Some(x11) = pw.x11_surface() {
                raised_x11.push(x11.clone());
            }
        }
        if let Some(ref mut xwm) = self.xwm {
            for x11 in raised_x11 {
                let _ = xwm.raise_window(&x11);
            }
        }
    }

    pub fn focus_window(&mut self, window: Option<Window>) {
        self.focus_window_with_raise(window, true);
    }

    pub fn focus_window_with_raise(&mut self, window: Option<Window>, raise: bool) {
        if let Some(ref w) = window {
            if Self::window_meta(w).override_redirect {
                return;
            }
            if Self::window_meta(w).minimized {
                let mut meta = Self::window_meta_mut(w);
                meta.minimized = false;
                meta.show_desktop_hidden = false;
            }
        }

        let prev = self.focused_window();
        if prev.as_ref() == window.as_ref() {
            if let Some(ref win) = window {
                if raise {
                    self.raise_window_layered(win, true);
                    self.wake_window_view(win);
                    self.needs_redraw = true;
                }
                self.sync_focused_pointer_constraint();
                return;
            }
        }

        if let Some(ref old) = prev {
            if let Some(old_surf) = Self::window_wl_surface(old) {
                with_pointer_constraint(&old_surf, &self.pointer, |constraint| {
                    if let Some(c) = constraint {
                        if c.is_active() {
                            c.deactivate();
                        }
                    }
                });
            }
            if old.set_activated(false) {
                if let Some(tl) = old.toplevel() {
                    tl.send_pending_configure();
                }
            }
        }

        let serial = SERIAL_COUNTER.next_serial();
        let keyboard = self.keyboard.clone();
        if let Some(win) = window {
            if raise {
                self.raise_window_layered(&win, true);
                self.wake_window_view(&win);
            }
            if win.set_activated(true) {
                if let Some(tl) = win.toplevel() {
                    tl.send_pending_configure();
                }
            }
            if let Some(target) = Self::window_focus_target(&win) {
                keyboard.set_focus(self, Some(target.clone()), serial);
                if !self.ui.is_popup_open() && !self.is_window_unresponsive(&win) {
                    if let Some(surf) = target.wl_surface() {
                        with_pointer_constraint(&surf, &self.pointer, |constraint| {
                            if let Some(c) = constraint {
                                if !c.is_active() {
                                    c.activate();
                                }
                            }
                        });
                    }
                }
            }
            self.clamp_pointer_to_active_game_bounds();
        } else {
            keyboard.set_focus(self, None, serial);
        }
        self.needs_redraw = true;
    }

    pub fn toggle_always_on_top_for(&mut self, win: &Window) {
        let now_pinned = {
            let mut m = Self::window_meta_mut(win);
            m.always_on_top = !m.always_on_top;
            m.always_on_top
        };
        if now_pinned {
            self.focus_window_with_raise(Some(win.clone()), true);
        } else if let Some(focused) = self.focused_window() {
            self.raise_window_layered(&focused, true);
        }
        self.needs_redraw = true;
    }

    pub fn close_window(&self, window: &Window) {
        Self::window_meta_mut(window)
            .close_requested_at
            .get_or_insert_with(Instant::now);
        if let Some(tl) = window.toplevel() {
            tl.send_close();
        } else if let Some(x11) = window.x11_surface() {
            let _ = x11.close();
        }
    }

    pub fn switch_workspace(&mut self, idx: usize) {
        if idx >= NUM_WORKSPACES || idx == self.active_workspace {
            return;
        }
        self.active_workspace = idx;
        let top = self
            .active_space()
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect && !m.minimized
            })
            .last()
            .cloned();
        self.focus_window(top);
        self.relayout_active_workspace();
        self.wake_workspace_views();
        self.needs_redraw = true;
    }

    /// Closes an extra desktop view created past the configured base desktop count,
    /// cleanly migrating its windows to the previous workspace and compacting trailing views.
    pub fn close_workspace(&mut self, idx: usize) {
        let initial_ws = self.config.effective_initial_visible_workspaces();
        let highest_occupied = (0..NUM_WORKSPACES)
            .rev()
            .find(|&ws| {
                ws == self.active_workspace
                    || self.workspaces[ws]
                        .elements()
                        .any(|w| !Self::window_meta(w).override_redirect)
            })
            .unwrap_or(0);
        let shown_ws = self
            .ui
            .visible_workspace_count
            .max(initial_ws)
            .max(highest_occupied + 1)
            .clamp(1, NUM_WORKSPACES);
        if idx < initial_ws || idx >= shown_ws || shown_ws <= 1 {
            return;
        }
        let dest_ws = idx.saturating_sub(1);

        let closing_wins: Vec<Window> = self.workspaces[idx].elements().cloned().collect();
        for win in closing_wins {
            Self::window_meta_mut(&win).last_configured_rect = None;
            self.workspaces[idx].unmap_elem(&win);
            self.workspaces[dest_ws].map_element(win, (32, 48), false);
        }
        for ws in (idx + 1)..shown_ws {
            let shifted: Vec<Window> = self.workspaces[ws].elements().cloned().collect();
            for win in shifted {
                Self::window_meta_mut(&win).last_configured_rect = None;
                self.workspaces[ws].unmap_elem(&win);
                self.workspaces[ws - 1].map_element(win, (32, 48), false);
            }
        }
        self.ui.visible_workspace_count = (shown_ws - 1).max(initial_ws);
        self.ui.clear_workspace_hover_state();

        if self.active_workspace == idx {
            self.active_workspace = dest_ws;
        } else if self.active_workspace > idx {
            self.active_workspace -= 1;
        }
        for ws in dest_ws..shown_ws {
            self.relayout_workspace(ws);
        }
        let top = self
            .active_space()
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect && !m.minimized
            })
            .last()
            .cloned();
        self.focus_window(top);
        self.wake_workspace_views();
        self.needs_redraw = true;
    }

    pub fn move_focused_to_workspace(&mut self, idx: usize) {
        if idx >= NUM_WORKSPACES || idx == self.active_workspace {
            return;
        }
        let Some(win) = self.focused_window() else {
            return;
        };
        Self::window_meta_mut(&win).last_configured_rect = None;
        self.active_space_mut().unmap_elem(&win);
        self.relayout_active_workspace();

        self.workspaces[idx].map_element(win.clone(), (32, 48), true);
        self.active_workspace = idx;
        self.relayout_active_workspace();
        self.focus_window(Some(win));
        self.needs_redraw = true;
    }

    pub fn cycle_focus(&mut self) {
        let windows: Vec<Window> = self
            .active_space()
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect && !m.minimized
            })
            .cloned()
            .collect();
        if windows.is_empty() {
            return;
        }
        let focused = self.focused_window();
        let next = match focused.and_then(|f| windows.iter().position(|w| w == &f)) {
            Some(pos) => windows[(pos + 1) % windows.len()].clone(),
            None => windows[0].clone(),
        };
        self.focus_window(Some(next));
    }

    pub fn focus_direction(&mut self, dir: Direction) {
        let Some(current) = self.focused_window() else {
            self.cycle_focus();
            return;
        };
        let Some(cur_geo) = self.active_space().element_geometry(&current) else {
            return;
        };
        let cur_cx = cur_geo.loc.x + cur_geo.size.w / 2;
        let cur_cy = cur_geo.loc.y + cur_geo.size.h / 2;

        let mut best: Option<(i64, Window)> = None;
        for win in self.active_space().elements() {
            let m = Self::window_meta(win);
            if win == &current || m.override_redirect || m.minimized {
                continue;
            }
            let Some(geo) = self.active_space().element_geometry(win) else {
                continue;
            };
            let cx = geo.loc.x + geo.size.w / 2;
            let cy = geo.loc.y + geo.size.h / 2;
            let dx = (cx - cur_cx) as i64;
            let dy = (cy - cur_cy) as i64;

            let matches = match dir {
                Direction::Left => dx < 0,
                Direction::Right => dx > 0,
                Direction::Up => dy < 0,
                Direction::Down => dy > 0,
            };
            if !matches {
                continue;
            }
            let dist = dx * dx + dy * dy;
            if best.as_ref().is_none_or(|(b, _)| dist < *b) {
                best = Some((dist, win.clone()));
            }
        }

        if let Some((_, target)) = best {
            self.focus_window(Some(target));
        }
    }

    pub fn swap_window_direction(&mut self, dir: Direction) {
        let Some(current) = self.focused_window() else {
            return;
        };
        let Some(cur_geo) = self.active_space().element_geometry(&current) else {
            return;
        };
        let cur_cx = cur_geo.loc.x + cur_geo.size.w / 2;
        let cur_cy = cur_geo.loc.y + cur_geo.size.h / 2;

        let mut best: Option<(i64, Window)> = None;
        for win in self.active_space().elements() {
            let m = Self::window_meta(win);
            if win == &current || m.override_redirect || m.minimized {
                continue;
            }
            let Some(geo) = self.active_space().element_geometry(win) else {
                continue;
            };
            let cx = geo.loc.x + geo.size.w / 2;
            let cy = geo.loc.y + geo.size.h / 2;
            let dx = (cx - cur_cx) as i64;
            let dy = (cy - cur_cy) as i64;
            let matches = match dir {
                Direction::Left => dx < 0,
                Direction::Right => dx > 0,
                Direction::Up => dy < 0,
                Direction::Down => dy > 0,
            };
            if matches {
                let dist = dx * dx + dy * dy;
                if best.as_ref().is_none_or(|(b, _)| dist < *b) {
                    best = Some((dist, win.clone()));
                }
            }
        }

        if let Some((_, other)) = best {
            self.swap_windows_order(&current, &other);
            self.focus_window(Some(current));
            self.needs_redraw = true;
        }
    }

    pub fn swap_windows_order(&mut self, win_a: &Window, win_b: &Window) {
        if win_a == win_b {
            return;
        }
        // First normalize deterministic order_hint across active workspace windows
        let ordered = self.active_ws_ordered_windows();
        for (idx, w) in ordered.iter().enumerate() {
            Self::window_meta_mut(w).order_hint = Some(idx);
        }
        let (hint_a, seq_a) = {
            let m = Self::window_meta(win_a);
            (m.order_hint, m.taskbar_order)
        };
        let (hint_b, seq_b) = {
            let m = Self::window_meta(win_b);
            (m.order_hint, m.taskbar_order)
        };
        {
            let mut ma = Self::window_meta_mut(win_a);
            ma.order_hint = hint_b;
            ma.taskbar_order = seq_b;
            ma.floating = false;
            ma.maximized = false;
            ma.snapped = None;
            ma.last_configured_rect = None;
        }
        {
            let mut mb = Self::window_meta_mut(win_b);
            mb.order_hint = hint_a;
            mb.taskbar_order = seq_a;
            mb.last_configured_rect = None;
        }
        let loc_a = self.active_space().element_location(win_a).unwrap_or_default();
        let loc_b = self.active_space().element_location(win_b).unwrap_or_default();
        self.active_space_mut().map_element(win_a.clone(), loc_b, false);
        self.active_space_mut().map_element(win_b.clone(), loc_a, false);
        self.relayout_active_workspace();
        self.needs_redraw = true;
    }

    pub fn tiled_swap_target_at(
        &self,
        pos: Point<f64, Logical>,
        dragged_win: &Window,
    ) -> Option<(Window, Rectangle<i32, Logical>)> {
        self.tiled_swap_target_for_backup(&self.active_move_backup, pos, dragged_win)
    }

    pub fn tiled_swap_target_for_backup(
        &self,
        backup: &Option<MoveGrabBackup>,
        pos: Point<f64, Logical>,
        dragged_win: &Window,
    ) -> Option<(Window, Rectangle<i32, Logical>)> {
        if !self.config.auto_tile || self.config.layout_mode == LayoutMode::Floating {
            return None;
        }
        let was_tiled = backup
            .as_ref()
            .is_some_and(|b| !b.was_floating && !b.was_maximized && !b.was_fullscreen && b.was_snapped.is_none());
        if !was_tiled {
            return None;
        }
        let pt = pos.to_i32_round();
        for win in self.active_space().elements().rev() {
            if win == dragged_win {
                continue;
            }
            let meta = Self::window_meta(win);
            if meta.minimized
                || meta.show_desktop_hidden
                || meta.override_redirect
                || meta.floating
                || meta.fullscreen
                || meta.maximized
                || meta.snapped.is_some()
            {
                continue;
            }
            drop(meta);
            let Some(rect) = self.window_effective_rect_in_ws(self.active_workspace, win) else {
                continue;
            };
            if rect.contains(pt) {
                return Some((win.clone(), rect));
            }
        }
        None
    }

    pub fn move_window_to_workspace(&mut self, win: &Window, target_ws: usize) {
        if target_ws >= NUM_WORKSPACES || target_ws == self.active_workspace {
            return;
        }
        Self::window_meta_mut(win).last_configured_rect = None;
        self.active_space_mut().unmap_elem(win);
        self.relayout_active_workspace();

        let usable = self.usable_workspace_rect();
        self.workspaces[target_ws]
            .map_element(win.clone(), (usable.loc.x + 32, usable.loc.y + 48), true);
        self.relayout_workspace(target_ws);
        let next = self
            .active_space()
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect && !m.minimized
            })
            .last()
            .cloned();
        self.focus_window(next);
        self.needs_redraw = true;
    }

    pub fn cancel_active_move_grab(&mut self) -> bool {
        let Some(backup) = self.active_move_backup.take() else {
            return false;
        };
        self.snap_previews.clear();
        let serial = SERIAL_COUNTER.next_serial();
        self.active_wm_grab = false;
        self.pointer_unset_grab(serial, 0);
        if self.active_space().elements().any(|w| w == &backup.window) {
            {
                let mut meta = Self::window_meta_mut(&backup.window);
                meta.floating = backup.was_floating;
                meta.maximized = backup.was_maximized;
                meta.fullscreen = backup.was_fullscreen;
                meta.snapped = backup.was_snapped;
                meta.last_configured_rect = None;
            }
            if let Some(tl) = backup.window.toplevel() {
                tl.with_pending_state(|s| {
                    if backup.was_maximized {
                        s.states.set(xdg_toplevel::State::Maximized);
                    } else {
                        s.states.unset(xdg_toplevel::State::Maximized);
                    }
                    if backup.was_fullscreen {
                        s.states.set(xdg_toplevel::State::Fullscreen);
                    } else {
                        s.states.unset(xdg_toplevel::State::Fullscreen);
                    }
                });
            }
            self.apply_window_bounds_force(
                &backup.window,
                (backup.initial_rect.loc.x, backup.initial_rect.loc.y),
                (backup.initial_rect.size.w, backup.initial_rect.size.h),
            );
            self.relayout_active_workspace();
            self.focus_window(Some(backup.window));
        }
        self.needs_redraw = true;
        true
    }

    fn fallback_restore_rect_for(&self, win: &Window) -> Rectangle<i32, Logical> {
        fallback_rect_for_usable(self.usable_rect_for_window(win))
    }

    /// Takes any saved restore_rect cleanly before computing fallback bounds (avoids holding RefMut across window_meta reads).
    fn take_clamped_restore_or_fallback(
        &self,
        win: &Window,
        usable: Rectangle<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        let saved = { Self::window_meta_mut(win).restore_rect.take() };
        saved
            .map(|r| clamp_rect_to_bounds(r, usable))
            .unwrap_or_else(|| self.fallback_restore_rect_for(win))
    }

    fn capture_restore_rect_if_needed(&self, win: &Window) {
        let already_expanded_or_saved = {
            let meta = Self::window_meta(win);
            meta.restore_rect.is_some()
                && (meta.maximized || meta.fullscreen || meta.snapped.is_some())
        };
        if already_expanded_or_saved {
            return;
        }
        let usable = self.usable_rect_for_window(win);
        let out_geo = self
            .output_for_window(win)
            .and_then(|o| self.active_space().output_geometry(&o))
            .unwrap_or(usable);
        let loc = self
            .active_space()
            .element_location(win)
            .unwrap_or((usable.loc.x + 32, usable.loc.y + 32).into());
        let size = win.geometry().size;
        if size.w >= 120 && size.h >= 100 {
            // Preserve pre-fullscreen geometry unless the window is already full-output fullscreen.
            if size.w < out_geo.size.w || size.h < out_geo.size.h {
                let clamped = clamp_rect_to_bounds(Rectangle::new(loc, size), usable);
                Self::window_meta_mut(win).restore_rect = Some(clamped);
            }
        }
    }

    pub fn maximize_window_for(&mut self, win: &Window) {
        crate::grabs::clear_resize_state(win);
        self.capture_restore_rect_if_needed(win);
        {
            let mut meta = Self::window_meta_mut(win);
            Self::clear_minimal_view_state(&mut meta);
            meta.minimized = false;
            meta.show_desktop_hidden = false;
            meta.fullscreen = false;
            meta.maximized = true;
            meta.snapped = Some(SnapZone::Maximize);
            meta.last_configured_rect = None;
        }
        if let Some(tl) = win.toplevel() {
            tl.with_pending_state(|s| {
                s.states.set(xdg_toplevel::State::Maximized);
                s.states.unset(xdg_toplevel::State::Fullscreen);
            });
        }
        if let Some(x11) = win.x11_surface() {
            let _ = x11.set_fullscreen(false);
            let _ = x11.set_maximized(true);
        }
        let usable = self.usable_rect_for_window(win);
        let gap = if self.config.layout_mode == LayoutMode::Floating || Self::window_meta(win).floating {
            0
        } else {
            self.config.gap_px.clamp(0, 32)
        };
        let rect = rect_for_snap_zone(SnapZone::Maximize, usable, gap);
        self.apply_window_bounds_force(win, (rect.loc.x, rect.loc.y), (rect.size.w, rect.size.h));
        self.focus_window(Some(win.clone()));
    }

    pub fn unmaximize_window_for(&mut self, win: &Window) {
        let is_tiled = {
            let mut meta = Self::window_meta_mut(win);
            Self::clear_minimal_view_state(&mut meta);
            meta.maximized = false;
            meta.fullscreen = false;
            meta.snapped = None;
            meta.last_configured_rect = None;
            meta.restore_clamp_commits = 4;
            !meta.floating && self.config.auto_tile && self.config.layout_mode != LayoutMode::Floating
        };
        if let Some(tl) = win.toplevel() {
            tl.with_pending_state(|s| {
                s.states.unset(xdg_toplevel::State::Maximized);
                s.states.unset(xdg_toplevel::State::Fullscreen);
            });
        }
        if let Some(x11) = win.x11_surface() {
            let _ = x11.set_maximized(false);
            let _ = x11.set_fullscreen(false);
        }

        if is_tiled {
            self.relayout_active_workspace();
            if Self::window_meta(win).last_configured_rect.is_none() {
                if let Some(tl) = win.toplevel() {
                    tl.send_pending_configure();
                }
            }
        } else {
            let usable = self.usable_rect_for_window(win);
            let rect = self.take_clamped_restore_or_fallback(win, usable);
            self.apply_window_bounds_force(
                win,
                (rect.loc.x, rect.loc.y),
                (rect.size.w, rect.size.h),
            );
        }
        self.focus_window(Some(win.clone()));
        self.needs_redraw = true;
    }

    pub fn toggle_maximize_for(&mut self, win: &Window) {
        let m = Self::window_meta(win);
        let is_expanded = m.maximized || m.fullscreen;
        drop(m);
        if is_expanded {
            self.unmaximize_window_for(win);
        } else {
            self.maximize_window_for(win);
        }
    }

    pub fn minimize_window_for(&mut self, win: &Window) {
        {
            let mut meta = Self::window_meta_mut(win);
            meta.minimized = true;
            meta.show_desktop_hidden = false;
        }
        let next = self
            .active_space()
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect && !m.minimized && *w != win
            })
            .last()
            .cloned();
        self.focus_window(next);
        self.relayout_active_workspace();
        self.wake_workspace_views();
        self.needs_redraw = true;
    }

    pub fn unminimize_window_for(&mut self, win: &Window) {
        {
            let mut meta = Self::window_meta_mut(win);
            meta.minimized = false;
            meta.show_desktop_hidden = false;
            meta.last_configured_rect = None;
        }
        if !self.is_dialog_or_utility_window(win) {
            let target_out = self.output_for_window(win);
            self.promote_full_sized_windows_for_multitasking(target_out);
        }
        self.relayout_active_workspace();
        self.focus_window(Some(win.clone()));
        self.wake_window_view(win);
        self.needs_redraw = true;
    }

    pub fn shrink_or_minimize_for(&mut self, win: &Window) {
        let (fs, max, snapped) = {
            let m = Self::window_meta(win);
            (m.fullscreen, m.maximized, m.snapped)
        };
        if fs {
            self.set_fullscreen_for(win, false);
        } else if max || snapped.is_some() {
            self.unmaximize_window_for(win);
        } else {
            self.minimize_window_for(win);
        }
    }

    pub fn expand_or_maximize_for(&mut self, win: &Window) {
        let fs = Self::window_meta(win).fullscreen;
        if fs {
            return;
        }
        self.maximize_window_for(win);
    }

    pub fn apply_snap_zone_for(
        &mut self,
        win: &Window,
        zone: SnapZone,
        snap_rect: Rectangle<i32, Logical>,
    ) {
        crate::grabs::clear_resize_state(win);
        if zone == SnapZone::Maximize {
            self.maximize_window_for(win);
            return;
        }
        self.capture_restore_rect_if_needed(win);
        {
            let mut meta = Self::window_meta_mut(win);
            Self::clear_minimal_view_state(&mut meta);
            meta.floating = true;
            meta.fullscreen = false;
            meta.maximized = false;
            meta.minimized = false;
            meta.snapped = Some(zone);
            meta.last_configured_rect = None;
            meta.restore_clamp_commits = 0;
            meta.unfullscreen_hold_until = None;
        }
        if let Some(tl) = win.toplevel() {
            tl.with_pending_state(|s| {
                s.states.unset(xdg_toplevel::State::Maximized);
                s.states.unset(xdg_toplevel::State::Fullscreen);
            });
        }
        if let Some(x11) = win.x11_surface() {
            let _ = x11.set_maximized(false);
            let _ = x11.set_fullscreen(false);
        }
        self.apply_window_bounds_force(
            win,
            (snap_rect.loc.x, snap_rect.loc.y),
            (snap_rect.size.w, snap_rect.size.h),
        );
        self.adapt_maximized_companions_on_snap(win, zone, snap_rect);
        self.focus_window(Some(win.clone()));
    }

    pub fn is_window_playing_video(&self, win: &Window) -> bool {
        let meta = Self::window_meta(win);
        if meta.override_redirect || meta.minimized {
            return false;
        }
        if meta.detected_video_fps > 0
            && !self.is_terminal_window(win)
            && meta
                .last_video_commit_at
                .is_some_and(|t| t.elapsed() < Duration::from_secs(7))
        {
            return true;
        }
        drop(meta);
        let Some(player) = self.sys_snap.playing_media_player() else {
            return false;
        };
        let app_low = Self::window_app_id(win).to_ascii_lowercase();
        let title_low = Self::window_title(win).to_ascii_lowercase();
        let id_low = player.identity.trim().to_ascii_lowercase();
        let bus_short = player
            .bus_name
            .strip_prefix("org.mpris.MediaPlayer2.")
            .unwrap_or(&player.bus_name)
            .split('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let player_title_low = player.title.trim().to_ascii_lowercase();

        const AUDIO_ONLY_PLAYERS: &[&str] = &[
            "spotify", "rhythmbox", "clementine", "strawberry", "elisa",
            "amberol", "lollypop", "audacious", "deadbeef", "cmus",
        ];
        if AUDIO_ONLY_PLAYERS
            .iter()
            .any(|p| app_low.contains(p) || id_low.contains(p) || bus_short.contains(p))
        {
            return false;
        }

        let family_match = (app_low.contains("zen")
            && (id_low.contains("zen") || id_low.contains("firefox") || bus_short.contains("firefox") || bus_short.contains("zen")))
            || (app_low.contains("firefox")
                && (id_low.contains("firefox") || id_low.contains("zen") || bus_short.contains("firefox")))
            || ((app_low.contains("chrom") || app_low.contains("brave") || app_low.contains("vivaldi"))
                && (id_low.contains("chrom") || id_low.contains("brave") || id_low.contains("vivaldi") || bus_short.contains("chrom")));

        let matches_app = family_match
            || (!id_low.is_empty()
                && (app_low.contains(&id_low)
                    || id_low.contains(&app_low) && app_low.len() >= 3
                    || title_low.contains(&id_low)))
            || (!bus_short.is_empty()
                && (app_low.contains(&bus_short) || title_low.contains(&bus_short)));
        let matches_title = player_title_low.len() >= 3 && title_low.contains(&player_title_low);
        if !matches_app && !matches_title {
            return false;
        }

        const DEDICATED_VIDEO_PLAYERS: &[&str] = &[
            "mpv", "vlc", "celluloid", "haruna", "totem", "clapper",
            "showtime", "kodi", "smplayer", "stremio", "dragon",
        ];
        if DEDICATED_VIDEO_PLAYERS
            .iter()
            .any(|v| app_low.contains(v) || id_low.contains(v) || bus_short.contains(v))
        {
            return true;
        }

        const VIDEO_SITE_HINTS: &[&str] = &[
            "youtube", "twitch", "netflix", "vimeo", "plex", "jellyfin",
            "emby", "disney+", "crunchyroll", "prime video", "primevideo",
            "dailymotion", "bilibili", "kick", "rumble", "odysee", " - watch",
            "apple tv", "nebula", "floatplane", "peertube", "hianime",
        ];
        matches_title || VIDEO_SITE_HINTS.iter().any(|h| title_low.contains(h))
    }

    fn window_rect_for_multitasking(
        &self,
        win: &Window,
        usable: Rectangle<i32, Logical>,
    ) -> Rectangle<i32, Logical> {
        let m = Self::window_meta(win);
        m.last_configured_rect.unwrap_or_else(|| {
            let loc = self.active_space().element_location(win).unwrap_or(usable.loc);
            Rectangle::new(loc, win.geometry().size)
        })
    }

    fn full_sized_companions_for_snap(
        &self,
        primary: &Window,
        usable: Rectangle<i32, Logical>,
        target_out: &Output,
    ) -> Vec<Window> {
        self.active_space()
            .elements()
            .filter(|w| {
                if *w == primary {
                    return false;
                }
                let m = Self::window_meta(w);
                if m.override_redirect
                    || m.minimized
                    || m.fullscreen
                    || m.pending_initial_placement
                    || self.is_dialog_or_utility_window(w)
                {
                    return false;
                }
                if self.output_for_window(w).as_ref() != Some(target_out) {
                    return false;
                }
                let rect = m.last_configured_rect.unwrap_or_else(|| {
                    let loc = self.active_space().element_location(w).unwrap_or(usable.loc);
                    Rectangle::new(loc, w.geometry().size)
                });
                is_window_full_sized_for_multitasking(rect, usable, m.maximized, m.snapped)
            })
            .cloned()
            .collect()
    }

    fn companion_quarter_for_half_and_target(
        existing_snap: SnapZone,
        target_zone: SnapZone,
    ) -> Option<SnapZone> {
        match (existing_snap, target_zone) {
            (SnapZone::RightHalf, SnapZone::TopRight) => Some(SnapZone::BottomRight),
            (SnapZone::RightHalf, SnapZone::BottomRight) => Some(SnapZone::TopRight),
            (SnapZone::LeftHalf, SnapZone::TopLeft) => Some(SnapZone::BottomLeft),
            (SnapZone::LeftHalf, SnapZone::BottomLeft) => Some(SnapZone::TopLeft),
            (SnapZone::TopHalf, SnapZone::TopLeft) => Some(SnapZone::TopRight),
            (SnapZone::TopHalf, SnapZone::TopRight) => Some(SnapZone::TopLeft),
            (SnapZone::BottomHalf, SnapZone::BottomLeft) => Some(SnapZone::BottomRight),
            (SnapZone::BottomHalf, SnapZone::BottomRight) => Some(SnapZone::BottomLeft),
            _ => None,
        }
    }

    fn multitasking_companions_for_snap(
        &self,
        primary: &Window,
        zone: SnapZone,
        usable: Rectangle<i32, Logical>,
        target_out: &Output,
    ) -> Vec<Window> {
        let full = self.full_sized_companions_for_snap(primary, usable, target_out);
        if !full.is_empty() || zone == SnapZone::Maximize {
            return full;
        }
        let gap = self.config.gap_px.clamp(0, 32);
        let (min_w, min_h) = self.config.effective_min_window_size();
        let target_rect = rect_for_snap_zone_with_min(zone, usable, gap, min_w, min_h);
        let target_area = (target_rect.size.w.max(1) as i64) * (target_rect.size.h.max(1) as i64);

        let others: Vec<(Window, Option<SnapZone>, Rectangle<i32, Logical>)> = self
            .active_space()
            .elements()
            .filter(|w| {
                if *w == primary {
                    return false;
                }
                let m = Self::window_meta(w);
                !m.override_redirect
                    && !m.minimized
                    && !m.show_desktop_hidden
                    && !m.fullscreen
                    && !m.pending_initial_placement
                    && !self.is_dialog_or_utility_window(w)
                    && self.output_for_window(w).as_ref() == Some(target_out)
            })
            .map(|w| {
                let snap = Self::window_meta(w).snapped;
                let rect = self.window_rect_for_multitasking(w, usable);
                (w.clone(), snap, rect)
            })
            .collect();

        if let Some((comp, _, _)) = others.iter().find(|(_, snap, _)| {
            snap.is_some_and(|s| Self::companion_quarter_for_half_and_target(s, zone).is_some())
        }) {
            return vec![comp.clone()];
        }

        if let Some(comp_zone) = crate::grabs::complementary_snap_zone(zone) {
            if others.len() == 1 {
                let (ref comp, comp_snap, comp_rect) = others[0];
                let overlap = rect_overlap_area(target_rect, comp_rect);
                let heavy_overlap = overlap * 100 >= target_area * 42;
                let video_half_pair = comp_snap == Some(comp_zone)
                    && (self.is_window_playing_video(primary) != self.is_window_playing_video(comp));
                if heavy_overlap || video_half_pair {
                    return vec![comp.clone()];
                }
            } else if let Some((comp, _, _)) = others.iter().find(|(_, comp_snap, comp_rect)| {
                comp_snap.is_none() && rect_overlap_area(target_rect, *comp_rect) * 100 >= target_area * 55
            }) {
                return vec![comp.clone()];
            }
        }
        Vec::new()
    }

    pub fn first_full_sized_companion_for(
        &self,
        primary: &Window,
        usable: Rectangle<i32, Logical>,
    ) -> Option<Window> {
        let out = self.output_for_window(primary)?;
        self.full_sized_companions_for_snap(primary, usable, &out)
            .into_iter()
            .next()
    }

    pub fn has_other_visible_windows_on_output(&self, win: &Window) -> bool {
        let Some(out) = self.output_for_window(win) else {
            return false;
        };
        self.active_space().elements().any(|w| {
            if w == win {
                return false;
            }
            let m = Self::window_meta(w);
            !m.override_redirect
                && !m.minimized
                && !m.show_desktop_hidden
                && self.output_for_window(w).as_ref() == Some(&out)
        })
    }

    fn compute_split_pair_rects(
        &self,
        primary: &Window,
        companion: Option<&Window>,
        zone: SnapZone,
        usable: Rectangle<i32, Logical>,
    ) -> (Rectangle<i32, Logical>, Option<(SnapZone, Rectangle<i32, Logical>)>) {
        let gap = self.config.gap_px.clamp(0, 32);
        let (min_w, min_h) = self.config.effective_min_window_size();
        let mut primary_rect = rect_for_snap_zone_with_min(zone, usable, gap, min_w, min_h);
        let Some(comp_win) = companion else {
            return (primary_rect, None);
        };
        let comp_meta_snap = Self::window_meta(comp_win).snapped;
        if let Some(existing_snap) = comp_meta_snap {
            if let Some(comp_quarter) = Self::companion_quarter_for_half_and_target(existing_snap, zone) {
                let comp_rect =
                    rect_for_snap_zone_with_min(comp_quarter, usable, gap, min_w, min_h);
                return (primary_rect, Some((comp_quarter, comp_rect)));
            }
        }
        let Some((comp_zone, mut comp_rect)) =
            complementary_rect_for_snap(zone, primary_rect, usable, gap, min_w, min_h)
        else {
            return (primary_rect, None);
        };

        let p_video = self.is_window_playing_video(primary);
        let c_video = self.is_window_playing_video(comp_win);
        if p_video != c_video {
            let ux = usable.loc.x + gap;
            let uy = usable.loc.y + gap;
            let uw = (usable.size.w - gap * 2).max(160);
            let uh = (usable.size.h - gap * 2).max(160);
            let ew_min = clamp_split_pair_min_dim(min_w, uw);
            let eh_min = clamp_split_pair_min_dim(min_h, uh);
            match (zone, comp_zone) {
                (SnapZone::LeftHalf, SnapZone::RightHalf)
                | (SnapZone::RightHalf, SnapZone::LeftHalf) => {
                    let avail = (uw - gap).max(ew_min * 2);
                    let major = ((avail as f32) * 0.64).round() as i32;
                    let minor = (avail - major).max(ew_min);
                    let major = (avail - minor).max(ew_min);
                    let (left_w, right_w) = if (zone == SnapZone::LeftHalf) == p_video {
                        (major, minor)
                    } else {
                        (minor, major)
                    };
                    if zone == SnapZone::LeftHalf {
                        primary_rect = Rectangle::new((ux, uy).into(), (left_w, uh).into());
                        comp_rect = Rectangle::new((ux + left_w + gap, uy).into(), (right_w, uh).into());
                    } else {
                        comp_rect = Rectangle::new((ux, uy).into(), (left_w, uh).into());
                        primary_rect = Rectangle::new((ux + left_w + gap, uy).into(), (right_w, uh).into());
                    }
                }
                (SnapZone::TopHalf, SnapZone::BottomHalf)
                | (SnapZone::BottomHalf, SnapZone::TopHalf) => {
                    let avail = (uh - gap).max(eh_min * 2);
                    let major = ((avail as f32) * 0.64).round() as i32;
                    let minor = (avail - major).max(eh_min);
                    let major = (avail - minor).max(eh_min);
                    let (top_h, bot_h) = if (zone == SnapZone::TopHalf) == p_video {
                        (major, minor)
                    } else {
                        (minor, major)
                    };
                    if zone == SnapZone::TopHalf {
                        primary_rect = Rectangle::new((ux, uy).into(), (uw, top_h).into());
                        comp_rect = Rectangle::new((ux, uy + top_h + gap).into(), (uw, bot_h).into());
                    } else {
                        comp_rect = Rectangle::new((ux, uy).into(), (uw, top_h).into());
                        primary_rect = Rectangle::new((ux, uy + top_h + gap).into(), (uw, bot_h).into());
                    }
                }
                _ => {}
            }
        }
        (primary_rect, Some((comp_zone, comp_rect)))
    }

    pub fn snap_preview_boxes_for_move(
        &self,
        win: &Window,
        edge_zone: Option<SnapZone>,
        usable: Rectangle<i32, Logical>,
        swap_target: Option<(Window, Rectangle<i32, Logical>)>,
    ) -> Vec<SnapPreviewBox> {
        let mut boxes = Vec::new();
        if let Some(zone) = edge_zone {
            let target_out = self.output_at_point((
                (usable.loc.x + usable.size.w / 2) as f64,
                (usable.loc.y + usable.size.h / 2) as f64,
            ).into());
            let companion = target_out.as_ref().and_then(|out| {
                self.multitasking_companions_for_snap(win, zone, usable, out)
                    .into_iter()
                    .next()
            });
            let (primary_rect, comp_pair) =
                self.compute_split_pair_rects(win, companion.as_ref(), zone, usable);
            boxes.push(SnapPreviewBox {
                rect: primary_rect,
                role: SnapPreviewRole::Primary,
            });
            if let Some((_, comp_rect)) = comp_pair {
                boxes.push(SnapPreviewBox {
                    rect: comp_rect,
                    role: SnapPreviewRole::Companion,
                });
            }
            return boxes;
        }
        if let Some((_, target_rect)) = swap_target {
            boxes.push(SnapPreviewBox {
                rect: target_rect,
                role: SnapPreviewRole::Primary,
            });
            if let Some(ref b) = self.active_move_backup {
                if b.initial_rect != target_rect {
                    boxes.push(SnapPreviewBox {
                        rect: b.initial_rect,
                        role: SnapPreviewRole::Companion,
                    });
                }
            }
        }
        boxes
    }

    /// Detects a snapped/adjacent split partner window whose boundary tracks with `win` during resize.
    pub fn find_split_resize_companion(
        &self,
        win: &Window,
        edges: crate::grabs::ResizeEdge,
        usable: Rectangle<i32, Logical>,
    ) -> Option<(Window, SnapZone, SnapZone)> {
        let meta = Self::window_meta(win);
        let my_snap = meta.snapped;
        let my_rect = meta.last_configured_rect.unwrap_or_else(|| {
            let loc = self.active_space().element_location(win).unwrap_or(usable.loc);
            Rectangle::new(loc, win.geometry().size)
        });
        drop(meta);
        let out = self.output_for_window(win)?;
        let tol = self.config.gap_px.clamp(0, 32) + 28;
        let overlap_1d = |a0: i32, a1: i32, b0: i32, b1: i32| (a1.min(b1) - a0.max(b0)).max(0);

        for other in self.active_space().elements().rev() {
            if other == win {
                continue;
            }
            let om = Self::window_meta(other);
            if om.override_redirect || om.minimized || om.fullscreen {
                continue;
            }
            if self.output_for_window(other).as_ref() != Some(&out) {
                continue;
            }
            let o_rect = om.last_configured_rect.unwrap_or_else(|| {
                let loc = self.active_space().element_location(other).unwrap_or(usable.loc);
                Rectangle::new(loc, other.geometry().size)
            });
            let o_snap = om.snapped;
            drop(om);

            let v_ov = overlap_1d(
                my_rect.loc.y,
                my_rect.loc.y + my_rect.size.h,
                o_rect.loc.y,
                o_rect.loc.y + o_rect.size.h,
            );
            let h_ov = overlap_1d(
                my_rect.loc.x,
                my_rect.loc.x + my_rect.size.w,
                o_rect.loc.x,
                o_rect.loc.x + o_rect.size.w,
            );

            let my_left_side = matches!(
                my_snap,
                Some(SnapZone::LeftHalf | SnapZone::TopLeft | SnapZone::BottomLeft)
            );
            let my_right_side = matches!(
                my_snap,
                Some(SnapZone::RightHalf | SnapZone::TopRight | SnapZone::BottomRight)
            );
            let my_top_side = matches!(
                my_snap,
                Some(SnapZone::TopHalf | SnapZone::TopLeft | SnapZone::TopRight)
            );
            let my_bottom_side = matches!(
                my_snap,
                Some(SnapZone::BottomHalf | SnapZone::BottomLeft | SnapZone::BottomRight)
            );

            if edges.intersects(crate::grabs::ResizeEdge::RIGHT)
                && v_ov >= 48
                && (my_left_side || my_rect.loc.x <= usable.loc.x + tol)
                && (o_rect.loc.x - (my_rect.loc.x + my_rect.size.w)).abs() <= tol
                && o_rect.loc.x >= my_rect.loc.x
            {
                let my_z = my_snap.unwrap_or(SnapZone::LeftHalf);
                let o_z = o_snap.unwrap_or(SnapZone::RightHalf);
                return Some((other.clone(), my_z, o_z));
            }
            if edges.intersects(crate::grabs::ResizeEdge::LEFT)
                && v_ov >= 48
                && (my_right_side
                    || (my_rect.loc.x + my_rect.size.w - (usable.loc.x + usable.size.w)).abs() <= tol)
                && (my_rect.loc.x - (o_rect.loc.x + o_rect.size.w)).abs() <= tol
                && o_rect.loc.x <= my_rect.loc.x
            {
                let my_z = my_snap.unwrap_or(SnapZone::RightHalf);
                let o_z = o_snap.unwrap_or(SnapZone::LeftHalf);
                return Some((other.clone(), my_z, o_z));
            }
            if edges.intersects(crate::grabs::ResizeEdge::BOTTOM)
                && h_ov >= 48
                && (my_top_side || my_rect.loc.y <= usable.loc.y + tol)
                && (o_rect.loc.y - (my_rect.loc.y + my_rect.size.h)).abs() <= tol
                && o_rect.loc.y >= my_rect.loc.y
            {
                let my_z = my_snap.unwrap_or(SnapZone::TopHalf);
                let o_z = o_snap.unwrap_or(SnapZone::BottomHalf);
                return Some((other.clone(), my_z, o_z));
            }
            if edges.intersects(crate::grabs::ResizeEdge::TOP)
                && h_ov >= 48
                && (my_bottom_side
                    || (my_rect.loc.y + my_rect.size.h - (usable.loc.y + usable.size.h)).abs() <= tol)
                && (my_rect.loc.y - (o_rect.loc.y + o_rect.size.h)).abs() <= tol
                && o_rect.loc.y <= my_rect.loc.y
            {
                let my_z = my_snap.unwrap_or(SnapZone::BottomHalf);
                let o_z = o_snap.unwrap_or(SnapZone::TopHalf);
                return Some((other.clone(), my_z, o_z));
            }
        }
        None
    }

    /// Places a newly mapped window into the best unoccupied multitasking slot when the workspace
    /// already holds snapped or floating windows (and balances video windows to stay largest).
    pub fn smart_place_new_window(&mut self, win: &Window) {
        let skip = {
            let m = Self::window_meta(win);
            m.override_redirect || m.fullscreen || m.maximized || m.snapped.is_some()
        };
        if skip || self.is_game_window(win) || self.is_dialog_or_utility_window(win) {
            return;
        }
        let Some(target_out) = self.output_for_window(win) else {
            return;
        };
        let usable = self.usable_rect_for_output(&target_out);
        let gap = self.config.gap_px.clamp(0, 32);
        let (min_w, min_h) = self.config.effective_min_window_size();

        let existing: Vec<(Window, Rectangle<i32, Logical>, bool, bool)> = self
            .active_space()
            .elements()
            .filter(|w| {
                if *w == win {
                    return false;
                }
                let m = Self::window_meta(w);
                !m.override_redirect
                    && !m.minimized
                    && !m.show_desktop_hidden
                    && !m.fullscreen
                    && !m.pending_initial_placement
                    && !self.is_dialog_or_utility_window(w)
                    && self.output_for_window(w).as_ref() == Some(&target_out)
            })
            .map(|w| {
                let m = Self::window_meta(w);
                let rect = m.last_configured_rect.unwrap_or_else(|| {
                    let loc = self.active_space().element_location(w).unwrap_or(usable.loc);
                    Rectangle::new(loc, w.geometry().size)
                });
                let snapped_or_float = m.snapped.is_some() || m.floating;
                let is_full = is_window_full_sized_for_multitasking(rect, usable, m.maximized, m.snapped);
                (w.clone(), rect, snapped_or_float, is_full)
            })
            .collect();

        if existing.is_empty() {
            return;
        }
        let has_snapped = existing
            .iter()
            .any(|(w, _, _, _)| Self::window_meta(w).snapped.is_some());
        let has_snapped_or_float = existing.iter().any(|(_, _, sf, _)| *sf);
        let tiled_mode_active =
            self.config.auto_tile && self.config.layout_mode != LayoutMode::Floating;
        if tiled_mode_active && !has_snapped_or_float {
            // Standard tiled layout + video priority in `relayout_workspace` handles placement.
            return;
        }
        // In floating mode with no existing split layout yet, avoid unsolicited auto-resizing;
        // `maybe_suggest_multitasking` offers a live preview banner after the first committed frame.
        if !tiled_mode_active && !has_snapped {
            return;
        }

        let usable_area = (usable.size.w.max(1) as i64) * (usable.size.h.max(1) as i64);
        let occupied: Vec<Rectangle<i32, Logical>> = existing
            .iter()
            .filter(|(_, r, _, is_full)| {
                if *is_full {
                    return false;
                }
                if existing.len() == 1 {
                    let r_area = (r.size.w.max(0) as i64) * (r.size.h.max(0) as i64);
                    if !tiled_mode_active && r.size.w >= 360 && r.size.h >= 260 && r_area * 100 >= usable_area * 42 {
                        return false;
                    }
                }
                true
            })
            .map(|(_, r, _, _)| *r)
            .collect();
        let candidates = [
            SnapZone::RightHalf,
            SnapZone::LeftHalf,
            SnapZone::BottomRight,
            SnapZone::TopRight,
            SnapZone::BottomLeft,
            SnapZone::TopLeft,
            SnapZone::BottomHalf,
            SnapZone::TopHalf,
        ];
        let mut best_zone = SnapZone::RightHalf;
        let mut best_overlap = i64::MAX;
        for &z in &candidates {
            let cand = rect_for_snap_zone_with_min(z, usable, gap, min_w, min_h);
            let overlap: i64 = occupied
                .iter()
                .map(|r| rect_overlap_area(cand, *r))
                .sum();
            if overlap == 0 {
                best_zone = z;
                best_overlap = 0;
                break;
            }
            if overlap < best_overlap {
                best_overlap = overlap;
                best_zone = z;
            }
        }
        if best_overlap > 0 && tiled_mode_active {
            return;
        }
        if !tiled_mode_active && occupied.is_empty() && existing.len() == 1 && !self.is_window_playing_video(win) {
            if self.is_window_playing_video(&existing[0].0) {
                best_zone = SnapZone::RightHalf;
            }
        }

        let companion = existing
            .iter()
            .find(|(_, _, _, is_full)| *is_full)
            .map(|(w, _, _, _)| w.clone())
            .or_else(|| {
                if existing.len() == 1 {
                    Some(existing[0].0.clone())
                } else {
                    None
                }
            });
        let (place_rect, comp_pair) =
            self.compute_split_pair_rects(win, companion.as_ref(), best_zone, usable);
        let adjust_existing_video_split = existing.len() == 1
            && comp_pair.is_some()
            && companion
                .as_ref()
                .is_some_and(|cw| self.is_window_playing_video(cw));

        {
            let mut m = Self::window_meta_mut(win);
            m.floating = true;
            m.maximized = false;
            m.fullscreen = false;
            m.snapped = Some(best_zone);
            m.last_configured_rect = None;
        }
        self.apply_window_bounds_force(
            win,
            (place_rect.loc.x, place_rect.loc.y),
            (place_rect.size.w, place_rect.size.h),
        );
        self.adapt_maximized_companions_on_snap(win, best_zone, place_rect);
        if adjust_existing_video_split {
            if let (Some(comp_win), Some((comp_zone, comp_rect))) = (companion, comp_pair) {
                if Self::window_meta(&comp_win).snapped == Some(comp_zone) {
                    self.apply_window_bounds_force(
                        &comp_win,
                        (comp_rect.loc.x, comp_rect.loc.y),
                        (comp_rect.size.w, comp_rect.size.h),
                    );
                }
            }
        }
    }

    fn adapt_maximized_companions_on_snap(
        &mut self,
        primary: &Window,
        zone: SnapZone,
        snap_rect: Rectangle<i32, Logical>,
    ) {
        let Some(target_out) = self.output_for_window(primary) else {
            return;
        };
        let usable = self.usable_rect_for_output(&target_out);
        let gap = self.config.gap_px.clamp(0, 32);
        let (min_w, min_h) = self.config.effective_min_window_size();
        let companions = self.multitasking_companions_for_snap(primary, zone, usable, &target_out);
        let first_comp = companions.first();
        let (pair_primary_rect, pair_comp) =
            self.compute_split_pair_rects(primary, first_comp, zone, usable);
        let fallback_comp = complementary_rect_for_snap(zone, snap_rect, usable, gap, min_w, min_h);
        let use_pair_rebalance = first_comp.is_some()
            && pair_comp.is_some()
            && (pair_primary_rect != snap_rect
                || first_comp.is_some_and(|c| Self::window_meta(c).snapped.is_some()));

        let Some((comp_zone, comp_rect)) = (if use_pair_rebalance {
            if pair_primary_rect != snap_rect {
                self.apply_window_bounds_force(
                    primary,
                    (pair_primary_rect.loc.x, pair_primary_rect.loc.y),
                    (pair_primary_rect.size.w, pair_primary_rect.size.h),
                );
            }
            pair_comp
        } else {
            fallback_comp
        }) else {
            return;
        };

        for companion in companions {
            crate::grabs::clear_resize_state(&companion);
            self.capture_restore_rect_if_needed(&companion);
            {
                let mut m = Self::window_meta_mut(&companion);
                m.floating = true;
                m.fullscreen = false;
                m.maximized = false;
                m.snapped = Some(comp_zone);
                m.last_configured_rect = None;
                m.restore_clamp_commits = 4;
                m.unfullscreen_hold_until = None;
            }
            if let Some(tl) = companion.toplevel() {
                tl.with_pending_state(|s| {
                    s.states.unset(xdg_toplevel::State::Maximized);
                    s.states.unset(xdg_toplevel::State::Fullscreen);
                });
            }
            if let Some(x11) = companion.x11_surface() {
                let _ = x11.set_maximized(false);
                let _ = x11.set_fullscreen(false);
            }
            self.apply_window_bounds_force(
                &companion,
                (comp_rect.loc.x, comp_rect.loc.y),
                (comp_rect.size.w, comp_rect.size.h),
            );
        }
    }

    pub fn dismiss_multitask_preview_only(&mut self) {
        if self.ui.multitask_suggestion.take().is_some() {
            self.snap_previews.clear();
            self.ui.multitask_card_hovered = false;
            self.needs_redraw = true;
        }
    }

    pub fn should_suggest_multitask_pair(
        last_suggest: Option<Instant>,
        now: Instant,
        cooldown: Duration,
        dismissed_pairs: &std::collections::HashSet<(u64, u64)>,
        pair: (u64, u64),
        companion_rect: Rectangle<i32, Logical>,
        primary_rect: Rectangle<i32, Logical>,
        usable: Rectangle<i32, Logical>,
        companion_full: bool,
    ) -> bool {
        let norm = (pair.0.min(pair.1), pair.0.max(pair.1));
        if dismissed_pairs.contains(&norm) {
            return false;
        }
        if last_suggest.is_some_and(|t| now.saturating_duration_since(t) < cooldown) {
            return false;
        }
        if primary_rect.size.w < 340
            || primary_rect.size.h < 240
            || companion_rect.size.w < 340
            || companion_rect.size.h < 240
        {
            return false;
        }
        let usable_area = (usable.size.w.max(1) as i64) * (usable.size.h.max(1) as i64);
        let comp_area =
            (companion_rect.size.w.max(0) as i64) * (companion_rect.size.h.max(0) as i64);
        let overlap = rect_overlap_area(primary_rect, companion_rect);
        companion_full || comp_area * 100 >= usable_area * 38 || overlap > 0
    }

    pub fn maybe_suggest_multitasking(&mut self, win: &Window) {
        let tiled_mode_active =
            self.config.auto_tile && self.config.layout_mode != LayoutMode::Floating;
        if tiled_mode_active
            || self.screen_locked
            || self.ui.is_popup_open()
            || self.is_pointer_grabbed()
            || !self.pending_restores.is_empty()
            || self.ui.multitask_suggestion.is_some()
        {
            return;
        }
        {
            let m = Self::window_meta(win);
            if m.override_redirect
                || m.minimized
                || m.show_desktop_hidden
                || m.fullscreen
                || m.maximized
                || m.snapped.is_some()
            {
                return;
            }
        }
        if self.is_game_window(win) || self.is_dialog_or_utility_window(win) {
            return;
        }

        let Some(target_out) = self.output_for_window(win) else {
            return;
        };
        let Some(out_geo) = self.active_space().output_geometry(&target_out) else {
            return;
        };
        let usable = self.usable_rect_for_output(&target_out);
        let prim_loc = self
            .active_space()
            .element_location(win)
            .unwrap_or(usable.loc);
        let prim_cur_rect = Rectangle::new(prim_loc, win.geometry().size);

        let existing: Vec<(Window, Rectangle<i32, Logical>, bool)> = self
            .active_space()
            .elements()
            .filter(|w| {
                if *w == win {
                    return false;
                }
                let m = Self::window_meta(w);
                !m.override_redirect
                    && !m.minimized
                    && !m.show_desktop_hidden
                    && !m.pending_initial_placement
                    && !self.is_dialog_or_utility_window(w)
                    && self.output_for_window(w).as_ref() == Some(&target_out)
            })
            .map(|w| {
                let m = Self::window_meta(w);
                let rect = m.last_configured_rect.unwrap_or_else(|| {
                    let loc = self.active_space().element_location(w).unwrap_or(usable.loc);
                    Rectangle::new(loc, w.geometry().size)
                });
                (w.clone(), rect, m.maximized)
            })
            .collect();

        if existing.is_empty() || existing.len() > 2 {
            return;
        }
        if existing.iter().any(|(w, _, _)| {
            let m = Self::window_meta(w);
            m.fullscreen || m.snapped.is_some() || self.is_game_window(w)
        }) {
            return;
        }

        let (companion, comp_rect, comp_max) = existing
            .into_iter()
            .max_by_key(|(w, r, is_m)| {
                (
                    u8::from(self.is_window_playing_video(w)),
                    u8::from(*is_m),
                    (r.size.w.max(0) as i64) * (r.size.h.max(0) as i64),
                )
            })
            .unwrap();
        let comp_full = is_window_full_sized_for_multitasking(comp_rect, usable, comp_max, None);
        let prim_id = Self::window_id(win);
        let comp_id = Self::window_id(&companion);
        let now = Instant::now();
        if !Self::should_suggest_multitask_pair(
            self.last_multitask_suggest_at,
            now,
            Duration::from_secs(90),
            &self.dismissed_multitask_pairs,
            (prim_id, comp_id),
            comp_rect,
            prim_cur_rect,
            usable,
            comp_full,
        ) {
            return;
        }

        let p_video = self.is_window_playing_video(win);
        let c_video = self.is_window_playing_video(&companion);
        let best_zone = if p_video && !c_video {
            SnapZone::LeftHalf
        } else {
            SnapZone::RightHalf
        };
        let (primary_rect, Some((comp_zone, comp_split_rect))) =
            self.compute_split_pair_rects(win, Some(&companion), best_zone, usable)
        else {
            return;
        };

        self.last_multitask_suggest_at = Some(now);
        self.snap_previews = vec![
            SnapPreviewBox {
                rect: primary_rect,
                role: SnapPreviewRole::Primary,
            },
            SnapPreviewBox {
                rect: comp_split_rect,
                role: SnapPreviewRole::Companion,
            },
        ];
        let label_for = |w: &Window| -> String {
            let app = Self::window_app_id(w);
            if !app.is_empty() {
                app.rsplit('.').next().unwrap_or(&app).to_string()
            } else {
                Self::window_title(w)
            }
        };
        self.ui.multitask_suggestion = Some(crate::shell_ui::MultitaskSuggestion {
            primary_id: prim_id,
            companion_id: comp_id,
            primary_title: label_for(win),
            companion_title: label_for(&companion),
            primary_zone: best_zone,
            companion_zone: comp_zone,
            primary_rect,
            companion_rect: comp_split_rect,
            primary_is_video: p_video,
            companion_is_video: c_video,
            output_name: target_out.name(),
            output_geo: out_geo,
            expires_at: now + Duration::from_secs(11),
        });
        self.needs_redraw = true;
    }

    pub fn apply_multitask_suggestion(&mut self) {
        let Some(sug) = self.ui.multitask_suggestion.take() else {
            return;
        };
        self.ui.multitask_card_hovered = false;
        self.snap_previews.clear();

        let prim = self
            .active_space()
            .elements()
            .find(|w| Self::window_id(w) == sug.primary_id)
            .cloned();
        let comp = self
            .active_space()
            .elements()
            .find(|w| Self::window_id(w) == sug.companion_id)
            .cloned();
        let (Some(primary), Some(companion)) = (prim, comp) else {
            self.needs_redraw = true;
            return;
        };
        let apply_pane = |state: &mut Self,
                          w: &Window,
                          zone: SnapZone,
                          rect: Rectangle<i32, Logical>| {
            crate::grabs::clear_resize_state(w);
            state.capture_restore_rect_if_needed(w);
            {
                let mut m = Self::window_meta_mut(w);
                m.minimized = false;
                m.show_desktop_hidden = false;
                m.floating = true;
                m.maximized = false;
                m.fullscreen = false;
                m.snapped = Some(zone);
                m.last_configured_rect = None;
                m.restore_clamp_commits = 2;
            }
            if let Some(tl) = w.toplevel() {
                tl.with_pending_state(|s| {
                    s.states.unset(xdg_toplevel::State::Maximized);
                    s.states.unset(xdg_toplevel::State::Fullscreen);
                });
            }
            if let Some(x11) = w.x11_surface() {
                let _ = x11.set_maximized(false);
                let _ = x11.set_fullscreen(false);
            }
            state.apply_window_bounds_force(w, (rect.loc.x, rect.loc.y), (rect.size.w, rect.size.h));
        };
        apply_pane(self, &companion, sug.companion_zone, sug.companion_rect);
        apply_pane(self, &primary, sug.primary_zone, sug.primary_rect);
        self.focus_window(Some(primary));
        self.relayout_active_workspace();
        self.needs_redraw = true;
    }

    pub fn dismiss_multitask_suggestion(&mut self, record_pair: bool) {
        if let Some(sug) = self.ui.multitask_suggestion.take() {
            if record_pair {
                let norm = (
                    sug.primary_id.min(sug.companion_id),
                    sug.primary_id.max(sug.companion_id),
                );
                self.dismissed_multitask_pairs.insert(norm);
                self.last_multitask_suggest_at = Some(Instant::now() + Duration::from_secs(90));
            }
        }
        self.ui.multitask_card_hovered = false;
        self.snap_previews.clear();
        self.needs_redraw = true;
    }

    pub fn tick_multitask_suggestion(&mut self) {
        let Some((pid, cid, expires_at)) = self
            .ui
            .multitask_suggestion
            .as_ref()
            .map(|s| (s.primary_id, s.companion_id, s.expires_at))
        else {
            return;
        };
        if self.screen_locked
            || self.ui.is_popup_open()
            || self.is_pointer_grabbed()
            || self.is_focused_fullscreen_game_active()
        {
            self.dismiss_multitask_preview_only();
            return;
        }
        let now = Instant::now();
        if self.ui.multitask_card_hovered {
            if let Some(ref mut sug) = self.ui.multitask_suggestion {
                sug.expires_at = now + Duration::from_secs(3);
            }
            return;
        }
        let expired = now >= expires_at;
        let valid_pair = {
            let mut found_p = false;
            let mut found_c = false;
            for w in self.active_space().elements() {
                let wid = Self::window_id(w);
                if wid == pid || wid == cid {
                    let m = Self::window_meta(w);
                    if m.minimized || m.fullscreen || m.snapped.is_some() || m.show_desktop_hidden {
                        found_p = false;
                        found_c = false;
                        break;
                    }
                    if wid == pid {
                        found_p = true;
                    } else {
                        found_c = true;
                    }
                }
            }
            found_p && found_c
        };
        if expired || !valid_pair {
            self.dismiss_multitask_preview_only();
        }
    }

    pub fn promote_full_sized_windows_for_multitasking(&mut self, target_output: Option<Output>) {
        if !self.config.auto_tile
            || self.config.layout_mode == LayoutMode::Floating
            || self.config.layout_mode == LayoutMode::Monocle
        {
            return;
        }
        let Some(output) = target_output.or_else(|| self.focused_output()) else {
            return;
        };
        let usable = self.usable_rect_for_output(&output);
        let eligible: Vec<Window> = self
            .active_space()
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect
                    && !m.minimized
                    && !m.fullscreen
                    && !m.pending_initial_placement
                    && !m.is_dialog_utility
                    && !self.is_dialog_or_utility_window(w)
                    && self.output_for_window(w).as_ref() == Some(&output)
            })
            .cloned()
            .collect();
        if eligible.len() < 2 {
            return;
        }

        for win in eligible {
            let should_promote = {
                let m = Self::window_meta(&win);
                let rect = m.last_configured_rect.unwrap_or_else(|| {
                    let loc = self.active_space().element_location(&win).unwrap_or(usable.loc);
                    Rectangle::new(loc, win.geometry().size)
                });
                m.maximized
                    || m.snapped == Some(SnapZone::Maximize)
                    || (m.floating
                        && is_window_full_sized_for_multitasking(rect, usable, m.maximized, m.snapped))
            };
            if should_promote {
                crate::grabs::clear_resize_state(&win);
                self.capture_restore_rect_if_needed(&win);
                {
                    let mut m = Self::window_meta_mut(&win);
                    m.floating = false;
                    m.maximized = false;
                    m.snapped = None;
                    m.last_configured_rect = None;
                    m.restore_clamp_commits = 4;
                }
                if let Some(tl) = win.toplevel() {
                    tl.with_pending_state(|s| {
                        s.states.unset(xdg_toplevel::State::Maximized);
                    });
                }
                if let Some(x11) = win.x11_surface() {
                    let _ = x11.set_maximized(false);
                }
            }
        }
    }

    fn prepare_active_workspace_for_layout(&mut self, mode: LayoutMode) {
        let windows: Vec<Window> = self.active_space().elements().cloned().collect();
        for win in windows {
            if mode == LayoutMode::Floating {
                Self::window_meta_mut(&win).last_configured_rect = None;
                continue;
            }
            if !Self::window_meta(&win).fullscreen && !Self::window_meta(&win).override_redirect {
                self.capture_restore_rect_if_needed(&win);
            }
            let unmaximize = {
                let mut m = Self::window_meta_mut(&win);
                m.last_configured_rect = None;
                if !m.fullscreen && !m.override_redirect {
                    m.floating = false;
                    m.snapped = None;
                    if mode != LayoutMode::Monocle && m.maximized {
                        m.maximized = false;
                        m.restore_clamp_commits = 4;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            };
            if unmaximize {
                if let Some(tl) = win.toplevel() {
                    tl.with_pending_state(|s| {
                        s.states.unset(xdg_toplevel::State::Maximized);
                    });
                }
                if let Some(x11) = win.x11_surface() {
                    let _ = x11.set_maximized(false);
                }
            }
        }
    }

    pub fn snap_direction_for(&mut self, win: &Window, zone: SnapZone) {
        let cur_snap = Self::window_meta(win).snapped;
        // Windows Snap Assist behavior: pressing opposite half while snapped shrinks back to center!
        if (zone == SnapZone::LeftHalf && cur_snap == Some(SnapZone::RightHalf))
            || (zone == SnapZone::RightHalf && cur_snap == Some(SnapZone::LeftHalf))
            || (zone == SnapZone::TopHalf && cur_snap == Some(SnapZone::BottomHalf))
            || (zone == SnapZone::BottomHalf && cur_snap == Some(SnapZone::TopHalf))
        {
            self.unmaximize_window_for(win);
            return;
        }
        let (min_w, min_h) = self.config.effective_min_window_size();
        let rect = rect_for_snap_zone_with_min(
            zone,
            self.usable_rect_for_window(win),
            self.config.gap_px.clamp(0, 32),
            min_w,
            min_h,
        );
        self.apply_snap_zone_for(win, zone, rect);
    }

    pub fn move_focused_to_next_monitor(&mut self) {
        if self.outputs.len() < 2 {
            return;
        }
        let Some(win) = self.focused_window() else {
            return;
        };
        let cur_out = self.output_for_window(&win);
        let next_pos = cur_out
            .and_then(|co| self.outputs.iter().position(|o| o == &co))
            .map(|i| (i + 1) % self.outputs.len())
            .unwrap_or(0);
        let target_out = self.outputs[next_pos].clone();
        let target_usable = self.usable_rect_for_output(&target_out);
        let cur_size = win.geometry().size;
        let w = cur_size.w.min(target_usable.size.w - 32).max(200);
        let h = cur_size.h.min(target_usable.size.h - 32).max(160);
        let x = target_usable.loc.x + (target_usable.size.w - w) / 2;
        let y = target_usable.loc.y + (target_usable.size.h - h) / 2;
        Self::window_meta_mut(&win).last_configured_rect = None;
        self.apply_window_bounds_force(&win, (x, y), (w, h));
        self.relayout_active_workspace();
        self.focus_window(Some(win));
    }

    /// Prepares a window for interactive mouse drag: if currently maximized/fullscreen, shrinks to
    /// restore size proportionally under the pointer cursor for zero-jump drag-to-unmaximize behavior.
    pub fn prepare_move_grab(&mut self, win: &Window, pointer_pos: Point<f64, Logical>) {
        self.dismiss_multitask_preview_only();
        crate::grabs::clear_resize_state(win);
        let usable = self.usable_rect_for_window(win);
        let cur_loc = self
            .active_space()
            .element_location(win)
            .unwrap_or(usable.loc);
        let cur_size = win.geometry().size;
        let cur_rect = Rectangle::new(cur_loc, cur_size);
        let (was_floating, was_max, was_fs, was_snapped) = {
            let meta = Self::window_meta(win);
            (
                meta.floating,
                meta.maximized || meta.snapped == Some(SnapZone::Maximize),
                meta.fullscreen,
                meta.snapped,
            )
        };
        self.active_move_backup = Some(MoveGrabBackup {
            window: win.clone(),
            initial_rect: cur_rect,
            was_floating,
            was_maximized: was_max,
            was_fullscreen: was_fs,
            was_snapped,
        });
        if was_max || was_fs {
            let restored = self.take_clamped_restore_or_fallback(win, usable);
            let ratio_x = if cur_rect.size.w > 0 {
                ((pointer_pos.x - cur_rect.loc.x as f64) / cur_rect.size.w as f64).clamp(0.10, 0.90)
            } else {
                0.5
            };
            let grab_offset_y = ((pointer_pos.y - cur_rect.loc.y as f64).round() as i32).clamp(12, 32);
            let target_rect = clamp_rect_to_bounds(
                Rectangle::new(
                    (
                        pointer_pos.x.round() as i32
                            - (restored.size.w as f64 * ratio_x).round() as i32,
                        pointer_pos.y.round() as i32 - grab_offset_y,
                    )
                        .into(),
                    restored.size,
                ),
                usable,
            );
            {
                let mut meta = Self::window_meta_mut(win);
                Self::clear_minimal_view_state(&mut meta);
                meta.floating = true;
                meta.maximized = false;
                meta.fullscreen = false;
                meta.snapped = None;
                meta.last_configured_rect = None;
                meta.restore_clamp_commits = 4;
            }
            if let Some(tl) = win.toplevel() {
                tl.with_pending_state(|s| {
                    s.states.unset(xdg_toplevel::State::Maximized);
                    s.states.unset(xdg_toplevel::State::Fullscreen);
                });
            }
            if let Some(x11) = win.x11_surface() {
                let _ = x11.set_maximized(false);
                let _ = x11.set_fullscreen(false);
            }
            self.apply_window_bounds_force(
                win,
                (target_rect.loc.x, target_rect.loc.y),
                (target_rect.size.w, target_rect.size.h),
            );
            self.animator.snap(Self::window_id(win), target_rect);
        } else {
            {
                let mut meta = Self::window_meta_mut(win);
                Self::clear_minimal_view_state(&mut meta);
                meta.floating = true;
                meta.maximized = false;
                meta.snapped = None;
            }
            if cur_rect.size.w > 0 && cur_rect.size.h > 0 {
                self.animator.snap(Self::window_id(win), cur_rect);
            }
        }
    }

    pub fn toggle_show_desktop(&mut self) {
        let any_visible = self.active_space().elements().any(|w| {
            let m = Self::window_meta(w);
            !m.override_redirect && !m.minimized
        });
        if any_visible {
            let wins: Vec<Window> = self
                .active_space()
                .elements()
                .filter(|w| !Self::window_meta(w).override_redirect && !Self::window_meta(w).minimized)
                .cloned()
                .collect();
            for win in wins {
                let mut meta = Self::window_meta_mut(&win);
                meta.minimized = true;
                meta.show_desktop_hidden = true;
            }
            self.focus_window(None);
        } else {
            let wins: Vec<Window> = self
                .active_space()
                .elements()
                .filter(|w| !Self::window_meta(w).override_redirect && Self::window_meta(w).show_desktop_hidden)
                .cloned()
                .collect();
            for win in &wins {
                let mut meta = Self::window_meta_mut(win);
                meta.minimized = false;
                meta.show_desktop_hidden = false;
                meta.last_configured_rect = None;
            }
            self.relayout_active_workspace();
            self.wake_workspace_views();
            if let Some(last) = wins.last().cloned() {
                self.focus_window(Some(last));
            }
        }
        self.needs_redraw = true;
    }

    pub fn toggle_floating_for(&mut self, win: &Window) {
        let (now_floating, was_expanded) = {
            let mut meta = Self::window_meta_mut(win);
            let was_expanded = meta.fullscreen || meta.maximized || meta.snapped.is_some();
            Self::clear_minimal_view_state(&mut meta);
            meta.floating = !meta.floating;
            meta.fullscreen = false;
            meta.maximized = false;
            meta.snapped = None;
            meta.last_configured_rect = None;
            meta.restore_clamp_commits = 4;
            (meta.floating, was_expanded)
        };
        if let Some(tl) = win.toplevel() {
            tl.with_pending_state(|s| {
                s.states.unset(xdg_toplevel::State::Maximized);
                s.states.unset(xdg_toplevel::State::Fullscreen);
            });
        }
        if let Some(x11) = win.x11_surface() {
            let _ = x11.set_maximized(false);
            let _ = x11.set_fullscreen(false);
        }
        if now_floating && was_expanded {
            let usable = self.usable_rect_for_window(win);
            let rect = self.take_clamped_restore_or_fallback(win, usable);
            self.apply_window_bounds_force(
                win,
                (rect.loc.x, rect.loc.y),
                (rect.size.w, rect.size.h),
            );
        }
        self.relayout_active_workspace();
        if Self::window_meta(win).last_configured_rect.is_none() {
            if let Some(tl) = win.toplevel() {
                tl.send_pending_configure();
            }
        }
        self.wake_workspace_views();
        self.needs_redraw = true;
    }

    pub fn toggle_floating(&mut self) {
        if let Some(win) = self.focused_window() {
            self.toggle_floating_for(&win);
        }
    }

    pub fn set_fullscreen_for(&mut self, win: &Window, now_fs: bool) {
        let (was_fs, was_max, was_snapped, is_floating_mode) = {
            let m = Self::window_meta(win);
            (
                m.fullscreen,
                m.maximized,
                m.snapped,
                m.floating || self.config.layout_mode == LayoutMode::Floating || !self.config.auto_tile,
            )
        };
        if was_fs == now_fs {
            return;
        }
        if now_fs {
            self.dismiss_multitask_preview_only();
            self.capture_restore_rect_if_needed(win);
            let mut meta = Self::window_meta_mut(win);
            if meta.is_game == Some(false) {
                meta.is_game = None;
            }
            meta.minimized = false;
            meta.show_desktop_hidden = false;
            meta.fullscreen = true;
            Self::clear_minimal_view_state(&mut meta);
            meta.last_configured_rect = None;
            meta.restore_clamp_commits = 0;
            meta.unfullscreen_hold_until = None;
        } else {
            let mut meta = Self::window_meta_mut(win);
            meta.fullscreen = false;
            meta.last_configured_rect = None;
            meta.restore_clamp_commits = 6;
            meta.unfullscreen_hold_until = Some(Instant::now() + Duration::from_millis(160));
        }
        if let Some(tl) = win.toplevel() {
            tl.with_pending_state(|s| {
                if now_fs {
                    s.states.set(xdg_toplevel::State::Fullscreen);
                    s.states.unset(xdg_toplevel::State::Maximized);
                } else {
                    s.states.unset(xdg_toplevel::State::Fullscreen);
                    if was_max {
                        s.states.set(xdg_toplevel::State::Maximized);
                    } else {
                        s.states.unset(xdg_toplevel::State::Maximized);
                    }
                }
            });
        }
        if let Some(x11) = win.x11_surface() {
            let _ = x11.set_fullscreen(now_fs);
            if !now_fs && was_max {
                let _ = x11.set_maximized(true);
            }
        }
        if !now_fs {
            if was_max {
                // relayout_active_workspace restores maximized usable bounds while keeping restore_rect intact.
            } else if let Some(zone) = was_snapped {
                let usable = self.usable_rect_for_window(win);
                let gap = self.config.gap_px.clamp(0, 32);
                let rect = clamp_rect_to_bounds(rect_for_snap_zone(zone, usable, gap), usable);
                self.apply_window_bounds_force(
                    win,
                    (rect.loc.x, rect.loc.y),
                    (rect.size.w, rect.size.h),
                );
            } else if is_floating_mode {
                let usable = self.usable_rect_for_window(win);
                let rect = self.take_clamped_restore_or_fallback(win, usable);
                self.apply_window_bounds_force(
                    win,
                    (rect.loc.x, rect.loc.y),
                    (rect.size.w, rect.size.h),
                );
            }
        }
        self.relayout_active_workspace();
        if Self::window_meta(win).last_configured_rect.is_none() {
            if let Some(tl) = win.toplevel() {
                tl.send_pending_configure();
            }
        }
        if !now_fs {
            self.wake_workspace_views();
        } else {
            self.clamp_pointer_to_active_game_bounds();
            self.sync_focused_pointer_constraint();
        }
        self.needs_redraw = true;
    }

    pub fn toggle_fullscreen_for(&mut self, win: &Window) {
        let cur = Self::window_meta(win).fullscreen;
        self.set_fullscreen_for(win, !cur);
    }

    pub fn toggle_fullscreen(&mut self) {
        if let Some(win) = self.focused_window() {
            self.toggle_fullscreen_for(&win);
        }
    }

    pub fn apply_window_bounds_force(&mut self, window: &Window, loc: (i32, i32), size: (i32, i32)) {
        Self::window_meta_mut(window).last_configured_rect = None;
        self.apply_window_bounds(window, loc, size);
    }

    fn apply_window_bounds_in_ws(
        &mut self,
        ws_idx: usize,
        window: &Window,
        loc: (i32, i32),
        size: (i32, i32),
    ) {
        let target_rect = Rectangle::new(loc.into(), size.into());
        {
            let mut meta = Self::window_meta_mut(window);
            if meta.last_configured_rect == Some(target_rect) {
                return;
            }
            meta.last_configured_rect = Some(target_rect);
        }

        if let Some(tl) = window.toplevel() {
            tl.with_pending_state(|s| {
                s.size = Some(size.into());
            });
            tl.send_pending_configure();
        }
        if let Some(x11) = window.x11_surface() {
            let _ = x11.configure(target_rect);
        }
        if let Some(ws) = self.workspaces.get_mut(ws_idx) {
            ws.map_element(window.clone(), loc, false);
        }
        self.needs_redraw = true;
    }

    fn apply_tiled_slot_in_ws(
        &mut self,
        ws_idx: usize,
        win: &Window,
        loc: (i32, i32),
        size: (i32, i32),
    ) {
        let min_size = Self::window_min_size(win);
        if self.config.minimal_view_enabled
            && Self::should_use_minimal_view(size.into(), min_size)
        {
            {
                let mut meta = Self::window_meta_mut(win);
                meta.minimal_view = true;
                meta.minimal_slot_size = size.into();
            }
            if let Some(ws) = self.workspaces.get_mut(ws_idx) {
                ws.map_element(win.clone(), loc, false);
            }
            self.needs_redraw = true;
            return;
        }
        {
            let mut meta = Self::window_meta_mut(win);
            if meta.minimal_view {
                Self::clear_minimal_view_state(&mut meta);
                meta.last_configured_rect = None;
            }
        }
        self.apply_window_bounds_in_ws(ws_idx, win, loc, size);
    }

    fn apply_window_bounds(&mut self, window: &Window, loc: (i32, i32), size: (i32, i32)) {
        self.apply_window_bounds_in_ws(self.active_workspace, window, loc, size);
    }

    pub fn relayout_active_workspace(&mut self) {
        self.relayout_workspace(self.active_workspace);
    }

    pub fn relayout_workspace(&mut self, ws_idx: usize) {
        let outputs = self.outputs.clone();
        if outputs.is_empty() || ws_idx >= NUM_WORKSPACES {
            return;
        }

        let gap = self.config.gap_px.clamp(0, 48);
        let layout_mode = self.config.layout_mode;
        let master_ratio = self.config.master_ratio.clamp(0.35, 0.80);

        // Sort deterministically by creation/explicit layout order so raising windows or
        // toggling fullscreen never shuffles Master/Stack slots into random corners.
        let mut indexed: Vec<(usize, u64, usize, Window)> = self.workspaces[ws_idx]
            .elements()
            .filter(|w| {
                let m = Self::window_meta(w);
                !m.override_redirect && !m.minimized
            })
            .enumerate()
            .map(|(idx, w)| {
                let m = Self::window_meta(w);
                (
                    m.order_hint.unwrap_or(usize::MAX),
                    m.taskbar_order,
                    idx,
                    w.clone(),
                )
            })
            .collect();
        indexed.sort_by_key(|(hint, seq, idx, _)| (*hint, *seq, *idx));
        let all_windows: Vec<Window> = indexed.into_iter().map(|(_, _, _, w)| w).collect();

        for output in &outputs {
            let Some(out_geo) = self.workspaces[ws_idx].output_geometry(output) else {
                continue;
            };
            let usable = self.usable_rect_for_output(output);
            let windows: Vec<Window> = all_windows
                .iter()
                .filter(|w| self.output_for_window_in_ws(ws_idx, w).as_ref() == Some(output))
                .cloned()
                .collect();

            for win in &windows {
                let (
                    is_fs,
                    is_max,
                    is_floating,
                    is_minimal,
                    has_snap,
                    last_conf_rect,
                    hold_until,
                ) = {
                    let m = Self::window_meta(win);
                    (
                        m.fullscreen,
                        m.maximized,
                        m.floating,
                        m.minimal_view,
                        m.snapped.is_some(),
                        m.last_configured_rect,
                        m.unfullscreen_hold_until,
                    )
                };
                if is_fs {
                    Self::clear_minimal_view_state(&mut Self::window_meta_mut(win));
                    self.apply_window_bounds_in_ws(
                        ws_idx,
                        win,
                        (out_geo.loc.x, out_geo.loc.y),
                        (out_geo.size.w, out_geo.size.h),
                    );
                } else if is_max {
                    Self::clear_minimal_view_state(&mut Self::window_meta_mut(win));
                    self.apply_window_bounds_in_ws(
                        ws_idx,
                        win,
                        (usable.loc.x, usable.loc.y),
                        (usable.size.w, usable.size.h),
                    );
                } else if is_floating && !is_minimal {
                    // Ensure floating windows stay within output usable bounds without clobbering
                    // newly snapped corners while the client still hasn't committed the resize configure.
                    let loc = self.workspaces[ws_idx].element_location(win);
                    let geom = win.geometry();
                    let pending_snap =
                        has_snap && last_conf_rect.is_some_and(|lr| lr.size != geom.size);
                    let eff_size = last_conf_rect
                        .filter(|_| has_snap)
                        .map(|lr| lr.size)
                        .unwrap_or(geom.size);
                    if !pending_snap {
                        if let (Some(loc), true) = (loc, eff_size.w > 0 && eff_size.h > 0) {
                            let rect = Rectangle::new(loc, eff_size);
                            let clamped = clamp_rect_to_bounds(rect, usable);
                            if clamped.loc != loc && hold_until.is_none() {
                                if let Some(ws) = self.workspaces.get_mut(ws_idx) {
                                    ws.map_element(win.clone(), clamped.loc, false);
                                }
                            }
                        }
                    }
                }
            }

            if layout_mode == LayoutMode::Floating || !self.config.auto_tile {
                continue;
            }

            let mut tiled: Vec<Window> = windows
                .into_iter()
                .filter(|w| {
                    let m = Self::window_meta(w);
                    !m.floating && !m.fullscreen && !m.maximized && m.snapped.is_none()
                })
                .collect();

            let n = tiled.len() as i32;
            if n == 0 {
                continue;
            }

            let video_flags: Vec<bool> = tiled
                .iter()
                .map(|w| self.is_window_playing_video(w))
                .collect();
            let has_video = video_flags.iter().any(|&v| v);
            if has_video && tiled.len() >= 2 {
                // Keep active video-playing windows in the largest Master/Primary slot.
                let mut paired: Vec<(bool, Window)> = video_flags.into_iter().zip(tiled).collect();
                paired.sort_by_key(|(is_vid, _)| std::cmp::Reverse(*is_vid));
                tiled = paired.into_iter().map(|(_, w)| w).collect();
            }
            let eff_master_ratio = if has_video && n >= 2 {
                master_ratio.max(0.64).clamp(0.35, 0.80)
            } else {
                master_ratio
            };

            let area_x = usable.loc.x + gap;
            let area_y = usable.loc.y + gap;
            let area_w = (usable.size.w - gap * 2).max(128);
            let area_h = (usable.size.h - gap * 2).max(128);

            if n == 1 || layout_mode == LayoutMode::Monocle {
                for win in &tiled {
                    self.apply_tiled_slot_in_ws(ws_idx, win, (area_x, area_y), (area_w, area_h));
                }
                continue;
            }

            if layout_mode == LayoutMode::Columns {
                if has_video {
                    let lead_w = ((area_w - gap) as f32 * eff_master_ratio).round() as i32;
                    self.apply_tiled_slot_in_ws(ws_idx, &tiled[0], (area_x, area_y), (lead_w, area_h));
                    let rest_n = n - 1;
                    let rem_x = area_x + lead_w + gap;
                    let rem_w = (area_w - lead_w - gap).max(80);
                    let each_w = ((rem_w - gap * (rest_n - 1)) / rest_n).max(80);
                    for (i, win) in tiled.iter().skip(1).enumerate() {
                        let i = i as i32;
                        let x = rem_x + i * (each_w + gap);
                        let w = if i == rest_n - 1 {
                            (area_x + area_w - x).max(80)
                        } else {
                            each_w
                        };
                        self.apply_tiled_slot_in_ws(ws_idx, win, (x, area_y), (w, area_h));
                    }
                } else {
                    let total_gaps = gap * (n - 1);
                    let each_w = ((area_w - total_gaps) / n).max(80);
                    for (i, win) in tiled.iter().enumerate() {
                        let i = i as i32;
                        let x = area_x + i * (each_w + gap);
                        let w = if i == n - 1 {
                            (area_x + area_w - x).max(80)
                        } else {
                            each_w
                        };
                        self.apply_tiled_slot_in_ws(ws_idx, win, (x, area_y), (w, area_h));
                    }
                }
                continue;
            }

            if layout_mode == LayoutMode::Grid && has_video {
                let lead_w = ((area_w - gap) as f32 * eff_master_ratio).round() as i32;
                self.apply_tiled_slot_in_ws(ws_idx, &tiled[0], (area_x, area_y), (lead_w, area_h));
                let stack_x = area_x + lead_w + gap;
                let stack_w = (area_w - lead_w - gap).max(80);
                let sc = n - 1;
                let each_h = ((area_h - gap * (sc - 1)) / sc).max(64);
                for (i, win) in tiled.iter().skip(1).enumerate() {
                    let i = i as i32;
                    let y = area_y + i * (each_h + gap);
                    let h = if i == sc - 1 {
                        (area_y + area_h - y).max(64)
                    } else {
                        each_h
                    };
                    self.apply_tiled_slot_in_ws(ws_idx, win, (stack_x, y), (stack_w, h));
                }
                continue;
            }

            if layout_mode == LayoutMode::Grid {
                let cols = ((n as f32).sqrt().ceil() as i32).max(1);
                let rows = ((n + cols - 1) / cols).max(1);
                let row_h = ((area_h - gap * (rows - 1)) / rows).max(64);
                let mut idx = 0i32;
                for r in 0..rows {
                    let remaining = n - idx;
                    let cols_in_row = remaining.min(cols);
                    let col_w = ((area_w - gap * (cols_in_row - 1)) / cols_in_row).max(80);
                    let y = area_y + r * (row_h + gap);
                    let h = if r == rows - 1 {
                        (area_y + area_h - y).max(64)
                    } else {
                        row_h
                    };
                    for c in 0..cols_in_row {
                        let x = area_x + c * (col_w + gap);
                        let w = if c == cols_in_row - 1 {
                            (area_x + area_w - x).max(80)
                        } else {
                            col_w
                        };
                        self.apply_tiled_slot_in_ws(ws_idx, &tiled[idx as usize], (x, y), (w, h));
                        idx += 1;
                    }
                }
                continue;
            }

            if layout_mode == LayoutMode::ThreeColumn && n >= 3 {
                let center_w = ((area_w - gap * 2) as f32
                    * if has_video {
                        eff_master_ratio.clamp(0.54, 0.66)
                    } else {
                        eff_master_ratio.clamp(0.40, 0.65)
                    })
                    .round() as i32;
                let side_avail = (area_w - gap * 2 - center_w).max(160);
                let left_w = side_avail / 2;
                let right_w = (side_avail - left_w).max(80);
                let center_x = area_x + left_w + gap;
                let right_x = center_x + center_w + gap;

                self.apply_tiled_slot_in_ws(ws_idx, &tiled[0], (center_x, area_y), (center_w, area_h));
                let mut left_stack = Vec::new();
                let mut right_stack = Vec::new();
                for (i, win) in tiled.iter().skip(1).enumerate() {
                    if i % 2 == 0 {
                        right_stack.push(win);
                    } else {
                        left_stack.push(win);
                    }
                }
                for (col_x, col_w, stack) in [
                    (area_x, left_w, left_stack),
                    (right_x, right_w, right_stack),
                ] {
                    let sc = stack.len() as i32;
                    if sc == 0 {
                        continue;
                    }
                    let each_h = ((area_h - gap * (sc - 1)) / sc).max(64);
                    for (i, win) in stack.into_iter().enumerate() {
                        let i = i as i32;
                        let y = area_y + i * (each_h + gap);
                        let h = if i == sc - 1 {
                            (area_y + area_h - y).max(64)
                        } else {
                            each_h
                        };
                        self.apply_tiled_slot_in_ws(ws_idx, win, (col_x, y), (col_w, h));
                    }
                }
                continue;
            }

            // Master-Stack (also cleanly handles ThreeColumn when n == 2)
            let master_w = ((area_w - gap) as f32 * eff_master_ratio).round() as i32;
            let stack_w = (area_w - gap - master_w).max(64);
            self.apply_tiled_slot_in_ws(ws_idx, &tiled[0], (area_x, area_y), (master_w, area_h));

            let stack_count = n - 1;
            let total_stack_gaps = gap * (stack_count - 1);
            let each_h = ((area_h - total_stack_gaps) / stack_count).max(64);
            let stack_x = area_x + master_w + gap;

            for (i, win) in tiled.iter().skip(1).enumerate() {
                let i = i as i32;
                let y = area_y + i * (each_h + gap);
                let h = if i == stack_count - 1 {
                    (area_y + area_h - y).max(64)
                } else {
                    each_h
                };
                self.apply_tiled_slot_in_ws(ws_idx, win, (stack_x, y), (stack_w, h));
            }
        }
    }

    fn cleanup_after_window_removal(&mut self, removed_ids: &[u64], removed_from_active: bool) {
        if !removed_ids.is_empty() {
            self.dismissed_multitask_pairs
                .retain(|(a, b)| !removed_ids.contains(a) && !removed_ids.contains(b));
            if self.ui.multitask_suggestion.as_ref().is_some_and(|s| {
                removed_ids.contains(&s.primary_id) || removed_ids.contains(&s.companion_id)
            }) {
                self.dismiss_multitask_preview_only();
            }
            if self
                .ui
                .unresponsive_app
                .as_ref()
                .is_some_and(|u| removed_ids.contains(&u.win_id))
            {
                self.ui.unresponsive_app = None;
                if self.ui.active_popup == ActivePopup::UnresponsiveApp {
                    self.ui.close_popup();
                    self.sync_focused_pointer_constraint();
                    self.needs_redraw = true;
                }
            }
        }
        if removed_from_active {
            let dragged_removed = self
                .active_move_backup
                .as_ref()
                .is_some_and(|b| removed_ids.contains(&Self::window_id(&b.window)));
            self.snap_previews.clear();
            self.active_move_backup = None;
            if dragged_removed && self.active_wm_grab && self.pointer_mutex_depth == 0 {
                let serial = SERIAL_COUNTER.next_serial();
                self.active_wm_grab = false;
                self.pointer_unset_grab(serial, 0);
            }
            let next = self
                .active_space()
                .elements()
                .filter(|w| {
                    let m = Self::window_meta(w);
                    !m.override_redirect && !m.minimized
                })
                .last()
                .cloned();
            self.focus_window(next);
            self.relayout_active_workspace();
            self.needs_redraw = true;
        }
        trim_process_heaps();
    }

    pub fn remove_window_everywhere(&mut self, surface: &WlSurface) {
        let mut removed_ids = Vec::new();
        let mut removed_from_active = false;
        for (idx, ws) in self.workspaces.iter_mut().enumerate() {
            let found = ws
                .elements()
                .find(|w| Self::window_wl_surface(w).as_ref() == Some(surface))
                .cloned();
            if let Some(win) = found {
                removed_ids.push(Self::window_id(&win));
                ws.unmap_elem(&win);
                if idx == self.active_workspace {
                    removed_from_active = true;
                }
            }
        }
        self.cleanup_after_window_removal(&removed_ids, removed_from_active);
    }

    pub fn remove_window_elem(&mut self, win: &Window) {
        let rem_id = Self::window_id(win);
        let is_or = Self::window_meta(win).override_redirect;
        let had_kb_focus =
            self.keyboard.current_focus().as_ref() == Self::window_focus_target(win).as_ref();
        let mut removed_from_active = false;
        for (idx, ws) in self.workspaces.iter_mut().enumerate() {
            if ws.elements().any(|w| w == win) {
                ws.unmap_elem(win);
                if idx == self.active_workspace {
                    removed_from_active = true;
                }
            }
        }
        self.cleanup_after_window_removal(&[rem_id], removed_from_active && (!is_or || had_kb_focus));
    }

    pub fn root_wl_surface(surface: &WlSurface) -> WlSurface {
        let mut cur = surface.clone();
        while let Some(parent) = get_parent(&cur) {
            cur = parent;
        }
        cur
    }

    pub fn find_window_location(&self, surface: &WlSurface) -> Option<(usize, Window)> {
        let root = Self::root_wl_surface(surface);
        for (idx, ws) in self.workspaces.iter().enumerate() {
            if let Some(w) = ws
                .elements()
                .find(|w| Self::window_wl_surface(w).as_ref() == Some(&root))
            {
                return Some((idx, w.clone()));
            }
        }
        None
    }

    pub fn window_for_surface(&self, surface: &WlSurface) -> Option<Window> {
        self.find_window_location(surface).map(|(_, w)| w)
    }

    pub fn wake_window_view(&mut self, win: &Window) {
        if let Some(past) = Instant::now().checked_sub(Duration::from_secs(2)) {
            Self::window_meta_mut(win).last_bg_frame_at = past;
        }
        self.last_visible_commit_at = Instant::now();
        self.needs_redraw = true;
    }

    pub fn wake_workspace_views(&mut self) {
        if let Some(past) = Instant::now().checked_sub(Duration::from_secs(2)) {
            for w in self.active_space().elements() {
                Self::window_meta_mut(w).last_bg_frame_at = past;
            }
        }
        self.last_visible_commit_at = Instant::now();
        self.needs_redraw = true;
    }

    /// Returns true if `window` actually needs view updates on `output`:
    /// false when minimized, Show-Desktop hidden, off-monitor, or behind a fullscreen window.
    pub fn is_window_visible_on_output(&self, output: &Output, window: &Window) -> bool {
        let meta = Self::window_meta(window);
        if meta.minimized || meta.show_desktop_hidden {
            return false;
        }
        let is_or = meta.override_redirect;
        drop(meta);

        let Some(out_geo) = self.active_space().output_geometry(output) else {
            return true;
        };
        let win_rect = self
            .active_space()
            .element_geometry(window)
            .unwrap_or_else(|| Rectangle::new((0, 0).into(), (0, 0).into()));
        if win_rect.size.w <= 0 || win_rect.size.h <= 0 {
            return true;
        }
        let is_moving = self.is_pointer_grabbed() || self.animator.any_active();
        if !is_moving && !win_rect.overlaps(out_geo) {
            return false;
        }

        if !is_or {
            for upper in self.active_space().elements().rev() {
                if upper == window {
                    break;
                }
                let um = Self::window_meta(upper);
                if um.minimized || um.show_desktop_hidden || um.override_redirect || !um.fullscreen
                {
                    continue;
                }
                drop(um);
                if let Some(u_rect) = self.active_space().element_geometry(upper) {
                    if u_rect.overlaps(out_geo)
                        && u_rect.loc.x <= win_rect.loc.x
                        && u_rect.loc.y <= win_rect.loc.y
                        && u_rect.loc.x + u_rect.size.w >= win_rect.loc.x + win_rect.size.w
                        && u_rect.loc.y + u_rect.size.h >= win_rect.loc.y + win_rect.size.h
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub fn is_window_visible_anywhere(&self, ws_idx: usize, window: &Window) -> bool {
        if ws_idx != self.active_workspace {
            return false;
        }
        if !self.active_space().elements().any(|w| w == window) {
            return false;
        }
        if self.outputs.is_empty() {
            let meta = Self::window_meta(window);
            return !meta.minimized && !meta.show_desktop_hidden;
        }
        self.outputs
            .iter()
            .any(|out| self.is_window_visible_on_output(out, window))
    }

    /// Keeps background/minimized/off-workspace/occluded apps alive (~1Hz keepalive callback)
    /// while their visual view remains frozen at 0 redraw cost.
    pub fn send_hidden_window_keepalives(&mut self, elapsed: Duration) {
        if !self.config.freeze_hidden_windows {
            return;
        }
        let Some(out) = self.outputs.first().cloned() else {
            return;
        };
        let mut to_notify = Vec::new();
        for (ws_idx, ws) in self.workspaces.iter().enumerate() {
            for w in ws.elements() {
                if !self.is_window_visible_anywhere(ws_idx, w)
                    && Self::window_meta(w).last_bg_frame_at.elapsed() >= Duration::from_secs(1)
                {
                    to_notify.push(w.clone());
                }
            }
        }
        let now = Instant::now();
        for w in to_notify {
            Self::window_meta_mut(&w).last_bg_frame_at = now;
            w.send_frame(&out, elapsed, Some(Duration::from_millis(1000)), |_, _| {
                Some(out.clone())
            });
        }
    }

    pub fn launch_app_by_index(&mut self, idx: usize) {
        if let Some(app) = self.apps.get(idx) {
            app.launch(
                &self.config.terminal_cmd,
                self.wayland_display.as_deref(),
                self.x11_display.as_deref(),
            );
            self.ui.close_popup();
            self.needs_redraw = true;
        }
    }

    pub fn save_config_with_feedback(&mut self) {
        self.sync_portal_file_picker();
        self.notif_svc.apply_config(&self.config);
        self.notif_snap = self.notif_svc.snapshot();
        if self.config.save() {
            self.ignore_reload_mtime = Config::config_modified_nanos();
            self.ui.notify_saved();
        }
    }

    pub fn apply_slider_value(&mut self, target: &SliderTarget, val: i32) {
        let max_vol = self.config.max_hardware_volume_pct() as i32;
        match target {
            SliderTarget::MasterSink { name } => {
                let pct = val.clamp(0, max_vol) as u8;
                let hw_name = self.sys_snap.effective_hardware_output_sink_name();
                if name == "@DEFAULT_SINK@" || *name == hw_name || *name == self.sys_snap.default_sink {
                    self.config.saved_volume_pct = Some(pct);
                    self.hardware_dirty = true;
                }
                self.sys.send(SysCommand::SetSinkVolume {
                    name: name.clone(),
                    pct,
                });
                self.refresh_system_snapshot();
            }
            SliderTarget::MasterSource { name } => {
                let pct = val.clamp(0, max_vol) as u8;
                if name == "@DEFAULT_SOURCE@" || *name == self.sys_snap.default_source {
                    self.config.saved_mic_volume_pct = Some(pct);
                    self.hardware_dirty = true;
                }
                self.sys.send(SysCommand::SetSourceVolume {
                    name: name.clone(),
                    pct,
                });
                self.refresh_system_snapshot();
            }
            SliderTarget::Stream { is_input, index } => {
                self.sys.send(SysCommand::SetStreamVolume {
                    is_input: *is_input,
                    index: *index,
                    pct: val.clamp(0, max_vol) as u8,
                });
                self.refresh_system_snapshot();
            }
            SliderTarget::Brightness => {
                let pct = val.clamp(5, 100) as u8;
                self.config.saved_brightness_pct = Some(pct);
                self.last_sent_dyn_backlight_pct = None;
                self.live_dyn_hw_backlight_pct = pct;
                self.hardware_dirty = true;
                self.sys.send(SysCommand::SetBrightness { pct });
                self.refresh_system_snapshot();
            }
            SliderTarget::PanelOpacity => {
                self.config.panel_opacity = val.clamp(120, 250) as u8;
                self.save_config_with_feedback();
            }
            SliderTarget::CornerRadius => {
                self.config.corner_radius = val.clamp(0, 18);
                self.save_config_with_feedback();
            }
            SliderTarget::GapPx => {
                self.config.gap_px = val.clamp(0, 32);
                self.save_config_with_feedback();
                self.relayout_active_workspace();
            }
            SliderTarget::MasterRatio => {
                self.config.master_ratio = (val.clamp(40, 75) as f32) / 100.0;
                self.save_config_with_feedback();
                self.relayout_active_workspace();
            }
        }
        self.needs_redraw = true;
    }

    fn active_ws_window_at(&self, idx: usize) -> Option<Window> {
        self.active_ws_ordered_windows().into_iter().nth(idx)
    }

    fn global_ws_window_at(&self, ws: usize, idx_in_ws: usize) -> Option<Window> {
        self.workspaces
            .get(ws)?
            .elements()
            .filter(|w| !Self::window_meta(w).override_redirect)
            .nth(idx_in_ws)
            .cloned()
    }

    pub fn launch_system_settings(&mut self) {
        self.ui.close_popup();
        let cmd = self.config.settings_cmd.clone();
        if !cmd.is_empty() && executable_exists(&cmd) {
            spawn_detached(&cmd);
        } else if let Ok(raw_exe) = std::env::current_exe() {
            let exe = crate::updates::clean_exe_path(&raw_exe);
            if let Some(dir) = exe.parent() {
                let sibling = dir.join("velox-settings");
                if sibling.exists() {
                    spawn_detached(&sibling.to_string_lossy());
                    self.needs_redraw = true;
                    return;
                }
            }
            self.sys.send(SysCommand::RefreshNow);
            self.ui.toggle_settings();
        } else {
            self.sys.send(SysCommand::RefreshNow);
            self.ui.toggle_settings();
        }
        self.needs_redraw = true;
    }

    fn apply_global_and_primary_refresh(&mut self, hz: u32) {
        self.config.output_refresh_hz = hz;
        if let Some(primary_name) = self
            .display_telemetry
            .outputs
            .iter()
            .find(|o| o.primary)
            .or_else(|| self.display_telemetry.outputs.first())
            .map(|o| o.name.clone())
        {
            if let Some(mon) = self.config.monitors.iter_mut().find(|m| m.name == primary_name) {
                mon.refresh_hz = hz;
            }
        }
        self.display_config_dirty = true;
        self.save_config_with_feedback();
    }

    pub fn execute_ui_action(&mut self, action: UiAction) {
        match action {
            UiAction::ToggleStartMenu => self.ui.toggle_start_menu(),
            UiAction::ToggleAudioMixer => {
                self.sys.send(SysCommand::RefreshNow);
                self.ui.toggle_audio_mixer();
            }
            UiAction::ToggleBrightnessPopup => {
                self.sys.send(SysCommand::RefreshNow);
                self.ui.toggle_brightness_popup();
            }
            UiAction::ToggleNetworkPopup => {
                let opening = self.ui.active_popup != ActivePopup::NetworkBt;
                self.sys.send(SysCommand::RefreshNow);
                if opening {
                    self.sys.send(SysCommand::ScanWifi);
                }
                self.ui.toggle_network_popup();
            }
            UiAction::ToggleQuickSettings => {
                self.sys.send(SysCommand::RefreshNow);
                self.ui.toggle_quick_settings();
            }
            UiAction::ToggleCalendar => self.ui.toggle_calendar(),
            UiAction::CalendarStepMonth(delta) => {
                self.ui.calendar_month_offset = (self.ui.calendar_month_offset + delta).clamp(-120, 120);
            }
            UiAction::CalendarResetToday => {
                self.ui.calendar_month_offset = 0;
            }
            UiAction::FocusTimerToggle => {
                self.ui.toggle_focus_timer();
            }
            UiAction::FocusTimerReset(mins) => {
                self.ui.reset_focus_timer(mins);
            }
            UiAction::ToggleTaskView => {
                self.ui.toggle_task_view();
            }
            UiAction::LaunchSystemSettings => {
                self.launch_system_settings();
            }
            UiAction::ToggleActiveApps => {
                self.sys.send(SysCommand::RefreshNow);
                self.ui.toggle_active_apps();
            }
            UiAction::ToggleSettings => {
                self.sys.send(SysCommand::RefreshNow);
                self.ui.toggle_settings();
            }
            UiAction::OpenSettingsTab(tab) => {
                self.sys.send(SysCommand::RefreshNow);
                self.ui.settings_tab = tab;
                if self.ui.active_popup != ActivePopup::ControlCenter {
                    self.ui.open_popup(ActivePopup::ControlCenter);
                }
            }
            UiAction::TogglePowerMenu => self.ui.toggle_power_menu(),
            UiAction::OpenContextMenu { target, pos } => {
                self.ui.open_context_menu(target, pos);
            }
            UiAction::ToggleContextSubmenu(sub) => {
                self.ui.toggle_context_submenu(sub);
            }
            UiAction::ClosePopup => {
                self.ui.close_popup();
                self.sync_focused_pointer_constraint();
            }
            UiAction::SwitchWorkspace(idx) => {
                self.ui.close_popup();
                self.switch_workspace(idx);
            }
            UiAction::ExpandWorkspaceSlot => {
                self.ui.close_popup();
                let next_count = self
                    .ui
                    .visible_workspace_count
                    .max(self.config.effective_initial_visible_workspaces())
                    .saturating_add(1)
                    .min(NUM_WORKSPACES);
                self.ui.visible_workspace_count = next_count;
                self.switch_workspace(next_count - 1);
            }
            UiAction::CloseWorkspace(idx) => {
                self.ui.close_popup();
                self.close_workspace(idx);
            }
            UiAction::FocusWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    if Self::window_meta(&win).minimized {
                        self.unminimize_window_for(&win);
                    } else {
                        self.focus_window(Some(win));
                    }
                }
            }
            UiAction::MinimizeWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    if Self::window_meta(&win).minimized {
                        self.unminimize_window_for(&win);
                    } else {
                        self.minimize_window_for(&win);
                    }
                }
            }
            UiAction::ToggleMaximizeWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    self.toggle_maximize_for(&win);
                }
            }
            UiAction::ShowDesktop => {
                self.ui.close_popup();
                self.toggle_show_desktop();
            }
            UiAction::CloseWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    self.close_window(&win);
                }
            }
            UiAction::OpenNewInstanceWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    let _ = self.open_new_instance_for_window(&win);
                }
                self.sync_focused_pointer_constraint();
            }
            UiAction::TerminalCopyPrimary => {
                self.ui.close_popup();
                self.last_terminal_right_click = None;
                self.terminal_copy_primary();
                self.sync_focused_pointer_constraint();
            }
            UiAction::TerminalPasteClipboard => {
                self.ui.close_popup();
                self.terminal_paste_clipboard();
                self.sync_focused_pointer_constraint();
            }
            UiAction::TerminalPasteSelection => {
                self.ui.close_popup();
                self.terminal_paste_selection();
                self.sync_focused_pointer_constraint();
            }
            UiAction::OpenNewTerminalForFocused => {
                self.ui.close_popup();
                if let Some((win, _)) = self.last_terminal_right_click.take() {
                    let _ = self.open_new_instance_for_window(&win);
                } else {
                    spawn_detached(&self.config.terminal_cmd);
                }
                self.sync_focused_pointer_constraint();
            }
            UiAction::CloseFocusedTerminal => {
                self.ui.close_popup();
                if let Some((win, _)) = self.last_terminal_right_click.take() {
                    self.close_window(&win);
                } else if let Some(win) = self.focused_window() {
                    self.close_window(&win);
                }
            }
            UiAction::SnapWindow(idx, zone) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    let rect = rect_for_snap_zone(
                        zone,
                        self.usable_workspace_rect(),
                        self.config.gap_px.clamp(0, 32),
                    );
                    self.apply_snap_zone_for(&win, zone, rect);
                }
            }
            UiAction::ToggleFloatWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    self.toggle_floating_for(&win);
                }
            }
            UiAction::ToggleAlwaysOnTopWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    self.toggle_always_on_top_for(&win);
                }
            }
            UiAction::ToggleFullscreenWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    self.toggle_fullscreen_for(&win);
                }
            }
            UiAction::MoveWindowNextWs(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    let next_ws = (self.active_workspace + 1) % NUM_WORKSPACES;
                    Self::window_meta_mut(&win).last_configured_rect = None;
                    Self::window_meta_mut(&win).minimized = false;
                    self.active_space_mut().unmap_elem(&win);
                    self.workspaces[next_ws].map_element(win.clone(), (32, 48), true);
                    self.switch_workspace(next_ws);
                    self.focus_window(Some(win));
                }
            }
            UiAction::ToggleMaximizeGlobal { ws, idx_in_ws } => {
                if let Some(win) = self.global_ws_window_at(ws, idx_in_ws) {
                    self.switch_workspace(ws);
                    self.toggle_maximize_for(&win);
                }
            }
            UiAction::SnapGlobal { ws, idx_in_ws, zone } => {
                if let Some(win) = self.global_ws_window_at(ws, idx_in_ws) {
                    self.ui.close_popup();
                    self.switch_workspace(ws);
                    let (min_w, min_h) = self.config.effective_min_window_size();
                    let rect = rect_for_snap_zone_with_min(
                        zone,
                        self.usable_rect_for_window(&win),
                        self.config.gap_px.clamp(0, 32),
                        min_w,
                        min_h,
                    );
                    self.apply_snap_zone_for(&win, zone, rect);
                }
            }
            UiAction::MinimizeGlobal { ws, idx_in_ws } => {
                if let Some(win) = self.global_ws_window_at(ws, idx_in_ws) {
                    if Self::window_meta(&win).minimized {
                        self.switch_workspace(ws);
                        self.unminimize_window_for(&win);
                    } else {
                        self.switch_workspace(ws);
                        self.minimize_window_for(&win);
                    }
                }
            }
            UiAction::CloseGlobal { ws, idx_in_ws } => {
                if let Some(win) = self.global_ws_window_at(ws, idx_in_ws) {
                    self.close_window(&win);
                }
            }
            UiAction::MoveNextWsGlobal { ws, idx_in_ws } => {
                if let Some(win) = self.global_ws_window_at(ws, idx_in_ws) {
                    let next_ws = (ws + 1) % NUM_WORKSPACES;
                    Self::window_meta_mut(&win).last_configured_rect = None;
                    Self::window_meta_mut(&win).minimized = false;
                    self.workspaces[ws].unmap_elem(&win);
                    self.workspaces[next_ws].map_element(win, (32, 48), true);
                    if ws == self.active_workspace {
                        self.relayout_active_workspace();
                    }
                }
            }
            UiAction::SelectAltTab(idx) => {
                self.ui.alt_tab_index = idx;
                self.commit_alt_tab();
            }
            UiAction::CycleLayoutMode => {
                let next_mode = self.config.layout_mode.cycle();
                self.config.layout_mode = next_mode;
                self.config.auto_tile = next_mode != LayoutMode::Floating;
                self.save_config_with_feedback();
                self.prepare_active_workspace_for_layout(next_mode);
                self.relayout_active_workspace();
                self.sync_workspace_telemetry_if_needed();
            }
            UiAction::SetLayoutMode(mode) => {
                self.config.layout_mode = mode;
                self.config.auto_tile = mode != LayoutMode::Floating;
                self.save_config_with_feedback();
                self.prepare_active_workspace_for_layout(mode);
                self.relayout_active_workspace();
                self.sync_workspace_telemetry_if_needed();
            }
            UiAction::SelectCategory(cat) => {
                self.ui.selected_category = cat;
                self.ui.selected_custom_category = None;
                self.ui.auto_switched_from_category = None;
                self.ui.app_scroll = 0;
                self.ui.selected_app_row = 0;
            }
            UiAction::SelectCustomCategory(cat) => {
                self.ui.selected_custom_category = Some(cat);
                self.ui.selected_category = AppCategory::All;
                self.ui.auto_switched_from_category = None;
                self.ui.app_scroll = 0;
                self.ui.selected_app_row = 0;
            }
            UiAction::SearchInAllCategories => {
                if self.ui.selected_category != AppCategory::All
                    || self.ui.selected_custom_category.is_some()
                {
                    let prev_custom = self.ui.selected_custom_category.take();
                    self.ui.auto_switched_from_category =
                        Some((self.ui.selected_category, prev_custom));
                    self.ui.selected_category = AppCategory::All;
                    self.ui.app_scroll = 0;
                    self.ui.selected_app_row = 0;
                }
            }
            UiAction::RestorePreviousCategory => {
                if let Some((prev_cat, prev_custom)) = self.ui.auto_switched_from_category.take() {
                    self.ui.selected_category = prev_cat;
                    self.ui.selected_custom_category = prev_custom;
                    self.ui.app_scroll = 0;
                    self.ui.selected_app_row = 0;
                }
            }
            UiAction::ClearSearch => {
                self.ui.search_query.clear();
                self.ui.app_scroll = 0;
                self.ui.selected_app_row = 0;
            }
            UiAction::LaunchApp(idx) => self.launch_app_by_index(idx),
            UiAction::LaunchQuickTerminal => {
                self.ui.close_popup();
                spawn_detached(&self.config.terminal_cmd);
            }
            UiAction::LaunchQuickFiles => {
                self.ui.close_popup();
                self.launch_default_files_app();
            }
            UiAction::LaunchQuickBrowser => {
                self.ui.close_popup();
                let preferred = self.config.browser_cmd.clone();
                if executable_exists(&preferred) {
                    spawn_detached(&preferred);
                } else {
                    for candidate in [
                        "zen-browser",
                        "firefox",
                        "chromium",
                        "google-chrome-stable",
                        "brave",
                    ] {
                        if executable_exists(candidate) {
                            spawn_detached(candidate);
                            break;
                        }
                    }
                }
            }
            UiAction::RescanApps => {
                self.refresh_apps_from_disk();
                self.ui.app_scroll = 0;
            }
            UiAction::SetAccent(name) => {
                self.config.accent_theme = name;
                self.save_config_with_feedback();
            }
            UiAction::SetWallpaperPreset(preset) => {
                self.config.wallpaper_preset = preset;
                self.config.use_custom_wallpaper = false;
                self.wallpaper_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::CycleWallpaperPreset => {
                self.ui.close_popup();
                let pos = WALLPAPER_PRESETS
                    .iter()
                    .position(|p| p.eq_ignore_ascii_case(&self.config.wallpaper_preset))
                    .map(|i| (i + 1) % WALLPAPER_PRESETS.len())
                    .unwrap_or(0);
                self.config.wallpaper_preset = WALLPAPER_PRESETS[pos].to_string();
                self.config.use_custom_wallpaper = false;
                self.wallpaper_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleCustomWallpaper => {
                self.config.use_custom_wallpaper = !self.config.use_custom_wallpaper;
                self.wallpaper_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::TogglePanelPosition => {
                self.config.panel_position = self.config.panel_position.toggle();
                self.save_config_with_feedback();
                self.relayout_active_workspace();
            }
            UiAction::ToggleShelfStyle => {
                self.config.shelf_style = self.config.shelf_style.toggle();
                self.save_config_with_feedback();
                self.relayout_active_workspace();
            }
            UiAction::AdjustPanelHeight(delta) => {
                self.config.panel_height = (self.config.panel_height + delta).clamp(34, 56);
                self.save_config_with_feedback();
                self.relayout_active_workspace();
            }
            UiAction::AdjustBorderWidth(delta) => {
                self.config.border_width = (self.config.border_width + delta).clamp(0, 4);
                self.save_config_with_feedback();
            }
            UiAction::ToggleEdgeSnap => {
                self.config.edge_snap = !self.config.edge_snap;
                self.save_config_with_feedback();
            }
            UiAction::ToggleFocusFollowsMouse => {
                self.config.focus_follows_mouse = !self.config.focus_follows_mouse;
                self.save_config_with_feedback();
            }
            UiAction::ToggleAnimations => {
                self.config.animations_enabled = !self.config.animations_enabled;
                self.save_config_with_feedback();
            }
            UiAction::CycleAnimationSpeed => {
                self.config.animation_speed = if self.config.animation_speed >= 0.34 {
                    0.16
                } else if self.config.animation_speed >= 0.22 {
                    0.36
                } else {
                    0.28
                };
                self.save_config_with_feedback();
            }
            UiAction::ToggleAutoRouteAudioRoles => {
                self.config.auto_route_audio_roles = !self.config.auto_route_audio_roles;
                self.sys.send(SysCommand::SetAutoRouteRoles {
                    enabled: self.config.auto_route_audio_roles,
                });
                self.save_config_with_feedback();
                self.refresh_system_snapshot();
            }
            UiAction::ToggleAutoLaunchTerminal => {
                self.config.auto_launch_terminal_on_login =
                    !self.config.auto_launch_terminal_on_login;
                self.save_config_with_feedback();
            }
            UiAction::ToggleWindowsShortcuts => {
                self.config.windows_shortcuts = !self.config.windows_shortcuts;
                self.save_config_with_feedback();
            }
            UiAction::ToggleShowSystemProcesses => {
                self.config.show_system_processes = !self.config.show_system_processes;
                self.sys.send(SysCommand::SetShowSystemProcesses {
                    enabled: self.config.show_system_processes,
                });
                self.save_config_with_feedback();
                self.refresh_system_snapshot();
            }
            UiAction::CycleRefreshHz => {
                let primary_out = self
                    .display_telemetry
                    .outputs
                    .iter()
                    .find(|o| o.primary)
                    .or_else(|| self.display_telemetry.outputs.first());
                let cur_hz = primary_out
                    .and_then(|o| self.config.monitor_cfg(&o.name))
                    .filter(|m| m.refresh_hz > 0)
                    .map(|m| m.refresh_hz)
                    .unwrap_or(self.config.output_refresh_hz);
                let mut opts: Vec<u32> = vec![0];
                if let Some(out) = primary_out {
                    for &hz in &out.available_hz {
                        if hz > 0 && !opts.contains(&hz) {
                            opts.push(hz);
                        }
                    }
                }
                if opts.len() == 1 {
                    opts.extend([60, 120, 144]);
                }
                let pos = opts
                    .iter()
                    .position(|&h| h == cur_hz)
                    .map(|i| (i + 1) % opts.len())
                    .unwrap_or(1 % opts.len());
                if self.config.confirm_before_display_apply {
                    self.ui.prompt_display_confirm(opts[pos], cur_hz, self.config.vrr_mode);
                } else {
                    self.apply_global_and_primary_refresh(opts[pos]);
                }
            }
            UiAction::ConfirmDisplayChange => {
                if let Some(target_hz) = self.ui.confirm_and_apply_display_immediately() {
                    self.apply_global_and_primary_refresh(target_hz);
                }
            }
            UiAction::KeepDisplayChange => {
                self.ui.keep_display_confirm();
                self.save_config_with_feedback();
            }
            UiAction::CancelRevertDisplayChange => {
                if let Some((prev_hz, prev_vrr)) = self.ui.revert_display_confirm() {
                    self.config.vrr_mode = prev_vrr;
                    self.apply_global_and_primary_refresh(prev_hz);
                }
            }
            UiAction::CycleVrrMode => {
                self.config.vrr_mode = self.config.vrr_mode.cycle();
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleVideoBatterySaver => {
                self.config.video_battery_saver = !self.config.video_battery_saver;
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleLowLatencyMode => {
                self.config.low_latency_mode = !self.config.low_latency_mode;
                self.wake_from_user_input();
                self.display_config_dirty = true;
                self.needs_redraw = true;
                self.save_config_with_feedback();
            }
            UiAction::CycleIdleRefreshHz => {
                self.config.idle_refresh_hz = match self.config.idle_refresh_hz {
                    24 => 10,
                    10 => 0,
                    _ => 24,
                };
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleBatterySaverModeset => {
                self.config.battery_saver_modeset = !self.config.battery_saver_modeset;
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleDimUnfocused => {
                self.config.dim_unfocused_windows = !self.config.dim_unfocused_windows;
                self.save_config_with_feedback();
            }
            UiAction::CycleDynamicBrightnessMode => {
                self.config.dynamic_brightness_mode = self.config.dynamic_brightness_mode.cycle();
                if !self.config.dynamic_brightness_mode.is_active() {
                    self.live_dyn_power_saved_pct = 0;
                    self.live_dyn_gain_pct = 100;
                    self.sync_dynamic_backlight_target(None);
                }
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleVaBurnInGuard => {
                self.config.va_burnin_guard = !self.config.va_burnin_guard;
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleDynamicBacklightSync => {
                self.config.dynamic_power_backlight_sync = !self.config.dynamic_power_backlight_sync;
                if !self.config.dynamic_power_backlight_sync {
                    self.sync_dynamic_backlight_target(None);
                }
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleFreezeHidden => {
                self.config.freeze_hidden_windows = !self.config.freeze_hidden_windows;
                self.wake_workspace_views();
                self.save_config_with_feedback();
            }
            UiAction::CleanRamCacheNow { deep_kernel } => {
                self.perform_periodic_memory_hygiene(true);
                self.sys.send(SysCommand::CleanRamCache { deep_kernel });
                self.refresh_system_snapshot();
            }
            UiAction::MoveWindowNextMonitor => {
                self.move_focused_to_next_monitor();
            }
            UiAction::CycleTerminalApp => {
                let choices: Vec<&str> = ["alacritty", "xfce4-terminal", "konsole", "kitty", "foot"]
                    .into_iter()
                    .filter(|c| executable_exists(c))
                    .collect();
                if !choices.is_empty() {
                    let pos = choices
                        .iter()
                        .position(|c| *c == self.config.terminal_cmd)
                        .map(|i| (i + 1) % choices.len())
                        .unwrap_or(0);
                    self.config.terminal_cmd = choices[pos].to_string();
                    self.save_config_with_feedback();
                }
            }
            UiAction::CycleBrowserApp => {
                let choices: Vec<&str> = [
                    "zen-browser",
                    "firefox",
                    "chromium",
                    "google-chrome-stable",
                    "brave",
                ]
                .into_iter()
                .filter(|c| executable_exists(c))
                .collect();
                if !choices.is_empty() {
                    let pos = choices
                        .iter()
                        .position(|c| *c == self.config.browser_cmd)
                        .map(|i| (i + 1) % choices.len())
                        .unwrap_or(0);
                    self.config.browser_cmd = choices[pos].to_string();
                    self.save_config_with_feedback();
                }
            }
            UiAction::CycleFilesApp => {
                let choices: Vec<&str> = crate::config::SUPPORTED_FILES_APPS
                    .iter()
                    .copied()
                    .filter(|c| executable_exists(c))
                    .collect();
                if !choices.is_empty() {
                    let pos = choices
                        .iter()
                        .position(|c| *c == self.config.files_cmd)
                        .map(|i| (i + 1) % choices.len())
                        .unwrap_or(0);
                    self.config.files_cmd = choices[pos].to_string();
                    self.save_config_with_feedback();
                }
            }
            UiAction::SaveConfigNow => {
                self.save_config_with_feedback();
            }
            UiAction::ResetConfig => {
                self.config = Config::default();
                self.save_config_with_feedback();
                self.wallpaper_dirty = true;
                for win in self.active_space().elements() {
                    Self::window_meta_mut(win).last_configured_rect = None;
                }
                self.relayout_active_workspace();
            }
            UiAction::ReloadConfig => {
                self.config = Config::load_or_create();
                self.apps = scan_desktop_apps();
                self.wallpaper_dirty = true;
                self.ui.close_popup();
                for win in self.active_space().elements() {
                    Self::window_meta_mut(win).last_configured_rect = None;
                }
                self.relayout_active_workspace();
            }
            UiAction::QuitSession => {
                self.persist_hardware_if_dirty();
                if !self.screen_locked {
                    persist_lock_state_marker(false);
                }
                self.notif_svc.shutdown();
                self.update_watcher.shutdown();
                self.should_quit = true;
            }
            UiAction::LockScreen => {
                self.lock_screen();
            }
            UiAction::ToggleNotifications => {
                self.ui.toggle_notifications();
                if self.ui.active_popup == ActivePopup::Notifications {
                    self.notif_svc.mark_all_read();
                    self.refresh_notifications_and_ui_flags();
                }
            }
            UiAction::ToggleDnd => {
                self.config.notifications_dnd = !self.config.notifications_dnd;
                self.save_config_with_feedback();
            }
            UiAction::SelectNotifTab(tab) => {
                self.ui.notif_tab = tab;
                self.ui.notif_scroll = 0;
                self.ui.notif_reply_target = None;
                self.ui.notif_reply_draft.clear();
                self.needs_redraw = true;
            }
            UiAction::ToggleOrganizerExpanded => {
                self.ui.notif_organizer_expanded = !self.ui.notif_organizer_expanded;
                self.needs_redraw = true;
            }
            UiAction::ToggleOrganizerSilenceCategory(cat) => {
                if let Some(pos) = self
                    .config
                    .organized_silenced_categories
                    .iter()
                    .position(|c| c.eq_ignore_ascii_case(&cat))
                {
                    self.config.organized_silenced_categories.remove(pos);
                } else {
                    self.config.organized_silenced_categories.push(cat);
                }
                self.save_config_with_feedback();
            }
            UiAction::ClearNotificationHistory => {
                self.notif_svc.clear_history();
                self.refresh_notifications_and_ui_flags();
            }
            UiAction::DismissNotification(id) => {
                if self.ui.notif_reply_target == Some(id) {
                    self.ui.notif_reply_target = None;
                    self.ui.notif_reply_draft.clear();
                }
                self.notif_svc.dismiss(id);
                self.refresh_notifications_and_ui_flags();
            }
            UiAction::SnoozeNotification { id, secs } => {
                self.notif_svc.snooze(id, secs);
                self.refresh_notifications_and_ui_flags();
            }
            UiAction::UnsnoozeNotification(id) => {
                self.notif_svc.unsnooze_now(id);
                self.refresh_notifications_and_ui_flags();
            }
            UiAction::TogglePriorityConversation(key) => {
                if let Some(pos) = self
                    .config
                    .priority_conversations
                    .iter()
                    .position(|k| k.eq_ignore_ascii_case(&key))
                {
                    self.config.priority_conversations.remove(pos);
                } else {
                    self.config.priority_conversations.push(key);
                }
                self.save_config_with_feedback();
            }
            UiAction::OpenInlineReply(id) => {
                if self.ui.notif_reply_target == Some(id) {
                    self.ui.notif_reply_target = None;
                    self.ui.notif_reply_draft.clear();
                } else {
                    self.ui.notif_reply_target = Some(id);
                    self.ui.notif_reply_draft.clear();
                }
                self.needs_redraw = true;
            }
            UiAction::SendNotificationReply { id, text } => {
                self.ui.notif_reply_target = None;
                self.ui.notif_reply_draft.clear();
                self.notif_svc.send_reply(id, &text);
                self.refresh_notifications_and_ui_flags();
            }
            UiAction::RunSuggestedAction { id, kind, payload } => {
                match kind {
                    SuggestedActionKind::QuickReply => {
                        self.notif_svc.send_reply(id, &payload);
                    }
                    SuggestedActionKind::CopyCode => {
                        copy_text_to_clipboard(&payload);
                        self.notif_svc.mark_read(id);
                    }
                    SuggestedActionKind::OpenUrl => {
                        let url = payload;
                        let _ = std::process::Command::new("xdg-open")
                            .arg(&url)
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .spawn();
                        self.notif_svc.mark_read(id);
                    }
                    SuggestedActionKind::MarkRead => {
                        self.notif_svc.mark_read(id);
                    }
                }
                self.refresh_notifications_and_ui_flags();
            }
            UiAction::ToggleAppNotifDisabled(app_name) => {
                let key = normalize_app_key(&app_name);
                if let Some(pos) = self
                    .config
                    .disabled_notification_apps
                    .iter()
                    .position(|a| normalize_app_key(a) == key)
                {
                    self.config.disabled_notification_apps.remove(pos);
                } else {
                    self.config.disabled_notification_apps.push(key);
                }
                self.save_config_with_feedback();
            }
            UiAction::ToggleAppNotifSilent(app_name) => {
                let key = normalize_app_key(&app_name);
                if let Some(pos) = self
                    .config
                    .silent_notification_apps
                    .iter()
                    .position(|a| normalize_app_key(a) == key)
                {
                    self.config.silent_notification_apps.remove(pos);
                } else {
                    self.config.silent_notification_apps.push(key);
                }
                self.save_config_with_feedback();
            }
            UiAction::ClearNotifications => {
                self.notif_svc.clear_all();
                self.refresh_notifications_and_ui_flags();
            }
            UiAction::InvokeNotificationAction { id, key } => {
                if key == "velox-reload" {
                    self.prompt_reload_with_preflight("Update installed — confirm live reload");
                } else if key == "velox-update-prompt" {
                    self.deactivate_focused_pointer_constraint();
                    self.ui.open_popup(ActivePopup::UpdateAvailable);
                } else if key.starts_with("bt:") {
                    self.execute_ui_action(UiAction::SelectNotifOption { notif_id: id, key });
                } else {
                    self.notif_svc.invoke_action(id, &key);
                    self.notif_svc.dismiss(id);
                    self.refresh_notifications_and_ui_flags();
                }
            }
            UiAction::ToggleNotifExpanded(id) => {
                if !self.ui.expanded_notifs.remove(&id) {
                    self.ui.expanded_notifs.insert(id);
                }
                self.needs_redraw = true;
            }
            UiAction::SelectNotifOption { notif_id, key } => {
                if let Some(rest) = key.strip_prefix("bt:") {
                    if let Some((mac, mode)) = rest.rsplit_once(':') {
                        let dev_name = self
                            .sys_snap
                            .bt_audio_devices
                            .iter()
                            .find(|d| d.mac.eq_ignore_ascii_case(mac))
                            .map(|d| d.name.clone())
                            .unwrap_or_else(|| self.sys_snap.bluetooth_connected_device.clone());
                        let mode_lbl = match mode {
                            "mic_audio" => "Mic + Audio",
                            "audio_only" => "Audio Only",
                            "mic_only" => "Mic Only",
                            _ => "Keep Current Audio",
                        };
                        self.sys.send(SysCommand::ApplyBluetoothAudioMode {
                            mac: mac.to_string(),
                            name: dev_name.clone(),
                            mode: mode.to_string(),
                        });
                        if matches!(mode, "mic_audio" | "audio_only" | "mic_only") {
                            let bt_key = format!("bluez_output.{}", mac.replace(':', "_"));
                            let cur_vol = self.config.saved_volume_pct;
                            let cur_muted = self.config.saved_muted;
                            self.config.remember_device_audio_state(
                                &bt_key,
                                cur_vol,
                                cur_muted,
                                Some(mode),
                            );
                            self.save_config_with_feedback();
                            self.sys.sync_audio_dsp_from_config(&self.config);
                        }
                        let body = if mode == "keep" {
                            "Keeping current audio source".to_string()
                        } else if dev_name.is_empty() {
                            format!("Active audio switched to {mode_lbl}")
                        } else {
                            format!("{dev_name} set to {mode_lbl}")
                        };
                        self.notif_svc
                            .update_notification_options(notif_id, &key, Some(&body));
                        self.refresh_notifications_and_ui_flags();
                        self.refresh_system_snapshot();
                    }
                }
            }
            UiAction::ApplyBluetoothAudioMode { mac, name, mode } => {
                self.ui.bt_codec_prompt = None;
                if matches!(
                    mode.as_str(),
                    "auto" | "mic_audio" | "audio_only" | "mic_only"
                ) {
                    let bt_key = format!("bluez_output.{}", mac.replace(':', "_"));
                    let cur_vol = self.config.saved_volume_pct;
                    let cur_muted = self.config.saved_muted;
                    self.config.remember_device_audio_state(
                        &bt_key,
                        cur_vol,
                        cur_muted,
                        Some(&mode),
                    );
                    self.save_config_with_feedback();
                    self.sys.sync_audio_dsp_from_config(&self.config);
                }
                self.sys.send(SysCommand::ApplyBluetoothAudioMode { mac, name, mode });
                self.refresh_system_snapshot();
                self.needs_redraw = true;
            }
            UiAction::PromptBluetoothCodecSwitch(prompt) => {
                self.ui.bt_codec_prompt = Some(prompt);
                self.needs_redraw = true;
            }
            UiAction::CancelBluetoothCodecSwitch => {
                self.ui.bt_codec_prompt = None;
                self.needs_redraw = true;
            }
            UiAction::ConfirmBluetoothCodecSwitch => {
                if let Some(prompt) = self.ui.bt_codec_prompt.take() {
                    let bt_key = format!("bluez_output.{}", prompt.mac.replace(':', "_"));
                    let remembered_mode = if prompt.target_is_hfp {
                        "mic_audio"
                    } else {
                        "audio_only"
                    };
                    self.config.remember_device_audio_state(
                        &bt_key,
                        self.config.saved_volume_pct,
                        self.config.saved_muted,
                        Some(remembered_mode),
                    );
                    self.save_config_with_feedback();
                    self.sys.sync_audio_dsp_from_config(&self.config);
                    self.sys.send(SysCommand::SetBluetoothCodec {
                        mac: prompt.mac,
                        name: prompt.device_name,
                        profile_id: prompt.target_profile_id,
                        codec_label: prompt.target_codec_label,
                    });
                    self.refresh_system_snapshot();
                    self.needs_redraw = true;
                }
            }
            UiAction::RespondBluetoothPairing {
                prompt_id,
                accepted,
                input,
            } => {
                let effective_input = if accepted && input.is_none() {
                    let trimmed = self.ui.bt_pin_draft.trim();
                    if !trimmed.is_empty() {
                        Some(trimmed.to_string())
                    } else {
                        None
                    }
                } else {
                    input
                };
                self.ui.bt_pin_draft.clear();
                self.sys.send(SysCommand::RespondBluetoothPairing {
                    prompt_id,
                    accepted,
                    input: effective_input,
                });
                self.refresh_system_snapshot();
            }
            UiAction::CheckUpdatesNow => {
                self.manual_update_check_requested = true;
                self.update_watcher.trigger_check();
                self.refresh_notifications_and_ui_flags();
            }
            UiAction::PromptReloadConfirm(reason) => {
                self.prompt_reload_with_preflight(reason);
            }
            UiAction::UpdateDownloadInstall => {
                self.update_watcher.download_and_install();
                self.ui.close_popup();
                self.sync_focused_pointer_constraint();
            }
            UiAction::UpdateDownloadOnly => {
                self.update_watcher.download_only();
                self.ui.close_popup();
                self.sync_focused_pointer_constraint();
            }
            UiAction::UpdateNotNow => {
                if let Some(tag) = self.update_status.github_latest_tag.clone() {
                    self.config.dismissed_update_tag = tag;
                    self.save_config_with_feedback();
                }
                self.ui.close_popup();
                self.sync_focused_pointer_constraint();
            }
            UiAction::AcceptMultitaskSuggestion => {
                self.apply_multitask_suggestion();
            }
            UiAction::DismissMultitaskSuggestion => {
                self.dismiss_multitask_suggestion(true);
            }
            UiAction::KillUnresponsiveApp => {
                self.kill_unresponsive_app();
            }
            UiAction::WaitUnresponsiveApp => {
                self.wait_unresponsive_app();
            }
            UiAction::CancelReloadConfirm => {
                self.ui.close_popup();
                self.sync_focused_pointer_constraint();
            }
            UiAction::SeamlessReloadWm => {
                self.trigger_seamless_reload();
            }
            UiAction::ToggleGamePointerLock => {
                self.config.game_pointer_lock = !self.config.game_pointer_lock;
                self.save_config_with_feedback();
            }
            UiAction::ToggleMouseAccel => {
                self.config.mouse_accel_enabled = !self.config.mouse_accel_enabled;
                self.mouse_config_dirty = true;
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleMouseRawInput => {
                self.config.mouse_raw_input = !self.config.mouse_raw_input;
                self.mouse_config_dirty = true;
                self.display_config_dirty = true;
                self.save_config_with_feedback();
            }
            UiAction::ToggleMouseAntiJump => {
                self.config.mouse_anti_jump = !self.config.mouse_anti_jump;
                self.mouse_filter.reset_motion();
                self.save_config_with_feedback();
            }
            UiAction::ToggleFullscreenTaskbarLock => {
                self.config.lock_fullscreen_taskbar = !self.config.lock_fullscreen_taskbar;
                self.save_config_with_feedback();
            }
            UiAction::ToggleAltTabMonitorScope => {
                self.config.alt_tab_current_monitor_only =
                    !self.config.alt_tab_current_monitor_only;
                let len = self.alt_tab_windows_list().len();
                if len > 0 {
                    self.ui.alt_tab_index = self.ui.alt_tab_index.min(len - 1);
                } else {
                    self.ui.alt_tab_index = 0;
                }
                self.save_config_with_feedback();
            }
            UiAction::CycleMultiMonitorTaskbarMode => {
                self.config.multi_monitor_taskbar = match self.config.multi_monitor_taskbar {
                    MultiMonitorTaskbarMode::PrimaryOnly => {
                        MultiMonitorTaskbarMode::IndependentAll
                    }
                    MultiMonitorTaskbarMode::IndependentAll => {
                        MultiMonitorTaskbarMode::SpannedAcross
                    }
                    MultiMonitorTaskbarMode::SpannedAcross => MultiMonitorTaskbarMode::PrimaryOnly,
                };
                self.ui.clear_extra_panels();
                self.relayout_active_workspace();
                self.save_config_with_feedback();
            }
            UiAction::ToggleTaskbarPerMonitorWindows => {
                self.config.taskbar_per_monitor_windows = !self.config.taskbar_per_monitor_windows;
                self.save_config_with_feedback();
            }
            UiAction::ToggleTaskbarSingleTray => {
                self.config.taskbar_single_tray = !self.config.taskbar_single_tray;
                self.ui.clear_extra_panels();
                self.relayout_active_workspace();
                self.save_config_with_feedback();
            }
            UiAction::ToggleTaskbarDynamicWidth => {
                self.config.taskbar_dynamic_width = !self.config.taskbar_dynamic_width;
                self.save_config_with_feedback();
            }
            UiAction::ToggleTaskbarAppTileStyle => {
                self.config.taskbar_app_tile_style = match self.config.taskbar_app_tile_style {
                    TaskbarAppTileStyle::Expanded => TaskbarAppTileStyle::CompactSmart,
                    TaskbarAppTileStyle::CompactSmart => TaskbarAppTileStyle::Expanded,
                };
                self.save_config_with_feedback();
            }
            UiAction::SystemSuspend => {
                self.ui.close_popup();
                spawn_detached("systemctl suspend");
            }
            UiAction::SystemReboot => {
                self.ui.close_popup();
                spawn_detached("systemctl reboot");
            }
            UiAction::SystemPoweroff => {
                self.ui.close_popup();
                spawn_detached("systemctl poweroff");
            }
            UiAction::ToggleSinkMute(name) => {
                let (_, was_muted) = self.sys_snap.default_output_vol();
                let hw_name = self.sys_snap.effective_hardware_output_sink_name();
                if name == "@DEFAULT_SINK@" || name == hw_name || name == self.sys_snap.default_sink {
                    self.config.saved_muted = Some(!was_muted);
                    self.remember_current_device_audio_state(None);
                    self.save_config_with_feedback();
                    self.sys.sync_audio_dsp_from_config(&self.config);
                }
                self.sys.send(SysCommand::ToggleSinkMute { name });
                self.refresh_system_snapshot();
            }
            UiAction::SetDefaultSink(name) => {
                self.remember_current_device_audio_state(None);
                self.save_config_with_feedback();
                self.sys.sync_audio_dsp_from_config(&self.config);
                self.sys.send(SysCommand::SetDefaultSink { name });
                self.refresh_system_snapshot();
            }
            UiAction::ToggleSourceMute(name) => {
                let (_, was_muted) = self.sys_snap.default_input_vol();
                if name == "@DEFAULT_SOURCE@" || name == self.sys_snap.default_source {
                    self.config.saved_mic_muted = Some(!was_muted);
                    self.save_config_with_feedback();
                }
                self.sys.send(SysCommand::ToggleSourceMute { name });
                self.refresh_system_snapshot();
            }
            UiAction::SetDefaultSource(name) => {
                self.sys.send(SysCommand::SetDefaultSource { name });
                self.refresh_system_snapshot();
            }
            UiAction::ToggleStreamMute { is_input, index } => {
                self.sys.send(SysCommand::ToggleStreamMute { is_input, index });
                self.refresh_system_snapshot();
            }
            UiAction::CycleStreamDevice { is_input, index } => {
                if is_input {
                    let cur_dev = self
                        .sys_snap
                        .source_outputs
                        .iter()
                        .find(|s| s.index == index)
                        .map(|s| s.device_index);
                    let enabled: Vec<_> = self.sys_snap.visible_sources().collect();
                    if !enabled.is_empty() {
                        let next_pos = cur_dev
                            .and_then(|d| enabled.iter().position(|s| s.index == d))
                            .map(|p| (p + 1) % enabled.len())
                            .unwrap_or(0);
                        let target = enabled[next_pos].name.clone();
                        self.sys.send(SysCommand::MoveStream {
                            is_input: true,
                            index,
                            target,
                        });
                    }
                } else {
                    let cur_dev = self
                        .sys_snap
                        .sink_inputs
                        .iter()
                        .find(|s| s.index == index)
                        .map(|s| s.device_index);
                    let enabled: Vec<_> = self.sys_snap.visible_sinks().collect();
                    if !enabled.is_empty() {
                        let next_pos = cur_dev
                            .and_then(|d| enabled.iter().position(|s| s.index == d))
                            .map(|p| (p + 1) % enabled.len())
                            .unwrap_or(0);
                        let target = enabled[next_pos].name.clone();
                        self.sys.send(SysCommand::MoveStream {
                            is_input: false,
                            index,
                            target,
                        });
                    }
                }
            }
            UiAction::CycleInputRoleRouting { is_comms } => {
                let enabled: Vec<_> = self.sys_snap.visible_sources().collect();
                if !enabled.is_empty() {
                    let cur = if is_comms {
                        self.sys_snap.comms_source.as_deref()
                    } else {
                        self.sys_snap.media_source.as_deref()
                    };
                    let next_pos = cur
                        .and_then(|name| enabled.iter().position(|s| s.name == name))
                        .map(|p| (p + 1) % enabled.len())
                        .unwrap_or(0);
                    let target_source = enabled[next_pos].name.clone();
                    if is_comms {
                        self.config.comms_input_device = Some(target_source.clone());
                    } else {
                        self.config.media_input_device = Some(target_source.clone());
                    }
                    self.save_config_with_feedback();
                    self.sys.send(SysCommand::RouteInputRole {
                        is_comms,
                        target_source: Some(target_source),
                    });
                    self.refresh_system_snapshot();
                }
            }
            UiAction::CycleRoleRouting { is_comms } => {
                let enabled: Vec<_> = self.sys_snap.visible_sinks().collect();
                if !enabled.is_empty() {
                    let cur = if is_comms {
                        self.sys_snap.comms_sink.as_deref()
                    } else {
                        self.sys_snap.media_sink.as_deref()
                    };
                    let next_pos = cur
                        .and_then(|name| enabled.iter().position(|s| s.name == name))
                        .map(|p| (p + 1) % enabled.len())
                        .unwrap_or(0);
                    let target_sink = enabled[next_pos].name.clone();
                    if is_comms {
                        self.config.comms_output_device = Some(target_sink.clone());
                    } else {
                        self.config.media_output_device = Some(target_sink.clone());
                    }
                    self.save_config_with_feedback();
                    self.sys.send(SysCommand::RouteRole {
                        is_comms,
                        target_sink: Some(target_sink),
                    });
                    self.refresh_system_snapshot();
                }
            }
            UiAction::AdjustBrightness(delta) => {
                let next = (self.sys_snap.brightness_pct as i32 + delta).clamp(5, 100) as u8;
                self.config.saved_brightness_pct = Some(next);
                self.last_sent_dyn_backlight_pct = None;
                self.live_dyn_hw_backlight_pct = next;
                self.save_config_with_feedback();
                self.sys.send(SysCommand::SetBrightness { pct: next });
                self.refresh_system_snapshot();
            }
            UiAction::AdjustDefaultVol(delta) => {
                let (cur, _) = self.sys_snap.default_output_vol();
                let max_vol = self.config.max_hardware_volume_pct() as i32;
                let next = (cur as i32 + delta).clamp(0, max_vol) as u8;
                self.config.saved_volume_pct = Some(next);
                self.remember_current_device_audio_state(None);
                self.save_config_with_feedback();
                self.sys.sync_audio_dsp_from_config(&self.config);
                self.sys.send(SysCommand::SetSinkVolume {
                    name: "@DEFAULT_SINK@".to_string(),
                    pct: next,
                });
                self.refresh_system_snapshot();
            }
            UiAction::SetPowerProfile(profile) => {
                self.config.saved_power_profile = Some(profile.clone());
                self.save_config_with_feedback();
                self.sys.send(SysCommand::SetPowerProfile { profile });
            }
            UiAction::ToggleWifi => {
                self.ui.wifi_password_target = None;
                zeroize_string(&mut self.ui.wifi_password_draft);
                self.sys.send(SysCommand::ToggleWifi);
            }
            UiAction::ScanWifi => {
                self.sys.send(SysCommand::ScanWifi);
            }
            UiAction::SelectWifiNetwork(ssid) => {
                let net_info = self
                    .sys_snap
                    .wifi_networks
                    .iter()
                    .find(|n| n.ssid == ssid)
                    .cloned();
                let needs_password = net_info.as_ref().is_some_and(|n| {
                    !n.saved && !n.security.eq_ignore_ascii_case("Open") && !n.security.is_empty()
                });
                if needs_password {
                    self.ui.wifi_password_target = Some(ssid);
                    zeroize_string(&mut self.ui.wifi_password_draft);
                } else {
                    self.ui.wifi_password_target = None;
                    zeroize_string(&mut self.ui.wifi_password_draft);
                    self.sys.send(SysCommand::ConnectWifi {
                        ssid,
                        password: None,
                    });
                }
            }
            UiAction::SubmitWifiPassword => {
                if let Some(ssid) = self.ui.wifi_password_target.take() {
                    let pw = std::mem::take(&mut self.ui.wifi_password_draft);
                    self.sys.send(SysCommand::ConnectWifi {
                        ssid,
                        password: if pw.is_empty() { None } else { Some(pw) },
                    });
                }
            }
            UiAction::CancelWifiPassword => {
                self.ui.wifi_password_target = None;
                zeroize_string(&mut self.ui.wifi_password_draft);
            }
            UiAction::DisconnectWifi(ssid) => {
                self.ui.wifi_password_target = None;
                zeroize_string(&mut self.ui.wifi_password_draft);
                self.sys.send(SysCommand::DisconnectWifi {
                    ssid: if ssid.is_empty() { None } else { Some(ssid) },
                });
            }
            UiAction::ForgetWifi(ssid) => {
                if self.ui.wifi_password_target.as_deref() == Some(ssid.as_str()) {
                    self.ui.wifi_password_target = None;
                    zeroize_string(&mut self.ui.wifi_password_draft);
                }
                self.sys.send(SysCommand::ForgetWifi { ssid });
            }
            UiAction::ToggleBluetooth => {
                if matches!(self.ui.active_popup, ActivePopup::ContextMenu { .. }) {
                    self.ui.close_popup();
                }
                let next_on = !self.sys_snap.bluetooth_on;
                self.config.saved_bluetooth_enabled = Some(next_on);
                self.save_config_with_feedback();
                self.sys.send(SysCommand::SetBluetoothPower {
                    enabled: next_on,
                    startup_enforce: false,
                });
                self.refresh_system_snapshot();
                self.needs_redraw = true;
            }
            UiAction::ScanBluetooth => {
                self.sys.send(SysCommand::ScanBluetooth);
                self.refresh_system_snapshot();
            }
            UiAction::ConnectBluetooth(mac) => {
                self.sys.send(SysCommand::ConnectBluetooth { mac });
                self.refresh_system_snapshot();
            }
            UiAction::DisconnectBluetooth(mac) => {
                self.sys.send(SysCommand::DisconnectBluetooth { mac });
                self.refresh_system_snapshot();
            }
            UiAction::ForgetBluetooth(mac) => {
                self.sys.send(SysCommand::ForgetBluetooth { mac });
                self.refresh_system_snapshot();
            }
            UiAction::ToggleBluetoothPopup => {
                self.sys.send(SysCommand::RefreshNow);
                self.ui.toggle_bluetooth_popup();
            }
            UiAction::ToggleMediaPopup => {
                self.sys.send(SysCommand::RefreshNow);
                self.ui.toggle_media_popup();
            }
            UiAction::MediaPlayPause => {
                self.sys.send(SysCommand::MediaPlayPause);
                self.refresh_system_snapshot();
            }
            UiAction::MediaNext => {
                self.sys.send(SysCommand::MediaNext);
            }
            UiAction::MediaPrev => {
                self.sys.send(SysCommand::MediaPrev);
            }
            UiAction::MediaCyclePlayer => {
                self.sys.send(SysCommand::MediaCyclePlayer);
                self.refresh_system_snapshot();
            }
            UiAction::ToggleTaskbarEditMode => {
                self.ui.taskbar_edit_mode = !self.ui.taskbar_edit_mode;
                self.ui.dragging_taskbar_tile = None;
                self.ui.dragging_taskbar_hover_idx = None;
                self.ui.close_popup();
            }
            UiAction::CycleTaskbarAppAlignment => {
                self.config.taskbar_app_alignment = self.config.taskbar_app_alignment.cycle();
                self.save_config_with_feedback();
            }
            UiAction::ToggleTaskbarExpansionMode => {
                self.config.taskbar_expansion_mode = self.config.taskbar_expansion_mode.toggle();
                self.save_config_with_feedback();
            }
            UiAction::BeginTaskbarTileDrag(tile_id) => {
                self.ui.begin_taskbar_tile_drag(tile_id);
            }
            UiAction::OpenBluetoothManager => {
                self.ui.close_popup();
                if executable_exists("blueman-manager") {
                    spawn_detached("blueman-manager");
                }
            }
            UiAction::OpenNetworkEditor => {
                self.ui.close_popup();
                if executable_exists("nm-connection-editor") {
                    spawn_detached("nm-connection-editor");
                }
            }
            UiAction::KillBgProcess { pids, force } => {
                let mut tree = collect_process_tree(&pids, false);
                tree.extend(pids.iter().copied());
                let mut to_close = Vec::new();
                for ws in &self.workspaces {
                    for win in ws.elements() {
                        let matched_wl = win
                            .toplevel()
                            .and_then(|tl| self.display_handle.get_client(tl.wl_surface().id()).ok())
                            .and_then(|c| c.get_credentials(&self.display_handle).ok())
                            .map(|cred| tree.contains(&(cred.pid as u32)))
                            .unwrap_or(false);
                        let matched_x11 = win
                            .x11_surface()
                            .and_then(|x| x.pid())
                            .map(|p| tree.contains(&p))
                            .unwrap_or(false);
                        if matched_wl || matched_x11 {
                            to_close.push(win.clone());
                        }
                    }
                }
                for win in to_close {
                    self.close_window(&win);
                }
                self.sys.send(SysCommand::KillProcess { pids, force });
                self.refresh_system_snapshot();
            }
            UiAction::RefreshSystem => {
                self.sys.send(SysCommand::RefreshNow);
                self.refresh_system_snapshot();
            }
            UiAction::EditLibraryAppInSettings(app_idx) => {
                self.open_settings_for_app(app_idx);
            }
            UiAction::SetLibraryAppCategory(app_idx, cat) => {
                self.apply_library_app_override(app_idx, Some(cat), None, None, None);
            }
            UiAction::ToggleLibraryAppTerminal(app_idx) => {
                let next_term = self
                    .apps
                    .get(app_idx)
                    .map(|a| !a.terminal);
                self.apply_library_app_override(app_idx, None, next_term, None, None);
            }
            UiAction::CycleLibraryAppGameOverride(app_idx) => {
                let next_game = self.apps.get(app_idx).map(|a| match a.is_game_override {
                    None => Some(true),
                    Some(true) => Some(false),
                    Some(false) => None,
                });
                self.apply_library_app_override(app_idx, None, None, next_game, None);
            }
            UiAction::ToggleLibraryAppHidden(app_idx) => {
                let next_hidden = self.apps.get(app_idx).map(|a| !a.hidden);
                self.apply_library_app_override(app_idx, None, None, None, next_hidden);
            }
            UiAction::ToggleQuickTileCustomize => {
                self.ui.customize_quick_tiles = !self.ui.customize_quick_tiles;
            }
            UiAction::OpenQuickTileCustomizer => {
                self.ui.open_popup(ActivePopup::QuickSettings);
                self.ui.customize_quick_tiles = true;
            }
            UiAction::MoveTaskbarQuickTile(tile, delta) => {
                if self.config.move_taskbar_tile(&tile, delta) {
                    self.save_config_with_feedback();
                }
            }
            UiAction::ToggleTaskbarQuickTileVisible(tile) => {
                if self.config.toggle_taskbar_tile_visible(&tile) {
                    self.save_config_with_feedback();
                }
            }
            UiAction::MoveQuickPanelTile(tile, delta) => {
                if self.config.move_quick_panel_tile(&tile, delta) {
                    self.save_config_with_feedback();
                }
            }
            UiAction::ResetTaskbarQuickTiles => {
                self.config.reset_taskbar_tiles();
                self.save_config_with_feedback();
            }
            UiAction::ToggleMinimalViewWindow(idx) => {
                self.ui.close_popup();
                if let Some(win) = self.active_ws_window_at(idx) {
                    self.toggle_minimal_view_for(&win);
                }
            }
            UiAction::StartSliderDrag {
                target,
                rect,
                min,
                max,
            } => {
                self.ui.begin_slider_drag(target.clone(), rect, min, max);
                if let Some((t, val)) = self.ui.update_slider_drag(self.pointer_location) {
                    self.apply_slider_value(&t, val);
                }
            }
            UiAction::LaunchAudioStudioSettings => {
                self.open_settings_tab_app("audio");
            }
        }
        self.needs_redraw = true;
    }

    fn apply_library_app_override(
        &mut self,
        app_idx: usize,
        category: Option<AppCategory>,
        terminal: Option<bool>,
        game_override: Option<Option<bool>>,
        hidden: Option<bool>,
    ) {
        let Some(app) = self.apps.get(app_idx).cloned() else {
            return;
        };
        let mut store = AppLibraryStore::load_or_default();
        if app.is_custom {
            if let Some(custom) = store.custom_apps.iter_mut().find(|c| c.id == app.id) {
                if let Some(cat) = category {
                    custom.category = cat;
                    custom.custom_category = None;
                }
                if let Some(term) = terminal {
                    custom.terminal = term;
                }
                if let Some(g) = game_override {
                    custom.is_game_override = g;
                }
            }
        } else {
            let mut entry = store
                .overrides
                .iter()
                .find(|o| o.id == app.id)
                .cloned()
                .unwrap_or_else(|| AppOverrideEntry {
                    id: app.id.clone(),
                    ..Default::default()
                });
            if let Some(cat) = category {
                entry.category = Some(cat);
                entry.custom_category = Some(String::new());
            }
            if let Some(term) = terminal {
                entry.terminal = Some(term);
            }
            if let Some(g) = game_override {
                entry.is_game_override = g;
            }
            if let Some(h) = hidden {
                entry.hidden = h;
            }
            store.upsert_override(entry);
        }
        if store.save() {
            self.refresh_apps_from_disk();
            if game_override.is_some() {
                for ws in &self.workspaces {
                    for w in ws.elements() {
                        Self::window_meta_mut(w).is_game = None;
                    }
                }
            }
            self.needs_redraw = true;
        }
    }

    fn open_settings_tab_app(&mut self, tab_key: &str) {
        self.ui.close_popup();
        send_settings_cmd(&format!("tab:{tab_key}"));
        let found_settings = (0..NUM_WORKSPACES).find_map(|ws_idx| {
            self.workspaces[ws_idx]
                .elements()
                .find(|w| Self::window_app_id(w).eq_ignore_ascii_case("velox-settings"))
                .cloned()
                .map(|win| (ws_idx, win))
        });
        if let Some((ws_idx, win)) = found_settings {
            self.switch_workspace(ws_idx);
            self.focus_window(Some(win));
            return;
        }
        let bin = std::env::current_exe()
            .ok()
            .map(|p| crate::updates::clean_exe_path(&p))
            .and_then(|p| p.parent().map(|d| d.join("velox-settings")))
            .filter(|p| p.exists())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| {
                if executable_exists("velox-settings") {
                    "velox-settings".to_string()
                } else {
                    self.config.settings_cmd.clone()
                }
            });
        if !bin.is_empty() {
            self.spawn_command_with_env(&[bin, "--tab".to_string(), tab_key.to_string()]);
        } else {
            self.sys.send(SysCommand::RefreshNow);
            self.ui.settings_tab = crate::shell_ui::SettingsTab::Audio;
            self.ui.open_popup(ActivePopup::ControlCenter);
        }
    }

    fn open_settings_for_app(&mut self, app_idx: usize) {
        let Some(app) = self.apps.get(app_idx).cloned() else {
            return;
        };
        self.ui.close_popup();
        send_settings_cmd(&format!("edit-app:{}", app.id));
        let found_settings = (0..NUM_WORKSPACES).find_map(|ws_idx| {
            self.workspaces[ws_idx]
                .elements()
                .find(|w| Self::window_app_id(w).eq_ignore_ascii_case("velox-settings"))
                .cloned()
                .map(|win| (ws_idx, win))
        });
        if let Some((ws_idx, win)) = found_settings {
            self.switch_workspace(ws_idx);
            self.focus_window(Some(win));
            return;
        }
        let bin = std::env::current_exe()
            .ok()
            .map(|p| crate::updates::clean_exe_path(&p))
            .and_then(|p| p.parent().map(|d| d.join("velox-settings")))
            .filter(|p| p.exists())
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| {
                if executable_exists("velox-settings") {
                    "velox-settings".to_string()
                } else {
                    self.config.settings_cmd.clone()
                }
            });
        if !bin.is_empty() {
            self.spawn_command_with_env(&[bin, "--app".to_string(), app.id]);
        }
    }

    pub fn toggle_minimal_view_for(&mut self, win: &Window) {
        let currently_minimal = Self::window_meta(win).minimal_view;
        if currently_minimal {
            self.expand_from_minimal_view(win);
            return;
        }
        let usable = self.usable_rect_for_window(win);
        let cur = self
            .active_space()
            .element_geometry(win)
            .unwrap_or_else(|| Rectangle::new((usable.loc.x + 24, usable.loc.y + 24).into(), (280, 152).into()));
        let card_w = cur.size.w.clamp(220, 310);
        let card_h = cur.size.h.clamp(120, 180);
        let clamped_loc = clamp_rect_to_bounds(
            Rectangle::new(cur.loc, (card_w, card_h).into()),
            usable,
        )
        .loc;
        {
            let mut meta = Self::window_meta_mut(win);
            meta.fullscreen = false;
            meta.maximized = false;
            meta.snapped = None;
            meta.minimal_view = true;
            meta.minimal_slot_size = (card_w, card_h).into();
            meta.minimal_card_sig.clear();
            meta.last_configured_rect = None;
        }
        self.active_space_mut()
            .map_element(win.clone(), clamped_loc, false);
        self.focus_window(Some(win.clone()));
        self.needs_redraw = true;
    }

    pub fn fractional_scale_for_window(&self, win: &Window) -> f64 {
        self.output_for_window(win)
            .or_else(|| self.outputs.first().cloned())
            .map(|o| o.current_scale().fractional_scale())
            .unwrap_or(1.0)
            .clamp(0.75, 4.0)
    }

    pub fn sync_fractional_scale_for_surface(&self, surface: &WlSurface, win: &Window) {
        let scale = self.fractional_scale_for_window(win);
        with_states(surface, |states| {
            with_fractional_scale(states, |fs| {
                fs.set_preferred_scale(scale);
            });
        });
    }

    pub fn sync_fractional_scales(&self) {
        for ws in &self.workspaces {
            for win in ws.elements() {
                if let Some(surf) = Self::window_wl_surface(win) {
                    let scale = self.fractional_scale_for_window(win);
                    with_states(&surf, |states| {
                        with_fractional_scale(states, |fs| {
                            fs.set_preferred_scale(scale);
                        });
                    });
                }
            }
        }
        for output in &self.outputs {
            let scale = output.current_scale().fractional_scale().clamp(0.75, 4.0);
            let map = layer_map_for_output(output);
            for layer in map.layers() {
                with_states(layer.wl_surface(), |states| {
                    with_fractional_scale(states, |fs| {
                        fs.set_preferred_scale(scale);
                    });
                });
            }
        }
    }
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl VeloxState {
    pub fn init_dmabuf(
        &mut self,
        dh: &DisplayHandle,
        feedback: DmabufFeedback,
        formats: Vec<Format>,
    ) {
        if self.dmabuf_global.is_some() {
            return;
        }
        let global = self
            .dmabuf_state
            .create_global_with_default_feedback::<Self>(dh, &feedback);
        self.dmabuf_global = Some(global);
        self.dmabuf_formats = formats;
    }
}

impl DmabufHandler for VeloxState {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let fmt = dmabuf.format();
        let valid_dims = dmabuf.width() > 0 && dmabuf.height() > 0 && dmabuf.num_planes() > 0;
        let supported = valid_dims
            && (self.dmabuf_formats.is_empty()
                || self.dmabuf_formats.contains(&fmt)
                || (fmt.modifier == Modifier::Invalid
                    && self.dmabuf_formats.iter().any(|f| f.code == fmt.code)));
        if supported {
            let _ = notifier.successful::<Self>();
        } else {
            tracing::debug!(?fmt, "Rejected unsupported DMABUF format");
            notifier.failed();
        }
    }
}

impl DrmSyncobjHandler for VeloxState {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.syncobj_state.as_mut()
    }
}

impl PointerConstraintsHandler for VeloxState {
    fn new_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>) {
        if self.ui.is_popup_open() {
            return;
        }
        let focused = self.focused_window();
        let same_win = focused.as_ref().is_some_and(|w| {
            Self::window_wl_surface(w)
                .is_some_and(|root| root == Self::root_wl_surface(surface))
        });
        if same_win {
            with_pointer_constraint(surface, pointer, |constraint| {
                if let Some(c) = constraint {
                    c.activate();
                }
            });
            self.clamp_pointer_to_active_game_bounds();
        }
    }

    fn cursor_position_hint(
        &mut self,
        surface: &WlSurface,
        pointer: &PointerHandle<Self>,
        location: Point<f64, Logical>,
    ) {
        if self.ui.is_popup_open() {
            return;
        }
        let active = with_pointer_constraint(surface, pointer, |constraint| {
            constraint.as_ref().is_some_and(|c| c.is_active())
        });
        if active {
            if let Some((ws_idx, win)) = self.find_window_location(surface) {
                if self.is_window_unresponsive(&win) {
                    return;
                }
                if ws_idx == self.active_workspace {
                    if let Some(loc) = self.active_space().element_location(&win) {
                        let mut next: Point<f64, Logical> =
                            (loc.x as f64 + location.x, loc.y as f64 + location.y).into();
                        if let Some(bounds) = self.active_game_pointer_bounds() {
                            next = (
                                next.x.clamp(
                                    bounds.loc.x as f64,
                                    (bounds.loc.x + bounds.size.w - 1).max(bounds.loc.x) as f64,
                                ),
                                next.y.clamp(
                                    bounds.loc.y as f64,
                                    (bounds.loc.y + bounds.size.h - 1).max(bounds.loc.y) as f64,
                                ),
                            )
                                .into();
                        }
                        self.pointer_location = next;
                        self.cursor_dirty = true;
                    }
                }
            }
        }
    }
}

impl FractionalScaleHandler for VeloxState {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        let scale = self
            .window_for_surface(&surface)
            .map(|w| self.fractional_scale_for_window(&w))
            .or_else(|| {
                self.outputs
                    .first()
                    .map(|o| o.current_scale().fractional_scale())
            })
            .unwrap_or(1.0)
            .clamp(0.75, 4.0);
        with_states(&surface, |states| {
            with_fractional_scale(states, |fs| {
                fs.set_preferred_scale(scale);
            });
        });
    }
}

delegate_dmabuf!(VeloxState);
delegate_drm_syncobj!(VeloxState);
delegate_viewporter!(VeloxState);
delegate_fractional_scale!(VeloxState);
delegate_pointer_constraints!(VeloxState);
delegate_relative_pointer!(VeloxState);

impl ClientData for ClientState {
    fn initialized(&self, client_id: ClientId) {
        tracing::debug!(?client_id, "Wayland client initialized");
    }

    fn disconnected(&self, client_id: ClientId, reason: DisconnectReason) {
        tracing::debug!(?client_id, ?reason, "Wayland client disconnected");
    }
}

fn spawn_pipe_reader_into_slot(read_fd: OwnedFd, slot: Arc<ServerSelectionSlot>, id: u64) {
    std::thread::spawn(move || {
        use std::io::Read;
        let mut file = std::fs::File::from(read_fd);
        let mut out = Vec::new();
        let mut chunk = [0u8; 8192];
        while out.len() < 4 * 1024 * 1024 {
            match file.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => out.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        slot.store(id, out);
    });
}

pub fn new_client_data() -> Arc<ClientState> {
    Arc::new(ClientState::default())
}

fn is_valid_unix_username(user: &str) -> bool {
    !user.is_empty()
        && user.len() <= 64
        && !user.starts_with('-')
        && user
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'$'))
}

fn resolve_current_username() -> Option<String> {
    let uid = unsafe { libc::geteuid() };
    let mut buf_len = 1024usize;
    while buf_len <= 16384 {
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut res: *mut libc::passwd = std::ptr::null_mut();
        let mut buf = vec![0u8; buf_len];
        let rc = unsafe {
            libc::getpwuid_r(
                uid,
                &mut pwd,
                buf.as_mut_ptr() as *mut libc::c_char,
                buf.len(),
                &mut res,
            )
        };
        if rc == libc::ERANGE {
            buf_len *= 2;
            continue;
        }
        if rc == 0 && !res.is_null() && !pwd.pw_name.is_null() {
            if let Ok(name) = unsafe { std::ffi::CStr::from_ptr(pwd.pw_name) }.to_str() {
                if is_valid_unix_username(name) {
                    return Some(name.to_string());
                }
            }
        }
        break;
    }
    std::env::var("USER")
        .ok()
        .filter(|u| is_valid_unix_username(u))
}

fn find_unix_chkpwd_binary() -> Option<&'static std::path::Path> {
    use std::os::unix::fs::PermissionsExt;
    ["/usr/sbin/unix_chkpwd", "/sbin/unix_chkpwd", "/usr/bin/unix_chkpwd"]
        .into_iter()
        .map(std::path::Path::new)
        .find(|p| {
            std::fs::metadata(p)
                .map(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
                .unwrap_or(false)
        })
}

fn verify_user_password_with_checker(
    user: Option<&str>,
    checker: Option<&std::path::Path>,
    password: &str,
) -> Result<bool, &'static str> {
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let Some(user) = user.filter(|u| is_valid_unix_username(u)) else {
        return Err("Unable to resolve account — lock screen failed closed");
    };
    let Some(checker) = checker else {
        return Err("unix_chkpwd missing — switch to LightDM greeter to unlock");
    };
    if password.is_empty() || password.as_bytes().contains(&0) {
        return Ok(false);
    }

    let mut cmd = Command::new(checker);
    cmd.args([user, "nonull"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT, libc::SIGINT] {
                libc::signal(sig, libc::SIG_DFL);
            }
            Ok(())
        });
    }
    let Ok(mut child) = cmd.spawn() else {
        return Err("Could not execute password verifier");
    };

    let mut payload = Vec::with_capacity(password.len() + 1);
    payload.extend_from_slice(password.as_bytes());
    payload.push(0);
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&payload);
    }
    zeroize_bytes(&mut payload);

    Ok(child.wait().map(|s| s.success()).unwrap_or(false))
}

fn verify_user_password_unix_chkpwd(password: &str) -> Result<bool, &'static str> {
    let user = resolve_current_username();
    let checker = find_unix_chkpwd_binary();
    verify_user_password_with_checker(user.as_deref(), checker, password)
}

/// Safely clamps a split-pane minimum dimension against a usable output span (`uw` / `uh`),
/// preventing `min > max` panics when usable spans are under 200px.
pub fn clamp_split_pair_min_dim(min_dim: i32, usable_dim: i32) -> i32 {
    let half_max = (usable_dim / 2).max(1);
    min_dim.clamp(100.min(half_max), half_max)
}

/// Clamps `rect` so its size fits within `bounds` respecting minimum dimensions `(min_w, min_h)`.
pub fn clamp_rect_to_bounds_with_min(
    rect: Rectangle<i32, Logical>,
    bounds: Rectangle<i32, Logical>,
    min_w: i32,
    min_h: i32,
) -> Rectangle<i32, Logical> {
    let bw = bounds.size.w.max(160);
    let bh = bounds.size.h.max(120);
    let eff_min_w = min_w.clamp(120, bw);
    let eff_min_h = min_h.clamp(90, bh);
    let w = rect.size.w.clamp(eff_min_w, bw);
    let h = rect.size.h.clamp(eff_min_h, bh);
    let max_x = bounds.loc.x + (bw - w).max(0);
    let max_y = bounds.loc.y + (bh - h).max(0);
    let x = rect.loc.x.clamp(bounds.loc.x, max_x);
    let y = rect.loc.y.clamp(bounds.loc.y, max_y);
    Rectangle::new((x, y).into(), (w, h).into())
}

/// Clamps `rect` so its size fits within `bounds` and none of its edges extend past `bounds`.
pub fn clamp_rect_to_bounds(
    rect: Rectangle<i32, Logical>,
    bounds: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    clamp_rect_to_bounds_with_min(rect, bounds, 200, 140)
}

/// Returns true when a window is maximized or spans almost the entire usable monitor area
/// (>= 74% width and >= 72% height without being a half/quarter split), so initiating a multitasking split
/// dynamically resizes it alongside the new window.
pub fn is_window_full_sized_for_multitasking(
    rect: Rectangle<i32, Logical>,
    usable: Rectangle<i32, Logical>,
    maximized: bool,
    snapped: Option<SnapZone>,
) -> bool {
    if maximized || snapped == Some(SnapZone::Maximize) {
        return true;
    }
    if snapped.is_some() {
        return false;
    }
    let uw = usable.size.w.max(1) as i64;
    let uh = usable.size.h.max(1) as i64;
    (rect.size.w.max(0) as i64) * 100 >= uw * 74
        && (rect.size.h.max(0) as i64) * 100 >= uh * 72
}

/// Returns the intersection area (in logical pixels squared) between two rectangles, or 0 if disjoint.
pub fn rect_overlap_area(a: Rectangle<i32, Logical>, b: Rectangle<i32, Logical>) -> i64 {
    let x1 = a.loc.x.max(b.loc.x);
    let y1 = a.loc.y.max(b.loc.y);
    let x2 = (a.loc.x + a.size.w).min(b.loc.x + b.size.w);
    let y2 = (a.loc.y + a.size.h).min(b.loc.y + b.size.h);
    ((x2 - x1).max(0) as i64) * ((y2 - y1).max(0) as i64)
}

/// Computes a balanced centered fallback window rectangle strictly within `usable`.
pub fn fallback_rect_for_usable(usable: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
    let margin_w = if usable.size.w > 240 { 32 } else { 0 };
    let margin_h = if usable.size.h > 200 { 32 } else { 0 };
    let avail_w = (usable.size.w - margin_w).max(160);
    let avail_h = (usable.size.h - margin_h).max(120);
    let w = (usable.size.w * 64 / 100).clamp(460.min(avail_w), avail_w);
    let h = (usable.size.h * 70 / 100).clamp(320.min(avail_h), avail_h);
    let x = usable.loc.x + ((usable.size.w - w) / 2).max(0);
    let y = usable.loc.y + ((usable.size.h - h) / 2).max(0);
    clamp_rect_to_bounds(Rectangle::new((x, y).into(), (w, h).into()), usable)
}

#[cfg(test)]
mod tests {
    use smithay::utils::{Logical, Rectangle};

    use super::{
        clamp_rect_to_bounds, fallback_rect_for_usable, resolve_current_username,
        verify_user_password_with_checker, zeroize_bytes, zeroize_string, VeloxState, WindowMeta,
    };

    #[test]
    fn window_meta_defaults_non_pinned_and_unordered() {
        let meta = WindowMeta::default();
        assert!(!meta.always_on_top);
        assert_eq!(meta.taskbar_order, 0);
        assert!(!meta.minimized);
        assert_eq!(meta.restore_clamp_commits, 0);
    }

    #[test]
    fn clamp_rect_to_bounds_pulls_offscreen_and_oversized_windows_inside_usable() {
        let primary = Rectangle::<i32, Logical>::new((0, 48).into(), (1920, 1032).into());

        // Right & bottom overflow (e.g. window extends beyond display border on unfullscreen)
        let overflow_rb = clamp_rect_to_bounds(
            Rectangle::new((1500, 800).into(), (800, 600).into()),
            primary,
        );
        assert_eq!(overflow_rb, Rectangle::new((1120, 480).into(), (800, 600).into()));

        // Negative / behind top panel
        let overflow_tl = clamp_rect_to_bounds(
            Rectangle::new((-180, 10).into(), (900, 700).into()),
            primary,
        );
        assert_eq!(overflow_tl, Rectangle::new((0, 48).into(), (900, 700).into()));

        // Fullscreen size exiting fullscreen clamps cleanly to usable
        let fs_exit = clamp_rect_to_bounds(
            Rectangle::new((0, 0).into(), (1920, 1080).into()),
            primary,
        );
        assert_eq!(fs_exit, primary);

        // Secondary monitor with extended stale coordinates
        let secondary = Rectangle::<i32, Logical>::new((1920, 0).into(), (2560, 1440).into());
        let far_offscreen = clamp_rect_to_bounds(
            Rectangle::new((4200, 1200).into(), (1000, 800).into()),
            secondary,
        );
        assert_eq!(
            far_offscreen,
            Rectangle::new((3480, 640).into(), (1000, 800).into())
        );

        let enforced_min = super::clamp_rect_to_bounds_with_min(
            Rectangle::new((100, 100).into(), (120, 80).into()),
            primary,
            420,
            300,
        );
        assert_eq!(enforced_min, Rectangle::new((100, 100).into(), (420, 300).into()));
    }

    #[test]
    fn fallback_rect_for_usable_stays_centered_within_monitor() {
        for usable in [
            Rectangle::<i32, Logical>::new((0, 48).into(), (1920, 1032).into()),
            Rectangle::<i32, Logical>::new((1920, 0).into(), (1920, 1080).into()),
            Rectangle::<i32, Logical>::new((0, 48).into(), (320, 240).into()),
        ] {
            let r = fallback_rect_for_usable(usable);
            assert!(r.loc.x >= usable.loc.x);
            assert!(r.loc.y >= usable.loc.y);
            assert!(r.loc.x + r.size.w <= usable.loc.x + usable.size.w);
            assert!(r.loc.y + r.size.h <= usable.loc.y + usable.size.h);
        }
    }

    #[test]
    fn cadence_tracker_handles_144hz_quantized_60fps_and_secondary_surfaces() {
        use super::CommitCadenceTracker;
        use std::time::{Duration, Instant};

        let mut tracker = CommitCadenceTracker::default();
        let mut t = Instant::now();
        // Alternating 13.89ms and 20.83ms commits (real 60fps video quantized onto 144Hz scanouts)
        // interleaved with periodic UI overlay commits on surface 202 must cleanly lock to 60 fps.
        for i in 0..24 {
            let step_us = if i % 2 == 0 { 13_889 } else { 20_833 };
            t += Duration::from_micros(step_us);
            tracker.record_commit_at(101, 1280 * 720, false, false, t);
            if i % 4 == 0 {
                tracker.record_commit_at(202, 500 * 220, false, false, t + Duration::from_millis(8));
            }
        }
        assert_eq!(tracker.detected_video_fps, 60);

        // Game surfaces must clear game cadence instead of dropping refresh rate.
        let mut game_tracker = CommitCadenceTracker::default();
        let mut gt = Instant::now();
        for _ in 0..20 {
            gt += Duration::from_micros(16_667);
            game_tracker.record_commit_at(303, 1920 * 1080, false, true, gt);
        }
        assert_eq!(game_tracker.detected_video_fps, 0);
    }

    #[test]
    fn minimal_view_triggers_when_slot_too_small_or_below_client_min_size() {
        use super::VeloxState;
        use smithay::utils::Size;

        assert!(!VeloxState::should_use_minimal_view(
            Size::from((640, 420)),
            Size::from((300, 200)),
        ));
        assert!(VeloxState::should_use_minimal_view(
            Size::from((310, 420)),
            Size::default(),
        ));
        assert!(VeloxState::should_use_minimal_view(
            Size::from((420, 200)),
            Size::default(),
        ));
        // Client declaring larger min_size than tile slot activates Minimal View instead of clipping
        assert!(VeloxState::should_use_minimal_view(
            Size::from((500, 400)),
            Size::from((600, 450)),
        ));

        // Maximized, fullscreen, or cleared windows must never remain in Minimal View.
        let mut meta = super::WindowMeta::default();
        meta.minimal_view = true;
        meta.minimal_slot_size = Size::from((910, 1360));
        assert!(VeloxState::meta_is_minimal_active(&meta, true));
        meta.maximized = true;
        assert!(!VeloxState::meta_is_minimal_active(&meta, true));
        meta.maximized = false;
        VeloxState::clear_minimal_view_state(&mut meta);
        assert!(!meta.minimal_view);
        assert_eq!(meta.minimal_slot_size, Size::from((0, 0)));

        // Expanding from Minimal View on 2560x1440 uses proportional size / client min_size, not 560x400.
        let usable_1440p = Rectangle::new((0, 0).into(), (2560, 1380).into());
        let steam_min = Size::from((1012, 600));
        let expanded_default = VeloxState::compute_minimal_expand_rect(
            usable_1440p,
            (100, 100).into(),
            None,
            steam_min,
        );
        assert!(expanded_default.size.w >= 1600 && expanded_default.size.h >= 900);
        let restored = VeloxState::compute_minimal_expand_rect(
            usable_1440p,
            (100, 100).into(),
            Some(Rectangle::new((120, 80).into(), (1920, 1120).into())),
            steam_min,
        );
        assert_eq!(restored.size, Size::from((1920, 1120)));
    }

    #[test]
    fn detects_full_sized_and_maximized_windows_for_dynamic_multitasking() {
        use super::{is_window_full_sized_for_multitasking, SnapZone};

        let usable = Rectangle::<i32, Logical>::new((0, 48).into(), (1920, 1032).into());
        assert!(is_window_full_sized_for_multitasking(
            Rectangle::new((0, 48).into(), (800, 600).into()),
            usable,
            true,
            None,
        ));
        assert!(is_window_full_sized_for_multitasking(
            Rectangle::new((10, 58).into(), (1880, 1000).into()),
            usable,
            false,
            None,
        ));
        assert!(!is_window_full_sized_for_multitasking(
            Rectangle::new((10, 58).into(), (945, 1012).into()),
            usable,
            false,
            Some(SnapZone::LeftHalf),
        ));
        assert!(is_window_full_sized_for_multitasking(
            Rectangle::new((200, 120).into(), (1500, 780).into()),
            usable,
            false,
            None,
        ));
        assert_eq!(
            super::VeloxState::companion_quarter_for_half_and_target(
                SnapZone::RightHalf,
                SnapZone::TopRight
            ),
            Some(SnapZone::BottomRight)
        );
    }

    #[test]
    fn video_aware_idle_dim_targets_keep_video_bright_and_inhibit_sleep() {
        use super::rect_overlap_area;
        use crate::dynamic_display::{compute_progressive_idle_plan, IdleDimStage};

        // Video playing + idle_dim_secs=300: screen theater dim waits ~90s (never 8s!).
        let p_early = compute_progressive_idle_plan(14, 300, 600, true, true, true, 0.86, false);
        assert!(!p_early.stage.is_idle_dimmed());
        assert_eq!(p_early.theater_dim_alpha, 0.0);
        assert!(!p_early.sleep_due);

        let p_theater = compute_progressive_idle_plan(95, 300, 600, true, true, true, 0.86, false);
        assert_eq!(p_theater.stage, IdleDimStage::VideoTheater);
        assert!(p_theater.theater_dim_alpha > 0.5);
        assert!(!p_theater.sleep_due);

        // Video playing + only 120s idle_dim_secs -> theater kicks in after ~45s.
        let p_short = compute_progressive_idle_plan(50, 120, 300, true, true, true, 0.86, false);
        assert_eq!(p_short.stage, IdleDimStage::VideoTheater);
        assert!(!p_short.sleep_due);

        // Disabled (idle_dim_secs=0) keeps both idle dim & theater dim off cleanly.
        let p_off = compute_progressive_idle_plan(20, 0, 0, true, true, true, 0.86, false);
        assert_eq!(p_off.stage, IdleDimStage::Active);
        assert_eq!(p_off.theater_dim_alpha, 0.0);

        // Taskbar gentle soft-fade waits smoothly (~120s for 5 min idle_dim) instead of startling early.
        assert_eq!(
            compute_progressive_idle_plan(25, 300, 900, true, false, true, 0.86, false).taskbar_dim_alpha,
            0.0
        );
        assert!(
            compute_progressive_idle_plan(125, 300, 900, true, false, true, 0.86, false).taskbar_dim_alpha
                > 0.1
        );
        assert_eq!(
            compute_progressive_idle_plan(125, 300, 900, true, false, true, 0.86, true).taskbar_dim_alpha,
            0.0
        );

        // No video playing + idle past pre-dim, deep-dim & sleep thresholds trigger progressive VA-safe steps.
        let p_deep = compute_progressive_idle_plan(15, 10, 300, true, false, true, 0.86, false);
        assert!(p_deep.stage.is_idle_dimmed() && !p_deep.sleep_due);
        let p_pre = compute_progressive_idle_plan(260, 300, 900, true, false, true, 0.86, false);
        assert_eq!(p_pre.stage, IdleDimStage::PreDim);
        let p_sleep = compute_progressive_idle_plan(305, 10, 300, true, false, true, 0.86, false);
        assert!(p_sleep.stage.is_idle_dimmed() && p_sleep.sleep_due);

        let a = Rectangle::<i32, Logical>::new((0, 0).into(), (950, 1000).into());
        let b = Rectangle::<i32, Logical>::new((960, 0).into(), (950, 1000).into());
        assert_eq!(rect_overlap_area(a, b), 0);
        let c = Rectangle::<i32, Logical>::new((900, 100).into(), (200, 300).into());
        assert_eq!(rect_overlap_area(a, c), 50 * 300);
    }

    #[test]
    fn game_exclusions_and_multitask_suggestion_rate_limit_work_cleanly() {
        use super::VeloxState;
        use std::collections::HashSet;
        use std::time::{Duration, Instant};

        assert!(VeloxState::excluded_non_game_name("zen-browser"));
        assert!(VeloxState::excluded_non_game_name("zen-alpha"));
        assert!(VeloxState::excluded_non_game_name("firefox-esr"));
        assert!(VeloxState::excluded_non_game_name("discord"));
        assert!(VeloxState::excluded_non_game_name("alacritty"));
        assert!(VeloxState::excluded_non_game_name("mpv"));
        assert!(VeloxState::excluded_non_game_name("steamwebhelper"));
        assert!(!VeloxState::excluded_non_game_name("cs2"));
        assert!(!VeloxState::excluded_non_game_name("steam_app_730"));

        let usable = Rectangle::<i32, Logical>::new((0, 48).into(), (1920, 1032).into());
        let big = Rectangle::<i32, Logical>::new((20, 60).into(), (1400, 900).into());
        let normal = Rectangle::<i32, Logical>::new((120, 120).into(), (800, 600).into());
        let tiny_dialog = Rectangle::<i32, Logical>::new((200, 200).into(), (300, 200).into());
        let non_overlap_a = Rectangle::<i32, Logical>::new((40, 80).into(), (420, 320).into());
        let non_overlap_b = Rectangle::<i32, Logical>::new((600, 80).into(), (420, 320).into());

        let now = Instant::now();
        let cooldown = Duration::from_secs(90);
        let mut dismissed = HashSet::new();

        // Eligible overlapping large pair on cold state triggers suggestion.
        assert!(VeloxState::should_suggest_multitask_pair(
            None,
            now,
            cooldown,
            &dismissed,
            (10, 20),
            big,
            normal,
            usable,
            false,
        ));
        // Cooldown suppresses back-to-back suggestions.
        assert!(!VeloxState::should_suggest_multitask_pair(
            Some(now - Duration::from_secs(30)),
            now,
            cooldown,
            &dismissed,
            (10, 21),
            big,
            normal,
            usable,
            false,
        ));
        // Past cooldown is eligible again unless pair was dismissed (order-insensitive).
        assert!(VeloxState::should_suggest_multitask_pair(
            Some(now - Duration::from_secs(95)),
            now,
            cooldown,
            &dismissed,
            (10, 21),
            big,
            normal,
            usable,
            false,
        ));
        dismissed.insert((10, 20));
        assert!(!VeloxState::should_suggest_multitask_pair(
            None,
            now,
            cooldown,
            &dismissed,
            (20, 10),
            big,
            normal,
            usable,
            false,
        ));
        // Small dialogs and non-overlapping small windows do not spam suggestions.
        assert!(!VeloxState::should_suggest_multitask_pair(
            None,
            now,
            cooldown,
            &HashSet::new(),
            (1, 2),
            big,
            tiny_dialog,
            usable,
            false,
        ));
        assert!(!VeloxState::should_suggest_multitask_pair(
            None,
            now,
            cooldown,
            &HashSet::new(),
            (3, 4),
            non_overlap_a,
            non_overlap_b,
            usable,
            false,
        ));
    }

    #[test]
    fn narrow_split_pair_min_dim_never_panics() {
        for usable_dim in [0, 1, 120, 160, 199, 200, 1920, 2560] {
            for min_dim in [80, 100, 260, 600, 1400] {
                let eff = super::clamp_split_pair_min_dim(min_dim, usable_dim);
                assert!(eff >= 1);
                assert!(eff <= (usable_dim / 2).max(1));
            }
        }
        let tiny = Rectangle::<i32, Logical>::new((0, 0).into(), (160, 160).into());
        let clamped = super::clamp_rect_to_bounds_with_min(
            Rectangle::new((-20, -20).into(), (800, 800).into()),
            tiny,
            320,
            240,
        );
        assert_eq!(clamped, tiny);
    }

    #[test]
    fn proton_ue4_and_bussim_game_detection_and_fullscreen_confinement_work() {
        use super::VeloxState;

        assert!(VeloxState::app_or_title_matches_game_tokens(
            "unrealwindow",
            "bus simulator 18"
        ));
        assert!(VeloxState::app_or_title_matches_game_tokens(
            "bussimulator18-win64-shipping.exe",
            "bus simulator 18"
        ));
        assert!(!VeloxState::app_or_title_matches_game_tokens(
            "firefox",
            "youtube"
        ));

        // Fullscreen non-excluded app/game confines pointer on monitor; browsers/video players do not.
        assert!(VeloxState::fullscreen_window_should_confine(
            true, true, false, true, "steam_app_515180", false
        ));
        assert!(VeloxState::fullscreen_window_should_confine(
            false, true, false, true, "bussimulator18", false
        ));
        assert!(!VeloxState::fullscreen_window_should_confine(
            false, true, false, true, "firefox", true
        ));
        assert!(!VeloxState::fullscreen_window_should_confine(
            false, true, false, true, "mpv", false
        ));
        assert!(!VeloxState::fullscreen_window_should_confine(
            false, true, false, true, "discord", false
        ));

        // Unrelated background apps cannot steal focus while a fullscreen game is active,
        // but Proton/Wine child game windows (e.g. steam:proton -> GenshinImpact.exe) or
        // newly launched fullscreen game windows are allowed to take focus cleanly.
        assert!(VeloxState::should_block_background_focus_steal_pair(
            Some(4242),
            "steam_app_515180",
            Some(9001),
            "discord",
            false,
            false,
            false,
        ));
        assert!(VeloxState::should_block_background_focus_steal_pair(
            Some(4242),
            "bussimulator18",
            Some(9002),
            "steamwebhelper",
            false,
            false,
            false,
        ));
        assert!(!VeloxState::should_block_background_focus_steal_pair(
            Some(12),
            "steam:proton",
            Some(45),
            "genshinimpact.exe",
            false,
            true,
            false,
        ));
        assert!(VeloxState::should_block_background_focus_steal_pair(
            Some(12),
            "steam:proton",
            Some(15),
            "steamwebhelper",
            false,
            false,
            true,
        ));
        assert!(!VeloxState::should_block_background_focus_steal_pair(
            Some(4242),
            "bussimulator18",
            Some(4242),
            "bussimulator18",
            false,
            true,
            true,
        ));

        // Frozen X11/Proton game detection allows anti-cheat/shader compilation while triggering
        // reliably for wedged apps (>=10s/8s regular, >=30s/25s game) and fast on close requests.
        assert_eq!(
            VeloxState::x11_unresponsive_wait_secs(None, 200, None, false, false),
            None
        );
        assert_eq!(
            VeloxState::x11_unresponsive_wait_secs(None, 9, Some(8), false, false),
            None
        );
        assert_eq!(
            VeloxState::x11_unresponsive_wait_secs(None, 12, Some(8), false, false),
            Some(12)
        );
        assert_eq!(
            VeloxState::x11_unresponsive_wait_secs(None, 12, Some(8), false, true),
            None
        );
        assert_eq!(
            VeloxState::x11_unresponsive_wait_secs(None, 30, Some(25), false, true),
            Some(30)
        );
        assert_eq!(
            VeloxState::x11_unresponsive_wait_secs(None, 65, Some(50), false, true),
            Some(65)
        );
        assert_eq!(
            VeloxState::x11_unresponsive_wait_secs(Some(5), 6, None, false, true),
            Some(5)
        );
        assert_eq!(
            VeloxState::x11_unresponsive_wait_secs(None, 14, None, true, false),
            Some(14)
        );
        assert!(!VeloxState::is_verified_host_x11_pid(2, "steam:proton", true));

        // Game WebView/verification overlays (e.g. Genshin ZFBrowser/Wine dialogs) match tokens
        // and only interactive override-redirect dialogs/normal popups receive keyboard focus.
        assert!(VeloxState::app_or_title_matches_game_tokens("zfbrowser", ""));
        assert!(VeloxState::app_or_title_matches_game_tokens("hoyopass", ""));
        assert!(VeloxState::is_focusable_x11_override_redirect_parts(
            Some(smithay::xwayland::xwm::WmWindowType::Dialog),
            480,
            360,
            Some(true),
        ));
        assert!(VeloxState::is_focusable_x11_override_redirect_parts(
            None, 420, 300, None
        ));
        assert!(!VeloxState::is_focusable_x11_override_redirect_parts(
            Some(smithay::xwayland::xwm::WmWindowType::Tooltip),
            480,
            360,
            Some(true),
        ));
        assert!(!VeloxState::is_focusable_x11_override_redirect_parts(
            Some(smithay::xwayland::xwm::WmWindowType::PopupMenu),
            240,
            220,
            Some(true),
        ));
        assert!(!VeloxState::is_focusable_x11_override_redirect_parts(
            Some(smithay::xwayland::xwm::WmWindowType::Normal),
            480,
            360,
            Some(false),
        ));
        assert!(!VeloxState::is_focusable_x11_override_redirect_for_output(
            None,
            2560,
            1440,
            Some(true),
            Some((2560, 1440).into()),
        ));
        assert!(VeloxState::is_focusable_x11_override_redirect_for_output(
            None,
            480,
            360,
            Some(true),
            Some((2560, 1440).into()),
        ));
    }

    #[test]
    fn built_in_lock_auth_fails_closed_and_zeroizes_secret_buffers() {
        use std::path::Path;

        let ok_bin = Path::new("/bin/true");
        assert!(verify_user_password_with_checker(None, Some(ok_bin), "secret").is_err());
        assert!(verify_user_password_with_checker(Some(""), Some(ok_bin), "secret").is_err());
        assert!(verify_user_password_with_checker(Some("-root"), Some(ok_bin), "secret").is_err());
        assert!(verify_user_password_with_checker(Some("simun\n"), Some(ok_bin), "secret").is_err());
        assert!(verify_user_password_with_checker(Some("simun"), None, "secret").is_err());

        // Reject invalid inputs and fail closed whenever checker execution cannot verify.
        assert!(
            verify_user_password_with_checker(
                Some("simun"),
                Some(Path::new("/nonexistent/unix_chkpwd")),
                "secret"
            )
            .is_err()
        );
        // Never unlock on empty password or embedded NUL byte even if helper exits 0.
        assert_eq!(verify_user_password_with_checker(Some("simun"), Some(ok_bin), ""), Ok(false));
        assert_eq!(
            verify_user_password_with_checker(Some("simun"), Some(ok_bin), "pass\0word"),
            Ok(false)
        );
        assert!(resolve_current_username().is_some());

        // Zeroization must scrub the full allocated capacity so cleared/popped secrets do not persist.
        let mut s = String::from("SuperSecret#2026");
        let cap = s.capacity();
        zeroize_string(&mut s);
        assert!(s.is_empty());
        assert_eq!(s.capacity(), cap);
        unsafe {
            let cleared = std::slice::from_raw_parts(s.as_ptr(), cap);
            assert!(cleared.iter().all(|&b| b == 0));
        }

        let mut buf = b"hunter2".to_vec();
        zeroize_bytes(&mut buf);
        assert!(buf.iter().all(|&b| b == 0));

        // VT reactivation and IPC command filtering must not clear an active built-in lock.
        assert!(VeloxState::lock_state_on_vt_activate(true));
        assert!(!VeloxState::lock_state_on_vt_activate(false));
        assert!(VeloxState::external_cmd_allowed_while_locked("lock-builtin"));
        assert!(VeloxState::external_cmd_allowed_while_locked("lock-builtin-warn:timeout"));
        assert!(!VeloxState::external_cmd_allowed_while_locked("reload-now"));
        assert!(!VeloxState::external_cmd_allowed_while_locked("confirm-reload"));
        assert!(!VeloxState::external_cmd_allowed_while_locked("lock-screen"));
        assert!(!VeloxState::external_cmd_allowed_while_locked("dsp-target:alsa_output.pci"));
    }

    #[test]
    fn file_operation_dialogs_and_file_pickers_are_excluded_from_multitasking() {
        use smithay::utils::Size;
        use smithay::xwayland::xwm::WmWindowType;

        let usable = Size::from((1920, 1032));
        let normal_min = Size::from((0, 0));
        let normal_max = Size::from((0, 0));

        // Thunar / Dolphin copy, move, rename, conflict, and properties windows (even with no parent!)
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "thunar",
            "File Operation Progress",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "org.kde.dolphin",
            "Copying — Dolphin",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "org.kde.dolphin",
            "File Already Exists — Dolphin",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "nautilus",
            "File Operations",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "org.kde.impl.portal.desktop.kde",
            "Select File",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "org.freedesktop.impl.portal.desktop.kde",
            "Open",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "zen-browser",
            "Save As — Zen Browser",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            true,
            false,
            None,
            "custom-app",
            "Normal Title",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            Some(WmWindowType::Dialog),
            "custom-app",
            "Prompt",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "custom-app",
            "Small bounded modal",
            Size::from((360, 200)),
            Size::from((640, 420)),
            usable,
        ));

        // Normal file manager windows, browsers, and emulators remain regular windows for multitasking.
        assert!(!VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "thunar",
            "Downloads - Thunar",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(!VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "org.kde.dolphin",
            "Home — Dolphin",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(!VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "zen-browser",
            "Copying files on Linux — Zen Browser",
            normal_min,
            normal_max,
            usable,
        ));
        assert!(!VeloxState::is_dialog_or_utility_window_parts(
            false,
            false,
            None,
            "dolphin-emu",
            "Copying Shader Cache",
            normal_min,
            normal_max,
            usable,
        ));
    }
}
