use wgpu::util::DeviceExt;

// The capture probe in xtask/src/perf/wayland.py fits this geometry.
const SCALE: f32 = 1.025;
const CURVATURE: f32 = 0.018;
const BURN_IN: usize = 1;

pub const CRT_CONTROLS: [(&str, &str, u8); 28] = [
    ("bloom", "Bloom", 0),
    ("burn_in", "Burn-in", 0),
    ("static_noise", "Static noise", 0),
    ("jitter", "Jitter", 0),
    ("glow_line", "Glow line", 0),
    ("curvature", "Screen curvature", 30),
    ("ambient_light", "Ambient light", 0),
    ("flicker", "Flicker", 0),
    ("horizontal_sync", "Horizontal sync", 0),
    ("rgb_shift", "RGB shift", 0),
    ("frame_shininess", "Frame shininess", 0),
    ("scanlines", "Scanlines", 12),
    ("red", "Red phosphor", 95),
    ("green", "Green phosphor", 100),
    ("blue", "Blue phosphor", 100),
    ("brightness", "Brightness", 50),
    ("contrast", "Contrast", 50),
    ("margin", "Margin", 25),
    ("radius", "Corner radius", 0),
    ("frame_size", "Frame size", 0),
    ("background_red", "Background red", 0),
    ("background_green", "Background green", 0),
    ("background_blue", "Background blue", 0),
    ("chroma", "Chroma", 100),
    ("frame_red", "Frame red", 100),
    ("frame_green", "Frame green", 100),
    ("frame_blue", "Frame blue", 100),
    ("saturation", "Saturation lift", 0),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrtLevels(pub [u8; CRT_CONTROLS.len()]);

impl Default for CrtLevels {
    fn default() -> Self {
        Self(CRT_CONTROLS.map(|(_, _, default)| default))
    }
}

impl CrtLevels {
    fn geometry(self) -> (f32, f32) {
        (
            1.0 / (1.0
                - f32::from(self.0[17]) * 0.001
                - f32::from(self.0[19]) * 0.0012
                - f32::from(self.0[18]) * 0.001),
            f32::from(self.0[5]) * CURVATURE / 30.0,
        )
    }
}

/// Brightness gains of the animated CRT flicker. The capture probe in
/// xtask/src/perf/wayland.py copies these values.
pub const FLICKER_GAINS: [f32; 3] = [1.0, 0.975, 0.955];

/// The flicker gain of one presented frame. It is a pure function of the frame number.
pub fn flicker_gain(frame: u32) -> f32 {
    let mut hash = frame;
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x7feb_352d);
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(0x846c_a68b);
    hash ^= hash >> 16;
    FLICKER_GAINS[hash as usize % FLICKER_GAINS.len()]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RenderMode {
    Plain,
    #[default]
    StaticCrt,
    /// Static CRT with a flicker gain that changes only on frames the app already draws.
    AnimatedCrt,
    CustomCrt(CrtLevels, bool),
}

impl RenderMode {
    /// Whether an active CRT path can use `next` without changing its pipelines or targets.
    pub fn can_update_crt(self, next: Self) -> bool {
        self != Self::Plain && next != Self::Plain && self.has_burn_in() == next.has_burn_in()
    }

    /// Whether the effect needs frames even when the scene has not changed.
    pub fn needs_effect_frames(self) -> bool {
        match self {
            Self::CustomCrt(
                CrtLevels([_, burn_in, noise, jitter, glow, _, _, flicker, sync, ..]),
                _,
            ) => [burn_in, noise, jitter, glow, flicker, sync]
                .into_iter()
                .any(|value| value != 0),
            _ => false,
        }
    }

    pub(crate) fn has_burn_in(self) -> bool {
        matches!(self, Self::CustomCrt(CrtLevels(levels), _) if levels[BURN_IN] != 0)
    }

    fn geometry(self) -> (f32, f32) {
        match self {
            Self::Plain => (1.0, 0.0),
            Self::CustomCrt(levels, _) => levels.geometry(),
            _ => (SCALE, CURVATURE),
        }
    }

    /// Whether both modes map points to the same display coordinates.
    pub fn has_same_geometry(self, other: Self) -> bool {
        self.geometry() == other.geometry()
    }

    fn frame_uniforms(self, frame: u32) -> [f32; 2] {
        let (animated, time) = match self {
            Self::CustomCrt(_, animated) => (animated, (frame % 16384) as f32),
            Self::AnimatedCrt => (true, -1.0),
            _ => (false, -1.0),
        };
        let gain = if animated { flicker_gain(frame) } else { 1.0 };
        [gain, time]
    }

    fn uniforms(self, frame: u32) -> [[u8; 4]; 4 + CRT_CONTROLS.len()] {
        let levels = match self {
            Self::CustomCrt(levels, _) => levels,
            _ => CrtLevels::default(),
        };
        let (scale, curve) = self.geometry();
        let [gain, time] = self.frame_uniforms(frame);
        let mut uniforms = [0.0; 4 + CRT_CONTROLS.len()];
        uniforms[..4].copy_from_slice(&[scale, curve, gain, time]);
        uniforms[4..].copy_from_slice(&levels.0.map(|value| f32::from(value) / 100.0));
        uniforms.map(f32::to_ne_bytes)
    }

    pub fn source_point(self, point: [f64; 2], size: [u32; 2]) -> [f64; 2] {
        self.map(point, size, false)
    }

    pub fn display_point(self, point: [f64; 2], size: [u32; 2]) -> [f64; 2] {
        self.map(point, size, true)
    }

    fn map(self, point: [f64; 2], size: [u32; 2], inverse: bool) -> [f64; 2] {
        if self == Self::Plain || size.contains(&0) {
            return point;
        }
        let [w, h] = size.map(f64::from);
        let [x, y] = [point[0] * 2.0 / w - 1.0, point[1] * 2.0 / h - 1.0];
        let radius_squared = x * x + y * y;
        let (scale, curvature) = self.geometry();
        let scale = f64::from(scale);
        let curve = f64::from(curvature) * radius_squared;
        let mut factor = scale + curve;
        if inverse {
            // The warp preserves direction. Solve for the inverse radial scale.
            factor = scale.recip();
            for _ in 0..5 {
                factor -= (scale * factor + curve * factor.powi(3) - 1.0)
                    / (scale + 3.0 * curve * factor * factor);
            }
        }
        [(x * factor + 1.0) * w / 2.0, (y * factor + 1.0) * h / 2.0]
    }
}

pub(crate) struct Crt {
    shader: wgpu::ShaderModule,
    layout: wgpu::PipelineLayout,
    pipeline: wgpu::RenderPipeline,
    persistence: Option<wgpu::RenderPipeline>,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    target: Option<Target>,
}

struct Target {
    size: [u32; 2],
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
    history: Option<History>,
}

struct History {
    views: [wgpu::TextureView; 2],
    binds: [wgpu::BindGroup; 2],
    previous: usize,
}

impl Crt {
    pub(crate) fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        mode: RenderMode,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/crt.wgsl"));
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("CRT bindings"),
            entries: &[
                texture(0),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                texture(3),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("CRT layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            ..Default::default()
        });
        let pipeline = make_pipeline(device, format, &shader, &layout, "fragment");
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("CRT geometry"),
            contents: mode.uniforms(0).as_flattened(),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        Self {
            shader,
            layout,
            pipeline,
            persistence: None,
            sampler,
            params,
            target: None,
        }
    }

    pub(crate) fn retain_size(&mut self, size: [u32; 2]) {
        if self
            .target
            .as_ref()
            .is_some_and(|target| target.size != size)
        {
            self.target = None;
        }
    }

    pub(crate) fn reset_history(&mut self) {
        if let Some(target) = &mut self.target {
            target.history = None;
        }
    }

    pub(crate) fn set_mode(&self, queue: &wgpu::Queue, mode: RenderMode, frame: u32) {
        queue.write_buffer(&self.params, 0, mode.uniforms(frame).as_flattened());
    }

    pub(crate) fn set_frame(&self, queue: &wgpu::Queue, mode: RenderMode, frame: u32) {
        if matches!(mode, RenderMode::CustomCrt(..) | RenderMode::AnimatedCrt) {
            let values = mode.frame_uniforms(frame).map(f32::to_ne_bytes);
            queue.write_buffer(&self.params, 8, values.as_flattened());
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: [u32; 2],
        burn_in: bool,
    ) -> &wgpu::TextureView {
        let make_bind = |scene: &wgpu::TextureView, history: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("CRT scene"),
                layout: &self.pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(scene),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(history),
                    },
                ],
            })
        };
        let target = self.target.get_or_insert_with(|| {
            let view = target_view(device, format, size, "CRT scene");
            // The shader skips the history sample when burn-in is zero.
            let bind = make_bind(&view, &view);
            Target {
                size,
                view,
                bind,
                history: None,
            }
        });
        if burn_in && target.history.is_none() {
            self.persistence.get_or_insert_with(|| {
                make_pipeline(device, format, &self.shader, &self.layout, "persistence")
            });
            let views = std::array::from_fn(|_| target_view(device, format, size, "CRT history"));
            let binds = views
                .each_ref()
                .map(|history| make_bind(&target.view, history));
            target.history = Some(History {
                views,
                binds,
                previous: 0,
            });
        }
        &target.view
    }

    pub(crate) fn draw(&mut self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        let target = self.target.as_mut().unwrap();
        let bind = if let Some(history) = &mut target.history {
            let next = 1 - history.previous;
            Self::draw_pass(
                encoder,
                &history.views[next],
                self.persistence.as_ref().unwrap(),
                &history.binds[history.previous],
            );
            history.previous = next;
            &history.binds[next]
        } else {
            &target.bind
        };
        Self::draw_pass(encoder, view, &self.pipeline, bind);
    }

    fn draw_pass(
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        bind: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn make_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    entry: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("CRT"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vertex"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
            targets: &[Some(format.into())],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn target_view(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    [width, height]: [u32; 2],
    label: &str,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crt_updates_require_an_active_path_with_the_same_burn_in_state() {
        let mut levels = CrtLevels::default();
        let custom = RenderMode::CustomCrt(levels, false);
        levels.0[BURN_IN] = 5;
        let burn_in = RenderMode::CustomCrt(levels, false);
        levels.0[BURN_IN] = 90;
        let stronger = RenderMode::CustomCrt(levels, true);

        assert!(RenderMode::StaticCrt.can_update_crt(RenderMode::AnimatedCrt));
        assert!(RenderMode::AnimatedCrt.can_update_crt(custom));
        assert!(custom.can_update_crt(RenderMode::StaticCrt));
        assert!(burn_in.can_update_crt(stronger));
        assert!(stronger.can_update_crt(burn_in));
        assert!(!custom.can_update_crt(burn_in));
        assert!(!burn_in.can_update_crt(custom));
        assert!(!RenderMode::Plain.can_update_crt(custom));
        assert!(!custom.can_update_crt(RenderMode::Plain));
        assert!(!RenderMode::Plain.can_update_crt(RenderMode::Plain));
        assert!(burn_in.needs_effect_frames());
        assert!(!custom.needs_effect_frames());
        assert!(!RenderMode::AnimatedCrt.needs_effect_frames());
    }

    #[test]
    fn geometry_tracks_warp_changes_without_tracking_other_effects() {
        let levels = CrtLevels::default();
        let before = RenderMode::CustomCrt(levels, false);
        let mut next = levels;
        next.0[0] = 40; // Bloom
        assert!(before.has_same_geometry(RenderMode::CustomCrt(next, true)));

        next.0[5] = 45; // Curvature
        let after = RenderMode::CustomCrt(next, false);
        assert!(before.can_update_crt(after));
        assert!(!before.has_same_geometry(after));
        assert!(!RenderMode::Plain.has_same_geometry(after));
    }

    #[test]
    fn curvature_retains_edges_and_round_trips() {
        for size in [[800, 500], [500, 900]] {
            let [w, h] = size.map(f64::from);
            for point in [[0.0, 0.0], [w, h], [w / 2.0, h / 2.0], [w, h / 2.0]] {
                let screen = RenderMode::StaticCrt.display_point(point, size);
                assert!((0.0..w).contains(&screen[0]) && (0.0..h).contains(&screen[1]));
                let source = RenderMode::StaticCrt.source_point(screen, size);
                assert!((source[0] - point[0]).abs() < 1e-8);
                assert!((source[1] - point[1]).abs() < 1e-8);
                assert_eq!(RenderMode::Plain.source_point(point, size), point);
                assert_eq!(RenderMode::AnimatedCrt.display_point(point, size), screen);
                assert_eq!(RenderMode::AnimatedCrt.source_point(screen, size), source);
            }
        }
    }

    #[test]
    fn flicker_gain_is_deterministic_and_bounded() {
        let mut seen = [false; FLICKER_GAINS.len()];
        for frame in 0..10_000 {
            let gain = flicker_gain(frame);
            assert_eq!(gain, flicker_gain(frame));
            let index = FLICKER_GAINS
                .iter()
                .position(|&value| value == gain)
                .unwrap();
            seen[index] = true;
        }
        assert!(seen.iter().all(|&found| found));
        assert_eq!(FLICKER_GAINS[0], 1.0);
        assert!(FLICKER_GAINS.iter().all(|&gain| gain >= 0.95));
    }

    #[test]
    fn flicker_gain_varies_between_frames() {
        let gains: Vec<f32> = (0..64).map(flicker_gain).collect();
        assert!(gains.iter().any(|&gain| gain != gains[0]));
        let mut run = 1;
        for pair in gains.windows(2) {
            run = if pair[0] == pair[1] { run + 1 } else { 1 };
            assert!(run <= 8, "flicker gain is constant for more than 8 frames");
        }
    }
}
