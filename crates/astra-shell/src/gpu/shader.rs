//! Hot-reloadable WGSL shaders for widget backgrounds.
//!
//! Shaders live in `shaders/*.wgsl`. A fixed fullscreen vertex stage supplies
//! `uv`; the fragment stage receives a uniform block with elapsed time and the
//! target size. Saving a file bumps a generation counter, and the render
//! pipeline is rebuilt on the next frame — no restart. A shader that fails to
//! compile is logged once and skipped, leaving the flat fill behind it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use egui_wgpu::wgpu;
use egui_wgpu::{CallbackTrait, ScreenDescriptor};
use parking_lot::Mutex;

/// Prepended to every user shader so the fullscreen triangle and the uniform
/// block are always available without boilerplate.
const PRELUDE: &str = r#"
struct Uniforms {
    time: f32,
    width: f32,
    height: f32,
    _pad: f32,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    // Fullscreen triangle; no vertex buffer needed.
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    var out: VertexOut;
    out.uv = vec2<f32>(x, y);
    out.position = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    return out;
}
"#;

#[derive(Clone)]
struct ShaderSource {
    source: String,
    generation: u64,
}

pub struct ShaderCache {
    dir: PathBuf,
    /// Colour format of the surface egui renders into; a pipeline whose
    /// target format differs is rejected by the render pass.
    format: wgpu::TextureFormat,
    /// Source text per shader name, reloaded when the watcher fires.
    sources: Arc<Mutex<HashMap<String, ShaderSource>>>,
    generation: Arc<Mutex<u64>>,
}

impl ShaderCache {
    pub fn new(data_dir: &Path, format: wgpu::TextureFormat) -> Self {
        let dir = data_dir.join("shaders");
        std::fs::create_dir_all(&dir).ok();
        Self {
            dir,
            format,
            sources: Arc::new(Mutex::new(HashMap::new())),
            generation: Arc::new(Mutex::new(1)),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Drop a cached source so it is re-read, and force a pipeline rebuild.
    pub fn invalidate(&self, name: &str) {
        self.sources.lock().remove(name);
        *self.generation.lock() += 1;
        tracing::info!(shader = name, "shader invalidated");
    }

    pub fn invalidate_all(&self) {
        self.sources.lock().clear();
        *self.generation.lock() += 1;
    }

    /// Read a shader from disk, caching the text until it is invalidated.
    fn source(&self, name: &str) -> Option<ShaderSource> {
        if let Some(cached) = self.sources.lock().get(name) {
            return Some(cached.clone());
        }

        let path = self.dir.join(name);
        let text = std::fs::read_to_string(&path)
            .inspect_err(|err| tracing::warn!(path = %path.display(), %err, "shader missing"))
            .ok()?;

        let entry =
            ShaderSource { source: format!("{PRELUDE}\n{text}"), generation: *self.generation.lock() };
        self.sources.lock().insert(name.to_owned(), entry.clone());
        Some(entry)
    }

    /// Queue a shader-painted rectangle into the current egui layer.
    pub fn paint(&self, ui: &egui::Ui, rect: egui::Rect, name: &str, time: f32) {
        let Some(entry) = self.source(name) else { return };

        ui.painter().add(egui_wgpu::Callback::new_paint_callback(
            rect,
            ShaderCallback {
                key: name.to_owned(),
                source: entry.source,
                generation: entry.generation,
                time,
                size: [rect.width(), rect.height()],
                format: self.format,
            },
        ));
    }
}

struct ShaderCallback {
    key: String,
    source: String,
    generation: u64,
    time: f32,
    size: [f32; 2],
    format: wgpu::TextureFormat,
}

/// One compiled pipeline plus its uniform plumbing.
struct Compiled {
    generation: u64,
    /// `None` once compilation has failed, so it is not retried every frame.
    pipeline: Option<wgpu::RenderPipeline>,
    bind_group: wgpu::BindGroup,
    buffer: wgpu::Buffer,
}

#[derive(Default)]
struct Store {
    shaders: HashMap<String, Compiled>,
}

impl CallbackTrait for ShaderCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let store = resources.entry::<Store>().or_insert_with(Store::default);

        let stale = store
            .shaders
            .get(&self.key)
            .is_none_or(|compiled| compiled.generation != self.generation);
        if stale {
            let compiled = compile(device, &self.key, &self.source, self.generation, self.format);
            store.shaders.insert(self.key.clone(), compiled);
        }

        if let Some(compiled) = store.shaders.get(&self.key) {
            let uniforms = [self.time, self.size[0], self.size[1], 0.0];
            queue.write_buffer(&compiled.buffer, 0, bytemuck_cast(&uniforms));
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(store) = resources.get::<Store>() else { return };
        let Some(compiled) = store.shaders.get(&self.key) else { return };
        let Some(pipeline) = &compiled.pipeline else { return };

        render_pass.set_pipeline(pipeline);
        render_pass.set_bind_group(0, &compiled.bind_group, &[]);
        render_pass.draw(0..3, 0..1);
    }
}

fn compile(
    device: &wgpu::Device,
    name: &str,
    source: &str,
    generation: u64,
    format: wgpu::TextureFormat,
) -> Compiled {
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("astra-shader-uniforms"),
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("astra-shader-layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    });

    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("astra-shader-bind-group"),
        layout: &layout,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
    });

    // A bad shader must not abort the process, so swallow the validation error
    // and report the shader as uncompilable instead.
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(name),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });

    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("astra-shader-pipeline-layout"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });

    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(name),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    let failed = pollster::block_on(scope.pop());
    if let Some(error) = failed {
        tracing::error!(shader = name, %error, "shader compile failed");
        return Compiled { generation, pipeline: None, bind_group, buffer };
    }

    tracing::info!(shader = name, "shader compiled");
    Compiled { generation, pipeline: Some(pipeline), bind_group, buffer }
}

/// `[f32; 4]` as bytes, without pulling in a casting crate for four floats.
fn bytemuck_cast(values: &[f32; 4]) -> &[u8] {
    // Safety: f32 has no padding or invalid bit patterns, and the slice borrows
    // the same lifetime as the input.
    unsafe { std::slice::from_raw_parts(values.as_ptr() as *const u8, std::mem::size_of_val(values)) }
}
