pub mod post_process;
pub mod udev;
pub mod winit;

use smithay::{
    backend::renderer::{
        damage::OutputDamageTracker,
        element::{
            memory::MemoryRenderBufferRenderElement,
            solid::SolidColorRenderElement,
            surface::WaylandSurfaceRenderElement,
            texture::TextureRenderElement,
            AsRenderElements, Kind,
        },
        gles::{GlesRenderer, GlesTexture},
        Color32F,
    },
    desktop::layer_map_for_output,
    output::Output,
    render_elements,
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::shell::wlr_layer::Layer,
};

use crate::{
    config::DisplaySleepMode,
    cursor::{CursorManager, CursorRenderElement},
    state::VeloxState,
    wallpaper::Wallpaper,
};

render_elements! {
    pub VeloxRenderElement<=GlesRenderer>;
    Cursor=CursorRenderElement<GlesRenderer>,
    Ui=MemoryRenderBufferRenderElement<GlesRenderer>,
    Wayland=WaylandSurfaceRenderElement<GlesRenderer>,
    Border=SolidColorRenderElement,
    Wallpaper=TextureRenderElement<GlesTexture>,
    Shader=post_process::OledPostProcessElement,
}

/// Renders a single output frame: cursor, Shell UI, layer-shell, animated windows + borders, wallpaper.
#[allow(clippy::too_many_arguments)]
pub fn compose_output_elements(
    state: &mut VeloxState,
    renderer: &mut GlesRenderer,
    output: &Output,
    output_size: Size<i32, Physical>,
    wallpaper: Option<&Wallpaper>,
    cursor: Option<&CursorManager>,
    dt_secs: f32,
) -> Vec<VeloxRenderElement> {
    let scale = output.current_scale().fractional_scale();
    let logical_size: Size<i32, Logical> = (
        (output_size.w as f64 / scale).round() as i32,
        (output_size.h as f64 / scale).round() as i32,
    )
        .into();
    let mut elements: Vec<VeloxRenderElement> = Vec::new();
    let is_primary_ui = state.outputs.first() == Some(output) || state.outputs.is_empty();
    let out_geo = state
        .active_space()
        .output_geometry(output)
        .unwrap_or_else(|| Rectangle::new((0, 0).into(), logical_size));
    state.step_idle_dim_animations(dt_secs);
    let output_has_video = state.output_has_playing_video(output);
    let global_video_theater = state.theater_dim_alpha > 0.004;

    // Black Screen Sleep Mode: cover entire output in solid black with zero desktop leakage.
    if state.idle_asleep && state.config.idle_sleep_mode == DisplaySleepMode::BlackScreen {
        state.idle_sleep_buf.update(logical_size, [0.0, 0.0, 0.0, 1.0]);
        elements.push(VeloxRenderElement::Border(
            SolidColorRenderElement::from_buffer(
                &state.idle_sleep_buf,
                (0, 0),
                scale,
                1.0,
                Kind::Unspecified,
            ),
        ));
        return elements;
    }

    // 1. Cursor (for bare-metal DRM mode)
    if let Some(cursor_mgr) = cursor {
        let out_loc = state
            .active_space()
            .output_geometry(output)
            .map(|g| g.loc.to_f64())
            .unwrap_or_default();
        let rel_pos = state.pointer_location - out_loc;
        for elem in cursor_mgr.render_elements(renderer, &state.cursor_status, rel_pos, scale) {
            elements.push(VeloxRenderElement::Cursor(elem));
        }
    }

    // Smooth OLED true-black inactivity / non-video-monitor dim curtain (below cursor & popups).
    // When OLED post-processing runs on this output, active idle dim + highlight peak compression
    // are rendered natively in the shader to avoid double-darkening.
    let post_handles_idle = state.should_post_process_output(output);
    let full_screen_dim_alpha = if !post_handles_idle && state.idle_dim_alpha > 0.004 {
        state.idle_dim_alpha.clamp(0.0, 0.95)
    } else if state.idle_dim_alpha <= 0.004 && global_video_theater && !output_has_video {
        state.theater_dim_alpha.clamp(0.0, 0.78)
    } else {
        0.0
    };
    if full_screen_dim_alpha > 0.004 {
        state
            .idle_dim_buf
            .update(logical_size, [0.0, 0.0, 0.0, full_screen_dim_alpha]);
        elements.push(VeloxRenderElement::Border(
            SolidColorRenderElement::from_buffer(
                &state.idle_dim_buf,
                (0, 0),
                scale,
                1.0,
                Kind::Unspecified,
            ),
        ));
    }

    // Lock Screen Overlay (covers all outputs cleanly and prevents any underlying window exposure)
    if state.screen_locked {
        for elem in state.ui.render_lock_screen(
            renderer,
            out_geo,
            is_primary_ui,
            scale,
            &state.config,
            &state.lock_password_input,
            &state.lock_error_msg,
            state.lock_auth_pending.is_some(),
        ) {
            elements.push(VeloxRenderElement::Ui(elem));
        }
        state.idle_sleep_buf.update(logical_size, [0.0, 0.0, 0.0, 1.0]);
        elements.push(VeloxRenderElement::Border(
            SolidColorRenderElement::from_buffer(
                &state.idle_sleep_buf,
                (0, 0),
                scale,
                1.0,
                Kind::Unspecified,
            ),
        ));
        return elements;
    }

    // 2. Built-in Panel, Start Menu, Notification Toasts, HUD & Active Popups/Context Menus (multi-monitor aware)
    let has_popup = state.ui.active_popup != crate::shell_ui::ActivePopup::None;
    let panel_role_opt = state.panel_role_for_output(output);
    let panel_role = panel_role_opt.unwrap_or(crate::shell_ui::PanelSpanRole::Full);
    if !is_primary_ui && panel_role_opt.is_none() {
        state.ui.hide_extra_panel_for_geo(out_geo);
    }
    if is_primary_ui || panel_role_opt.is_some() || has_popup {
        let primary_geo = state
            .outputs
            .first()
            .and_then(|o| state.active_space().output_geometry(o))
            .unwrap_or(out_geo);
        let output_containing = |pt: Point<i32, Logical>| -> Rectangle<i32, Logical> {
            state
                .outputs
                .iter()
                .filter_map(|o| state.active_space().output_geometry(o))
                .find(|g| g.contains(pt))
                .unwrap_or(primary_geo)
        };
        let panel_output_geo = if has_popup {
            state.ui.last_popup_panel_geo.unwrap_or(primary_geo)
        } else {
            primary_geo
        };
        let popup_geo = match &state.ui.active_popup {
            crate::shell_ui::ActivePopup::ContextMenu { target, pos } => {
                if matches!(
                    target,
                    crate::shell_ui::ContextTarget::TaskbarWindow(_)
                        | crate::shell_ui::ContextTarget::TaskbarPanel { .. }
                ) {
                    panel_output_geo
                } else {
                    output_containing((*pos).into())
                }
            }
            crate::shell_ui::ActivePopup::AltTab => state
                .active_alt_tab_output_name()
                .and_then(|name| {
                    state
                        .outputs
                        .iter()
                        .find(|o| o.name() == name)
                        .and_then(|o| state.active_space().output_geometry(o))
                })
                .unwrap_or_else(|| output_containing(state.pointer_location.to_i32_round())),
            crate::shell_ui::ActivePopup::TaskView
            | crate::shell_ui::ActivePopup::DisplayConfirm
            | crate::shell_ui::ActivePopup::ReloadConfirm { .. }
            | crate::shell_ui::ActivePopup::UpdateAvailable => {
                output_containing(state.pointer_location.to_i32_round())
            }
            crate::shell_ui::ActivePopup::UnresponsiveApp => state
                .ui
                .unresponsive_app
                .as_ref()
                .and_then(|u| {
                    state
                        .outputs
                        .iter()
                        .find(|o| o.name() == u.output_name)
                        .and_then(|o| state.active_space().output_geometry(o))
                })
                .unwrap_or_else(|| output_containing(state.pointer_location.to_i32_round())),
            _ => panel_output_geo,
        };

        let ws_counts = state.workspace_counts();
        let tasks = state.taskbar_windows();
        let panel_filter = state.panel_output_filter_for_output(output);
        let global_windows = if matches!(state.ui.active_popup, crate::shell_ui::ActivePopup::AltTab)
        {
            state.alt_tab_windows_list()
        } else {
            state.global_windows_list()
        };
        let has_fs = state.has_fullscreen_on_output(output);
        let taskbar_locked = state.is_taskbar_locked_for_output(output);
        let expanded_non_game = state.has_expanded_non_game_on_output(output);
        state.ui.dynamic_classic_active =
            state.config.dynamic_classic_on_expand && expanded_non_game;
        let show_shelf = panel_role_opt.is_some()
            && !taskbar_locked
            && (!has_fs || state.ui.active_popup != crate::shell_ui::ActivePopup::None);
        let allow_toasts = is_primary_ui && !has_fs && !taskbar_locked;
        state.ui.step_fullscreen_scrim(
            &output.name(),
            has_fs,
            dt_secs,
            &state.config,
        );
        state.ui.panel_idle_dim_alpha = if show_shelf && !has_popup {
            state.taskbar_dim_alpha.max(if global_video_theater && output_has_video {
                (state.theater_dim_alpha * 0.78).clamp(0.0, 0.62)
            } else {
                0.0
            })
        } else {
            0.0
        };
        let ui_elems = state.ui.render_elements_with_role(
            renderer,
            out_geo,
            panel_output_geo,
            popup_geo,
            is_primary_ui,
            panel_role,
            panel_filter.as_deref(),
            scale,
            dt_secs,
            &state.config,
            state.active_workspace,
            &ws_counts,
            &tasks,
            &global_windows,
            &state.apps,
            &state.sys_snap,
            &state.notif_snap,
            &state.update_status,
            show_shelf,
            allow_toasts,
        );
        for elem in ui_elems {
            elements.push(VeloxRenderElement::Ui(elem));
        }
    }

    // 3. Layer-shell Overlay & Top
    let layer_map = layer_map_for_output(output);
    for layer_kind in [Layer::Overlay, Layer::Top] {
        for layer in layer_map.layers_on(layer_kind).rev() {
            let loc = layer_map
                .layer_geometry(layer)
                .map(|g| g.loc)
                .unwrap_or_default()
                .to_physical_precise_round(scale);
            for elem in layer.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                loc,
                scale.into(),
                1.0,
            ) {
                elements.push(VeloxRenderElement::Wayland(elem));
            }
        }
    }

    // 4. Windows in active workspace (front-to-back) with CSD-aligned coords & cached borders
    let out_loc = state
        .active_space()
        .output_geometry(output)
        .map(|g| g.loc)
        .unwrap_or_default();
    let focused_win = state.focused_window();
    let bw = state.config.border_width.clamp(0, 4);
    let accent = state.config.accent_rgb();
    let anim_enabled = state.config.animations_enabled;
    let anim_speed = state.config.animation_speed;

    // Translucent multitasking snap/split preview overlays with crisp accent outline borders
    if !state.snap_previews.is_empty() {
        let mut fill_idx = 0usize;
        let mut edge_idx = 0usize;
        for item in &state.snap_previews {
            if item.rect.size.w <= 0
                || item.rect.size.h <= 0
                || crate::state::rect_overlap_area(item.rect, out_geo) <= 0
            {
                continue;
            }
            let (fill_col, edge_col) = match item.role {
                crate::state::SnapPreviewRole::Primary => (
                    Color32F::from([
                        accent[0] as f32 / 255.0,
                        accent[1] as f32 / 255.0,
                        accent[2] as f32 / 255.0,
                        0.22,
                    ]),
                    Color32F::from([
                        accent[0] as f32 / 255.0,
                        accent[1] as f32 / 255.0,
                        accent[2] as f32 / 255.0,
                        0.92,
                    ]),
                ),
                crate::state::SnapPreviewRole::Companion => (
                    Color32F::from([0.36, 0.78, 0.96, 0.16]),
                    Color32F::from([0.45, 0.86, 1.0, 0.85]),
                ),
            };
            while state.snap_preview_fill_bufs.len() <= fill_idx {
                state
                    .snap_preview_fill_bufs
                    .push(smithay::backend::renderer::element::solid::SolidColorBuffer::default());
            }
            state.snap_preview_fill_bufs[fill_idx].update(item.rect.size, fill_col);
            let rel_rect = item.rect.loc - out_loc;
            let fill_pos: Point<i32, Physical> = rel_rect.to_physical_precise_round(scale);
            elements.push(VeloxRenderElement::Border(
                SolidColorRenderElement::from_buffer(
                    &state.snap_preview_fill_bufs[fill_idx],
                    fill_pos,
                    scale,
                    1.0,
                    Kind::Unspecified,
                ),
            ));
            fill_idx += 1;

            let eb = 2;
            let strips = [
                (rel_rect, (item.rect.size.w, eb)),
                (
                    (rel_rect.x, rel_rect.y + item.rect.size.h - eb).into(),
                    (item.rect.size.w, eb),
                ),
                (rel_rect, (eb, item.rect.size.h)),
                (
                    (rel_rect.x + item.rect.size.w - eb, rel_rect.y).into(),
                    (eb, item.rect.size.h),
                ),
            ];
            for (s_loc, s_sz) in strips {
                if s_sz.0 <= 0 || s_sz.1 <= 0 {
                    continue;
                }
                while state.snap_preview_edge_bufs.len() <= edge_idx {
                    state
                        .snap_preview_edge_bufs
                        .push(smithay::backend::renderer::element::solid::SolidColorBuffer::default());
                }
                state.snap_preview_edge_bufs[edge_idx].update(Size::from(s_sz), edge_col);
                let edge_pos: Point<i32, Physical> = s_loc.to_physical_precise_round(scale);
                elements.push(VeloxRenderElement::Border(
                    SolidColorRenderElement::from_buffer(
                        &state.snap_preview_edge_bufs[edge_idx],
                        edge_pos,
                        scale,
                        1.0,
                        Kind::Unspecified,
                    ),
                ));
                edge_idx += 1;
            }
        }
    }

    let windows: Vec<_> = state.active_space().elements().rev().cloned().collect();
    let mut live_ids = Vec::with_capacity(windows.len());
    let mut pushed_fs_scrim = false;
    let fs_scrim_alpha = state.ui.fullscreen_scrim_alpha(&output.name());

    for window in &windows {
        let win_id = (window.user_data() as *const _) as usize as u64;
        live_ids.push(win_id);

        let meta = VeloxState::window_meta(window);
        if meta.minimized {
            continue;
        }
        let is_or = meta.override_redirect;
        let is_fullscreen = meta.fullscreen;
        let is_minimal =
            VeloxState::meta_is_minimal_active(&meta, state.config.minimal_view_enabled);
        let minimal_slot = meta.minimal_slot_size;
        let unfs_hold_until = meta.unfullscreen_hold_until;
        drop(meta);

        if state.config.freeze_hidden_windows && !state.is_window_visible_on_output(output, window) {
            continue;
        }

        let target_loc = state
            .active_space()
            .element_location(window)
            .unwrap_or_default();
        let geom = window.geometry();
        let eff_size = if is_minimal && minimal_slot.w >= 48 && minimal_slot.h >= 36 {
            minimal_slot
        } else {
            geom.size
        };

        // While client hasn't committed its post-fullscreen buffer yet (1-3 frames), keep origin
        // anchored to output origin so a fullscreen-sized frame doesn't overhang screen borders.
        let holding_pre_unfs = !is_fullscreen
            && !is_minimal
            && unfs_hold_until.is_some_and(|dl| std::time::Instant::now() < dl)
            && geom.size.w >= out_geo.size.w
            && geom.size.h >= out_geo.size.h;
        if !is_fullscreen && unfs_hold_until.is_some() && !holding_pre_unfs {
            VeloxState::window_meta_mut(window).unfullscreen_hold_until = None;
        }
        let anim_target = if holding_pre_unfs {
            Rectangle::new(out_geo.loc, eff_size)
        } else {
            Rectangle::new(target_loc, eff_size)
        };

        let base_vis_loc = if is_or {
            target_loc
        } else if holding_pre_unfs {
            state.animator.snap(win_id, anim_target);
            state.needs_redraw = true;
            out_geo.loc
        } else {
            state
                .animator
                .step(win_id, anim_target, anim_enabled, anim_speed, dt_secs)
        };
        let vis_loc = if !post_handles_idle
            && state.config.va_burnin_guard
            && (state.idle_shift_px.0.abs() > 0.1 || state.idle_shift_px.1.abs() > 0.1)
        {
            base_vis_loc
                + Point::from((
                    state.idle_shift_px.0.round() as i32,
                    state.idle_shift_px.1.round() as i32,
                ))
        } else {
            base_vis_loc
        };

        let is_focused = focused_win.as_ref() == Some(window);
        let window_playing_video = state.is_window_playing_video(window);
        let is_win_video = global_video_theater && output_has_video && window_playing_video;
        let theater_win_dim = if global_video_theater && output_has_video && !is_win_video && !is_or {
            state.theater_dim_alpha.clamp(0.0, 0.90)
        } else {
            0.0
        };
        let allow_dim = focused_win.is_some()
            && !is_focused
            && !is_or
            && !window_playing_video
            && !(is_fullscreen && state.config.dim_exclude_fullscreen);
        let win_alpha = if allow_dim {
            state.config.unfocused_window_opacity.clamp(0.60, 1.0)
        } else {
            1.0
        };

        // Match Smithay Space::render_location(): subtract geom.loc so CSD shadow offsets align perfectly!
        let render_loc = vis_loc - geom.loc - out_loc;
        let phys_pos: Point<i32, Physical> = render_loc.to_physical_precise_round(scale);

        // Pure OLED true-black dim tint directly in front of unfocused or theater-inactive windows.
        let focus_black_dim = if allow_dim
            && state.config.dim_unfocused_windows
            && state.config.unfocused_dim_opacity > 0.01
        {
            state.config.unfocused_dim_opacity.clamp(0.0, 0.72)
        } else {
            0.0
        };
        let combined_dim_alpha = focus_black_dim.max(theater_win_dim);
        if combined_dim_alpha > 0.005 && eff_size.w > 0 && eff_size.h > 0 {
            let dim_buf =
                VeloxState::update_dim_buffer(window, eff_size, [0.0, 0.0, 0.0, combined_dim_alpha]);
            let dim_pos: Point<i32, Physical> = (vis_loc - out_loc).to_physical_precise_round(scale);
            elements.push(VeloxRenderElement::Border(
                SolidColorRenderElement::from_buffer(&dim_buf, dim_pos, scale, 1.0, Kind::Unspecified),
            ));
        }

        if is_minimal && eff_size.w >= 48 && eff_size.h >= 36 {
            if let Some(card_buf) = state.ensure_minimal_card(window, eff_size, is_focused) {
                let card_pos: Point<i32, Physical> =
                    (vis_loc - out_loc).to_physical_precise_round(scale);
                if let Ok(elem) = MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    (card_pos.x as f64, card_pos.y as f64),
                    &card_buf,
                    Some(win_alpha),
                    None,
                    None,
                    Kind::Unspecified,
                ) {
                    elements.push(VeloxRenderElement::Ui(elem));
                }
            }
        } else {
            for elem in window.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                phys_pos,
                scale.into(),
                win_alpha,
            ) {
                elements.push(VeloxRenderElement::Wayland(elem));
            }
        }

        // Cached 4 thin opaque edge strips around the window (suppressed during theater/OLED idle dim to avoid burn-in).
        if bw > 0 && !is_or && eff_size.w > 0 && eff_size.h > 0 && !is_fullscreen {
            let border_color = if theater_win_dim > 0.25
                || (global_video_theater && state.theater_dim_alpha > 0.35 && is_win_video)
                || (state.config.va_burnin_guard && state.idle_dim_alpha > 0.22)
            {
                [0.0, 0.0, 0.0, 0.0]
            } else if is_win_video {
                [0.06, 0.06, 0.07, 0.28]
            } else if is_focused {
                [
                    accent[0] as f32 / 255.0,
                    accent[1] as f32 / 255.0,
                    accent[2] as f32 / 255.0,
                    1.0,
                ]
            } else if focus_black_dim > 0.01 {
                [0.10, 0.11, 0.13, 0.45]
            } else {
                [0.20, 0.25, 0.36, 0.85]
            };
            let rel_loc = vis_loc - out_loc;
            let strip_specs = [
                ((rel_loc.x - bw, rel_loc.y - bw), (eff_size.w + bw * 2, bw)),
                ((rel_loc.x - bw, rel_loc.y + eff_size.h), (eff_size.w + bw * 2, bw)),
                ((rel_loc.x - bw, rel_loc.y), (bw, eff_size.h)),
                ((rel_loc.x + eff_size.w, rel_loc.y), (bw, eff_size.h)),
            ];
            let bufs = VeloxState::update_border_buffers(window, eff_size, bw, border_color);
            for (i, (pos_l, _)) in strip_specs.into_iter().enumerate() {
                let p: Point<i32, Physical> =
                    Point::<i32, Logical>::from(pos_l).to_physical_precise_round(scale);
                elements.push(VeloxRenderElement::Border(
                    SolidColorRenderElement::from_buffer(&bufs[i], p, scale, 1.0, Kind::Unspecified),
                ));
            }
        }
        if is_fullscreen && !pushed_fs_scrim && fs_scrim_alpha > 0.005 {
            pushed_fs_scrim = true;
            let scrim_buf = state.fs_scrim_bufs.entry(output.name()).or_default();
            scrim_buf.update(logical_size, [0.0, 0.0, 0.0, (fs_scrim_alpha * 0.92).clamp(0.0, 0.95)]);
            elements.push(VeloxRenderElement::Border(
                SolidColorRenderElement::from_buffer(
                    scrim_buf,
                    (0, 0),
                    scale,
                    1.0,
                    Kind::Unspecified,
                ),
            ));
        }
    }
    if !pushed_fs_scrim && fs_scrim_alpha > 0.005 {
        let scrim_buf = state.fs_scrim_bufs.entry(output.name()).or_default();
        scrim_buf.update(logical_size, [0.0, 0.0, 0.0, (fs_scrim_alpha * 0.92).clamp(0.0, 0.95)]);
        elements.push(VeloxRenderElement::Border(
            SolidColorRenderElement::from_buffer(
                scrim_buf,
                (0, 0),
                scale,
                1.0,
                Kind::Unspecified,
            ),
        ));
    }
    state.animator.retain_ids(&live_ids);

    // Theater-mode OLED backdrop dim behind windows so wallpapers & idle desktops stay near-black while video plays.
    if global_video_theater && output_has_video {
        state
            .theater_bg_dim_buf
            .update(logical_size, [0.0, 0.0, 0.0, state.theater_dim_alpha.clamp(0.0, 0.90)]);
        elements.push(VeloxRenderElement::Border(
            SolidColorRenderElement::from_buffer(
                &state.theater_bg_dim_buf,
                (0, 0),
                scale,
                1.0,
                Kind::Unspecified,
            ),
        ));
    }

    // 5. Layer-shell Bottom & Background
    for layer_kind in [Layer::Bottom, Layer::Background] {
        for layer in layer_map.layers_on(layer_kind).rev() {
            let loc = layer_map
                .layer_geometry(layer)
                .map(|g| g.loc)
                .unwrap_or_default()
                .to_physical_precise_round(scale);
            for elem in layer.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(
                renderer,
                loc,
                scale.into(),
                1.0,
            ) {
                elements.push(VeloxRenderElement::Wayland(elem));
            }
        }
    }
    drop(layer_map);

    // 6. Built-in GPU wallpaper
    if let Some(wp) = wallpaper {
        elements.push(VeloxRenderElement::Wallpaper(wp.render_element(output_size)));
    }

    elements
}

pub fn render_with_damage_tracker<'a>(
    damage_tracker: &mut OutputDamageTracker,
    renderer: &mut GlesRenderer,
    framebuffer: &mut <GlesRenderer as smithay::backend::renderer::RendererSuper>::Framebuffer<'a>,
    age: usize,
    elements: &[VeloxRenderElement],
    clear_color: [f32; 4],
) -> Result<Option<Vec<Rectangle<i32, Physical>>>, Box<dyn std::error::Error>> {
    let color = Color32F::new(clear_color[0], clear_color[1], clear_color[2], clear_color[3]);
    let res = damage_tracker.render_output(renderer, framebuffer, age, elements, color)?;
    Ok(res.damage.cloned())
}
