//! CRT Look loader and GPU renderer powered by `librashader` (`MPL-2.0`).
//!
//! Supports arbitrary frame sizes and both RGBX (`Rgba8Unorm`) and ARGB
//! (`Bgra8Unorm`) uploads, parameter introspection and live tuning, off-thread
//! loading, and clean fallback on any load or validation failure.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use librashader::presets::{get_parameter_meta, ShaderFeatures, ShaderPreset};
use librashader::runtime::wgpu::{FilterChain, FilterChainOptions, WgpuOutputView};
use librashader::runtime::{FilterChainParameters, Size, Viewport};

pub use crate::picture::PictureRect;

/// Device features requested when loading looks (used only where the adapter
/// supports them).
pub fn wanted_features() -> wgpu::Features {
    wgpu::Features::ADDRESS_MODE_CLAMP_TO_BORDER
        | wgpu::Features::PIPELINE_CACHE
        | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
        | wgpu::Features::FLOAT32_FILTERABLE
}

/// A look request: caller id and path to its `.slangp` preset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookRequest {
    pub id: String,
    pub preset: PathBuf,
}

/// Outcome of loading or drawing a look.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LookEvent {
    Loaded { id: String, took: Duration },
    Failed { id: String, error: String },
}

/// Metadata for one `#pragma parameter` declared by a preset's shaders.
#[derive(Clone, Debug, PartialEq)]
pub struct LookParam {
    pub id: String,
    pub description: String,
    pub initial: f32,
    pub min: f32,
    pub max: f32,
    pub step: f32,
}

impl LookParam {
    /// True when the description starts with `[` (a section heading).
    pub fn heading(&self) -> bool {
        self.description.trim_start().starts_with('[')
    }
}

/// Live parameter overrides for a look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LookTuning {
    pub look: String,
    pub values: Vec<(String, f32)>,
}

/// Load a `.slangp` preset synchronously into a `librashader` filter chain.
pub fn load(
    preset: &Path,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    adapter: &wgpu::AdapterInfo,
) -> Result<FilterChain, String> {
    let name = preset.file_name().map_or_else(
        || preset.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let failed = |what: String| format!("{name}: {what}\nin {}", preset.display());
    if !preset.is_file() {
        return Err(failed("not found".to_owned()));
    }
    let options = FilterChainOptions {
        force_no_mipmaps: false,
        enable_cache: device.features().contains(wgpu::Features::PIPELINE_CACHE),
        adapter_info: Some(adapter.clone()),
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    #[allow(clippy::result_large_err)]
    let result = catch_unwind(AssertUnwindSafe(|| {
        FilterChain::load_from_path(preset, ShaderFeatures::NONE, device, queue, Some(&options))
    }));
    let validation = pollster::block_on(scope.pop());
    match (result, validation) {
        (Ok(Ok(chain)), None) => Ok(chain),
        (Ok(Ok(_)), Some(e)) => Err(failed(e.to_string())),
        (Ok(Err(e)), _) => Err(failed(e.to_string())),
        (Err(panic), _) => {
            let what = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_else(|| "a panic".to_owned());
            Err(failed(what))
        }
    }
}

/// Read every `#pragma parameter` declared by `preset`'s passes in declaration
/// order, with the preset's own values as `initial`.
pub fn parameters(preset: &Path) -> Result<Vec<LookParam>, String> {
    let parsed = ShaderPreset::try_parse(preset, ShaderFeatures::NONE)
        .map_err(|e| format!("{}: {e}", preset.display()))?;
    let mut meta: Vec<_> = get_parameter_meta(&parsed)
        .map_err(|e| format!("{}: {e}", preset.display()))?
        .collect();
    let mut order = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for pass in &parsed.passes {
        declared(&pass.path, &mut order, &mut seen);
    }
    let rank = |id: &str| order.iter().position(|o| o == id).unwrap_or(usize::MAX);
    meta.sort_by(|a, b| rank(&a.id).cmp(&rank(&b.id)).then_with(|| a.id.cmp(&b.id)));
    Ok(meta
        .into_iter()
        .map(|p| LookParam {
            id: p.id.to_string(),
            description: p.description,
            initial: p.initial,
            min: p.minimum,
            max: p.maximum,
            step: p.step,
        })
        .collect())
}

fn declared(source: &Path, order: &mut Vec<String>, seen: &mut std::collections::HashSet<PathBuf>) {
    if !seen.insert(source.to_path_buf()) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(source) else {
        return;
    };
    for line in text.lines() {
        let line = line.trim_start();
        if let Some(rest) = line.strip_prefix("#include") {
            if let Some(name) = rest
                .trim()
                .strip_prefix('"')
                .and_then(|r| r.split('"').next())
            {
                let dir = source.parent().unwrap_or(Path::new("."));
                declared(&dir.join(name), order, seen);
            }
        } else if let Some(rest) = line.strip_prefix("#pragma parameter ") {
            if let Some(id) = rest.split_whitespace().next() {
                if !order.iter().any(|o| o == id) {
                    order.push(id.to_owned());
                }
            }
        }
    }
}

type Loaded = (String, Result<FilterChain, String>, Duration);

/// Loads one look at a time on a worker thread. Newer requests supersede older
/// ones. Also reads parameter metadata for tuning screens.
#[derive(Default)]
pub struct Loader {
    pending: Option<mpsc::Receiver<(Loaded, Vec<LookParam>)>>,
    parameters: Option<(String, Vec<LookParam>)>,
}

impl Loader {
    pub fn request(
        &mut self,
        request: &LookRequest,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        adapter: &wgpu::AdapterInfo,
    ) {
        let (tx, rx) = mpsc::channel();
        let id = request.id.clone();
        let (request, device, queue, adapter) = (
            request.clone(),
            device.clone(),
            queue.clone(),
            adapter.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("look loader".to_owned())
            .stack_size(16 << 20)
            .spawn(move || {
                let start = Instant::now();
                let result = load(&request.preset, &device, &queue, &adapter);
                let took = start.elapsed();
                let params = match &result {
                    Ok(_) => parameters(&request.preset).unwrap_or_default(),
                    Err(_) => Vec::new(),
                };
                crate::shaders::release(&request.preset);
                let _ = tx.send(((request.id, result, took), params));
            });
        self.pending = match spawned {
            Ok(_) => Some(rx),
            Err(e) => {
                let (tx, rx) = mpsc::channel();
                let _ = tx.send((
                    (id, Err(format!("the loader thread: {e}")), Duration::ZERO),
                    Vec::new(),
                ));
                Some(rx)
            }
        };
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }

    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }

    pub fn poll(&mut self) -> Option<Loaded> {
        let rx = self.pending.as_ref()?;
        match rx.try_recv() {
            Ok(done) => {
                self.pending = None;
                Some(self.took(done))
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                None
            }
        }
    }

    pub fn wait(&mut self) -> Option<Loaded> {
        let done = self.pending.take()?.recv().ok()?;
        Some(self.took(done))
    }

    fn took(&mut self, (loaded, params): (Loaded, Vec<LookParam>)) -> Loaded {
        self.parameters = Some((loaded.0.clone(), params));
        loaded
    }

    pub fn take_parameters(&mut self) -> Option<(String, Vec<LookParam>)> {
        self.parameters.take()
    }
}

const COMPOSITE: &str = r#"
struct Place { origin: vec2<f32>, srgb: f32, pad: f32 };
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> place: Place;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i & 2u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn linear(c: vec3<f32>) -> vec3<f32> {
    return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let p = floor(at.xy - place.origin);
    let size = vec2<f32>(textureDimensions(picture));
    if (any(p < vec2<f32>(0.0)) || any(p >= size)) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let c = textureLoad(picture, vec2<i32>(p), 0).rgb;
    return vec4<f32>(select(c, linear(c), place.srgb > 0.5), 1.0);
}
"#;

const PICTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Loaded CRT Look drawing onto targets of one surface format.
pub struct Look {
    pub id: String,
    chain: FilterChain,
    input: Option<(wgpu::Texture, wgpu::TextureFormat)>,
    bytes: Vec<u8>,
    picture: Option<(wgpu::Texture, wgpu::BindGroup)>,
    fresh: bool,
    frames: usize,
    pipeline: wgpu::RenderPipeline,
    place: wgpu::Buffer,
    srgb: bool,
    defaults: Vec<(String, f32)>,
    tuned: Vec<(String, f32)>,
}

impl Look {
    pub fn new(
        id: &str,
        chain: FilterChain,
        device: &wgpu::Device,
        target: wgpu::TextureFormat,
    ) -> Look {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("look composite"),
            source: wgpu::ShaderSource::Wgsl(COMPOSITE.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("look composite"),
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
        let place = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("look place"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Look {
            id: id.to_owned(),
            chain,
            input: None,
            bytes: Vec::new(),
            picture: None,
            fresh: false,
            frames: 0,
            pipeline,
            place,
            srgb: target.is_srgb(),
            defaults: Vec::new(),
            tuned: Vec::new(),
        }
    }

    pub fn set_defaults(&mut self, params: &[LookParam]) {
        self.defaults = params
            .iter()
            .filter(|p| !p.heading())
            .map(|p| (p.id.clone(), p.initial))
            .collect();
    }

    pub fn tune(&mut self, values: &[(String, f32)]) {
        if self.tuned == values {
            return;
        }
        let defaults = &self.defaults;
        self.chain.parameters().update_parameters(|map| {
            for (id, initial) in defaults {
                let value = values
                    .iter()
                    .find(|(v, _)| v == id)
                    .map_or(*initial, |&(_, v)| v);
                map.insert(id.as_str().into(), value);
            }
            for (id, value) in values {
                map.insert(id.as_str().into(), *value);
            }
        });
        self.tuned = values.to_vec();
        self.fresh = false;
    }

    pub fn parameter(&self, id: &str) -> Option<f32> {
        self.chain.parameters().parameter_value(id)
    }

    fn ensure_input(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        format: wgpu::TextureFormat,
    ) -> &wgpu::Texture {
        let fits = self
            .input
            .as_ref()
            .is_some_and(|(t, f)| (t.width(), t.height()) == size && *f == format);
        if !fits {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("look input"),
                size: wgpu::Extent3d {
                    width: size.0,
                    height: size.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            self.input = Some((tex, format));
        }
        &self.input.as_ref().expect("input created").0
    }

    /// Upload an RGBX byte buffer (`Rgba8Unorm`).
    pub fn upload_rgbx(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        rgbx: &[u8],
    ) {
        let input = self.ensure_input(device, size, wgpu::TextureFormat::Rgba8Unorm);
        queue.write_texture(
            input.as_image_copy(),
            rgbx,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: Some(size.1),
            },
            input.size(),
        );
        self.fresh = false;
    }

    /// Upload an ARGB `u32` buffer (`Bgra8Unorm` in little-endian memory).
    pub fn upload_argb(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        argb: &[u32],
    ) {
        self.bytes.resize(argb.len() * 4, 0);
        for (out, px) in self.bytes.as_chunks_mut::<4>().0.iter_mut().zip(argb) {
            *out = px.to_le_bytes();
        }
        let _ = self.ensure_input(device, size, wgpu::TextureFormat::Bgra8Unorm);
        let input = &self.input.as_ref().expect("input created").0;
        queue.write_texture(
            input.as_image_copy(),
            &self.bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: Some(size.1),
            },
            input.size(),
        );
        self.fresh = false;
    }

    pub fn has_picture(&self) -> bool {
        self.input.is_some()
    }

    /// Draw the loaded filter chain into `rect` on `target`, clearing outside
    /// to black.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        rect: PictureRect,
    ) -> Result<(), String> {
        let Some((input, _)) = &self.input else {
            return Err("no game picture to draw".to_owned());
        };
        let (w, h) = (rect.size.0.max(1), rect.size.1.max(1));
        let resized = self
            .picture
            .as_ref()
            .is_none_or(|(t, _)| (t.width(), t.height()) != (w, h));
        if resized {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("look picture"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: PICTURE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("look composite"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.place.as_entire_binding(),
                    },
                ],
            });
            self.picture = Some((texture, bind));
            self.fresh = false;
        }
        let (texture, bind) = self.picture.as_ref().expect("picture created");
        if !self.fresh {
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let viewport = Viewport {
                x: 0.0,
                y: 0.0,
                mvp: None,
                output: WgpuOutputView::new_from_raw(&view, Size::new(w, h), PICTURE_FORMAT),
                size: Size::new(w, h),
            };
            self.chain
                .frame(input, &viewport, encoder, self.frames, None)
                .map_err(|e| format!("drawing the look: {e}"))?;
            self.frames += 1;
            self.fresh = true;
        }
        let values = [
            rect.origin.0 as f32,
            rect.origin.1 as f32,
            if self.srgb { 1.0 } else { 0.0 },
            0.0,
        ];
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&self.place, 0, &bytes);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("look composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
        Ok(())
    }
}

/// First non-empty line of a look error, suited for short status notices.
pub fn first_line(error: &str) -> &str {
    error
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNTH_SHADER: &str = r#"#version 450
layout(push_constant) uniform Push {
    vec4 SourceSize;
    vec4 OutputSize;
    float GAIN;
} params;

#pragma parameter GAIN "Gain" 1.0 0.0 4.0 0.1

layout(std140, set = 0, binding = 0) uniform UBO {
    mat4 MVP;
} global;

#pragma stage vertex
layout(location = 0) in vec4 Position;
layout(location = 1) in vec2 TexCoord;
layout(location = 0) out vec2 vTexCoord;
void main() {
    gl_Position = global.MVP * Position;
    vTexCoord = TexCoord;
}

#pragma stage fragment
layout(location = 0) in vec2 vTexCoord;
layout(location = 0) out vec4 FragColor;
layout(set = 0, binding = 2) uniform sampler2D Source;
void main() {
    vec3 c = texture(Source, vTexCoord).rgb * params.GAIN;
    FragColor = vec4(clamp(c, 0.0, 1.0), 1.0);
}
"#;

    fn gpu() -> Option<(wgpu::Device, wgpu::Queue, wgpu::AdapterInfo)> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .ok()?;
        let mut limits = wgpu::Limits::default();
        limits.max_inter_stage_shader_variables = adapter.limits().max_inter_stage_shader_variables;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("look test"),
            required_features: wanted_features() & adapter.features(),
            required_limits: limits,
            ..wgpu::DeviceDescriptor::default()
        }))
        .ok()?;
        Some((device, queue, adapter.get_info()))
    }

    fn scratch_preset(name: &str) -> (PathBuf, PathBuf) {
        let dir = std::env::temp_dir().join(format!("cps-host-look-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let shader = dir.join("gain.slang");
        let preset = dir.join("gain.slangp");
        std::fs::write(&shader, SYNTH_SHADER).unwrap();
        std::fs::write(
            &preset,
            "shaders = 1\nshader0 = gain.slang\nfilter_linear0 = false\nGAIN = 1.0\n",
        )
        .unwrap();
        (dir, preset)
    }

    #[test]
    fn first_line_trims_and_keeps_summary() {
        assert_eq!(first_line("\n  a.slangp: not found\nin /tmp"), "a.slangp: not found");
        assert_eq!(first_line("one line"), "one line");
        assert_eq!(first_line(""), "");
    }

    #[test]
    fn loader_parameters_and_tuning_work_with_synthetic_shader() {
        let Some((device, queue, info)) = gpu() else {
            eprintln!("skipping: no graphics adapter");
            return;
        };
        let (dir, preset) = scratch_preset("synth");
        let mut loader = Loader::default();
        loader.request(
            &LookRequest {
                id: "gain".into(),
                preset: preset.clone(),
            },
            &device,
            &queue,
            &info,
        );
        let (id, result, _) = loader.wait().expect("loader returns");
        assert_eq!(id, "gain");
        let (_, params) = loader.take_parameters().expect("params returned");
        assert_eq!(params.len(), 1);
        assert_eq!(params[0].id, "GAIN");

        let mut look = Look::new(&id, result.unwrap(), &device, wgpu::TextureFormat::Rgba8Unorm);
        look.set_defaults(&params);
        look.tune(&[("GAIN".to_owned(), 2.0)]);
        assert_eq!(look.parameter("GAIN"), Some(2.0));

        let rgbx = [64u8, 64, 64, 255].repeat(8 * 8);
        look.upload_rgbx(&device, &queue, (8, 8), &rgbx);
        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 64 * 4 * 64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        look.draw(
            &device,
            &queue,
            &mut encoder,
            &view,
            PictureRect {
                origin: (16, 16),
                size: (32, 32),
                scale: 4,
            },
        )
        .unwrap();
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(64),
                },
            },
            target.size(),
        );
        queue.submit([encoder.finish()]);
        readback.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .unwrap();
        let bytes = readback.slice(..).get_mapped_range().unwrap();
        let inside = &bytes[(32 * 64 + 32) * 4..(32 * 64 + 32) * 4 + 3];
        let outside = &bytes[..3];
        assert!(inside[0] > 100 && inside[0] < 160, "gained pixel: {inside:?}");
        assert_eq!(outside, [0, 0, 0], "black border");
        drop(bytes);

        let missing = load(&dir.join("missing.slangp"), &device, &queue, &info)
            .err()
            .unwrap();
        assert!(first_line(&missing).contains("missing.slangp"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
