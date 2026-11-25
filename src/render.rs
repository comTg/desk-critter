use crate::motion::{EGG_HALF_DEPTH, EGG_HALF_HEIGHT, EGG_HALF_WIDTH, EGG_TAPER, Point};
use std::{
    error::Error,
    f64::consts::{FRAC_PI_2, TAU},
};
use wgpu::{util::DeviceExt, *};

const SAMPLES: u32 = 4;
const MATCAP_SIZE: u32 = 256;
const FORMAT: TextureFormat = TextureFormat::Bgra8Unorm;

pub struct Renderer<'window> {
    surface: Surface<'window>,
    device: Device,
    queue: Queue,
    config: SurfaceConfiguration,
    pipeline: RenderPipeline,
    uniform: Buffer,
    scene: BindGroup,
    vertices: Buffer,
    vertex_count: u32,
    msaa_view: TextureView,
}

impl<'window> Renderer<'window> {
    pub fn new(
        instance: &Instance,
        surface: Surface<'window>,
        size: [u32; 2],
        alpha_mode: CompositeAlphaMode,
    ) -> Result<Self, Box<dyn Error>> {
        let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        if !surface.get_capabilities(&adapter).formats.contains(&FORMAT)
            || !adapter
                .get_texture_format_features(FORMAT)
                .flags
                .sample_count_supported(SAMPLES)
        {
            return Err("surface does not support 4× MSAA with BGRA8".into());
        }
        let (device, queue) =
            pollster::block_on(adapter.request_device(&DeviceDescriptor::default()))?;
        let config = SurfaceConfiguration {
            usage: TextureUsages::RENDER_ATTACHMENT,
            format: FORMAT,
            color_space: SurfaceColorSpace::Srgb,
            width: size[0],
            height: size[1],
            present_mode: PresentMode::Fifo,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("egg matcap"),
            source: ShaderSource::Wgsl(include_str!("egg.wgsl").into()),
        });
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("egg MSAA pipeline"),
            layout: None,
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vertex_main"),
                compilation_options: Default::default(),
                buffers: &[Some(VertexBufferLayout {
                    array_stride: 20,
                    step_mode: VertexStepMode::Vertex,
                    attributes: &vertex_attr_array![0 => Float32x2, 1 => Float32x3],
                })],
            },
            primitive: PrimitiveState::default(),
            depth_stencil: None,
            multisample: MultisampleState {
                count: SAMPLES,
                ..Default::default()
            },
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fragment_main"),
                compilation_options: Default::default(),
                targets: &[Some(ColorTargetState {
                    format: FORMAT,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform = device.create_buffer(&BufferDescriptor {
            label: Some("egg scene uniform"),
            size: 24,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let matcap = make_matcap(&device, &queue);
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let scene = device.create_bind_group(&BindGroupDescriptor {
            label: Some("egg scene"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(&matcap),
                },
            ],
        });
        let mesh = egg_mesh();
        let vertices = device.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("egg mesh"),
            contents: &mesh,
            usage: BufferUsages::VERTEX,
        });
        let msaa_view = multisampled_view(&device, size);
        Ok(Self {
            surface,
            device,
            queue,
            config,
            pipeline,
            uniform,
            scene,
            vertices,
            vertex_count: (mesh.len() / 20) as u32,
            msaa_view,
        })
    }

    pub fn draw(
        &mut self,
        size: [u32; 2],
        points: Point,
        center: Point,
        yaw: f32,
    ) -> Result<bool, &'static str> {
        if size != [self.config.width, self.config.height] {
            self.config.width = size[0];
            self.config.height = size[1];
            self.surface.configure(&self.device, &self.config);
            self.msaa_view = multisampled_view(&self.device, size);
        }
        let frame = match self.surface.get_current_texture() {
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                return Ok(false);
            }
            CurrentSurfaceTexture::Timeout | CurrentSurfaceTexture::Occluded => return Ok(false),
            CurrentSurfaceTexture::Lost => return Err("Metal surface was lost"),
            CurrentSurfaceTexture::Validation => return Err("Metal surface validation failed"),
        };
        let sx = 2.0 / points.x as f32;
        let sy = 2.0 / points.y as f32;
        let uniform = [
            center.x as f32 * sx - 1.0,
            1.0 - center.y as f32 * sy,
            sx,
            sy,
            yaw.cos(),
            yaw.sin(),
        ];
        let mut uniform_bytes = [0; 24];
        for (bytes, value) in uniform_bytes.chunks_exact_mut(4).zip(uniform) {
            bytes.copy_from_slice(&value.to_ne_bytes());
        }
        self.queue.write_buffer(&self.uniform, 0, &uniform_bytes);
        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &self.msaa_view,
                    depth_slice: None,
                    resolve_target: Some(&view),
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Discard,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.scene, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.draw(0..self.vertex_count, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        Ok(true)
    }
}

fn multisampled_view(device: &Device, size: [u32; 2]) -> TextureView {
    device
        .create_texture(&TextureDescriptor {
            label: Some("4× MSAA color"),
            size: Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: SAMPLES,
            dimension: TextureDimension::D2,
            format: FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TRANSIENT_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&TextureViewDescriptor::default())
}

fn egg_mesh() -> Vec<u8> {
    const RINGS: u32 = 16;
    const SEGMENTS: u32 = 64;
    let mut bytes = Vec::with_capacity((RINGS * SEGMENTS * 6 * 20) as usize);
    for ring in 0..RINGS {
        for segment in 0..SEGMENTS {
            for (r, s) in [(0, 0), (1, 0), (1, 1), (0, 0), (1, 1), (0, 1)] {
                let polar = f64::from(ring + r) * FRAC_PI_2 / f64::from(RINGS);
                let angle = f64::from(segment + s) * TAU / f64::from(SEGMENTS);
                let x = polar.sin() * angle.cos();
                let y = polar.sin() * angle.sin();
                let z = polar.cos();
                let taper = 1.0 - EGG_TAPER * y;
                // Inverse transpose of the tapered ellipsoid's deformation.
                let nx = x / (EGG_HALF_WIDTH * taper);
                let ny = (y + EGG_TAPER * (x * x + z * z) / taper) / EGG_HALF_HEIGHT;
                let nz = z / (EGG_HALF_DEPTH * taper);
                let len = nx.hypot(ny).hypot(nz);
                for value in [
                    x * EGG_HALF_WIDTH * taper,
                    y * EGG_HALF_HEIGHT,
                    nx / len,
                    ny / len,
                    nz / len,
                ] {
                    bytes.extend_from_slice(&(value as f32).to_ne_bytes());
                }
            }
        }
    }
    bytes
}

fn make_matcap(device: &Device, queue: &Queue) -> TextureView {
    let size = Extent3d {
        width: MATCAP_SIZE,
        height: MATCAP_SIZE,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("procedural clay matcap"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut texels = Vec::with_capacity((MATCAP_SIZE * MATCAP_SIZE * 4) as usize);
    for row in 0..MATCAP_SIZE {
        for col in 0..MATCAP_SIZE {
            let mut x = ((col as f32 + 0.5) / MATCAP_SIZE as f32 - 0.5) / 0.48;
            let mut y = (0.5 - (row as f32 + 0.5) / MATCAP_SIZE as f32) / 0.48;
            let radius = x.hypot(y);
            x /= radius.max(1.0);
            y /= radius.max(1.0);
            let z = (1.0 - x * x - y * y).max(0.0).sqrt();
            let light = (-0.45 * x + 0.60 * y + 0.66 * z).max(0.0);
            let sheen = (-0.25 * x + 0.32 * y + 0.91 * z).max(0.0).powi(22);
            let bounce = (0.55 * x - 0.80 * y + 0.22 * z).max(0.0);
            texels.extend([
                (36.0 + 77.0 * light + 53.0 * sheen + 22.0 * bounce) as u8,
                (103.0 + 101.0 * light + 35.0 * sheen + 21.0 * bounce) as u8,
                (107.0 + 93.0 * light + 27.0 * sheen + 34.0 * bounce) as u8,
                255,
            ]);
        }
    }
    queue.write_texture(
        texture.as_image_copy(),
        &texels,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(MATCAP_SIZE * 4),
            rows_per_image: Some(MATCAP_SIZE),
        },
        size,
    );
    texture.create_view(&TextureViewDescriptor::default())
}
