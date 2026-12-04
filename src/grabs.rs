use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

use smithay::{
    backend::input::ButtonState,
    desktop::Window,
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent,
        GesturePinchBeginEvent, GesturePinchEndEvent, GesturePinchUpdateEvent,
        GestureSwipeBeginEvent, GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData,
        MotionEvent, PointerGrab, PointerInnerHandle, RelativeMotionEvent,
    },
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel,
    utils::{Logical, Point, Rectangle, Size},
    wayland::{compositor::with_states, shell::xdg::SurfaceCachedState},
};

use crate::state::{SnapPreviewBox, SnapPreviewRole, VeloxState};
pub use crate::updates::SnapZone;

/// Computes which snap zone the pointer is currently hovering near screen edges.
/// Supports 4 quarters (`TopLeft`, `TopRight`, `BottomLeft`, `BottomRight`),
/// 4 halves (`LeftHalf`, `RightHalf`, `TopHalf`, `BottomHalf`), and `Maximize` (top center).
pub fn snap_zone_for_point(
    pos: Point<f64, Logical>,
    usable: Rectangle<i32, Logical>,
) -> Option<SnapZone> {
    let margin_x = 28.0;
    let margin_y = 32.0;
    let x = pos.x;
    let y = pos.y;
    let left = usable.loc.x as f64;
    let top = usable.loc.y as f64;
    let right = (usable.loc.x + usable.size.w) as f64;
    let bottom = (usable.loc.y + usable.size.h) as f64;
    let width = (usable.size.w as f64).max(1.0);
    let height = (usable.size.h as f64).max(1.0);
    let corner_x = (width * 0.125).clamp(160.0, 290.0);
    let corner_y = (height * 0.25).clamp(160.0, 280.0);
    let inner_corner = 84.0;

    let near_left = x <= left + margin_x;
    let near_right = x >= right - margin_x;
    let near_top = y <= top + margin_y;
    let near_bottom = y >= bottom - margin_y;

    let in_tl_box = x <= left + inner_corner && y <= top + inner_corner;
    let in_tr_box = x >= right - inner_corner && y <= top + inner_corner;
    let in_bl_box = x <= left + inner_corner && y >= bottom - inner_corner;
    let in_br_box = x >= right - inner_corner && y >= bottom - inner_corner;

    if (near_left && y <= top + corner_y) || (near_top && x <= left + corner_x) || in_tl_box {
        Some(SnapZone::TopLeft)
    } else if (near_right && y <= top + corner_y)
        || (near_top && x >= right - corner_x)
        || in_tr_box
    {
        Some(SnapZone::TopRight)
    } else if (near_left && y >= bottom - corner_y)
        || (near_bottom && x <= left + corner_x)
        || in_bl_box
    {
        Some(SnapZone::BottomLeft)
    } else if (near_right && y >= bottom - corner_y)
        || (near_bottom && x >= right - corner_x)
        || in_br_box
    {
        Some(SnapZone::BottomRight)
    } else if near_top {
        let quarter_band = (width * 0.21).max(corner_x + 16.0);
        if x < left + quarter_band || x > right - quarter_band {
            Some(SnapZone::TopHalf)
        } else {
            Some(SnapZone::Maximize)
        }
    } else if near_bottom {
        Some(SnapZone::BottomHalf)
    } else if near_left {
        Some(SnapZone::LeftHalf)
    } else if near_right {
        Some(SnapZone::RightHalf)
    } else {
        None
    }
}

/// Returns the ideal complementary snap zone for an already-open full-sized window when `zone`
/// is snapped on the same monitor.
pub fn complementary_snap_zone(zone: SnapZone) -> Option<SnapZone> {
    match zone {
        SnapZone::LeftHalf | SnapZone::TopLeft | SnapZone::BottomLeft => Some(SnapZone::RightHalf),
        SnapZone::RightHalf | SnapZone::TopRight | SnapZone::BottomRight => Some(SnapZone::LeftHalf),
        SnapZone::TopHalf => Some(SnapZone::BottomHalf),
        SnapZone::BottomHalf => Some(SnapZone::TopHalf),
        SnapZone::Maximize => None,
    }
}

/// Computes the exact non-overlapping complementary rectangle for a full-sized companion window
/// next to `primary_rect` within `usable`.
pub fn complementary_rect_for_snap(
    zone: SnapZone,
    primary_rect: Rectangle<i32, Logical>,
    usable: Rectangle<i32, Logical>,
    gap: i32,
    min_w: i32,
    min_h: i32,
) -> Option<(SnapZone, Rectangle<i32, Logical>)> {
    let comp_zone = complementary_snap_zone(zone)?;
    let ux = usable.loc.x + gap;
    let uy = usable.loc.y + gap;
    let uw = (usable.size.w - gap * 2).max(160);
    let uh = (usable.size.h - gap * 2).max(160);
    let eff_min_w = min_w.clamp(100, uw);
    let eff_min_h = min_h.clamp(100, uh);

    let comp_rect = match comp_zone {
        SnapZone::RightHalf => {
            let cx = (primary_rect.loc.x + primary_rect.size.w + gap).max(ux);
            let avail_w = (ux + uw - cx).max(eff_min_w).min(uw);
            Rectangle::new((ux + uw - avail_w, uy).into(), (avail_w, uh).into())
        }
        SnapZone::LeftHalf => {
            let max_right = (primary_rect.loc.x - gap).min(ux + uw);
            let avail_w = (max_right - ux).max(eff_min_w).min(uw);
            Rectangle::new((ux, uy).into(), (avail_w, uh).into())
        }
        SnapZone::BottomHalf => {
            let cy = (primary_rect.loc.y + primary_rect.size.h + gap).max(uy);
            let avail_h = (uy + uh - cy).max(eff_min_h).min(uh);
            Rectangle::new((ux, uy + uh - avail_h).into(), (uw, avail_h).into())
        }
        SnapZone::TopHalf => {
            let max_bottom = (primary_rect.loc.y - gap).min(uy + uh);
            let avail_h = (max_bottom - uy).max(eff_min_h).min(uh);
            Rectangle::new((ux, uy).into(), (uw, avail_h).into())
        }
        _ => rect_for_snap_zone_with_min(comp_zone, usable, gap, eff_min_w, eff_min_h),
    };
    Some((comp_zone, comp_rect))
}

pub fn complementary_rect_for_resize(
    comp_zone: SnapZone,
    primary_rect: Rectangle<i32, Logical>,
    comp_orig: Rectangle<i32, Logical>,
    edges: ResizeEdge,
    usable: Rectangle<i32, Logical>,
    gap: i32,
    min_w: i32,
    min_h: i32,
) -> Option<Rectangle<i32, Logical>> {
    let ux = usable.loc.x + gap;
    let uy = usable.loc.y + gap;
    let uw = (usable.size.w - gap * 2).max(160);
    let uh = (usable.size.h - gap * 2).max(160);
    let eff_min_w = min_w.clamp(100, uw);
    let eff_min_h = min_h.clamp(100, uh);

    let (cy, ch) = match comp_zone {
        SnapZone::LeftHalf | SnapZone::RightHalf => (uy, uh),
        _ => (
            comp_orig.loc.y.clamp(uy, uy + uh - eff_min_h),
            comp_orig.size.h.clamp(eff_min_h, uh),
        ),
    };
    let (cx_orig, cw_orig) = match comp_zone {
        SnapZone::TopHalf | SnapZone::BottomHalf => (ux, uw),
        _ => (
            comp_orig.loc.x.clamp(ux, ux + uw - eff_min_w),
            comp_orig.size.w.clamp(eff_min_w, uw),
        ),
    };

    if edges.intersects(ResizeEdge::RIGHT)
        && matches!(
            comp_zone,
            SnapZone::RightHalf | SnapZone::TopRight | SnapZone::BottomRight
        )
    {
        let cx = (primary_rect.loc.x + primary_rect.size.w + gap).max(ux);
        let avail_w = (ux + uw - cx).max(eff_min_w).min(uw);
        Some(Rectangle::new((ux + uw - avail_w, cy).into(), (avail_w, ch).into()))
    } else if edges.intersects(ResizeEdge::LEFT)
        && matches!(
            comp_zone,
            SnapZone::LeftHalf | SnapZone::TopLeft | SnapZone::BottomLeft
        )
    {
        let max_right = (primary_rect.loc.x - gap).min(ux + uw);
        let avail_w = (max_right - ux).max(eff_min_w).min(uw);
        Some(Rectangle::new((ux, cy).into(), (avail_w, ch).into()))
    } else if edges.intersects(ResizeEdge::BOTTOM)
        && matches!(
            comp_zone,
            SnapZone::BottomHalf | SnapZone::BottomLeft | SnapZone::BottomRight
        )
    {
        let cy_top = (primary_rect.loc.y + primary_rect.size.h + gap).max(uy);
        let avail_h = (uy + uh - cy_top).max(eff_min_h).min(uh);
        Some(Rectangle::new((cx_orig, uy + uh - avail_h).into(), (cw_orig, avail_h).into()))
    } else if edges.intersects(ResizeEdge::TOP)
        && matches!(
            comp_zone,
            SnapZone::TopHalf | SnapZone::TopLeft | SnapZone::TopRight
        )
    {
        let max_bottom = (primary_rect.loc.y - gap).min(uy + uh);
        let avail_h = (max_bottom - uy).max(eff_min_h).min(uh);
        Some(Rectangle::new((cx_orig, uy).into(), (cw_orig, avail_h).into()))
    } else {
        None
    }
}

pub fn rect_for_snap_zone_with_min(
    zone: SnapZone,
    usable: Rectangle<i32, Logical>,
    gap: i32,
    min_w: i32,
    min_h: i32,
) -> Rectangle<i32, Logical> {
    let x = usable.loc.x + gap;
    let y = usable.loc.y + gap;
    let w = (usable.size.w - gap * 2).max(160);
    let h = (usable.size.h - gap * 2).max(160);
    let half_w = ((w - gap) / 2).max(100);
    let half_h = ((h - gap) / 2).max(100);
    let eff_min_w = min_w.clamp(100, w);
    let eff_min_h = min_h.clamp(100, h);
    let qw = half_w.max(eff_min_w);
    let qh = half_h.max(eff_min_h);
    let rw = (w - half_w - gap).max(eff_min_w);
    let rh = (h - half_h - gap).max(eff_min_h);

    match zone {
        SnapZone::Maximize => Rectangle::new((x, y).into(), (w, h).into()),
        SnapZone::LeftHalf => Rectangle::new((x, y).into(), (qw, h).into()),
        SnapZone::RightHalf => Rectangle::new((x + w - rw, y).into(), (rw, h).into()),
        SnapZone::TopHalf => Rectangle::new((x, y).into(), (w, qh).into()),
        SnapZone::BottomHalf => Rectangle::new((x, y + h - rh).into(), (w, rh).into()),
        SnapZone::TopLeft => Rectangle::new((x, y).into(), (qw, qh).into()),
        SnapZone::TopRight => Rectangle::new((x + w - rw, y).into(), (rw, qh).into()),
        SnapZone::BottomLeft => Rectangle::new((x, y + h - rh).into(), (qw, rh).into()),
        SnapZone::BottomRight => Rectangle::new((x + w - rw, y + h - rh).into(), (rw, rh).into()),
    }
}

pub fn rect_for_snap_zone(
    zone: SnapZone,
    usable: Rectangle<i32, Logical>,
    gap: i32,
) -> Rectangle<i32, Logical> {
    rect_for_snap_zone_with_min(zone, usable, gap, 100, 100)
}

/// Clears any pending interactive resize state on `window` so subsequent snaps/moves never inherit stale origins.
pub fn clear_resize_state(window: &Window) {
    if let Some(toplevel) = window.toplevel() {
        with_states(toplevel.wl_surface(), |states| {
            if let Some(cell) = states.data_map.get::<RefCell<ResizeData>>() {
                cell.borrow_mut().state = ResizeState::Idle;
            }
        });
    }
}

/// Interactive pointer grab for zero-latency window moving with edge snap preview.
fn effective_drag_window_size(window: &Window) -> Size<i32, Logical> {
    let geom_size = window.geometry().size;
    let m = VeloxState::window_meta(window);
    if m.restore_clamp_commits > 0 {
        if let Some(lr) = m.last_configured_rect {
            return lr.size;
        }
    }
    geom_size
}

pub struct MoveSurfaceGrab {
    pub start_data: GrabStartData<VeloxState>,
    pub window: Window,
    pub initial_window_location: Point<i32, Logical>,
    pub last_location: Point<i32, Logical>,
    pub usable_rect: Rectangle<i32, Logical>,
    last_x11_configure: Instant,
}

impl MoveSurfaceGrab {
    pub fn start(
        state: &mut VeloxState,
        start_data: GrabStartData<VeloxState>,
        window: Window,
        initial_window_location: Point<i32, Logical>,
        usable_rect: Rectangle<i32, Logical>,
    ) -> Self {
        clear_resize_state(&window);
        state.active_wm_grab = true;
        Self {
            start_data,
            window,
            initial_window_location,
            last_location: initial_window_location,
            usable_rect,
            last_x11_configure: Instant::now() - Duration::from_millis(20),
        }
    }

    fn motion_inner(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        data.pointer_location = event.location;

        // Guard against window closing or unmapping mid-drag so pointer grab never gets stuck.
        if !data.active_space().elements().any(|w| w == &self.window) {
            data.snap_previews.clear();
            data.active_move_backup = None;
            handle.unset_grab(self, data, event.serial, event.time, true);
            data.needs_redraw = true;
            return;
        }

        let delta = event.location - self.start_data.location;
        let raw_location = (self.initial_window_location.to_f64() + delta).to_i32_round();
        let drag_size = effective_drag_window_size(&self.window);
        let new_location = data.clamp_move_location(drag_size, raw_location, event.location);
        if new_location != self.last_location {
            self.last_location = new_location;
            let win_id = (self.window.user_data() as *const _) as usize as u64;
            let target_rect = Rectangle::new(new_location, drag_size);
            data.animator.snap(win_id, target_rect);
            data.active_space_mut()
                .map_element(self.window.clone(), new_location, false);
            if let Some(x11) = self.window.x11_surface() {
                if self.last_x11_configure.elapsed() >= Duration::from_millis(8) {
                    VeloxState::window_meta_mut(&self.window).last_configured_rect = Some(target_rect);
                    let _ = x11.configure(target_rect);
                    self.last_x11_configure = Instant::now();
                }
            }
        }

        self.usable_rect = data.usable_workspace_rect_at(event.location);
        let edge_zone = if data.config.edge_snap {
            snap_zone_for_point(event.location, self.usable_rect)
        } else {
            None
        };
        let swap_target = if edge_zone.is_none() {
            data.tiled_swap_target_at(event.location, &self.window)
        } else {
            None
        };
        let next_previews =
            data.snap_preview_boxes_for_move(&self.window, edge_zone, self.usable_rect, swap_target);
        if next_previews != data.snap_previews {
            data.snap_previews = next_previews;
        }
        data.needs_redraw = true;
    }

    fn button_inner(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if event.state == ButtonState::Released
            && (event.button == self.start_data.button
                || !handle.current_pressed().contains(&self.start_data.button))
        {
            let backup = data.active_move_backup.take();
            if !data.active_space().elements().any(|w| w == &self.window) {
                data.snap_previews.clear();
                handle.unset_grab(self, data, event.serial, event.time, true);
                data.needs_redraw = true;
                return;
            }

            // 1. Check if dropped directly onto a taskbar Virtual Desktop pill (1..9)
            if let Some(target_ws) = data.ui.workspace_pill_at(data.pointer_location) {
                data.snap_previews.clear();
                handle.unset_grab(self, data, event.serial, event.time, true);
                let was_tiled = backup
                    .as_ref()
                    .is_some_and(|b| !b.was_floating && !b.was_maximized && !b.was_fullscreen);
                if was_tiled {
                    VeloxState::window_meta_mut(&self.window).floating = false;
                }
                data.move_window_to_workspace(&self.window, target_ws);
                data.needs_redraw = true;
                return;
            }

            // 2. Check edge/corner snap zones or tiled-window swap drop zone
            self.usable_rect = data.usable_workspace_rect_at(data.pointer_location);
            let edge_zone = if data.config.edge_snap {
                snap_zone_for_point(data.pointer_location, self.usable_rect)
            } else {
                None
            };
            if let Some(zone) = edge_zone {
                let (min_w, min_h) = data.config.effective_min_window_size();
                let primary_preview = data
                    .snap_previews
                    .iter()
                    .find(|b| b.role == crate::state::SnapPreviewRole::Primary)
                    .map(|b| b.rect);
                data.snap_previews.clear();
                handle.unset_grab(self, data, event.serial, event.time, true);
                let snap_rect = primary_preview.unwrap_or_else(|| {
                    rect_for_snap_zone_with_min(
                        zone,
                        self.usable_rect,
                        data.config.gap_px.clamp(0, 32),
                        min_w,
                        min_h,
                    )
                });
                data.apply_snap_zone_for(&self.window, zone, snap_rect);
                data.relayout_active_workspace();
            } else if let Some((target_win, _)) =
                data.tiled_swap_target_for_backup(&backup, data.pointer_location, &self.window)
            {
                data.snap_previews.clear();
                handle.unset_grab(self, data, event.serial, event.time, true);
                data.swap_windows_order(&self.window, &target_win);
                data.focus_window(Some(self.window.clone()));
            } else {
                data.snap_previews.clear();
                handle.unset_grab(self, data, event.serial, event.time, true);
                let drop_size = effective_drag_window_size(&self.window);
                let clamped = data.clamp_rect_to_best_output(
                    &self.window,
                    Rectangle::new(self.last_location, drop_size),
                    false,
                );
                VeloxState::window_meta_mut(&self.window).floating = true;
                data.apply_window_bounds_force(
                    &self.window,
                    (clamped.loc.x, clamped.loc.y),
                    (clamped.size.w, clamped.size.h),
                );
                data.relayout_active_workspace();
                data.focus_window(Some(self.window.clone()));
            }
            data.needs_redraw = true;
        }
    }
}

impl PointerGrab<VeloxState> for MoveSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        _focus: Option<(
            <VeloxState as smithay::input::SeatHandler>::PointerFocus,
            Point<f64, Logical>,
        )>,
        event: &MotionEvent,
    ) {
        data.pointer_mutex_depth = data.pointer_mutex_depth.saturating_add(1);
        self.motion_inner(data, handle, event);
        data.pointer_mutex_depth = data.pointer_mutex_depth.saturating_sub(1);
    }

    fn relative_motion(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        focus: Option<(
            <VeloxState as smithay::input::SeatHandler>::PointerFocus,
            Point<f64, Logical>,
        )>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &ButtonEvent,
    ) {
        data.pointer_mutex_depth = data.pointer_mutex_depth.saturating_add(1);
        self.button_inner(data, handle, event);
        data.pointer_mutex_depth = data.pointer_mutex_depth.saturating_sub(1);
    }

    fn axis(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut VeloxState, handle: &mut PointerInnerHandle<'_, VeloxState>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &GrabStartData<VeloxState> {
        &self.start_data
    }

    fn unset(&mut self, data: &mut VeloxState) {
        data.active_wm_grab = false;
        data.snap_previews.clear();
    }
}

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct ResizeEdge: u32 {
        const TOP          = 0b0001;
        const BOTTOM       = 0b0010;
        const LEFT         = 0b0100;
        const RIGHT        = 0b1000;
        const TOP_LEFT     = Self::TOP.bits() | Self::LEFT.bits();
        const BOTTOM_LEFT  = Self::BOTTOM.bits() | Self::LEFT.bits();
        const TOP_RIGHT    = Self::TOP.bits() | Self::RIGHT.bits();
        const BOTTOM_RIGHT = Self::BOTTOM.bits() | Self::RIGHT.bits();
    }
}

impl From<xdg_toplevel::ResizeEdge> for ResizeEdge {
    fn from(edge: xdg_toplevel::ResizeEdge) -> Self {
        match edge {
            xdg_toplevel::ResizeEdge::Top => Self::TOP,
            xdg_toplevel::ResizeEdge::Bottom => Self::BOTTOM,
            xdg_toplevel::ResizeEdge::Left => Self::LEFT,
            xdg_toplevel::ResizeEdge::Right => Self::RIGHT,
            xdg_toplevel::ResizeEdge::TopLeft => Self::TOP_LEFT,
            xdg_toplevel::ResizeEdge::BottomLeft => Self::BOTTOM_LEFT,
            xdg_toplevel::ResizeEdge::TopRight => Self::TOP_RIGHT,
            xdg_toplevel::ResizeEdge::BottomRight => Self::BOTTOM_RIGHT,
            _ => Self::BOTTOM_RIGHT,
        }
    }
}

/// Picks the intuitive resize edge/corner based on where the pointer sits inside `rect`.
pub fn nearest_resize_edges(pos: Point<f64, Logical>, rect: Rectangle<i32, Logical>) -> ResizeEdge {
    let rel_x = (pos.x - rect.loc.x as f64) / rect.size.w.max(1) as f64;
    let rel_y = (pos.y - rect.loc.y as f64) / rect.size.h.max(1) as f64;

    let mut edges = ResizeEdge::empty();
    if rel_x < 0.35 {
        edges |= ResizeEdge::LEFT;
    } else if rel_x > 0.65 {
        edges |= ResizeEdge::RIGHT;
    }
    if rel_y < 0.35 {
        edges |= ResizeEdge::TOP;
    } else if rel_y > 0.65 {
        edges |= ResizeEdge::BOTTOM;
    }

    if edges.is_empty() {
        ResizeEdge::BOTTOM_RIGHT
    } else {
        edges
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResizeState {
    Idle,
    Resizing {
        edges: ResizeEdge,
        initial_window_location: Point<i32, Logical>,
        initial_window_size: Size<i32, Logical>,
    },
    WaitingForLastCommit {
        edges: ResizeEdge,
        initial_window_location: Point<i32, Logical>,
        initial_window_size: Size<i32, Logical>,
    },
}

#[derive(Debug)]
pub struct ResizeData {
    pub state: ResizeState,
}

impl Default for ResizeData {
    fn default() -> Self {
        Self {
            state: ResizeState::Idle,
        }
    }
}

/// Interactive pointer grab for resizing a window smoothly with configure rate-limiting
/// so 1000Hz–4000Hz gaming mice never flood apps with GPU buffer reallocations.
pub struct ResizeSurfaceGrab {
    pub start_data: GrabStartData<VeloxState>,
    pub window: Window,
    pub edges: ResizeEdge,
    pub initial_rect: Rectangle<i32, Logical>,
    pub last_window_size: Size<i32, Logical>,
    last_configure_sent: Instant,
    tiled_split: bool,
    split_companion: Option<(Window, SnapZone, SnapZone)>,
    pending_companion_rect: Option<Rectangle<i32, Logical>>,
    hidden_full_companion: Option<Window>,
    pending_hidden_split: Option<(SnapZone, SnapZone, Rectangle<i32, Logical>)>,
}

impl ResizeSurfaceGrab {
    pub fn start(
        state: &mut VeloxState,
        start_data: GrabStartData<VeloxState>,
        window: Window,
        edges: ResizeEdge,
        initial_window_rect: Rectangle<i32, Logical>,
    ) -> Self {
        let usable = state.usable_rect_for_window(&window);
        let (was_snapped, was_maximized, was_floating, was_fullscreen) = {
            let m = VeloxState::window_meta(&window);
            (m.snapped, m.maximized, m.floating, m.fullscreen)
        };
        let was_tiled = !was_floating && !was_maximized && !was_fullscreen && was_snapped.is_none();
        let tiled_split = was_tiled
            && edges.intersects(ResizeEdge::LEFT | ResizeEdge::RIGHT)
            && matches!(
                state.config.layout_mode,
                crate::config::LayoutMode::MasterStack | crate::config::LayoutMode::ThreeColumn
            )
            && state.has_other_visible_windows_on_output(&window);

        let split_companion = if !tiled_split {
            state.find_split_resize_companion(&window, edges, usable)
        } else {
            None
        };
        let hidden_full_companion = if !tiled_split
            && split_companion.is_none()
            && (was_maximized
                || crate::state::is_window_full_sized_for_multitasking(
                    initial_window_rect,
                    usable,
                    was_maximized,
                    was_snapped,
                )) {
            state.first_full_sized_companion_for(&window, usable)
        } else {
            None
        };

        if !tiled_split {
            {
                let mut meta = VeloxState::window_meta_mut(&window);
                meta.floating = true;
                meta.maximized = false;
                meta.fullscreen = false;
                meta.snapped = None;
                meta.last_configured_rect = None;
                meta.restore_clamp_commits = 0;
            }
            if let Some(toplevel) = window.toplevel() {
                toplevel.with_pending_state(|s| {
                    s.states.unset(xdg_toplevel::State::Maximized);
                    s.states.unset(xdg_toplevel::State::Fullscreen);
                });
                with_states(toplevel.wl_surface(), |states| {
                    let mut resize_data = states
                        .data_map
                        .get_or_insert(|| RefCell::new(ResizeData::default()))
                        .borrow_mut();
                    resize_data.state = ResizeState::Resizing {
                        edges,
                        initial_window_location: initial_window_rect.loc,
                        initial_window_size: initial_window_rect.size,
                    };
                });
            }
            if let Some(x11) = window.x11_surface() {
                let _ = x11.set_maximized(false);
                let _ = x11.set_fullscreen(false);
            }
        }

        state.active_wm_grab = true;
        Self {
            start_data,
            window,
            edges,
            initial_rect: initial_window_rect,
            last_window_size: initial_window_rect.size,
            last_configure_sent: Instant::now() - Duration::from_millis(20),
            tiled_split,
            split_companion,
            pending_companion_rect: None,
            hidden_full_companion,
            pending_hidden_split: None,
        }
    }

    fn current_rect_for_size(&self, size: Size<i32, Logical>) -> Rectangle<i32, Logical> {
        let mut loc = self.initial_rect.loc;
        if self.edges.intersects(ResizeEdge::LEFT) {
            loc.x = self.initial_rect.loc.x + (self.initial_rect.size.w - size.w);
        }
        if self.edges.intersects(ResizeEdge::TOP) {
            loc.y = self.initial_rect.loc.y + (self.initial_rect.size.h - size.h);
        }
        Rectangle::new(loc, size)
    }

    fn client_min_size(&self) -> Size<i32, Logical> {
        if let Some(toplevel) = self.window.toplevel() {
            with_states(toplevel.wl_surface(), |states| {
                states
                    .cached_state
                    .get::<SurfaceCachedState>()
                    .current()
                    .min_size
            })
        } else if let Some(x11) = self.window.x11_surface() {
            x11.min_size().unwrap_or_default()
        } else {
            Size::default()
        }
    }

    fn emit_configure(&mut self, data: &mut VeloxState, resizing: bool) {
        let min_size = self.client_min_size();
        let minimal = data.config.minimal_view_enabled
            && VeloxState::should_use_minimal_view(self.last_window_size, min_size);

        let mut loc = data
            .active_space()
            .element_location(&self.window)
            .unwrap_or(self.initial_rect.loc);
        if self.edges.intersects(ResizeEdge::LEFT) {
            loc.x = self.initial_rect.loc.x + (self.initial_rect.size.w - self.last_window_size.w);
        }
        if self.edges.intersects(ResizeEdge::TOP) {
            loc.y = self.initial_rect.loc.y + (self.initial_rect.size.h - self.last_window_size.h);
        }

        if minimal {
            {
                let mut meta = VeloxState::window_meta_mut(&self.window);
                meta.minimal_view = true;
                meta.minimal_slot_size = self.last_window_size;
            }
            let rect = Rectangle::new(loc, self.last_window_size);
            data.active_space_mut()
                .map_element(self.window.clone(), loc, false);
            let win_id = (self.window.user_data() as *const _) as usize as u64;
            data.animator.snap(win_id, rect);
        } else {
            {
                let mut meta = VeloxState::window_meta_mut(&self.window);
                if meta.minimal_view {
                    meta.minimal_view = false;
                    meta.minimal_card_sig.clear();
                }
            }
            if let Some(toplevel) = self.window.toplevel() {
                toplevel.with_pending_state(|state| {
                    if resizing {
                        state.states.set(xdg_toplevel::State::Resizing);
                    } else {
                        state.states.unset(xdg_toplevel::State::Resizing);
                    }
                    state.size = Some(self.last_window_size);
                });
                toplevel.send_pending_configure();
            } else if let Some(x11) = self.window.x11_surface() {
                let rect = Rectangle::new(loc, self.last_window_size);
                VeloxState::window_meta_mut(&self.window).last_configured_rect = Some(rect);
                let _ = x11.configure(rect);
                data.active_space_mut()
                    .map_element(self.window.clone(), loc, false);
                let win_id = (self.window.user_data() as *const _) as usize as u64;
                data.animator.snap(win_id, rect);
            }
        }
        self.last_configure_sent = Instant::now();
        data.needs_redraw = true;
    }

    fn motion_inner(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &MotionEvent,
    ) {
        handle.motion(data, None, event);
        data.pointer_location = event.location;

        let delta = (event.location - self.start_data.location).to_i32_round::<i32>();
        let mut new_w = self.initial_rect.size.w;
        let mut new_h = self.initial_rect.size.h;

        if self.edges.intersects(ResizeEdge::LEFT) {
            new_w -= delta.x;
        } else if self.edges.intersects(ResizeEdge::RIGHT) {
            new_w += delta.x;
        }

        if self.edges.intersects(ResizeEdge::TOP) {
            new_h -= delta.y;
        } else if self.edges.intersects(ResizeEdge::BOTTOM) {
            new_h += delta.y;
        }

        let (min_w, min_h) = data.config.effective_min_window_size();
        let max_size = self
            .window
            .toplevel()
            .map(|tl| {
                with_states(tl.wl_surface(), |states| {
                    states
                        .cached_state
                        .get::<SurfaceCachedState>()
                        .current()
                        .max_size
                })
            })
            .unwrap_or_default();

        let (eff_min_w, eff_min_h) = if data.config.minimal_view_enabled {
            (min_w.max(120), min_h.max(84))
        } else {
            let min_size = self.client_min_size();
            (min_size.w.max(min_w), min_size.h.max(min_h))
        };
        new_w = new_w.max(eff_min_w);
        new_h = new_h.max(eff_min_h);
        if max_size.w > 0 {
            new_w = new_w.min(max_size.w);
        }
        if max_size.h > 0 {
            new_h = new_h.min(max_size.h);
        }
        let usable = data.usable_rect_for_window(&self.window);
        let gap = data.config.gap_px.clamp(0, 32);
        if self.edges.intersects(ResizeEdge::TOP) {
            let max_h_top =
                (self.initial_rect.loc.y + self.initial_rect.size.h - usable.loc.y).max(eff_min_h);
            new_h = new_h.min(max_h_top);
        } else if self.edges.intersects(ResizeEdge::BOTTOM) {
            let max_h_bot =
                (usable.loc.y + usable.size.h - self.initial_rect.loc.y).max(eff_min_h);
            new_h = new_h.min(max_h_bot);
        }
        if self.edges.intersects(ResizeEdge::LEFT) {
            let max_w_left =
                (self.initial_rect.loc.x + self.initial_rect.size.w - usable.loc.x).max(eff_min_w);
            new_w = new_w.min(max_w_left);
        } else if self.edges.intersects(ResizeEdge::RIGHT) {
            let max_w_right =
                (usable.loc.x + usable.size.w - self.initial_rect.loc.x).max(eff_min_w);
            new_w = new_w.min(max_w_right);
        }
        if self.split_companion.is_some() {
            if self.edges.intersects(ResizeEdge::LEFT | ResizeEdge::RIGHT) {
                let max_shared_w = (usable.size.w - gap * 3 - min_w.max(140)).max(eff_min_w);
                new_w = new_w.min(max_shared_w);
            }
            if self.edges.intersects(ResizeEdge::TOP | ResizeEdge::BOTTOM) {
                let max_shared_h = (usable.size.h - gap * 3 - min_h.max(120)).max(eff_min_h);
                new_h = new_h.min(max_shared_h);
            }
        }

        let next_size = Size::from((new_w, new_h));
        if next_size == self.last_window_size {
            return;
        }
        self.last_window_size = next_size;

        let cur_rect = self.current_rect_for_size(next_size);
        let mut previews = Vec::new();
        self.pending_companion_rect = None;
        self.pending_hidden_split = None;

        if self.tiled_split {
            let area_w = (usable.size.w - gap * 2).max(200);
            let master_ratio = (next_size.w as f32 / (area_w - gap).max(1) as f32).clamp(0.35, 0.80);
            data.config.master_ratio = master_ratio;
            let mw = ((area_w - gap) as f32 * master_ratio).round() as i32;
            let sw = (area_w - gap - mw).max(64);
            let ux = usable.loc.x + gap;
            let uy = usable.loc.y + gap;
            let uh = (usable.size.h - gap * 2).max(120);
            previews.push(SnapPreviewBox {
                rect: Rectangle::new((ux, uy).into(), (mw, uh).into()),
                role: SnapPreviewRole::Primary,
            });
            previews.push(SnapPreviewBox {
                rect: Rectangle::new((ux + mw + gap, uy).into(), (sw, uh).into()),
                role: SnapPreviewRole::Companion,
            });
            data.snap_previews = previews;
            if self.last_configure_sent.elapsed() >= Duration::from_millis(8) {
                data.relayout_active_workspace();
                self.last_configure_sent = Instant::now();
            }
            data.needs_redraw = true;
            return;
        }

        if let Some((comp_win, my_zone, comp_zone)) = &self.split_companion {
            previews.push(SnapPreviewBox {
                rect: cur_rect,
                role: SnapPreviewRole::Primary,
            });
            let comp_orig = VeloxState::window_meta(comp_win)
                .last_configured_rect
                .unwrap_or_else(|| {
                    let loc = data
                        .active_space()
                        .element_location(comp_win)
                        .unwrap_or(usable.loc);
                    Rectangle::new(loc, comp_win.geometry().size)
                });
            let comp_rect = complementary_rect_for_resize(
                *comp_zone,
                cur_rect,
                comp_orig,
                self.edges,
                usable,
                gap,
                min_w,
                min_h,
            )
            .or_else(|| {
                complementary_rect_for_snap(*my_zone, cur_rect, usable, gap, min_w, min_h)
                    .map(|(_, r)| r)
            });
            if let Some(comp_rect) = comp_rect {
                previews.push(SnapPreviewBox {
                    rect: comp_rect,
                    role: SnapPreviewRole::Companion,
                });
                self.pending_companion_rect = Some(comp_rect);
            }
        } else if self.hidden_full_companion.is_some() {
            let split_candidate = if cur_rect.size.w <= usable.size.w * 82 / 100 {
                let my_zone = if self.edges.intersects(ResizeEdge::RIGHT)
                    || cur_rect.loc.x <= usable.loc.x + gap + 40
                {
                    SnapZone::LeftHalf
                } else {
                    SnapZone::RightHalf
                };
                complementary_rect_for_snap(my_zone, cur_rect, usable, gap, min_w, min_h)
                    .map(|(cz, cr)| (my_zone, cz, cr))
            } else if cur_rect.size.h <= usable.size.h * 82 / 100 {
                let my_zone = if self.edges.intersects(ResizeEdge::BOTTOM)
                    || cur_rect.loc.y <= usable.loc.y + gap + 40
                {
                    SnapZone::TopHalf
                } else {
                    SnapZone::BottomHalf
                };
                complementary_rect_for_snap(my_zone, cur_rect, usable, gap, min_w, min_h)
                    .map(|(cz, cr)| (my_zone, cz, cr))
            } else {
                None
            };
            previews.push(SnapPreviewBox {
                rect: cur_rect,
                role: SnapPreviewRole::Primary,
            });
            if let Some((mz, cz, cr)) = split_candidate {
                previews.push(SnapPreviewBox {
                    rect: cr,
                    role: SnapPreviewRole::Companion,
                });
                self.pending_hidden_split = Some((mz, cz, cr));
            }
        } else if data.has_other_visible_windows_on_output(&self.window) {
            previews.push(SnapPreviewBox {
                rect: cur_rect,
                role: SnapPreviewRole::Primary,
            });
        }
        data.snap_previews = previews;

        // Rate-limit resize configure events to ~125Hz (8ms) so 4kHz mice never stall apps/GPU.
        if self.last_configure_sent.elapsed() >= Duration::from_millis(8) {
            self.emit_configure(data, true);
            if let (Some((comp_win, _, _)), Some(comp_rect)) =
                (&self.split_companion, self.pending_companion_rect)
            {
                data.apply_window_bounds_force(
                    comp_win,
                    (comp_rect.loc.x, comp_rect.loc.y),
                    (comp_rect.size.w, comp_rect.size.h),
                );
            }
        }
    }

    fn button_inner(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if event.state == ButtonState::Released
            && (event.button == self.start_data.button
                || !handle.current_pressed().contains(&self.start_data.button))
        {
            data.snap_previews.clear();
            handle.unset_grab(self, data, event.serial, event.time, true);
            if self.tiled_split {
                data.relayout_active_workspace();
                data.needs_redraw = true;
                return;
            }
            self.emit_configure(data, false);
            if let (Some((comp_win, my_zone, comp_zone)), Some(comp_rect)) =
                (&self.split_companion, self.pending_companion_rect)
            {
                let mut cm = VeloxState::window_meta_mut(comp_win);
                cm.snapped = Some(*comp_zone);
                cm.floating = true;
                cm.last_configured_rect = Some(comp_rect);
                drop(cm);
                data.apply_window_bounds_force(
                    comp_win,
                    (comp_rect.loc.x, comp_rect.loc.y),
                    (comp_rect.size.w, comp_rect.size.h),
                );
                let cur_rect = self.current_rect_for_size(self.last_window_size);
                let mut m = VeloxState::window_meta_mut(&self.window);
                m.snapped = Some(*my_zone);
                m.last_configured_rect = Some(cur_rect);
            } else if let (Some(comp_win), Some((my_zone, comp_zone, comp_rect))) =
                (self.hidden_full_companion.take(), self.pending_hidden_split.take())
            {
                let cur_rect = self.current_rect_for_size(self.last_window_size);
                {
                    let mut m = VeloxState::window_meta_mut(&self.window);
                    m.snapped = Some(my_zone);
                    m.last_configured_rect = Some(cur_rect);
                }
                {
                    let mut cm = VeloxState::window_meta_mut(&comp_win);
                    cm.floating = true;
                    cm.maximized = false;
                    cm.fullscreen = false;
                    cm.snapped = Some(comp_zone);
                    cm.last_configured_rect = Some(comp_rect);
                }
                data.apply_window_bounds_force(
                    &comp_win,
                    (comp_rect.loc.x, comp_rect.loc.y),
                    (comp_rect.size.w, comp_rect.size.h),
                );
            }

            let pending_resize = self.window.geometry().size != self.last_window_size;
            if let Some(toplevel) = self.window.toplevel() {
                with_states(toplevel.wl_surface(), |states| {
                    let mut resize_data = states
                        .data_map
                        .get_or_insert(|| RefCell::new(ResizeData::default()))
                        .borrow_mut();
                    if let ResizeState::Resizing {
                        edges,
                        initial_window_location,
                        initial_window_size,
                    } = resize_data.state
                    {
                        resize_data.state = if pending_resize {
                            ResizeState::WaitingForLastCommit {
                                edges,
                                initial_window_location,
                                initial_window_size,
                            }
                        } else {
                            ResizeState::Idle
                        };
                    }
                });
            }
        }
    }
}

impl PointerGrab<VeloxState> for ResizeSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        _focus: Option<(
            <VeloxState as smithay::input::SeatHandler>::PointerFocus,
            Point<f64, Logical>,
        )>,
        event: &MotionEvent,
    ) {
        data.pointer_mutex_depth = data.pointer_mutex_depth.saturating_add(1);
        self.motion_inner(data, handle, event);
        data.pointer_mutex_depth = data.pointer_mutex_depth.saturating_sub(1);
    }

    fn relative_motion(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        focus: Option<(
            <VeloxState as smithay::input::SeatHandler>::PointerFocus,
            Point<f64, Logical>,
        )>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &ButtonEvent,
    ) {
        data.pointer_mutex_depth = data.pointer_mutex_depth.saturating_add(1);
        self.button_inner(data, handle, event);
        data.pointer_mutex_depth = data.pointer_mutex_depth.saturating_sub(1);
    }

    fn axis(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut VeloxState, handle: &mut PointerInnerHandle<'_, VeloxState>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut VeloxState,
        handle: &mut PointerInnerHandle<'_, VeloxState>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &GrabStartData<VeloxState> {
        &self.start_data
    }

    fn unset(&mut self, data: &mut VeloxState) {
        data.active_wm_grab = false;
        data.snap_previews.clear();
    }
}

/// Adjusts window origin when resizing from TOP or LEFT edges after commit.
pub fn handle_resize_commit(space: &mut smithay::desktop::Space<Window>, window: &Window) {
    let Some(toplevel) = window.toplevel() else {
        return;
    };
    let Some(mut loc) = space.element_location(window) else {
        return;
    };
    let geom = window.geometry();

    let is_snapped_or_expanded = {
        let m = VeloxState::window_meta(window);
        m.snapped.is_some() || m.maximized || m.fullscreen
    };

    let mut changed = false;
    with_states(toplevel.wl_surface(), |states| {
        let mut resize_data = states
            .data_map
            .get_or_insert(|| RefCell::new(ResizeData::default()))
            .borrow_mut();

        if is_snapped_or_expanded {
            resize_data.state = ResizeState::Idle;
            return;
        }

        match resize_data.state {
            ResizeState::Resizing {
                edges,
                initial_window_location,
                initial_window_size,
            } => {
                if edges.intersects(ResizeEdge::LEFT) {
                    loc.x = initial_window_location.x + (initial_window_size.w - geom.size.w);
                    changed = true;
                }
                if edges.intersects(ResizeEdge::TOP) {
                    loc.y = initial_window_location.y + (initial_window_size.h - geom.size.h);
                    changed = true;
                }
            }
            ResizeState::WaitingForLastCommit {
                edges,
                initial_window_location,
                initial_window_size,
            } => {
                if edges.intersects(ResizeEdge::LEFT) {
                    loc.x = initial_window_location.x + (initial_window_size.w - geom.size.w);
                }
                if edges.intersects(ResizeEdge::TOP) {
                    loc.y = initial_window_location.y + (initial_window_size.h - geom.size.h);
                }
                resize_data.state = ResizeState::Idle;
                changed = true;
            }
            ResizeState::Idle => {}
        }
    });

    if changed {
        space.map_element(window.clone(), loc, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_zone_detects_all_halves_quarters_and_maximize() {
        let usable = Rectangle::new((0, 0).into(), (1920, 1036).into());

        // 4 Quarters (corners)
        assert_eq!(snap_zone_for_point((8.0, 8.0).into(), usable), Some(SnapZone::TopLeft));
        assert_eq!(snap_zone_for_point((1912.0, 8.0).into(), usable), Some(SnapZone::TopRight));
        assert_eq!(snap_zone_for_point((8.0, 1030.0).into(), usable), Some(SnapZone::BottomLeft));
        assert_eq!(
            snap_zone_for_point((1912.0, 1030.0).into(), usable),
            Some(SnapZone::BottomRight)
        );

        // Left & Right Halves
        assert_eq!(snap_zone_for_point((4.0, 500.0).into(), usable), Some(SnapZone::LeftHalf));
        assert_eq!(snap_zone_for_point((1916.0, 500.0).into(), usable), Some(SnapZone::RightHalf));

        // TopHalf (upper side band) & Maximize (upper center) & BottomHalf
        assert_eq!(snap_zone_for_point((260.0, 4.0).into(), usable), Some(SnapZone::TopHalf));
        assert_eq!(snap_zone_for_point((960.0, 4.0).into(), usable), Some(SnapZone::Maximize));
        assert_eq!(snap_zone_for_point((960.0, 1032.0).into(), usable), Some(SnapZone::BottomHalf));

        // Geometries for TopHalf and BottomHalf partition the usable height cleanly
        let top_r = rect_for_snap_zone(SnapZone::TopHalf, usable, 10);
        let bot_r = rect_for_snap_zone(SnapZone::BottomHalf, usable, 10);
        assert_eq!(top_r.loc, (10, 10).into());
        assert_eq!(top_r.size.w, 1900);
        assert_eq!(bot_r.size.w, 1900);
        assert!(bot_r.loc.y > top_r.loc.y + top_r.size.h);

        // Minimum size enforcement on BottomLeft / BottomRight stays anchored to bottom-left/bottom-right corners
        let bl = rect_for_snap_zone_with_min(SnapZone::BottomLeft, usable, 10, 620, 560);
        assert_eq!(bl.loc.x, usable.loc.x + 10);
        assert_eq!(bl.loc.y + bl.size.h, usable.loc.y + usable.size.h - 10);
        assert!(bl.size.w >= 620 && bl.size.h >= 560);

        let br = rect_for_snap_zone_with_min(SnapZone::BottomRight, usable, 10, 620, 560);
        assert_eq!(br.loc.x + br.size.w, usable.loc.x + usable.size.w - 10);
        assert_eq!(br.loc.y + br.size.h, usable.loc.y + usable.size.h - 10);

        // Generous top-right corner catching keeps small corner snap instead of accidentally maximizing/half-snapping
        assert_eq!(
            snap_zone_for_point((1740.0, 14.0).into(), usable),
            Some(SnapZone::TopRight)
        );
        assert_eq!(
            snap_zone_for_point((1904.0, 180.0).into(), usable),
            Some(SnapZone::TopRight)
        );
        assert_eq!(
            snap_zone_for_point((1864.0, 56.0).into(), usable),
            Some(SnapZone::TopRight)
        );

        let tr = rect_for_snap_zone_with_min(SnapZone::TopRight, usable, 10, 260, 200);
        let (comp_zone, comp_rect) =
            complementary_rect_for_snap(SnapZone::TopRight, tr, usable, 10, 260, 200).unwrap();
        assert_eq!(comp_zone, SnapZone::LeftHalf);
        assert!(
            comp_rect.loc.x + comp_rect.size.w < tr.loc.x,
            "companion LeftHalf must leave clear gap beside TopRight window"
        );
    }

    #[test]
    fn split_companion_rect_tracks_asymmetric_resize_edge_to_edge() {
        let usable = Rectangle::new((0, 44).into(), (1920, 1036).into());
        let gap = 10;
        let primary_wide_left = Rectangle::new((10, 54).into(), (1200, 1016).into());
        let (comp_zone, comp_right) =
            complementary_rect_for_snap(SnapZone::LeftHalf, primary_wide_left, usable, gap, 260, 200)
                .unwrap();
        assert_eq!(comp_zone, SnapZone::RightHalf);
        assert_eq!(comp_right.loc.x, 10 + 1200 + 10);
        assert_eq!(comp_right.loc.x + comp_right.size.w, 1920 - 10);
        assert_eq!(comp_right.size.h, 1016);
    }

    #[test]
    fn quarter_split_resize_and_1440p_corners_behave_cleanly() {
        let usable_qhd = Rectangle::new((0, 48).into(), (2560, 1392).into());
        assert_eq!(
            snap_zone_for_point((2290.0, 56.0).into(), usable_qhd),
            Some(SnapZone::TopRight)
        );
        assert_eq!(
            snap_zone_for_point((1280.0, 56.0).into(), usable_qhd),
            Some(SnapZone::Maximize)
        );
        let tr = Rectangle::new((1400, 60).into(), (1148, 678).into());
        let br_orig = Rectangle::new((1286, 750).into(), (1262, 678).into());
        let resized_bl = complementary_rect_for_resize(
            SnapZone::LeftHalf,
            tr,
            Rectangle::new((12, 60).into(), (1262, 1368).into()),
            ResizeEdge::LEFT,
            usable_qhd,
            12,
            235,
            145,
        )
        .unwrap();
        assert_eq!(resized_bl.loc.x, 12);
        assert_eq!(resized_bl.loc.x + resized_bl.size.w, 1400 - 12);
        assert_eq!(resized_bl.size.h, 1368);

        let resized_br = complementary_rect_for_resize(
            SnapZone::BottomRight,
            Rectangle::new((1400, 60).into(), (1148, 760).into()),
            br_orig,
            ResizeEdge::BOTTOM,
            usable_qhd,
            12,
            235,
            145,
        )
        .unwrap();
        assert_eq!(resized_br.loc.x, br_orig.loc.x);
        assert_eq!(resized_br.size.w, br_orig.size.w);
        assert_eq!(resized_br.loc.y, 60 + 760 + 12);
    }

    #[test]
    fn snap_rects_never_panic_on_minimum_usable_bounds() {
        let tiny = Rectangle::new((0, 0).into(), (160, 160).into());
        let narrow = Rectangle::new((0, 40).into(), (196, 196).into());
        let zones = [
            SnapZone::Maximize,
            SnapZone::LeftHalf,
            SnapZone::RightHalf,
            SnapZone::TopHalf,
            SnapZone::BottomHalf,
            SnapZone::TopLeft,
            SnapZone::TopRight,
            SnapZone::BottomLeft,
            SnapZone::BottomRight,
        ];
        for usable in [tiny, narrow] {
            for &zone in &zones {
                let prim = rect_for_snap_zone_with_min(zone, usable, 12, 320, 240);
                assert!(prim.size.w >= 100 && prim.size.h >= 100);
                if let Some((comp_zone, comp_rect)) =
                    complementary_rect_for_snap(zone, prim, usable, 12, 320, 240)
                {
                    assert!(comp_rect.size.w >= 100 && comp_rect.size.h >= 100);
                    let mut matched_any = false;
                    for edges in [
                        ResizeEdge::RIGHT | ResizeEdge::BOTTOM,
                        ResizeEdge::LEFT | ResizeEdge::TOP,
                    ] {
                        if let Some(resized) = complementary_rect_for_resize(
                            comp_zone,
                            prim,
                            comp_rect,
                            edges,
                            usable,
                            12,
                            320,
                            240,
                        ) {
                            assert!(resized.size.w >= 100 && resized.size.h >= 100);
                            matched_any = true;
                        }
                    }
                    assert!(matched_any);
                }
            }
        }
    }
}
