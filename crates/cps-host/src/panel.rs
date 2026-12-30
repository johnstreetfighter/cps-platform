//! Sharp overlay panel drawn after any CRT Look at a whole-number scale on
//! the left or right edge of the window surface.

use crate::picture::{PictureRect, DEFAULT_CANVAS};

/// Which edge of the surface a panel occupies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelSide {
    Left,
    #[default]
    Right,
}

/// An opaque ARGB pixel panel drawn at an integer scale over the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub side: PanelSide,
    pub width: usize,
    pub height: usize,
    pub argb: Vec<u32>,
}

/// Default cell grid for a tuning-style panel (`32x28` cells of `8x8` px).
pub const PANEL_COLS: usize = 32;
pub const PANEL_ROWS: usize = 28;
pub const PANEL_SIZE: (u32, u32) = (PANEL_COLS as u32 * 8, PANEL_ROWS as u32 * 8);
pub const MIN_SURFACE_SIZE: (u32, u32) = DEFAULT_CANVAS;

/// Compute top-left corner and whole-number scale for a panel on `surface`.
pub fn panel_place(surface: (u32, u32), size: (u32, u32), side: PanelSide) -> ((i32, i32), u32) {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let (width, height) = match side {
        PanelSide::Left => (
            (u64::from(surface.0) * 5 / 6) as u32,
            (u64::from(surface.1) * 3 / 4) as u32,
        ),
        PanelSide::Right => ((u64::from(surface.0) * 2 / 5) as u32, surface.1),
    };
    let scale = (height / h).min(width / w).max(1);
    let x = match side {
        PanelSide::Right => i64::from(surface.0) - i64::from(w * scale),
        PanelSide::Left => 0,
    };
    let y = (i64::from(surface.1) - i64::from(h * scale)) / 2;
    ((x as i32, y as i32), scale)
}

/// Shift `rect` to the edge opposite `side` while a panel is open.
pub fn beside_panel(rect: PictureRect, surface_width: u32, side: PanelSide) -> PictureRect {
    let x = match side {
        PanelSide::Right => rect.origin.0.min(0),
        PanelSide::Left if rect.origin.0 < 0 => rect.origin.0,
        PanelSide::Left => rect.origin.0.max(surface_width as i32 - rect.size.0 as i32),
    };
    PictureRect {
        origin: (x, rect.origin.1),
        ..rect
    }
}

const SHADER: &str = r#"
struct Place { origin: vec2<f32>, scale: f32, pad: f32 };
@group(0) @binding(0) var panel: texture_2d<f32>;
@group(0) @binding(1) var<uniform> place: Place;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i & 2u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let offset = vec2<i32>(floor(at.xy)) - vec2<i32>(place.origin);
    if (any(offset < vec2<i32>(0))) {
        discard;
    }
    let p = offset / vec2<i32>(i32(place.scale));
    let size = vec2<i32>(textureDimensions(panel));
    if (any(p >= size)) {
        discard;
    }
    return vec4<f32>(textureLoad(panel, p, 0).rgb, 1.0);
}
"#;

/// GPU texture and render pipeline for compositing a [`Panel`].
pub struct PanelLayer {
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    texture: wgpu::Texture,
    place: wgpu::Buffer,
    bytes: Vec<u8>,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    side: PanelSide,
}

fn panel_texture(
    device: &wgpu::Device,
    target: wgpu::TextureFormat,
    size: (u32, u32),
) -> (wgpu::Texture, wgpu::TextureFormat) {
    let format = if target.is_srgb() {
        wgpu::TextureFormat::Bgra8UnormSrgb
    } else {
        wgpu::TextureFormat::Bgra8Unorm
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("panel"),
        size: wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    (texture, format)
}

fn panel_bind_group(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    texture: &wgpu::Texture,
    place: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("panel"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: place.as_entire_binding(),
            },
        ],
    })
}

impl PanelLayer {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> PanelLayer {
        let (texture, format) = panel_texture(device, target, PANEL_SIZE);
        let place = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("panel place"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("panel"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("panel"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let bind_group = panel_bind_group(device, &pipeline, &texture, &place);
        PanelLayer {
            pipeline,
            bind_group,
            texture,
            place,
            bytes: vec![0; (PANEL_SIZE.0 * PANEL_SIZE.1 * 4) as usize],
            format,
            size: PANEL_SIZE,
            side: PanelSide::Right,
        }
    }

    pub fn side(&self) -> PanelSide {
        self.side
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    pub fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, panel: &Panel) {
        let size = (panel.width as u32, panel.height as u32);
        if size.0 == 0 || size.1 == 0 || panel.argb.len() != panel.width * panel.height {
            return;
        }
        if size != self.size {
            let (texture, _) = panel_texture(device, self.format, size);
            self.bind_group = panel_bind_group(device, &self.pipeline, &texture, &self.place);
            self.texture = texture;
            self.bytes = vec![0; (size.0 * size.1 * 4) as usize];
            self.size = size;
        }
        self.side = panel.side;
        for (out, px) in self.bytes.as_chunks_mut::<4>().0.iter_mut().zip(&panel.argb) {
            *out = px.to_le_bytes();
        }
        queue.write_texture(
            self.texture.as_image_copy(),
            &self.bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(self.size.0 * 4),
                rows_per_image: Some(self.size.1),
            },
            self.texture.size(),
        );
    }

    pub fn place(&self, queue: &wgpu::Queue, surface: (u32, u32)) {
        let ((x, y), scale) = panel_place(surface, self.size, self.side);
        let values = [x as f32, y as f32, scale as f32, 0.0];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&self.place, 0, &bytes);
    }

    pub fn draw(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("panel"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::{picture_rect, Aspect};

    #[test]
    fn places_right_and_left_panels_and_shifts_picture() {
        assert_eq!(
            panel_place((3200, 2000), PANEL_SIZE, PanelSide::Right),
            ((1920, 440), 5)
        );
        let rect = beside_panel(
            picture_rect((3200, 2000), Aspect::True4x3),
            3200,
            PanelSide::Right,
        );
        assert_eq!((rect.origin, rect.size), ((0, 104), (2389, 1792)));

        let left_size = (320, 224);
        assert_eq!(
            panel_place((3200, 2000), left_size, PanelSide::Left),
            ((0, 328), 6)
        );
        let left_rect = beside_panel(
            picture_rect((3200, 2000), Aspect::True4x3),
            3200,
            PanelSide::Left,
        );
        assert_eq!((left_rect.origin, left_rect.size), ((811, 104), (2389, 1792)));

        let overhanging = PictureRect {
            origin: (-42, -12),
            size: (384, 224),
            scale: 1,
        };
        assert_eq!(beside_panel(overhanging, 300, PanelSide::Right), overhanging);
        assert_eq!(beside_panel(overhanging, 300, PanelSide::Left), overhanging);
    }
}
