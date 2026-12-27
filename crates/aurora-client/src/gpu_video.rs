//! GPU-accelerated NV12 -> RGB rendering and hardware-first adapter selection
//! for `eframe::wgpu` clients (desktop Windows/Linux/macOS).

#[cfg(not(target_os = "android"))]
use std::sync::Arc;

use aurora_video::{Gpu, GpuVendor};

/// Score a wgpu adapter so real hardware GPUs strictly beat virtual/software
/// adapters, and the adapter matching the OS primary hardware GPU vendor wins
/// (avoiding cross-GPU presentation copies on multi-GPU systems).
#[cfg(not(target_os = "android"))]
pub fn score_adapter(
    info: &eframe::wgpu::AdapterInfo,
    primary_vendor: Option<GpuVendor>,
) -> (u8, u8, u8, u8) {
    use eframe::wgpu::{Backend, DeviceType};

    let vendor = GpuVendor::from_pci_vendor(info.vendor);
    let device_tier = match info.device_type {
        DeviceType::DiscreteGpu => 3,
        DeviceType::IntegratedGpu => 3,
        DeviceType::VirtualGpu => 1,
        DeviceType::Other => 1,
        DeviceType::Cpu => 0,
    };
    let matches_primary = u8::from(
        device_tier >= 3 && primary_vendor.is_some_and(|pv| pv != GpuVendor::Other && pv == vendor),
    );
    let discrete_tiebreak = u8::from(matches!(info.device_type, DeviceType::DiscreteGpu));
    let backend_rank = if cfg!(windows) {
        match info.backend {
            Backend::Dx12 => 4,
            Backend::Vulkan => 3,
            Backend::Metal => 3,
            Backend::Gl => 1,
            _ => 0,
        }
    } else if cfg!(target_os = "macos") {
        match info.backend {
            Backend::Metal => 4,
            Backend::Vulkan => 3,
            Backend::Dx12 => 2,
            Backend::Gl => 1,
            _ => 0,
        }
    } else {
        match info.backend {
            Backend::Vulkan => 4,
            Backend::Gl => 2,
            Backend::Metal | Backend::Dx12 => 3,
            _ => 0,
        }
    };
    (device_tier, matches_primary, discrete_tiebreak, backend_rank)
}

/// Pure helper returning the primary real hardware GPU vendor from `aurora-video`.
pub fn primary_hardware_vendor(gpus: &[Gpu]) -> Option<GpuVendor> {
    gpus.iter()
        .find(|gpu| gpu.primary && gpu.is_hardware() && gpu.vendor != GpuVendor::Other)
        .or_else(|| {
            gpus.iter()
                .find(|gpu| gpu.is_hardware() && gpu.vendor != GpuVendor::Other)
        })
        .map(|gpu| gpu.vendor)
}

/// Exact BT.709 limited-range NV12 -> sRGB conversion used by unit tests to
/// cross-check the WGSL shader constants.
#[cfg(test)]
fn bt709_nv12_to_rgb_f32(y: f32, cb: f32, cr: f32) -> [f32; 3] {
    let luma = (y - 16.0 / 255.0).max(0.0) * (255.0 / 219.0);
    let u = (cb - 128.0 / 255.0) * (255.0 / 224.0);
    let v = (cr - 128.0 / 255.0) * (255.0 / 224.0);
    [
        (luma + 1.5748 * v).clamp(0.0, 1.0),
        (luma - 0.1873 * u - 0.4681 * v).clamp(0.0, 1.0),
        (luma + 1.8556 * u).clamp(0.0, 1.0),
    ]
}

#[cfg(not(target_os = "android"))]
const NV12_SHADER_WGSL: &str = r#"
struct Params {
    output_linear: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var tex_y: texture_2d<f32>;
@group(0) @binding(1) var tex_uv: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> params: Params;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var uvs = array<vec2<f32>, 3>(
        vec2<f32>(0.0, 1.0),
        vec2<f32>(2.0, 1.0),
        vec2<f32>(0.0, -1.0),
    );
    var out: VsOut;
    out.pos = vec4<f32>(positions[idx], 0.0, 1.0);
    out.uv = uvs[idx];
    return out;
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let y_sample = textureSample(tex_y, samp, in.uv).r;
    let uv_sample = textureSample(tex_uv, samp, in.uv).rg;

    let luma = max(y_sample - 16.0 / 255.0, 0.0) * (255.0 / 219.0);
    let cb = (uv_sample.r - 128.0 / 255.0) * (255.0 / 224.0);
    let cr = (uv_sample.g - 128.0 / 255.0) * (255.0 / 224.0);

    var rgb = vec3<f32>(
        luma + 1.5748 * cr,
        luma - 0.1873 * cb - 0.4681 * cr,
        luma + 1.8556 * cb,
    );
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    if (params.output_linear != 0u) {
        rgb = vec3<f32>(
            srgb_to_linear_channel(rgb.r),
            srgb_to_linear_channel(rgb.g),
            srgb_to_linear_channel(rgb.b),
        );
    }
    return vec4<f32>(rgb, 1.0);
}
"#;

#[cfg(not(target_os = "android"))]
#[repr(C)]
#[derive(Clone, Copy)]
struct ShaderParams {
    output_linear: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
}

#[cfg(not(target_os = "android"))]
impl ShaderParams {
    fn as_bytes(&self) -> [u8; 16] {
        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&self.output_linear.to_le_bytes());
        bytes
    }
}

/// GPU resources stored inside `egui_wgpu::CallbackResources`.
#[cfg(not(target_os = "android"))]
pub struct Nv12GpuRenderer {
    pipeline: eframe::wgpu::RenderPipeline,
    bind_group_layout: eframe::wgpu::BindGroupLayout,
    sampler: eframe::wgpu::Sampler,
    params_buffer: eframe::wgpu::Buffer,
    tex_y: Option<eframe::wgpu::Texture>,
    tex_uv: Option<eframe::wgpu::Texture>,
    bind_group: Option<eframe::wgpu::BindGroup>,
    size: (u32, u32),
    uploaded_seq: u64,
}

#[cfg(not(target_os = "android"))]
impl Nv12GpuRenderer {
    pub fn new(device: &eframe::wgpu::Device, target_format: eframe::wgpu::TextureFormat) -> Self {
        use eframe::wgpu;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("aurora-nv12-shader"),
            source: wgpu::ShaderSource::Wgsl(NV12_SHADER_WGSL.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("aurora-nv12-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("aurora-nv12-pl"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("aurora-nv12-pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("aurora-nv12-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let params = ShaderParams {
            output_linear: u32::from(target_format.is_srgb()),
            _pad0: 0,
            _pad1: 0,
            _pad2: 0,
        };
        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("aurora-nv12-params"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        params_buffer
            .slice(..)
            .get_mapped_range_mut()
            .copy_from_slice(&params.as_bytes());
        params_buffer.unmap();

        Self {
            pipeline,
            bind_group_layout,
            sampler,
            params_buffer,
            tex_y: None,
            tex_uv: None,
            bind_group: None,
            size: (0, 0),
            uploaded_seq: 0,
        }
    }

    pub fn upload_if_needed(
        &mut self,
        device: &eframe::wgpu::Device,
        queue: &eframe::wgpu::Queue,
        seq: u64,
        width: u32,
        height: u32,
        nv12: &[u8],
    ) {
        use eframe::wgpu;

        if width < 2 || height < 2 || width % 2 != 0 || height % 2 != 0 {
            return;
        }
        let y_len = width as usize * height as usize;
        let expected = y_len + y_len / 2;
        if nv12.len() != expected {
            return;
        }
        if self.uploaded_seq == seq && self.size == (width, height) && self.bind_group.is_some() {
            return;
        }
        if self.size != (width, height) || self.tex_y.is_none() || self.tex_uv.is_none() {
            let tex_y = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("aurora-nv12-y"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let tex_uv = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("aurora-nv12-uv"),
                size: wgpu::Extent3d {
                    width: width / 2,
                    height: height / 2,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rg8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view_y = tex_y.create_view(&wgpu::TextureViewDescriptor::default());
            let view_uv = tex_uv.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("aurora-nv12-bg"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view_y),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&view_uv),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.params_buffer.as_entire_binding(),
                    },
                ],
            });
            self.tex_y = Some(tex_y);
            self.tex_uv = Some(tex_uv);
            self.bind_group = Some(bind_group);
            self.size = (width, height);
        }

        let tex_y = self.tex_y.as_ref().expect("tex_y ready");
        let tex_uv = self.tex_uv.as_ref().expect("tex_uv ready");
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex_y,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &nv12[..y_len],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex_uv,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &nv12[y_len..],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width),
                rows_per_image: Some(height / 2),
            },
            wgpu::Extent3d {
                width: width / 2,
                height: height / 2,
                depth_or_array_layers: 1,
            },
        );
        self.uploaded_seq = seq;
    }
}

/// egui `PaintCallback` that uploads the latest NV12 planes and draws a
/// fullscreen triangle directly onto the swapchain inside egui's render pass.
#[cfg(not(target_os = "android"))]
pub struct Nv12PaintCallback {
    pub seq: u64,
    pub width: u32,
    pub height: u32,
    pub data: Arc<Vec<u8>>,
}

#[cfg(not(target_os = "android"))]
impl eframe::egui_wgpu::CallbackTrait for Nv12PaintCallback {
    fn prepare(
        &self,
        device: &eframe::wgpu::Device,
        queue: &eframe::wgpu::Queue,
        _screen_descriptor: &eframe::egui_wgpu::ScreenDescriptor,
        _egui_encoder: &mut eframe::wgpu::CommandEncoder,
        callback_resources: &mut eframe::egui_wgpu::CallbackResources,
    ) -> Vec<eframe::wgpu::CommandBuffer> {
        if let Some(renderer) = callback_resources.get_mut::<Nv12GpuRenderer>() {
            renderer.upload_if_needed(device, queue, self.seq, self.width, self.height, &self.data);
        }
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        render_pass: &mut eframe::wgpu::RenderPass<'static>,
        callback_resources: &eframe::egui_wgpu::CallbackResources,
    ) {
        if let Some(renderer) = callback_resources.get::<Nv12GpuRenderer>() {
            if let Some(bind_group) = &renderer.bind_group {
                render_pass.set_pipeline(&renderer.pipeline);
                render_pass.set_bind_group(0, bind_group, &[]);
                render_pass.draw(0..3, 0..1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_video::GpuKind;

    #[test]
    fn bt709_constants_match_black_white_and_midgray() {
        let black = bt709_nv12_to_rgb_f32(16.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0);
        assert!(black.iter().all(|&c| c < 0.001));
        let white = bt709_nv12_to_rgb_f32(235.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0);
        assert!(white.iter().all(|&c| (c - 1.0).abs() < 0.001));
        let gray = bt709_nv12_to_rgb_f32(126.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0);
        assert!((gray[0] - 0.5).abs() < 0.01 && (gray[1] - 0.5).abs() < 0.01);
    }

    #[test]
    fn primary_hardware_vendor_ignores_software_adapters() {
        let gpus = vec![
            Gpu {
                vendor: GpuVendor::Other,
                kind: GpuKind::Software,
                name: "Virtual IDD".into(),
                index: 0,
                has_display: true,
                primary: true,
            },
            Gpu {
                vendor: GpuVendor::Amd,
                kind: GpuKind::Discrete,
                name: "RX 580".into(),
                index: 1,
                has_display: true,
                primary: false,
            },
        ];
        assert_eq!(primary_hardware_vendor(&gpus), Some(GpuVendor::Amd));
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn adapter_scoring_prefers_hardware_and_matching_vendor_over_cpu() {
        use eframe::wgpu::{AdapterInfo, Backend, DeviceType};

        let make = |vendor, device_type, backend| AdapterInfo {
            name: String::new(),
            vendor,
            device: 0,
            device_type,
            driver: String::new(),
            driver_info: String::new(),
            backend,
        };
        let cpu = make(0x1414, DeviceType::Cpu, Backend::Dx12);
        let igpu = make(0x8086, DeviceType::IntegratedGpu, Backend::Dx12);
        let amd = make(0x1002, DeviceType::DiscreteGpu, Backend::Dx12);

        assert!(score_adapter(&igpu, Some(GpuVendor::Amd)) > score_adapter(&cpu, Some(GpuVendor::Amd)));
        assert!(score_adapter(&amd, Some(GpuVendor::Amd)) > score_adapter(&igpu, Some(GpuVendor::Amd)));
        assert!(score_adapter(&igpu, Some(GpuVendor::Intel)) > score_adapter(&amd, Some(GpuVendor::Intel)));
    }
}
