//! GPU video presentation for the egui/wgpu UI.
//!
//! Decoded planes are uploaded as-is (8-bit or 16-bit textures, at their
//! native stride) and converted to RGB in a fragment shader: colour matrix
//! (BT.601/709/2020), limited/full range, a basic HDR→SDR tone map, and the
//! user's picture adjustments. Rotation, flips and crop are a texture
//! coordinate transform; aspect ratio and zoom decide the target rectangle
//! (see [`geometry`]). This replaces VLC's `vout` + OpenGL converters
//! (`modules/video_output/opengl/*`).

pub mod geometry;

use aether_core::player::PictureSettings;
use aether_engine::{Matrix, PixelLayout, Transfer, VideoFrame};
use eframe::egui;
use eframe::egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor, wgpu};
use std::num::NonZeroU64;
use std::sync::Arc;

const SHADER_COMMON: &str = include_str!("shader.wgsl");

const FLOAT_SAMPLING: &str = r"
@group(0) @binding(1) var t0: texture_2d<f32>;
@group(0) @binding(2) var t1: texture_2d<f32>;
@group(0) @binding(3) var t2: texture_2d<f32>;
@group(0) @binding(4) var smp: sampler;
fn sample_y(tc: vec2<f32>) -> f32 { return textureSampleLevel(t0, smp, tc, 0.0).r; }
fn sample_u(tc: vec2<f32>) -> f32 { return textureSampleLevel(t1, smp, tc, 0.0).r; }
fn sample_v(tc: vec2<f32>) -> f32 { return textureSampleLevel(t2, smp, tc, 0.0).r; }
fn sample_uv(tc: vec2<f32>) -> vec2<f32> { return textureSampleLevel(t1, smp, tc, 0.0).rg; }
fn sample_rgba(tc: vec2<f32>) -> vec3<f32> { return textureSampleLevel(t0, smp, tc, 0.0).rgb; }
";

const UINT_SAMPLING: &str = r"
@group(0) @binding(1) var t0: texture_2d<u32>;
@group(0) @binding(2) var t1: texture_2d<u32>;
@group(0) @binding(3) var t2: texture_2d<u32>;
fn load_px(t: texture_2d<u32>, p: vec2<i32>) -> vec4<f32> {
    let d = vec2<i32>(textureDimensions(t));
    return vec4<f32>(textureLoad(t, clamp(p, vec2(0), d - vec2(1)), 0));
}
fn bilinear(t: texture_2d<u32>, tc: vec2<f32>) -> vec4<f32> {
    let pos = tc * vec2<f32>(textureDimensions(t)) - 0.5;
    let f = fract(pos);
    let i = vec2<i32>(floor(pos));
    let a = load_px(t, i);
    let b = load_px(t, i + vec2(1, 0));
    let c = load_px(t, i + vec2(0, 1));
    let d = load_px(t, i + vec2(1, 1));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y) * u.adj2.z;
}
fn sample_y(tc: vec2<f32>) -> f32 { return bilinear(t0, tc).r; }
fn sample_u(tc: vec2<f32>) -> f32 { return bilinear(t1, tc).r; }
fn sample_v(tc: vec2<f32>) -> f32 { return bilinear(t2, tc).r; }
fn sample_uv(tc: vec2<f32>) -> vec2<f32> { return bilinear(t1, tc).rg; }
fn sample_rgba(tc: vec2<f32>) -> vec3<f32> { return bilinear(t0, tc).rgb; }
";

/// Shader uniforms (layout mirrors `Uniforms` in `shader.wgsl`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Uniforms {
    m: [[f32; 4]; 3],
    uv: [[f32; 4]; 2],
    adj: [f32; 4],
    adj2: [f32; 4],
    modes: [u32; 4],
}

/// Kr/Kb luma coefficients of a colour matrix.
fn coefficients(m: Matrix) -> (f32, f32) {
    match m {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt2020 => (0.2627, 0.0593),
    }
}

/// YUV→RGB rows acting on normalised (Y', Cb', Cr', 1) for `bits`-deep
/// samples in limited (TV) or full (PC) range.
pub fn yuv_matrix(m: Matrix, full_range: bool, bits: u32) -> [[f32; 4]; 3] {
    let (kr, kb) = coefficients(m);
    let kg = 1.0 - kr - kb;
    let bits = bits.clamp(8, 16);
    let maxv = ((1u32 << bits) - 1) as f32;
    let sh = (1u32 << (bits - 8)) as f32;
    let (ys, yo, cs, co) = if full_range {
        (1.0, 0.0, 1.0, (1u32 << (bits - 1)) as f32 / maxv)
    } else {
        (
            maxv / (219.0 * sh),
            16.0 * sh / maxv,
            maxv / (224.0 * sh),
            128.0 * sh / maxv,
        )
    };
    // R = Y + rv·Cr ; G = Y + gu·Cb + gv·Cr ; B = Y + bu·Cb
    let rv = 2.0 * (1.0 - kr);
    let gu = -2.0 * kb * (1.0 - kb) / kg;
    let gv = -2.0 * kr * (1.0 - kr) / kg;
    let bu = 2.0 * (1.0 - kb);
    let row = |u: f32, v: f32| [ys, u * cs, v * cs, -yo * ys - (u + v) * cs * co];
    [row(0.0, rv), row(gu, gv), row(bu, 0.0)]
}

/// Builds the shader uniforms for presenting `frame` with `picture` settings.
pub fn uniforms(frame: &VideoFrame, picture: &PictureSettings, srgb_target: bool) -> Uniforms {
    let rotation = geometry::total_rotation(frame.rotation, picture);
    let uvm = geometry::uv_transform(rotation, picture);
    let (mode, bits, scale) = match frame.layout {
        PixelLayout::Yuv420p | PixelLayout::Yuvj420p => (0, 8, 1.0),
        PixelLayout::Nv12 => (1, 8, 1.0),
        PixelLayout::Yuv420p10 => (0, 10, 1.0 / 1023.0),
        // P010 keeps 10 bits in the high bits of each 16-bit sample:
        // normalised by 65535 the codes behave like 16-bit range codes.
        PixelLayout::P010 => (1, 16, 1.0 / 65535.0),
        PixelLayout::Rgba | PixelLayout::Other => (2, 8, 1.0),
    };
    let m = if mode == 2 {
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]
    } else {
        yuv_matrix(frame.matrix(), frame.full_range(), bits)
    };
    let transfer = match frame.transfer() {
        Transfer::Sdr => 0,
        Transfer::Pq => 1,
        Transfer::Hlg => 2,
    };
    let p = picture.sanitized();
    let hue = p.hue.to_radians();
    Uniforms {
        m,
        uv: [
            [uvm[0][0], uvm[0][1], uvm[0][2], 0.0],
            [uvm[1][0], uvm[1][1], uvm[1][2], 0.0],
        ],
        adj: [p.brightness, p.contrast, p.saturation, 1.0 / p.gamma],
        adj2: [
            hue.cos(),
            hue.sin(),
            scale,
            if p.color_is_neutral() { 0.0 } else { 1.0 },
        ],
        modes: [
            mode,
            transfer,
            frame.bt2020_primaries() as u32,
            srgb_target as u32,
        ],
    }
}

struct Planes {
    key: (PixelLayout, u32, u32),
    /// texture, width, height, bytes per texel
    textures: Vec<(wgpu::Texture, u32, u32, u32)>,
    bind_group: wgpu::BindGroup,
    uint: bool,
}

/// GPU state for the video view, stored in egui's callback resources.
pub struct VideoResources {
    float_pipeline: wgpu::RenderPipeline,
    uint_pipeline: wgpu::RenderPipeline,
    float_layout: wgpu::BindGroupLayout,
    uint_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    dummy_float: wgpu::TextureView,
    dummy_uint: wgpu::TextureView,
    planes: Option<Planes>,
    last_frame: u64,
    srgb_target: bool,
}

fn bind_layout(device: &wgpu::Device, uint: bool) -> wgpu::BindGroupLayout {
    let tex = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            multisampled: false,
            sample_type: if uint {
                wgpu::TextureSampleType::Uint
            } else {
                wgpu::TextureSampleType::Float { filterable: true }
            },
            view_dimension: wgpu::TextureViewDimension::D2,
        },
        count: None,
    };
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(std::mem::size_of::<Uniforms>() as u64),
            },
            count: None,
        },
        tex(1),
        tex(2),
        tex(3),
    ];
    if !uint {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 4,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
    }
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("aether-video-bgl"),
        entries: &entries,
    })
}

fn pipeline(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uint: bool,
    target: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let src = format!(
        "{}\n{}",
        if uint { UINT_SAMPLING } else { FLOAT_SAMPLING },
        SHADER_COMMON
    );
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(if uint {
            "aether-video-uint"
        } else {
            "aether-video-float"
        }),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("aether-video-pl"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("aether-video"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_main"),
            targets: &[Some(wgpu::ColorTargetState {
                format: target,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn dummy(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("aether-video-dummy"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl VideoResources {
    pub fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let float_layout = bind_layout(device, false);
        let uint_layout = bind_layout(device, true);
        Self {
            float_pipeline: pipeline(device, &float_layout, false, target),
            uint_pipeline: pipeline(device, &uint_layout, true, target),
            float_layout,
            uint_layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("aether-video-sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("aether-video-uniforms"),
                size: std::mem::size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            dummy_float: dummy(device, wgpu::TextureFormat::R8Unorm),
            dummy_uint: dummy(device, wgpu::TextureFormat::R16Uint),
            planes: None,
            last_frame: u64::MAX,
            srgb_target: target.is_srgb(),
        }
    }

    pub fn srgb_target(&self) -> bool {
        self.srgb_target
    }

    fn ensure_planes(&mut self, device: &wgpu::Device, frame: &VideoFrame) -> bool {
        let key = (frame.layout, frame.width, frame.height);
        if self.planes.as_ref().is_some_and(|p| p.key == key) {
            return true;
        }
        let (w, h) = (frame.width.max(1), frame.height.max(1));
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        use wgpu::TextureFormat as F;
        let (specs, uint): (Vec<(F, u32, u32, u32)>, bool) = match frame.layout {
            PixelLayout::Yuv420p | PixelLayout::Yuvj420p => (
                vec![
                    (F::R8Unorm, w, h, 1),
                    (F::R8Unorm, cw, ch, 1),
                    (F::R8Unorm, cw, ch, 1),
                ],
                false,
            ),
            PixelLayout::Nv12 => (vec![(F::R8Unorm, w, h, 1), (F::Rg8Unorm, cw, ch, 2)], false),
            PixelLayout::Yuv420p10 => (
                vec![
                    (F::R16Uint, w, h, 2),
                    (F::R16Uint, cw, ch, 2),
                    (F::R16Uint, cw, ch, 2),
                ],
                true,
            ),
            PixelLayout::P010 => (vec![(F::R16Uint, w, h, 2), (F::Rg16Uint, cw, ch, 4)], true),
            PixelLayout::Rgba => (vec![(F::Rgba8Unorm, w, h, 4)], false),
            PixelLayout::Other => return false,
        };
        let max = device.limits().max_texture_dimension_2d;
        if w > max || h > max {
            tracing::error!("video {w}×{h} exceeds the GPU texture limit {max}");
            return false;
        }
        let textures: Vec<_> = specs
            .iter()
            .map(|&(format, tw, th, bpp)| {
                let t = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("aether-video-plane"),
                    size: wgpu::Extent3d {
                        width: tw,
                        height: th,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                (t, tw, th, bpp)
            })
            .collect();
        let views: Vec<wgpu::TextureView> = textures
            .iter()
            .map(|(t, ..)| t.create_view(&wgpu::TextureViewDescriptor::default()))
            .collect();
        let dummy = if uint {
            &self.dummy_uint
        } else {
            &self.dummy_float
        };
        let view = |i: usize| views.get(i).unwrap_or(dummy);
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: self.uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(view(0)),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(view(1)),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(view(2)),
            },
        ];
        if !uint {
            entries.push(wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            });
        }
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("aether-video-bg"),
            layout: if uint {
                &self.uint_layout
            } else {
                &self.float_layout
            },
            entries: &entries,
        });
        self.planes = Some(Planes {
            key,
            textures,
            bind_group,
            uint,
        });
        self.last_frame = u64::MAX;
        true
    }

    /// Uploads `frame` (unless it is already on the GPU) and the uniforms.
    /// Returns false when the frame cannot be shown.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &VideoFrame,
        u: &Uniforms,
    ) -> bool {
        if !self.ensure_planes(device, frame) {
            self.planes = None;
            return false;
        }
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(u));
        if frame.id == self.last_frame {
            return true;
        }
        let Some(p) = self.planes.as_ref() else {
            return false;
        };
        let planes = frame.planes();
        for (i, (tex, tw, th, bpp)) in p.textures.iter().enumerate() {
            let Some(pl) = planes.get(i) else {
                return false;
            };
            let row = (*tw * *bpp) as usize;
            let needed = pl.stride * (*th as usize - 1) + row;
            if pl.stride < row || pl.data.len() < needed {
                tracing::error!(
                    "plane {i} too small: stride {} len {} need {needed}",
                    pl.stride,
                    pl.data.len()
                );
                return false;
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &pl.data[..needed],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pl.stride as u32),
                    rows_per_image: Some(*th),
                },
                wgpu::Extent3d {
                    width: *tw,
                    height: *th,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.last_frame = frame.id;
        true
    }

    /// Draws the prepared picture into the current viewport.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(p) = &self.planes {
            pass.set_pipeline(if p.uint {
                &self.uint_pipeline
            } else {
                &self.float_pipeline
            });
            pass.set_bind_group(0, &p.bind_group, &[]);
            pass.draw(0..4, 0..1);
        }
    }
}

/// Registers the renderer with eframe's wgpu state. Call once at startup.
pub fn install(render_state: &egui_wgpu::RenderState) {
    let res = VideoResources::new(&render_state.device, render_state.target_format);
    render_state.renderer.write().callback_resources.insert(res);
}

struct VideoCallback {
    frame: Arc<VideoFrame>,
    picture: PictureSettings,
}

impl CallbackTrait for VideoCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _screen: &ScreenDescriptor,
        _encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(r) = resources.get_mut::<VideoResources>() {
            let u = uniforms(&self.frame, &self.picture, r.srgb_target());
            r.prepare(device, queue, &self.frame, &u);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        if let Some(r) = resources.get::<VideoResources>() {
            r.draw(pass);
        }
    }
}

/// A paint callback that draws `frame` filling `rect` (compute `rect` with
/// [`geometry::video_rect`]; the painter's clip rect hides zoomed overflow).
pub fn paint_callback(
    rect: egui::Rect,
    frame: Arc<VideoFrame>,
    picture: PictureSettings,
) -> egui::PaintCallback {
    egui_wgpu::Callback::new_paint_callback(rect, VideoCallback { frame, picture })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(m: &[[f32; 4]; 3], y: f32, u: f32, v: f32) -> [f32; 3] {
        let p = [y, u, v, 1.0];
        m.map(|r| r.iter().zip(p).map(|(a, b)| a * b).sum())
    }

    #[test]
    fn bt601_limited_range_primaries() {
        let m = yuv_matrix(Matrix::Bt601, false, 8);
        let n = |v: f32| v / 255.0;
        // FFmpeg's BT.601 TV-range red: Y=81, Cb=90, Cr=240.
        let red = apply(&m, n(81.0), n(90.0), n(240.0));
        assert!(
            (red[0] - 1.0).abs() < 0.01 && red[1].abs() < 0.01 && red[2].abs() < 0.01,
            "{red:?}"
        );
        let white = apply(&m, n(235.0), n(128.0), n(128.0));
        assert!(white.iter().all(|c| (c - 1.0).abs() < 1e-3), "{white:?}");
        let black = apply(&m, n(16.0), n(128.0), n(128.0));
        assert!(black.iter().all(|c| c.abs() < 1e-3), "{black:?}");
    }

    #[test]
    fn full_range_and_ten_bit() {
        let m = yuv_matrix(Matrix::Bt709, true, 8);
        let grey = apply(&m, 0.5, 128.0 / 255.0, 128.0 / 255.0);
        assert!(grey.iter().all(|c| (c - 0.5).abs() < 1e-3));
        let m10 = yuv_matrix(Matrix::Bt2020, false, 10);
        let white = apply(&m10, 940.0 / 1023.0, 512.0 / 1023.0, 512.0 / 1023.0);
        assert!(white.iter().all(|c| (c - 1.0).abs() < 1e-3), "{white:?}");
    }
}
