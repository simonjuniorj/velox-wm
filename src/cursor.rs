use std::sync::Mutex;

use drm_fourcc::DrmFourcc;
use smithay::{
    backend::renderer::{
        element::{
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            Kind,
        },
        gles::GlesRenderer,
        ImportAll, ImportMem,
    },
    input::pointer::{CursorImageAttributes, CursorImageStatus},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    render_elements,
    utils::{Logical, Physical, Point, Transform},
    wayland::compositor::with_states,
};

render_elements! {
    pub CursorRenderElement<R> where R: ImportAll + ImportMem;
    Surface=WaylandSurfaceRenderElement<R>,
    Memory=MemoryRenderBufferRenderElement<R>,
}

/// Extracts the logical cursor hotspot `(hotspot_x, hotspot_y)` set by the client via
/// `wl_pointer.set_cursor(serial, surface, hotspot_x, hotspot_y)`.
pub fn cursor_surface_hotspot(surface: &WlSurface) -> Point<i32, Logical> {
    with_states(surface, |states| {
        states
            .data_map
            .get::<Mutex<CursorImageAttributes>>()
            .and_then(|m| m.lock().ok().map(|attr| attr.hotspot))
            .unwrap_or_default()
    })
}

/// Computes the exact physical top-left render position of a cursor surface so its visual
/// hotspot `(hotspot_x, hotspot_y)` lands on `location` at the given output `scale`.
pub fn apply_cursor_hotspot(
    location: Point<f64, Logical>,
    hotspot: Point<i32, Logical>,
    scale: f64,
) -> Point<i32, Physical> {
    let adjusted = location - hotspot.to_f64();
    adjusted.to_physical_precise_round(scale)
}

/// Manages rendering the pointer cursor in bare-metal DRM mode.
pub struct CursorManager {
    default_buffer: MemoryRenderBuffer,
}

impl CursorManager {
    pub fn new() -> Self {
        let (rgba, w, h) = build_default_cursor_rgba();
        let default_buffer = MemoryRenderBuffer::from_slice(
            &rgba,
            DrmFourcc::Abgr8888,
            (w, h),
            1,
            Transform::Normal,
            None,
        );
        Self { default_buffer }
    }

    pub fn render_elements(
        &self,
        renderer: &mut GlesRenderer,
        status: &CursorImageStatus,
        location: Point<f64, Logical>,
        scale: f64,
    ) -> Vec<CursorRenderElement<GlesRenderer>> {
        match status {
            CursorImageStatus::Hidden => Vec::new(),
            CursorImageStatus::Surface(surface) => {
                let hotspot = cursor_surface_hotspot(surface);
                let pos = apply_cursor_hotspot(location, hotspot, scale);
                render_elements_from_surface_tree(
                    renderer,
                    surface,
                    pos,
                    scale,
                    1.0,
                    Kind::Cursor,
                )
                .into_iter()
                .map(CursorRenderElement::Surface)
                .collect()
            }
            CursorImageStatus::Named(_) => {
                let pos = apply_cursor_hotspot(location, (0, 0).into(), scale);
                match MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    (pos.x as f64, pos.y as f64),
                    &self.default_buffer,
                    None,
                    None,
                    None,
                    Kind::Cursor,
                ) {
                    Ok(elem) => vec![CursorRenderElement::Memory(elem)],
                    Err(_) => Vec::new(),
                }
            }
        }
    }
}

/// Generates a crisp 20x20 white arrow cursor with a dark 1px border (tip hotspot at 0,0).
fn build_default_cursor_rgba() -> (Vec<u8>, i32, i32) {
    const W: usize = 20;
    const H: usize = 20;
    #[rustfmt::skip]
    const SHAPE: [&str; H] = [
        "B...................",
        "BB..................",
        "BWB.................",
        "BWWB................",
        "BWWWB...............",
        "BWWWWB..............",
        "BWWWWWB.............",
        "BWWWWWWB............",
        "BWWWWWWWB...........",
        "BWWWWWWWWB..........",
        "BWWWWWWWWWB.........",
        "BWWWWWWWWWWB........",
        "BWWWWWWBBBBBB.......",
        "BWWWBWWB............",
        "BWWB.BWWB...........",
        "BWB..BWWB...........",
        "BB....BWWB..........",
        "B.....BWWB..........",
        ".......BB...........",
        "....................",
    ];

    let mut rgba = Vec::with_capacity(W * H * 4);
    for row in SHAPE {
        for ch in row.bytes() {
            match ch {
                b'B' => rgba.extend_from_slice(&[12, 16, 28, 255]),
                b'W' => rgba.extend_from_slice(&[245, 248, 255, 255]),
                _ => rgba.extend_from_slice(&[0, 0, 0, 0]),
            }
        }
    }
    (rgba, W as i32, H as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_hotspot_subtraction_aligns_visual_tip_with_logical_point() {
        let logical_click: Point<f64, Logical> = (400.0, 300.0).into();
        let hotspot: Point<i32, Logical> = (12, 8).into();

        // At 1.0x scale: surface top-left must shift by (-12, -8) so pixel (12, 8) lands on (400, 300)
        let phys_1x = apply_cursor_hotspot(logical_click, hotspot, 1.0);
        assert_eq!(phys_1x, Point::<i32, Physical>::from((388, 292)));

        // At 1.5x fractional HiDPI scale: (400 - 12) * 1.5 = 582, (300 - 8) * 1.5 = 438
        let phys_15x = apply_cursor_hotspot(logical_click, hotspot, 1.5);
        assert_eq!(phys_15x, Point::<i32, Physical>::from((582, 438)));

        // At 2.0x HiDPI scale: (400 - 12) * 2 = 776, (300 - 8) * 2 = 584
        let phys_2x = apply_cursor_hotspot(logical_click, hotspot, 2.0);
        assert_eq!(phys_2x, Point::<i32, Physical>::from((776, 584)));
    }
}
