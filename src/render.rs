use crate::animation::MAX_JOINTS;
use crate::model::{Pet, Vertex};
use crate::motion::Point;
use crate::prop::{PropKind, PropPhase};
use crate::scene_art::{self, ArtVertex, RainRoof, SceneArt};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};
use std::error::Error;
use wgpu::{util::DeviceExt, *};

const SAMPLES: u32 = 4;
const MATCAP_SIZE: u32 = 256;
const FORMAT: TextureFormat = TextureFormat::Bgra8Unorm;
const DEPTH: TextureFormat = TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Scene {
    center_clip: [f32; 2],
    points_to_clip: [f32; 2],
    yaw: [f32; 2],
    shadow_extent_and_foot_offset: [f32; 2],
    origin_and_scale: [f32; 4],
    matcap_fill: f32,
    shadow_opacity: f32,
    _padding: [f32; 2],
}

pub struct Viewport {
    pub pixels: [u32; 2],
    pub points: Point,
    pub center: Point,
    pub pet_scale: f32,
    pub clip: Option<[u32; 4]>,
    /// The foot shadow's opacity, 0 to 1.
    pub shadow: f32,
    pub prop_phase: Option<PropPhase>,
    pub scene_art: Option<SceneArt>,
    pub body_visible: bool,
}

pub struct Renderer<'window> {
    surface: Surface<'window>,
    device: Device,
    queue: Queue,
    config: SurfaceConfiguration,
    pet_pipeline: RenderPipeline,
    shadow_pipeline: RenderPipeline,
    art_pipeline: RenderPipeline,
    art_bindings: BindGroup,
    art_buffer: Buffer,
    art_vertices: Vec<ArtVertex>,
    door_occluders: std::ops::Range<usize>,
    canopy: Option<Canopy>,
    scene_uniform: Buffer,
    joint_uniform: Buffer,
    pet_bindings: BindGroup,
    shadow_bindings: BindGroup,
    vertices: Buffer,
    indices: Buffer,
    color: TextureView,
    depth: TextureView,
}

impl<'window> Renderer<'window> {
    pub fn new(
        instance: &Instance,
        surface: Surface<'window>,
        size: [u32; 2],
        alpha_mode: CompositeAlphaMode,
        (pet, vertices, indices): (&Pet, &[Vertex], &[u32]),
        trace: bool,
    ) -> Result<Self, Box<dyn Error>> {
        let canopy = pet
            .body
            .rain
            .then(|| Canopy::from_mesh(pet, vertices, indices))
            .flatten();
        let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        if trace {
            let info = adapter.get_info();
            println!(
                "backend={:?} adapter={} type={:?}",
                info.backend, info.name, info.device_type
            );
        }
        let supports_msaa = |format| {
            adapter
                .get_texture_format_features(format)
                .flags
                .sample_count_supported(SAMPLES)
        };
        if !surface.get_capabilities(&adapter).formats.contains(&FORMAT)
            || !supports_msaa(FORMAT)
            || !supports_msaa(DEPTH)
        {
            return Err("surface does not support 4× MSAA with BGRA8 and depth".into());
        }
        let (device, queue) = pollster::block_on(adapter.request_device(&DeviceDescriptor {
            // DX12 sizes its shader-visible view heap from this limit. The model
            // and shadow use fewer than a dozen views even during a surface resize.
            required_limits: Limits {
                max_non_sampler_bindings: 128,
                ..Limits::default()
            },
            memory_hints: MemoryHints::MemoryUsage,
            ..Default::default()
        }))?;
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
            label: Some("skinned matcap and shadow"),
            source: ShaderSource::Wgsl(include_str!("pet.wgsl").into()),
        });
        let pet_layout = [Some(VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: VertexStepMode::Vertex,
            attributes: &vertex_attr_array![
                0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Uint16x4, 4 => Float32x4
            ],
        })];
        let pet_pipeline = make_pipeline(&device, &shader, &pet_layout, DrawKind::Pet);
        let shadow_pipeline = make_pipeline(&device, &shader, &[], DrawKind::Shadow);
        let art_shader = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("flat scene effects"),
            source: ShaderSource::Wgsl(include_str!("scene_art.wgsl").into()),
        });
        let art_layout = [Some(VertexBufferLayout {
            array_stride: size_of::<ArtVertex>() as u64,
            step_mode: VertexStepMode::Vertex,
            attributes: &vertex_attr_array![0 => Float32x2, 1 => Unorm8x4],
        })];
        let art_pipeline = make_pipeline(&device, &art_shader, &art_layout, DrawKind::Art);
        let art_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("scene effects vertices"),
            size: (scene_art::MAX_VERTICES * size_of::<ArtVertex>()) as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform = |label, size| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let scene_uniform = uniform("view and model", size_of::<Scene>());
        let joint_uniform = uniform("skin matrices", size_of::<[[f32; 16]; MAX_JOINTS]>());
        let matcap = make_matcap(&device, &queue);
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let scene_binding = BindGroupEntry {
            binding: 0,
            resource: scene_uniform.as_entire_binding(),
        };
        let pet_bindings = device.create_bind_group(&BindGroupDescriptor {
            label: Some("view, matcap and joints"),
            layout: &pet_pipeline.get_bind_group_layout(0),
            entries: &[
                scene_binding.clone(),
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(&matcap),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: joint_uniform.as_entire_binding(),
                },
            ],
        });
        let shadow_bindings = device.create_bind_group(&BindGroupDescriptor {
            label: Some("shadow view"),
            layout: &shadow_pipeline.get_bind_group_layout(0),
            entries: &[scene_binding],
        });
        let art_bindings = device.create_bind_group(&BindGroupDescriptor {
            label: Some("scene effects view"),
            layout: &art_pipeline.get_bind_group_layout(0),
            entries: &[BindGroupEntry {
                binding: 0,
                resource: scene_uniform.as_entire_binding(),
            }],
        });
        let vertices = device.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("pet vertices"),
            contents: bytemuck::cast_slice(vertices),
            usage: BufferUsages::VERTEX,
        });
        let indices = device.create_buffer_init(&util::BufferInitDescriptor {
            label: Some("pet indices"),
            contents: bytemuck::cast_slice(indices),
            usage: BufferUsages::INDEX,
        });
        Ok(Self {
            surface,
            color: multisampled_view(&device, size, FORMAT),
            depth: multisampled_view(&device, size, DEPTH),
            device,
            queue,
            config,
            pet_pipeline,
            shadow_pipeline,
            art_pipeline,
            art_bindings,
            art_buffer,
            art_vertices: Vec::with_capacity(scene_art::MAX_VERTICES),
            door_occluders: 0..0,
            canopy,
            scene_uniform,
            joint_uniform,
            pet_bindings,
            shadow_bindings,
            vertices,
            indices,
        })
    }

    pub fn door_covers(&self, point_from_center: Point, height: f64) -> bool {
        !self.door_occluders.is_empty()
            && scene_art::covers(
                &self.art_vertices[self.door_occluders.clone()],
                Vec2::new(
                    (point_from_center.x / height) as f32,
                    (0.5 - point_from_center.y / height) as f32,
                ),
            )
    }

    pub fn draw(
        &mut self,
        viewport: Viewport,
        yaw: f32,
        pet: &Pet,
        matrices: &[Mat4; MAX_JOINTS],
    ) -> Result<bool, &'static str> {
        let Viewport {
            pixels: size,
            points,
            center,
            pet_scale,
            clip,
            shadow,
            prop_phase,
            scene_art,
            body_visible,
        } = viewport;
        if size != [self.config.width, self.config.height] {
            self.config.width = size[0];
            self.config.height = size[1];
            self.surface.configure(&self.device, &self.config);
            self.color = multisampled_view(&self.device, size, FORMAT);
            self.depth = multisampled_view(&self.device, size, DEPTH);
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
            CurrentSurfaceTexture::Lost => return Err("render surface was lost"),
            CurrentSurfaceTexture::Validation => return Err("render surface validation failed"),
        };
        let sx = 2.0 / points.x as f32;
        let sy = 2.0 / points.y as f32;
        let scene = Scene {
            center_clip: [center.x as f32 * sx - 1.0, 1.0 - center.y as f32 * sy],
            points_to_clip: [sx, sy],
            yaw: [yaw.cos(), yaw.sin()],
            shadow_extent_and_foot_offset: [
                pet.shadow_half_width * pet_scale,
                pet.height_points * 0.5 * pet_scale,
            ],
            origin_and_scale: pet
                .origin
                .extend(pet.points_per_unit * pet_scale)
                .to_array(),
            matcap_fill: pet.matcap_fill,
            shadow_opacity: shadow.clamp(0.0, 1.0),
            _padding: [0.0; 2],
        };
        self.queue
            .write_buffer(&self.scene_uniform, 0, bytemuck::bytes_of(&scene));
        if body_visible {
            let palette = matrices.map(|matrix| matrix.to_cols_array());
            self.queue
                .write_buffer(&self.joint_uniform, 0, bytemuck::cast_slice(&palette));
        }
        let [behind, in_front] = scene_art.map_or([0..0, 0..0], |art| {
            let roof = match art {
                SceneArt::Rain { elapsed, facing }
                    if (crate::scene::RAIN_RUN as f32..crate::scene::RAIN_CLEAR as f32)
                        .contains(&elapsed) =>
                {
                    self.canopy
                        .map(|canopy| canopy.project(pet, matrices, yaw, facing))
                }
                _ => None,
            };
            let head = matches!(
                art,
                SceneArt::Doze { .. }
                    | SceneArt::Stars { .. }
                    | SceneArt::Bubbles { .. }
                    | SceneArt::Butterfly { .. }
            )
            .then(|| pet.head_top(matrices, yaw))
            .flatten();
            let ranges = scene_art::build(art, roof, head, &mut self.art_vertices);
            if !self.art_vertices.is_empty() {
                self.queue.write_buffer(
                    &self.art_buffer,
                    0,
                    bytemuck::cast_slice(&self.art_vertices),
                );
            }
            ranges
        });
        self.door_occluders = if matches!(scene_art, Some(SceneArt::Door { .. })) {
            in_front.start as usize..in_front.end as usize
        } else {
            0..0
        };
        let view = frame.texture.create_view(&TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &self.color,
                    depth_slice: None,
                    resolve_target: Some(&view),
                    ops: Operations {
                        load: LoadOp::Clear(Color::TRANSPARENT),
                        store: StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(Operations {
                        load: LoadOp::Clear(1.0),
                        store: StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            if let Some([x, y, width, height]) = clip {
                pass.set_scissor_rect(x, y, width, height);
            }
            if body_visible && shadow > 0.0 {
                pass.set_pipeline(&self.shadow_pipeline);
                pass.set_bind_group(0, &self.shadow_bindings, &[]);
                pass.draw(0..4, 0..1);
            }
            let draw_art = |pass: &mut RenderPass<'_>, range: std::ops::Range<u32>| {
                if !range.is_empty() {
                    pass.set_pipeline(&self.art_pipeline);
                    pass.set_bind_group(0, &self.art_bindings, &[]);
                    pass.set_vertex_buffer(0, self.art_buffer.slice(..));
                    pass.draw(range, 0..1);
                }
            };
            draw_art(&mut pass, behind);
            if body_visible {
                pass.set_pipeline(&self.pet_pipeline);
                pass.set_bind_group(0, &self.pet_bindings, &[]);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                pass.set_index_buffer(self.indices.slice(..), IndexFormat::Uint32);
                let (body, prop) = pet.draw_ranges(prop_phase);
                pass.draw_indexed(body, 0, 0..1);
                if let Some(prop) = prop {
                    pass.draw_indexed(prop, 0, 0..1);
                }
            }
            draw_art(&mut pass, in_front);
        }
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        Ok(true)
    }
}

/// A compact support-point set for the canopy, selected once from the prop mesh.
/// The shipped umbrella has a rigid canopy joint (separate from the handle).
#[derive(Clone, Copy)]
struct Canopy {
    joint: usize,
    points: [Vec3; 50],
}

impl Canopy {
    fn from_mesh(pet: &Pet, vertices: &[Vertex], indices: &[u32]) -> Option<Self> {
        let (body, prop) = pet.draw_ranges(Some(PropPhase {
            kind: PropKind::Umbrella,
            elapsed: 1.30,
        }));
        let range = prop.unwrap_or_else(|| pet.draw_ranges(None).0.end..body.end);
        let mesh = |range: std::ops::Range<u32>| {
            indices[range.start as usize..range.end as usize]
                .iter()
                .map(|&i| &vertices[i as usize])
        };
        let mut counts = [0u32; MAX_JOINTS];
        for vertex in mesh(range.clone()).filter(|v| v.weights[0] == 1.0) {
            counts[usize::from(vertex.joints[0])] += 1;
        }
        let (joint, &count) = counts.iter().enumerate().max_by_key(|&(_, count)| count)?;
        if count == 0 {
            return None;
        }
        // Sample the supporting point in each of several evenly spaced
        // directions; unlike an AABB these preserve the actual domed outline.
        let directions: [Vec3; 50] = std::array::from_fn(|i| match i {
            48 => Vec3::Y,
            49 => Vec3::NEG_Y,
            _ => {
                let azimuth = (i % 16) as f32 * std::f32::consts::TAU / 16.0;
                let (x, z) = azimuth.sin_cos();
                Vec3::new(x, (i / 16) as f32 - 1.0, z)
            }
        });
        let mut scores = [f32::NEG_INFINITY; 50];
        let mut points = [Vec3::ZERO; 50];
        for v in mesh(range).filter(|v| usize::from(v.joints[0]) == joint && v.weights[0] == 1.0) {
            let point = Vec3::from_array(v.position);
            for ((score, saved), direction) in scores.iter_mut().zip(&mut points).zip(directions) {
                let candidate = point.dot(direction);
                if candidate > *score {
                    *score = candidate;
                    *saved = point;
                }
            }
        }
        Some(Self { joint, points })
    }

    fn project(&self, pet: &Pet, matrices: &[Mat4; MAX_JOINTS], yaw: f32, facing: f32) -> RainRoof {
        let y_slant = scene_art::rain_slant(facing);
        let (sin, cos) = yaw.sin_cos();
        let scale = pet.points_per_unit / pet.height_points;
        let project = |point| {
            let p = matrices[self.joint].transform_point3(point) - pet.origin;
            Vec2::new(cos * p.x + sin * p.z, p.y) * scale
        };
        let mut projected = self.points.iter().copied().map(project);
        let first = projected.next().unwrap_or_default();
        let mut roof = RainRoof {
            left: first,
            top: first,
            right: first,
        };
        let rain_column = |p: Vec2| p.x - p.y * y_slant;
        for point in projected {
            if rain_column(point) < rain_column(roof.left) {
                roof.left = point;
            }
            if rain_column(point) > rain_column(roof.right) {
                roof.right = point;
            }
            if point.y > roof.top.y {
                roof.top = point;
            }
        }
        roof
    }
}

#[derive(Clone, Copy)]
enum DrawKind {
    Pet,
    Shadow,
    Art,
}

fn make_pipeline(
    device: &Device,
    shader: &ShaderModule,
    buffers: &[Option<VertexBufferLayout<'_>>],
    kind: DrawKind,
) -> RenderPipeline {
    let pet = matches!(kind, DrawKind::Pet);
    let (label, vertex, fragment, topology) = match kind {
        DrawKind::Pet => (
            "pet",
            "pet_vertex",
            "pet_fragment",
            PrimitiveTopology::TriangleList,
        ),
        DrawKind::Shadow => (
            "shadow",
            "shadow_vertex",
            "shadow_fragment",
            PrimitiveTopology::TriangleStrip,
        ),
        DrawKind::Art => (
            "scene effects",
            "art_vertex",
            "art_fragment",
            PrimitiveTopology::TriangleList,
        ),
    };
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some(label),
        layout: None,
        vertex: VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: PrimitiveState {
            topology,
            ..Default::default()
        },
        depth_stencil: Some(DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(pet),
            depth_compare: Some(if pet {
                CompareFunction::Less
            } else {
                CompareFunction::Always
            }),
            stencil: StencilState::default(),
            bias: DepthBiasState::default(),
        }),
        multisample: MultisampleState {
            count: SAMPLES,
            ..Default::default()
        },
        fragment: Some(FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState {
                format: FORMAT,
                blend: (!pet).then_some(BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn multisampled_view(device: &Device, size: [u32; 2], format: TextureFormat) -> TextureView {
    device
        .create_texture(&TextureDescriptor {
            label: Some("transient 4× MSAA attachment"),
            size: Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: SAMPLES,
            dimension: TextureDimension::D2,
            format,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TRANSIENT_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&TextureViewDescriptor::default())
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
        format: TextureFormat::R8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let mut texels = Vec::with_capacity((MATCAP_SIZE * MATCAP_SIZE) as usize);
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
            texels.push((48.0 + 130.0 * light + 44.0 * sheen + 23.0 * bounce) as u8);
        }
    }
    queue.write_texture(
        texture.as_image_copy(),
        &texels,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(MATCAP_SIZE),
            rows_per_image: Some(MATCAP_SIZE),
        },
        size,
    );
    texture.create_view(&TextureViewDescriptor::default())
}
