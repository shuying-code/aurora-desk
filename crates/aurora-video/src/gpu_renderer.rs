//! 基于 wgpu 的 GPU 适配器选型与 NV12/RGBA 画面渲染器（对应 Java 工程中的 `infrastructure.video` 层）。
//!
//! 面向 `eframe::wgpu` 桌面客户端（Windows/Linux/macOS）的 GPU 加速 NV12 -> RGB 渲染与硬件优先适配器选择。

#[cfg(not(target_os = "android"))] // 条件编译属性
use std::sync::Arc; // 引入模块 std::sync::Arc

use crate::{Gpu, GpuVendor}; // 引入模块 crate::

/// 为 wgpu 适配器打分，使真实硬件 GPU 严格优于虚拟/软件适配器，
/// 并优先选择与操作系统主硬件 GPU 厂商匹配的适配器（避免多 GPU 系统上的跨卡呈现拷贝）。
#[cfg(not(target_os = "android"))] // 条件编译属性
pub fn score_adapter( // 定义公开函数 score_adapter
    info: &eframe::wgpu::AdapterInfo, // 字段/参数 info
    primary_vendor: Option<GpuVendor>, // 字段/参数 primary_vendor
) -> (u8, u8, u8, u8) { // 执行语句
    use eframe::wgpu::{Backend, DeviceType}; // 引入模块 eframe::wgpu::

    let vendor = GpuVendor::from_pci_vendor(info.vendor); // 绑定变量 vendor
    let device_tier = match info.device_type { // 绑定变量 device_tier
        DeviceType::DiscreteGpu => 3, // 匹配分支处理
        DeviceType::IntegratedGpu => 3, // 匹配分支处理
        DeviceType::VirtualGpu => 1, // 匹配分支处理
        DeviceType::Other => 1, // 匹配分支处理
        DeviceType::Cpu => 0, // 匹配分支处理
    }; // 结束代码块
    let matches_primary = u8::from( // 绑定变量 matches_primary
        device_tier >= 3 && primary_vendor.is_some_and(|pv| pv != GpuVendor::Other && pv == vendor), // 执行语句
    ); // 执行语句
    let discrete_tiebreak = u8::from(matches!(info.device_type, DeviceType::DiscreteGpu)); // 绑定变量 discrete_tiebreak
    let backend_rank = if cfg!(windows) { // 绑定变量 backend_rank
        match info.backend { // 模式匹配分支
            Backend::Dx12 => 4, // 匹配分支处理
            Backend::Vulkan => 3, // 匹配分支处理
            Backend::Metal => 3, // 匹配分支处理
            Backend::Gl => 1, // 匹配分支处理
            _ => 0, // 匹配分支处理
        } // 结束代码块
    } else if cfg!(target_os = "macos") { // 否则若满足条件
        match info.backend { // 模式匹配分支
            Backend::Metal => 4, // 匹配分支处理
            Backend::Vulkan => 3, // 匹配分支处理
            Backend::Dx12 => 2, // 匹配分支处理
            Backend::Gl => 1, // 匹配分支处理
            _ => 0, // 匹配分支处理
        } // 结束代码块
    } else { // 否则分支
        match info.backend { // 模式匹配分支
            Backend::Vulkan => 4, // 匹配分支处理
            Backend::Gl => 2, // 匹配分支处理
            Backend::Metal | Backend::Dx12 => 3, // 匹配分支处理
            _ => 0, // 匹配分支处理
        } // 结束代码块
    }; // 结束代码块
    (device_tier, matches_primary, discrete_tiebreak, backend_rank) // 执行语句
} // 结束代码块

/// 从 `aurora-video` 获取主真实硬件 GPU 厂商的纯辅助函数。
pub fn primary_hardware_vendor(gpus: &[Gpu]) -> Option<GpuVendor> { // 定义公开函数 primary_hardware_vendor
    gpus.iter() // 执行语句
        .find(|gpu| gpu.primary && gpu.is_hardware() && gpu.vendor != GpuVendor::Other) // 调用方法 find
        .or_else(|| { // 调用方法 or_else
            gpus.iter() // 执行语句
                .find(|gpu| gpu.is_hardware() && gpu.vendor != GpuVendor::Other) // 调用方法 find
        }) // 结束代码块
        .map(|gpu| gpu.vendor) // 映射转换值
} // 结束代码块

/// 精确的 BT.709 有限范围 NV12 -> sRGB 转换，用于单元测试交叉校验 WGSL 着色器常量。
#[cfg(test)] // 仅测试环境编译
fn bt709_nv12_to_rgb_f32(y: f32, cb: f32, cr: f32) -> [f32; 3] { // 定义函数 bt709_nv12_to_rgb_f32
    let luma = (y - 16.0 / 255.0).max(0.0) * (255.0 / 219.0); // 绑定变量 luma
    let u = (cb - 128.0 / 255.0) * (255.0 / 224.0); // 绑定变量 u
    let v = (cr - 128.0 / 255.0) * (255.0 / 224.0); // 绑定变量 v
    [ // 开始代码块
        (luma + 1.5748 * v).clamp(0.0, 1.0), // 执行语句
        (luma - 0.1873 * u - 0.4681 * v).clamp(0.0, 1.0), // 执行语句
        (luma + 1.8556 * u).clamp(0.0, 1.0), // 执行语句
    ] // 结束代码块
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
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
"#; // 执行语句

#[cfg(not(target_os = "android"))] // 条件编译属性
#[repr(C)] // 指定内存布局方式
#[derive(Clone, Copy)] // 派生常用特征实现
struct ShaderParams { // 定义结构体 ShaderParams
    output_linear: u32, // 字段/参数 output_linear
    _pad0: u32, // 字段/参数 _pad0
    _pad1: u32, // 字段/参数 _pad1
    _pad2: u32, // 字段/参数 _pad2
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
impl ShaderParams { // 实现方法或特征
    fn as_bytes(&self) -> [u8; 16] { // 定义函数 as_bytes
        let mut bytes = [0u8; 16]; // 声明可变变量 bytes
        bytes[0..4].copy_from_slice(&self.output_linear.to_le_bytes()); // 执行语句
        bytes // 执行语句
    } // 结束代码块
} // 结束代码块

/// 存放在 `egui_wgpu::CallbackResources` 中的 GPU 资源。
#[cfg(not(target_os = "android"))] // 条件编译属性
pub struct Nv12GpuRenderer { // 定义结构体 Nv12GpuRenderer
    pipeline: eframe::wgpu::RenderPipeline, // 字段/参数 pipeline
    bind_group_layout: eframe::wgpu::BindGroupLayout, // 字段/参数 bind_group_layout
    sampler: eframe::wgpu::Sampler, // 字段/参数 sampler
    params_buffer: eframe::wgpu::Buffer, // 字段/参数 params_buffer
    tex_y: Option<eframe::wgpu::Texture>, // 字段/参数 tex_y
    tex_uv: Option<eframe::wgpu::Texture>, // 字段/参数 tex_uv
    bind_group: Option<eframe::wgpu::BindGroup>, // 字段/参数 bind_group
    size: (u32, u32), // 字段/参数 size
    uploaded_seq: u64, // 字段/参数 uploaded_seq
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
impl Nv12GpuRenderer { // 实现方法或特征
    pub fn new(device: &eframe::wgpu::Device, target_format: eframe::wgpu::TextureFormat) -> Self { // 定义公开函数 new
        use eframe::wgpu; // 引入模块 eframe::wgpu

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor { // 绑定变量 shader
            label: Some("aurora-nv12-shader"), // 字段/参数 label
            source: wgpu::ShaderSource::Wgsl(NV12_SHADER_WGSL.into()), // 字段/参数 source
        }); // 结束代码块
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { // 绑定变量 bind_group_layout
            label: Some("aurora-nv12-bgl"), // 字段/参数 label
            entries: &[ // 字段/参数 entries
                wgpu::BindGroupLayoutEntry { // 字段/参数 wgpu
                    binding: 0, // 字段/参数 binding
                    visibility: wgpu::ShaderStages::FRAGMENT, // 字段/参数 visibility
                    ty: wgpu::BindingType::Texture { // 字段/参数 ty
                        sample_type: wgpu::TextureSampleType::Float { filterable: true }, // 字段/参数 sample_type
                        view_dimension: wgpu::TextureViewDimension::D2, // 字段/参数 view_dimension
                        multisampled: false, // 字段/参数 multisampled
                    }, // 结束代码块
                    count: None, // 字段/参数 count
                }, // 结束代码块
                wgpu::BindGroupLayoutEntry { // 字段/参数 wgpu
                    binding: 1, // 字段/参数 binding
                    visibility: wgpu::ShaderStages::FRAGMENT, // 字段/参数 visibility
                    ty: wgpu::BindingType::Texture { // 字段/参数 ty
                        sample_type: wgpu::TextureSampleType::Float { filterable: true }, // 字段/参数 sample_type
                        view_dimension: wgpu::TextureViewDimension::D2, // 字段/参数 view_dimension
                        multisampled: false, // 字段/参数 multisampled
                    }, // 结束代码块
                    count: None, // 字段/参数 count
                }, // 结束代码块
                wgpu::BindGroupLayoutEntry { // 字段/参数 wgpu
                    binding: 2, // 字段/参数 binding
                    visibility: wgpu::ShaderStages::FRAGMENT, // 字段/参数 visibility
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering), // 字段/参数 ty
                    count: None, // 字段/参数 count
                }, // 结束代码块
                wgpu::BindGroupLayoutEntry { // 字段/参数 wgpu
                    binding: 3, // 字段/参数 binding
                    visibility: wgpu::ShaderStages::FRAGMENT, // 字段/参数 visibility
                    ty: wgpu::BindingType::Buffer { // 字段/参数 ty
                        ty: wgpu::BufferBindingType::Uniform, // 字段/参数 ty
                        has_dynamic_offset: false, // 字段/参数 has_dynamic_offset
                        min_binding_size: None, // 字段/参数 min_binding_size
                    }, // 结束代码块
                    count: None, // 字段/参数 count
                }, // 结束代码块
            ], // 结束代码块
        }); // 结束代码块
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { // 绑定变量 pipeline_layout
            label: Some("aurora-nv12-pl"), // 字段/参数 label
            bind_group_layouts: &[&bind_group_layout], // 字段/参数 bind_group_layouts
            push_constant_ranges: &[], // 字段/参数 push_constant_ranges
        }); // 结束代码块
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor { // 绑定变量 pipeline
            label: Some("aurora-nv12-pipeline"), // 字段/参数 label
            layout: Some(&pipeline_layout), // 字段/参数 layout
            vertex: wgpu::VertexState { // 字段/参数 vertex
                module: &shader, // 字段/参数 module
                entry_point: Some("vs_main"), // 字段/参数 entry_point
                buffers: &[], // 字段/参数 buffers
                compilation_options: Default::default(), // 字段/参数 compilation_options
            }, // 结束代码块
            fragment: Some(wgpu::FragmentState { // 字段/参数 fragment
                module: &shader, // 字段/参数 module
                entry_point: Some("fs_main"), // 字段/参数 entry_point
                targets: &[Some(wgpu::ColorTargetState { // 字段/参数 targets
                    format: target_format, // 字段/参数 format
                    blend: None, // 字段/参数 blend
                    write_mask: wgpu::ColorWrites::ALL, // 字段/参数 write_mask
                })], // 执行语句
                compilation_options: Default::default(), // 字段/参数 compilation_options
            }), // 执行语句
            primitive: wgpu::PrimitiveState { // 字段/参数 primitive
                topology: wgpu::PrimitiveTopology::TriangleList, // 字段/参数 topology
                ..Default::default() // 链式调用
            }, // 结束代码块
            depth_stencil: None, // 字段/参数 depth_stencil
            multisample: wgpu::MultisampleState::default(), // 字段/参数 multisample
            multiview: None, // 字段/参数 multiview
            cache: None, // 字段/参数 cache
        }); // 结束代码块
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor { // 绑定变量 sampler
            label: Some("aurora-nv12-sampler"), // 字段/参数 label
            mag_filter: wgpu::FilterMode::Linear, // 字段/参数 mag_filter
            min_filter: wgpu::FilterMode::Linear, // 字段/参数 min_filter
            mipmap_filter: wgpu::FilterMode::Nearest, // 字段/参数 mipmap_filter
            address_mode_u: wgpu::AddressMode::ClampToEdge, // 字段/参数 address_mode_u
            address_mode_v: wgpu::AddressMode::ClampToEdge, // 字段/参数 address_mode_v
            ..Default::default() // 链式调用
        }); // 结束代码块
        let params = ShaderParams { // 绑定变量 params
            output_linear: u32::from(target_format.is_srgb()), // 字段/参数 output_linear
            _pad0: 0, // 字段/参数 _pad0
            _pad1: 0, // 字段/参数 _pad1
            _pad2: 0, // 字段/参数 _pad2
        }; // 结束代码块
        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor { // 绑定变量 params_buffer
            label: Some("aurora-nv12-params"), // 字段/参数 label
            size: 16, // 字段/参数 size
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, // 字段/参数 usage
            mapped_at_creation: true, // 字段/参数 mapped_at_creation
        }); // 结束代码块
        params_buffer // 执行语句
            .slice(..) // 调用方法 slice
            .get_mapped_range_mut() // 调用方法 get_mapped_range_mut
            .copy_from_slice(&params.as_bytes()); // 调用方法 copy_from_slice
        params_buffer.unmap(); // 执行语句

        Self { // 构造或分支 Self
            pipeline, // 传入或列举 pipeline
            bind_group_layout, // 传入或列举 bind_group_layout
            sampler, // 传入或列举 sampler
            params_buffer, // 传入或列举 params_buffer
            tex_y: None, // 字段/参数 tex_y
            tex_uv: None, // 字段/参数 tex_uv
            bind_group: None, // 字段/参数 bind_group
            size: (0, 0), // 字段/参数 size
            uploaded_seq: 0, // 字段/参数 uploaded_seq
        } // 结束代码块
    } // 结束代码块

    pub fn upload_if_needed( // 定义公开函数 upload_if_needed
        &mut self, // 执行语句
        device: &eframe::wgpu::Device, // 字段/参数 device
        queue: &eframe::wgpu::Queue, // 字段/参数 queue
        seq: u64, // 字段/参数 seq
        width: u32, // 字段/参数 width
        height: u32, // 字段/参数 height
        nv12: &[u8], // 字段/参数 nv12
    ) { // 执行语句
        use eframe::wgpu; // 引入模块 eframe::wgpu

        if width < 2 || height < 2 || width % 2 != 0 || height % 2 != 0 { // 条件判断
            return; // 返回结果
        } // 结束代码块
        let y_len = width as usize * height as usize; // 绑定变量 y_len
        let expected = y_len + y_len / 2; // 绑定变量 expected
        if nv12.len() != expected { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if self.uploaded_seq == seq && self.size == (width, height) && self.bind_group.is_some() { // 条件判断
            return; // 返回结果
        } // 结束代码块
        if self.size != (width, height) || self.tex_y.is_none() || self.tex_uv.is_none() { // 条件判断
            let tex_y = device.create_texture(&wgpu::TextureDescriptor { // 绑定变量 tex_y
                label: Some("aurora-nv12-y"), // 字段/参数 label
                size: wgpu::Extent3d { // 字段/参数 size
                    width, // 传入或列举 width
                    height, // 传入或列举 height
                    depth_or_array_layers: 1, // 字段/参数 depth_or_array_layers
                }, // 结束代码块
                mip_level_count: 1, // 字段/参数 mip_level_count
                sample_count: 1, // 字段/参数 sample_count
                dimension: wgpu::TextureDimension::D2, // 字段/参数 dimension
                format: wgpu::TextureFormat::R8Unorm, // 字段/参数 format
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, // 字段/参数 usage
                view_formats: &[], // 字段/参数 view_formats
            }); // 结束代码块
            let tex_uv = device.create_texture(&wgpu::TextureDescriptor { // 绑定变量 tex_uv
                label: Some("aurora-nv12-uv"), // 字段/参数 label
                size: wgpu::Extent3d { // 字段/参数 size
                    width: width / 2, // 字段/参数 width
                    height: height / 2, // 字段/参数 height
                    depth_or_array_layers: 1, // 字段/参数 depth_or_array_layers
                }, // 结束代码块
                mip_level_count: 1, // 字段/参数 mip_level_count
                sample_count: 1, // 字段/参数 sample_count
                dimension: wgpu::TextureDimension::D2, // 字段/参数 dimension
                format: wgpu::TextureFormat::Rg8Unorm, // 字段/参数 format
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST, // 字段/参数 usage
                view_formats: &[], // 字段/参数 view_formats
            }); // 结束代码块
            let view_y = tex_y.create_view(&wgpu::TextureViewDescriptor::default()); // 绑定变量 view_y
            let view_uv = tex_uv.create_view(&wgpu::TextureViewDescriptor::default()); // 绑定变量 view_uv
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor { // 绑定变量 bind_group
                label: Some("aurora-nv12-bg"), // 字段/参数 label
                layout: &self.bind_group_layout, // 字段/参数 layout
                entries: &[ // 字段/参数 entries
                    wgpu::BindGroupEntry { // 字段/参数 wgpu
                        binding: 0, // 字段/参数 binding
                        resource: wgpu::BindingResource::TextureView(&view_y), // 字段/参数 resource
                    }, // 结束代码块
                    wgpu::BindGroupEntry { // 字段/参数 wgpu
                        binding: 1, // 字段/参数 binding
                        resource: wgpu::BindingResource::TextureView(&view_uv), // 字段/参数 resource
                    }, // 结束代码块
                    wgpu::BindGroupEntry { // 字段/参数 wgpu
                        binding: 2, // 字段/参数 binding
                        resource: wgpu::BindingResource::Sampler(&self.sampler), // 字段/参数 resource
                    }, // 结束代码块
                    wgpu::BindGroupEntry { // 字段/参数 wgpu
                        binding: 3, // 字段/参数 binding
                        resource: self.params_buffer.as_entire_binding(), // 字段/参数 resource
                    }, // 结束代码块
                ], // 结束代码块
            }); // 结束代码块
            self.tex_y = Some(tex_y); // 赋值 self.tex_y
            self.tex_uv = Some(tex_uv); // 赋值 self.tex_uv
            self.bind_group = Some(bind_group); // 赋值 self.bind_group
            self.size = (width, height); // 赋值 self.size
        } // 结束代码块

        let tex_y = self.tex_y.as_ref().expect("tex_y ready"); // 绑定变量 tex_y
        let tex_uv = self.tex_uv.as_ref().expect("tex_uv ready"); // 绑定变量 tex_uv
        queue.write_texture( // 执行语句
            wgpu::TexelCopyTextureInfo { // 字段/参数 wgpu
                texture: tex_y, // 字段/参数 texture
                mip_level: 0, // 字段/参数 mip_level
                origin: wgpu::Origin3d::ZERO, // 字段/参数 origin
                aspect: wgpu::TextureAspect::All, // 字段/参数 aspect
            }, // 结束代码块
            &nv12[..y_len], // 执行语句
            wgpu::TexelCopyBufferLayout { // 字段/参数 wgpu
                offset: 0, // 字段/参数 offset
                bytes_per_row: Some(width), // 字段/参数 bytes_per_row
                rows_per_image: Some(height), // 字段/参数 rows_per_image
            }, // 结束代码块
            wgpu::Extent3d { // 字段/参数 wgpu
                width, // 传入或列举 width
                height, // 传入或列举 height
                depth_or_array_layers: 1, // 字段/参数 depth_or_array_layers
            }, // 结束代码块
        ); // 执行语句
        queue.write_texture( // 执行语句
            wgpu::TexelCopyTextureInfo { // 字段/参数 wgpu
                texture: tex_uv, // 字段/参数 texture
                mip_level: 0, // 字段/参数 mip_level
                origin: wgpu::Origin3d::ZERO, // 字段/参数 origin
                aspect: wgpu::TextureAspect::All, // 字段/参数 aspect
            }, // 结束代码块
            &nv12[y_len..], // 执行语句
            wgpu::TexelCopyBufferLayout { // 字段/参数 wgpu
                offset: 0, // 字段/参数 offset
                bytes_per_row: Some(width), // 字段/参数 bytes_per_row
                rows_per_image: Some(height / 2), // 字段/参数 rows_per_image
            }, // 结束代码块
            wgpu::Extent3d { // 字段/参数 wgpu
                width: width / 2, // 字段/参数 width
                height: height / 2, // 字段/参数 height
                depth_or_array_layers: 1, // 字段/参数 depth_or_array_layers
            }, // 结束代码块
        ); // 执行语句
        self.uploaded_seq = seq; // 赋值 self.uploaded_seq
    } // 结束代码块
} // 结束代码块

/// egui `PaintCallback`：在 egui 的渲染通道内上传最新 NV12 平面，并直接向交换链绘制全屏三角形。
#[cfg(not(target_os = "android"))] // 条件编译属性
pub struct Nv12PaintCallback { // 定义结构体 Nv12PaintCallback
    pub seq: u64, // 字段/参数 seq
    pub width: u32, // 字段/参数 width
    pub height: u32, // 字段/参数 height
    pub data: Arc<Vec<u8>>, // 字段/参数 data
} // 结束代码块

#[cfg(not(target_os = "android"))] // 条件编译属性
impl eframe::egui_wgpu::CallbackTrait for Nv12PaintCallback { // 实现方法或特征
    fn prepare( // 定义函数 prepare
        &self, // 执行语句
        device: &eframe::wgpu::Device, // 字段/参数 device
        queue: &eframe::wgpu::Queue, // 字段/参数 queue
        _screen_descriptor: &eframe::egui_wgpu::ScreenDescriptor, // 字段/参数 _screen_descriptor
        _egui_encoder: &mut eframe::wgpu::CommandEncoder, // 字段/参数 _egui_encoder
        callback_resources: &mut eframe::egui_wgpu::CallbackResources, // 字段/参数 callback_resources
    ) -> Vec<eframe::wgpu::CommandBuffer> { // 执行语句
        if let Some(renderer) = callback_resources.get_mut::<Nv12GpuRenderer>() { // 模式匹配条件分支
            renderer.upload_if_needed(device, queue, self.seq, self.width, self.height, &self.data); // 执行语句
        } // 结束代码块
        Vec::new() // 执行语句
    } // 结束代码块

    fn paint( // 定义函数 paint
        &self, // 执行语句
        _info: egui::PaintCallbackInfo, // 字段/参数 _info
        render_pass: &mut eframe::wgpu::RenderPass<'static>, // 字段/参数 render_pass
        callback_resources: &eframe::egui_wgpu::CallbackResources, // 字段/参数 callback_resources
    ) { // 执行语句
        if let Some(renderer) = callback_resources.get::<Nv12GpuRenderer>() { // 模式匹配条件分支
            if let Some(bind_group) = &renderer.bind_group { // 模式匹配条件分支
                render_pass.set_pipeline(&renderer.pipeline); // 执行语句
                render_pass.set_bind_group(0, bind_group, &[]); // 执行语句
                render_pass.draw(0..3, 0..1); // 执行语句
            } // 结束代码块
        } // 结束代码块
    } // 结束代码块
} // 结束代码块

#[cfg(test)] // 仅测试环境编译
mod tests { // 声明子模块 tests
    use super::*; // 引入模块 super::*
    use crate::GpuKind; // 引入模块 crate::GpuKind

    #[test] // 单元测试用例标记
    fn bt709_constants_match_black_white_and_midgray() { // 定义函数 bt709_constants_match_black_white_and_midgray
        let black = bt709_nv12_to_rgb_f32(16.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0); // 绑定变量 black
        assert!(black.iter().all(|&c| c < 0.001)); // 断言校验结果
        let white = bt709_nv12_to_rgb_f32(235.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0); // 绑定变量 white
        assert!(white.iter().all(|&c| (c - 1.0).abs() < 0.001)); // 断言校验结果
        let gray = bt709_nv12_to_rgb_f32(126.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0); // 绑定变量 gray
        assert!((gray[0] - 0.5).abs() < 0.01 && (gray[1] - 0.5).abs() < 0.01); // 断言校验结果
    } // 结束代码块

    #[test] // 单元测试用例标记
    fn primary_hardware_vendor_ignores_software_adapters() { // 定义函数 primary_hardware_vendor_ignores_software_adapters
        let gpus = vec![ // 绑定变量 gpus
            Gpu { // 构造或分支 Gpu
                vendor: GpuVendor::Other, // 字段/参数 vendor
                kind: GpuKind::Software, // 字段/参数 kind
                name: "Virtual IDD".into(), // 字段/参数 name
                index: 0, // 字段/参数 index
                has_display: true, // 字段/参数 has_display
                primary: true, // 字段/参数 primary
            }, // 结束代码块
            Gpu { // 构造或分支 Gpu
                vendor: GpuVendor::Amd, // 字段/参数 vendor
                kind: GpuKind::Discrete, // 字段/参数 kind
                name: "RX 580".into(), // 字段/参数 name
                index: 1, // 字段/参数 index
                has_display: true, // 字段/参数 has_display
                primary: false, // 字段/参数 primary
            }, // 结束代码块
        ]; // 执行语句
        assert_eq!(primary_hardware_vendor(&gpus), Some(GpuVendor::Amd)); // 断言校验结果
    } // 结束代码块

    #[cfg(not(target_os = "android"))] // 条件编译属性
    #[test] // 单元测试用例标记
    fn adapter_scoring_prefers_hardware_and_matching_vendor_over_cpu() { // 定义函数 adapter_scoring_prefers_hardware_and_matching_vendor_over_cpu
        use eframe::wgpu::{AdapterInfo, Backend, DeviceType}; // 引入模块 eframe::wgpu::

        let make = |vendor, device_type, backend| AdapterInfo { // 绑定变量 make
            name: String::new(), // 字段/参数 name
            vendor, // 传入或列举 vendor
            device: 0, // 字段/参数 device
            device_type, // 传入或列举 device_type
            driver: String::new(), // 字段/参数 driver
            driver_info: String::new(), // 字段/参数 driver_info
            backend, // 传入或列举 backend
        }; // 结束代码块
        let cpu = make(0x1414, DeviceType::Cpu, Backend::Dx12); // 绑定变量 cpu
        let igpu = make(0x8086, DeviceType::IntegratedGpu, Backend::Dx12); // 绑定变量 igpu
        let amd = make(0x1002, DeviceType::DiscreteGpu, Backend::Dx12); // 绑定变量 amd

        assert!(score_adapter(&igpu, Some(GpuVendor::Amd)) > score_adapter(&cpu, Some(GpuVendor::Amd))); // 断言校验结果
        assert!(score_adapter(&amd, Some(GpuVendor::Amd)) > score_adapter(&igpu, Some(GpuVendor::Amd))); // 断言校验结果
        assert!(score_adapter(&igpu, Some(GpuVendor::Intel)) > score_adapter(&amd, Some(GpuVendor::Intel))); // 断言校验结果
    } // 结束代码块
} // 结束代码块
