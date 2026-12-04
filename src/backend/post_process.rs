use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            damage::OutputDamageTracker,
            element::{Element, Id, Kind, RenderElement},
            gles::{
                GlesError, GlesFrame, GlesMapping, GlesRenderer, GlesTexProgram, GlesTexture,
                Uniform, UniformName, UniformType, UniformValue,
            },
            utils::{CommitCounter, DamageBag, DamageSet, DamageSnapshot, OpaqueRegions},
            Bind, Color32F, ContextId, ExportMem, Frame, Offscreen, Renderer, Texture,
        },
    },
    output::Output,
    utils::{Buffer as BufferCoord, Physical, Rectangle, Scale, Size, Transform},
};

use crate::{
    backend::VeloxRenderElement,
    dynamic_display::{
        analyze_sampled_rgba_frame, compute_backlight_target_pct, DynamicOutputState,
        OLED_DYNAMIC_FRAGMENT_SHADER,
    },
    state::VeloxState,
};

const LUMA_SAMPLE_W: i32 = 32;
const LUMA_SAMPLE_H: i32 = 18;
const LUMA_SAMPLE_INTERVAL: Duration = Duration::from_millis(110);

/// Custom exact-physical post-process element with a persistent `Id` so `OutputDamageTracker`
/// maps offscreen `scene_tex` 1:1 to physical display pixels without fractional-scale blurring or
/// spurious full-screen damage invalidation.
#[derive(Debug)]
pub struct OledPostProcessElement {
    id: Id,
    context_id: ContextId<GlesTexture>,
    texture: GlesTexture,
    output_size: Size<i32, Physical>,
    program: GlesTexProgram,
    uniforms: Vec<Uniform<'static>>,
    snapshot: DamageSnapshot<i32, BufferCoord>,
}

impl Element for OledPostProcessElement {
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.snapshot.current_commit()
    }

    fn src(&self) -> Rectangle<f64, BufferCoord> {
        Rectangle::from_size(self.texture.size().to_f64())
    }

    fn geometry(&self, _scale: Scale<f64>) -> Rectangle<i32, Physical> {
        Rectangle::from_size(self.output_size)
    }

    fn damage_since(
        &self,
        _scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        let out_rect = Rectangle::from_size(self.output_size);
        match self.snapshot.damage_since(commit) {
            Some(rects) => rects
                .into_iter()
                .filter_map(|r| {
                    Rectangle::<i32, Physical>::new((r.loc.x, r.loc.y).into(), (r.size.w, r.size.h).into())
                        .intersection(out_rect)
                })
                .collect(),
            None => DamageSet::from_slice(&[out_rect]),
        }
    }

    fn opaque_regions(&self, _scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        std::iter::once(Rectangle::from_size(self.output_size)).collect()
    }

    fn kind(&self) -> Kind {
        Kind::Unspecified
    }
}

impl RenderElement<GlesRenderer> for OledPostProcessElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoord>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        if frame.context_id() != self.context_id {
            return Ok(());
        }
        frame.render_texture_from_to(
            &self.texture,
            src,
            dst,
            damage,
            opaque_regions,
            Transform::Normal,
            1.0,
            Some(&self.program),
            &self.uniforms,
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DynamicOutputReport {
    pub apl_pct: u8,
    pub gain_pct: u8,
    pub power_saved_pct: u8,
    pub hw_backlight_pct: u8,
}

struct PerOutputPostSurface {
    scene_tex: Option<GlesTexture>,
    scene_tracker: OutputDamageTracker,
    scene_id: Id,
    damage_bag: DamageBag<i32, BufferCoord>,
    luma_tex: Option<GlesTexture>,
    pending_luma: Option<GlesMapping>,
    last_sample_at: Instant,
    tracked_size: Size<i32, Physical>,
    tracked_scale: f64,
    dyn_state: DynamicOutputState,
    report: DynamicOutputReport,
}

impl PerOutputPostSurface {
    fn new(output_size: Size<i32, Physical>, scale: f64) -> Self {
        let mut dmg = DamageBag::default();
        dmg.add([Rectangle::from_size((output_size.w.max(1), output_size.h.max(1)).into())]);
        Self {
            scene_tex: None,
            scene_tracker: OutputDamageTracker::new(
                output_size,
                Scale::from(scale),
                Transform::Normal,
            ),
            scene_id: Id::new(),
            damage_bag: dmg,
            luma_tex: None,
            pending_luma: None,
            last_sample_at: Instant::now() - Duration::from_secs(10),
            tracked_size: output_size,
            tracked_scale: scale,
            dyn_state: DynamicOutputState::default(),
            report: DynamicOutputReport {
                apl_pct: 45,
                gain_pct: 100,
                power_saved_pct: 0,
                hw_backlight_pct: 80,
            },
        }
    }
}

pub struct OledPostProcessor {
    program: Option<GlesTexProgram>,
    compile_failed: bool,
    outputs: HashMap<String, PerOutputPostSurface>,
}

impl Default for OledPostProcessor {
    fn default() -> Self {
        Self {
            program: None,
            compile_failed: false,
            outputs: HashMap::new(),
        }
    }
}

impl OledPostProcessor {
    fn ensure_program(&mut self, renderer: &mut GlesRenderer) -> Option<GlesTexProgram> {
        if let Some(ref prog) = self.program {
            return Some(prog.clone());
        }
        if self.compile_failed {
            return None;
        }
        let uniforms = [
            UniformName::new("u_zl", UniformType::Matrix4x4),
            UniformName::new("u_zr", UniformType::Matrix4x4),
            UniformName::new("u_dyn", UniformType::_4f),
            UniformName::new("u_tone", UniformType::_4f),
            UniformName::new("u_idle", UniformType::_4f),
        ];
        match renderer.compile_custom_texture_shader(OLED_DYNAMIC_FRAGMENT_SHADER, &uniforms) {
            Ok(prog) => {
                self.program = Some(prog.clone());
                Some(prog)
            }
            Err(err) => {
                tracing::warn!(?err, "Failed to compile OLED dynamic brightness shader; falling back to native composition");
                self.compile_failed = true;
                None
            }
        }
    }

    pub fn is_animating_any(&self, state: &VeloxState) -> bool {
        if !state.config.dynamic_brightness_mode.is_active() {
            return false;
        }
        self.outputs.values().any(|s| {
            (0..crate::dynamic_display::ZONE_COUNT).any(|i| {
                (s.dyn_state.cur_zone_gain[i] - s.dyn_state.target_zone_gain[i]).abs() > 0.004
            }) || (s.dyn_state.cur_global_gain - s.dyn_state.target_global_gain).abs() > 0.004
                || (s.dyn_state.cur_mix - s.dyn_state.target_mix).abs() > 0.004
        })
    }

    pub fn aggregate_report(&self, state: &VeloxState) -> Option<DynamicOutputReport> {
        let mut count = 0u32;
        let mut apl_acc = 0u32;
        let mut gain_acc = 0u32;
        let mut saved_acc = 0u32;
        let mut hw_min = 100u8;
        let mut any_hw = false;
        for out in &state.outputs {
            if let Some(surf) = self.outputs.get(&out.name()) {
                count += 1;
                apl_acc += surf.report.apl_pct as u32;
                gain_acc += surf.report.gain_pct as u32;
                saved_acc += surf.report.power_saved_pct as u32;
                hw_min = hw_min.min(surf.report.hw_backlight_pct);
                any_hw = true;
            }
        }
        if count == 0 {
            return None;
        }
        Some(DynamicOutputReport {
            apl_pct: (apl_acc / count) as u8,
            gain_pct: (gain_acc / count) as u8,
            power_saved_pct: (saved_acc / count) as u8,
            hw_backlight_pct: if any_hw { hw_min } else { state.sys_snap.brightness_pct },
        })
    }

    pub fn retain_outputs(&mut self, live_names: &[String]) {
        self.outputs.retain(|k, _| live_names.iter().any(|n| n == k));
    }

    /// Runs damage-tracked offscreen scene composition, async 32x18 luminance PBO readback,
    /// and returns `[CursorElements..., TextureShaderElement]` ready for scanout or output blitting.
    /// Falls back cleanly to raw `elements` whenever post-processing is disabled/bypassed or errors.
    #[allow(clippy::too_many_arguments)]
    pub fn process_elements(
        &mut self,
        state: &mut VeloxState,
        renderer: &mut GlesRenderer,
        output: &Output,
        output_size: Size<i32, Physical>,
        clear_color: [f32; 4],
        dt_secs: f32,
        mut elements: Vec<VeloxRenderElement>,
    ) -> Vec<VeloxRenderElement> {
        if !state.should_post_process_output(output)
            || output_size.w <= 0
            || output_size.h <= 0
        {
            return elements;
        }

        let Some(program) = self.ensure_program(renderer) else {
            state.post_process_shader_failed = true;
            return elements;
        };

        // Keep cursor on the frontmost hardware plane / crisp un-crushed layer above post-process.
        let cursor_end = elements
            .iter()
            .take_while(|e| matches!(e, VeloxRenderElement::Cursor(_)))
            .count();
        let scene_elements = elements.split_off(cursor_end);
        let cursor_elements = elements;

        let out_name = output.name();
        let scale = output.current_scale().fractional_scale();
        let surf = self
            .outputs
            .entry(out_name)
            .or_insert_with(|| PerOutputPostSurface::new(output_size, scale));

        let mut just_allocated = false;
        let tex_size_mismatch = surf
            .scene_tex
            .as_ref()
            .is_none_or(|t| t.size() != Size::from((output_size.w, output_size.h)));
        if tex_size_mismatch
            || surf.tracked_size != output_size
            || (surf.tracked_scale - scale).abs() > 0.001
        {
            let buf_size: Size<i32, BufferCoord> = (output_size.w, output_size.h).into();
            match renderer.create_buffer(Fourcc::Xbgr8888, buf_size) {
                Ok(tex) => {
                    surf.scene_tex = Some(tex);
                    surf.scene_tracker = OutputDamageTracker::new(
                        output_size,
                        Scale::from(scale),
                        Transform::Normal,
                    );
                    surf.scene_id = Id::new();
                    surf.damage_bag = DamageBag::default();
                    surf.damage_bag.add([Rectangle::from_size(buf_size)]);
                    surf.pending_luma = None;
                    surf.tracked_size = output_size;
                    surf.tracked_scale = scale;
                    just_allocated = true;
                }
                Err(err) => {
                    tracing::warn!(?err, "Failed to create offscreen scene texture; bypassing dynamic shader");
                    let mut out = cursor_elements;
                    out.extend(scene_elements);
                    return out;
                }
            }
        }

        if surf.luma_tex.is_none() {
            if let Ok(lt) =
                renderer.create_buffer(Fourcc::Abgr8888, (LUMA_SAMPLE_W, LUMA_SAMPLE_H).into())
            {
                surf.luma_tex = Some(lt);
            }
        }

        let Some(mut scene_tex) = surf.scene_tex.take() else {
            let mut out = cursor_elements;
            out.extend(scene_elements);
            return out;
        };

        // 1. Collect previously scheduled async 32x18 PBO readback with zero pipeline stall.
        if let Some(mapping) = surf.pending_luma.take() {
            if let Ok(bytes) = renderer.map_texture(&mapping) {
                let metrics = analyze_sampled_rgba_frame(
                    bytes,
                    LUMA_SAMPLE_W as usize,
                    LUMA_SAMPLE_H as usize,
                    false,
                );
                let baseline_hw = state.sys_snap.brightness_pct;
                let want_hw = compute_backlight_target_pct(
                    baseline_hw,
                    state.config.dynamic_brightness_mode,
                    state.config.dynamic_power_backlight_sync,
                    metrics.apl,
                    metrics.dark_fraction,
                    state.idle_dim_stage,
                    state.config.va_burnin_guard,
                );
                let hw_cut_ratio = if state.config.dynamic_power_backlight_sync
                    && state.sys_snap.brightness_supported
                    && baseline_hw > 0
                {
                    ((baseline_hw.saturating_sub(want_hw)) as f32 / baseline_hw as f32)
                        .clamp(0.0, 0.55)
                } else {
                    0.0
                };
                surf.dyn_state.update_targets(
                    &metrics,
                    state.config.dynamic_brightness_mode,
                    state.config.dynamic_contrast_strength,
                    state.config.dynamic_black_floor,
                    state.config.dynamic_visibility_boost,
                    hw_cut_ratio,
                );
                surf.report.apl_pct = (metrics.apl * 100.0).round() as u8;
                surf.report.gain_pct = (surf.dyn_state.cur_global_gain * 100.0).round() as u8;
                surf.report.power_saved_pct = surf.dyn_state.estimated_power_saved_pct;
                surf.report.hw_backlight_pct = want_hw;
            }
        }

        // 2. Render scene elements into offscreen texture with exact damage tracking.
        let age = if just_allocated { 0 } else { 1 };
        let color = Color32F::new(clear_color[0], clear_color[1], clear_color[2], clear_color[3]);
        let render_result: Result<Option<Vec<Rectangle<i32, BufferCoord>>>, String> = {
            match renderer.bind(&mut scene_tex) {
                Ok(mut target) => {
                    let out = match surf.scene_tracker.render_output(
                        renderer,
                        &mut target,
                        age,
                        &scene_elements,
                        color,
                    ) {
                        Ok(out_res) => Ok(out_res.damage.map(|rects| {
                            rects
                                .iter()
                                .map(|r| {
                                    Rectangle::new(
                                        (r.loc.x, r.loc.y).into(),
                                        (r.size.w, r.size.h).into(),
                                    )
                                })
                                .collect()
                        })),
                        Err(err) => Err(format!("Offscreen render_output failed: {err:?}")),
                    };
                    drop(target);
                    out
                }
                Err(err) => Err(format!("Failed to bind offscreen scene texture: {err:?}")),
            }
        };
        let render_damage = match render_result {
            Ok(dmg) => dmg,
            Err(msg) => {
                tracing::warn!("{msg}; bypassing dynamic shader");
                surf.scene_tex = Some(scene_tex);
                let mut out = cursor_elements;
                out.extend(scene_elements);
                return out;
            }
        };

        let scene_damaged = render_damage.as_ref().is_some_and(|d| !d.is_empty());

        // 3. Downsample damaged scene into 32x18 and kick off async PBO copy at <= 9 Hz.
        if state.config.dynamic_brightness_mode.is_active()
            && (scene_damaged || just_allocated)
            && surf.last_sample_at.elapsed() >= LUMA_SAMPLE_INTERVAL
            && surf.pending_luma.is_none()
        {
            if let Some(mut luma_tex) = surf.luma_tex.take() {
                let sample_ok = match renderer.bind(&mut luma_tex) {
                    Ok(mut luma_target) => {
                        let res = renderer
                            .render(
                                &mut luma_target,
                                Size::from((LUMA_SAMPLE_W, LUMA_SAMPLE_H)),
                                Transform::Normal,
                            )
                            .and_then(|mut frame| {
                                let dst = Rectangle::from_size((LUMA_SAMPLE_W, LUMA_SAMPLE_H).into());
                                let src = Rectangle::from_size(
                                    (output_size.w as f64, output_size.h as f64).into(),
                                );
                                frame.clear(Color32F::BLACK, &[dst])?;
                                frame.render_texture_from_to(
                                    &scene_tex,
                                    src,
                                    dst,
                                    &[dst],
                                    &[],
                                    Transform::Normal,
                                    1.0,
                                    None,
                                    &[],
                                )?;
                                frame.finish()
                            });
                        drop(luma_target);
                        res.is_ok()
                    }
                    Err(_) => false,
                };
                if sample_ok {
                    if let Ok(mapping) = renderer.copy_texture(
                        &luma_tex,
                        Rectangle::from_size((LUMA_SAMPLE_W, LUMA_SAMPLE_H).into()),
                        Fourcc::Abgr8888,
                    ) {
                        surf.pending_luma = Some(mapping);
                        surf.last_sample_at = Instant::now();
                    }
                }
                surf.luma_tex = Some(luma_tex);
            }
        }

        // 4. Advance temporal adaptation and pack uniforms.
        if !state.config.dynamic_brightness_mode.is_active() {
            surf.dyn_state.target_mix = 0.0;
        }
        let dyn_animating = surf.dyn_state.step(dt_secs);
        let shift_px_x = if state.idle_shift_px.0.abs() > 0.01 {
            state.idle_shift_px.0.round()
        } else {
            0.0
        };
        let shift_px_y = if state.idle_shift_px.1.abs() > 0.01 {
            state.idle_shift_px.1.round()
        } else {
            0.0
        };
        let shift_uv = (
            shift_px_x / output_size.w.max(1) as f32,
            shift_px_y / output_size.h.max(1) as f32,
        );
        let screen_dim = if state.idle_dim_alpha > 0.004 {
            state.idle_dim_alpha.clamp(0.0, 0.96)
        } else {
            0.0
        };
        let sig_changed =
            surf.dyn_state
                .update_signature(screen_dim, state.idle_highlight_cap, shift_uv);
        let uniforms =
            surf.dyn_state
                .shader_uniforms(screen_dim, state.idle_highlight_cap, shift_uv);
        surf.report.gain_pct = (surf.dyn_state.cur_global_gain * 100.0).round() as u8;

        let buf_size: Size<i32, BufferCoord> = (output_size.w, output_size.h).into();
        if sig_changed || just_allocated {
            surf.damage_bag.add([Rectangle::from_size(buf_size)]);
        } else if let Some(rects) = render_damage {
            if !rects.is_empty() {
                surf.damage_bag.add(rects);
            }
        }
        if dyn_animating {
            state.needs_redraw = true;
        }

        let snapshot = surf.damage_bag.snapshot();
        let shader_elem = OledPostProcessElement {
            id: surf.scene_id.clone(),
            context_id: renderer.context_id(),
            texture: scene_tex.clone(),
            output_size,
            program,
            uniforms: vec![
                Uniform::new(
                    "u_zl",
                    UniformValue::Matrix4x4 {
                        matrices: vec![uniforms.zones_left],
                        transpose: false,
                    },
                ),
                Uniform::new(
                    "u_zr",
                    UniformValue::Matrix4x4 {
                        matrices: vec![uniforms.zones_right],
                        transpose: false,
                    },
                ),
                Uniform::new("u_dyn", UniformValue::from(uniforms.dyn_vec)),
                Uniform::new("u_tone", UniformValue::from(uniforms.tone_vec)),
                Uniform::new("u_idle", UniformValue::from(uniforms.idle_vec)),
            ],
            snapshot,
        };
        surf.scene_tex = Some(scene_tex);

        let mut out = cursor_elements;
        out.push(VeloxRenderElement::Shader(shader_elem));
        out
    }
}
