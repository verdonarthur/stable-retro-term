//! Draws scenes into a texture view: fills, images, text, native panes, then the CRT pass.

use std::io;
use std::ops::Range;
use std::sync::{Arc, Weak};

use crate::scene::{FrameScene, NativePane, Rect, Scene};
use crate::{Fonts, RenderMode, RenderResult, effects, image, text, upscale};

const FILL_STRIDE: u64 = 7 * 4;

pub(crate) enum SceneSource<'a> {
    Scene(&'a Scene),
    Frame(&'a FrameScene),
    Retained(&'a Arc<FrameScene>),
}

pub struct GridRenderer {
    text: text::Text,
    pipeline: wgpu::RenderPipeline,
    chrome: SceneBuffers,
    panes: Vec<SceneBuffers>,
    fill_bytes: Vec<u8>,
    crt: Option<effects::Crt>,
    crt_scene: Option<([u32; 2], Weak<FrameScene>)>,
    upscale: Option<upscale::Upscale>,
    images: Option<image::Images>,
    mode: RenderMode,
    animation_frame: u32,
    format: wgpu::TextureFormat,
}

impl GridRenderer {
    /// The target format must be an sRGB color attachment.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        fonts: Fonts,
    ) -> Self {
        Self::with_mode(device, queue, format, fonts, RenderMode::Plain)
    }

    pub fn with_mode(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        fonts: Fonts,
        mode: RenderMode,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("rect.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("terminal fills"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: FILL_STRIDE,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x3],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            text: text::Text::new(device, queue, format, fonts),
            pipeline,
            chrome: SceneBuffers::default(),
            panes: Vec::new(),
            fill_bytes: Vec::new(),
            crt: None,
            crt_scene: None,
            upscale: None,
            images: None,
            mode,
            animation_frame: 0,
            format,
        }
    }

    pub fn cell_width(&mut self, font_size: u16, line_height: u16) -> u16 {
        self.text.fonts.cell_width(font_size, line_height)
    }

    /// Only custom CRT modes read the frame number.
    pub fn set_animation_frame(&mut self, frame: u32) {
        self.animation_frame = frame;
    }

    /// Updates compatible CRT parameters. Returns false if the draw path must change.
    pub fn update_crt(&mut self, queue: &wgpu::Queue, mode: RenderMode) -> bool {
        if !self.mode.can_update_crt(mode) {
            return false;
        }
        self.set_mode(queue, mode);
        true
    }

    /// Switches the effect while preserving the grid and its text cache.
    pub fn set_mode(&mut self, queue: &wgpu::Queue, mode: RenderMode) {
        if self.mode != mode {
            if let Some(crt) = &mut self.crt {
                if !mode.has_history() {
                    crt.reset_history();
                }
                if mode != RenderMode::Plain {
                    crt.set_mode(queue, mode);
                }
            }
            self.mode = mode;
        }
    }

    pub(crate) fn mode(&self) -> RenderMode {
        self.mode
    }

    pub(crate) fn native_font_size(&self) -> Option<u16> {
        self.text.fonts.native_size()
    }

    /// Forgets earlier CRT frames, so the next draw starts without persistence.
    pub(crate) fn reset_crt_history(&mut self) {
        if let Some(crt) = &mut self.crt {
            crt.reset_history();
        }
    }

    /// Makes the next draw render the scene again instead of reusing the CRT source.
    pub(crate) fn forget_retained_scene(&mut self) {
        self.crt_scene = None;
    }

    pub(crate) fn retain_crt_size(&mut self, size: [u32; 2]) {
        if self
            .crt_scene
            .as_ref()
            .is_some_and(|(extent, _)| *extent != size)
        {
            self.crt_scene = None;
        }
        if let Some(crt) = &mut self.crt {
            crt.retain_size(size);
        }
    }

    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: [u32; 2],
        scene: &Scene,
    ) -> RenderResult<wgpu::SubmissionIndex> {
        self.draw_scenes(device, queue, view, size, SceneSource::Scene(scene))
    }

    pub fn draw_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: [u32; 2],
        frame: &FrameScene,
    ) -> RenderResult<wgpu::SubmissionIndex> {
        self.draw_scenes(device, queue, view, size, SceneSource::Frame(frame))
    }

    /// Reuse the CRT source when this same frame is drawn again at the same size.
    pub fn draw_retained_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: [u32; 2],
        frame: &Arc<FrameScene>,
    ) -> RenderResult<wgpu::SubmissionIndex> {
        self.draw_scenes(device, queue, view, size, SceneSource::Retained(frame))
    }

    pub(crate) fn draw_scenes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view: &wgpu::TextureView,
        size: [u32; 2],
        source: SceneSource<'_>,
    ) -> RenderResult<wgpu::SubmissionIndex> {
        if size.contains(&0) {
            return Err(io::Error::other("cannot draw a zero-sized terminal").into());
        }
        self.retain_crt_size(size);
        let crt_active = self.mode != RenderMode::Plain;
        let (scene, panes, identity) = match source {
            SceneSource::Scene(scene) => (scene, &[][..], None),
            SceneSource::Frame(frame) => (&frame.chrome, frame.panes.as_slice(), None),
            SceneSource::Retained(frame) => (
                &frame.chrome,
                frame.panes.as_slice(),
                crt_active.then_some(frame),
            ),
        };
        let reuse = identity.is_some_and(|frame| {
            self.crt_scene
                .as_ref()
                .is_some_and(|(_, previous)| std::ptr::eq(Arc::as_ptr(frame), previous.as_ptr()))
        });
        if !reuse {
            validate_panes(panes, size)?;
            // Native panes can write the target before encoding the last scene fails.
            self.crt_scene = None;
        }
        let crt_view = if crt_active {
            let crt = self
                .crt
                .get_or_insert_with(|| effects::Crt::new(device, self.format, self.mode));
            crt.set_frame(queue, self.mode, size, self.animation_frame);
            let target = crt.prepare(device, self.format, size, self.mode);
            (!reuse).then(|| target.clone())
        } else {
            None
        };
        let commands = if reuse {
            Ok(
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("CRT effects"),
                }),
            )
        } else {
            // Bind the atlas after all scenes are prepared, since preparation can grow it.
            let scene_view = crt_view.as_ref().unwrap_or(view);
            self.prepare_scenes(device, queue, size, scene, panes)
                .and_then(|()| self.encode_frame(device, scene_view, scene, panes))
        };
        let mut commands = match commands {
            Ok(commands) => commands,
            Err(error) => {
                // Glyphon can queue atlas uploads before returning a preparation error.
                queue.submit([]);
                self.text.trim();
                return Err(error);
            }
        };
        if let Some(crt) = self.crt.as_mut().filter(|_| crt_active) {
            crt.draw(&mut commands, view, self.mode, !reuse);
        }
        let submission = queue.submit([commands.finish()]);
        if !reuse {
            self.crt_scene = identity.map(|frame| (size, Arc::downgrade(frame)));
            self.text.trim();
        }
        Ok(submission)
    }

    fn prepare_scenes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
        scene: &Scene,
        panes: &[NativePane],
    ) -> RenderResult<()> {
        self.panes.resize_with(panes.len(), SceneBuffers::default);
        if let Some(upscale) = &mut self.upscale {
            upscale.retain_extents(panes);
        }
        let scenes = panes.iter().map(|pane| &pane.scene).chain([scene]);
        if self.images.is_some() || scenes.clone().any(|scene| !scene.images.is_empty()) {
            self.images
                .get_or_insert_with(|| image::Images::new(device, self.format))
                .update(device, queue, scenes);
        }
        for (buffers, pane) in self.panes.iter_mut().zip(panes) {
            buffers.prepare(
                device,
                queue,
                &mut self.text,
                &mut self.fill_bytes,
                pane.extent,
                &pane.scene,
            )?;
        }
        self.chrome.prepare(
            device,
            queue,
            &mut self.text,
            &mut self.fill_bytes,
            size,
            scene,
        )
    }

    fn encode_frame(
        &mut self,
        device: &wgpu::Device,
        scene_view: &wgpu::TextureView,
        scene: &Scene,
        panes: &[NativePane],
    ) -> RenderResult<wgpu::CommandEncoder> {
        let mut commands = device.create_command_encoder(&Default::default());
        let mut load = clear_scene(scene);
        for (buffers, pane) in self.panes.iter().zip(panes) {
            let upscale = self
                .upscale
                .get_or_insert_with(|| upscale::Upscale::new(device, self.format));
            let native_view = upscale.target(device, self.format, pane.extent);
            buffers.encode(
                &mut scene_pass(&mut commands, native_view, clear_scene(&pane.scene)),
                &self.pipeline,
                self.images.as_ref(),
                &self.text,
                &pane.scene,
            )?;
            upscale.draw(&mut scene_pass(&mut commands, scene_view, load), pane);
            load = wgpu::LoadOp::Load;
        }
        self.chrome.encode(
            &mut scene_pass(&mut commands, scene_view, load),
            &self.pipeline,
            self.images.as_ref(),
            &self.text,
            scene,
        )?;
        Ok(commands)
    }
}

#[derive(Default)]
struct SceneBuffers {
    fills: Option<wgpu::Buffer>,
    images: Option<wgpu::Buffer>,
    text: Option<text::SceneText>,
}

impl SceneBuffers {
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        text: &mut text::Text,
        fill_bytes: &mut Vec<u8>,
        size: [u32; 2],
        scene: &Scene,
    ) -> RenderResult<()> {
        if !scene.glyphs.is_empty() {
            let scene_text = self.text.get_or_insert_with(|| text.new_scene(device));
            text.prepare(scene_text, device, queue, size, scene)?;
        }
        let x_unit = 2.0 / size[0] as f32;
        let y_unit = 2.0 / size[1] as f32;
        let positions = |bounds: Rect| {
            [
                bounds.x as f32 * x_unit - 1.0,
                1.0 - bounds.y as f32 * y_unit,
                bounds.width as f32 * x_unit,
                -(bounds.height as f32 * y_unit),
            ]
        };
        if !scene.fills.is_empty() {
            fill_bytes.clear();
            for fill in &scene.fills {
                for value in positions(fill.bounds)
                    .into_iter()
                    .chain(fill.color.linear())
                {
                    fill_bytes.extend_from_slice(&value.to_ne_bytes());
                }
            }
            write_instances(device, queue, &mut self.fills, fill_bytes);
        }
        if !scene.images.is_empty() {
            fill_bytes.clear();
            for quad in &scene.images {
                for value in positions(quad.bounds).into_iter().chain(quad.uv) {
                    fill_bytes.extend_from_slice(&value.to_ne_bytes());
                }
            }
            write_instances(device, queue, &mut self.images, fill_bytes);
        }
        Ok(())
    }

    fn encode(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        images: Option<&image::Images>,
        text: &text::Text,
        scene: &Scene,
    ) -> RenderResult<()> {
        let draw_fills = |pass: &mut wgpu::RenderPass<'_>, fills: Range<usize>| {
            if !fills.is_empty() {
                let len = scene.fills.len() as u64 * FILL_STRIDE;
                pass.set_pipeline(pipeline);
                pass.set_vertex_buffer(0, self.fills.as_ref().unwrap().slice(..len));
                pass.draw(0..4, fills.start as u32..fills.end as u32);
            }
        };
        let (mut fill, mut quad) = (0, 0);
        while let Some((run, fills_below)) = scene.image_run(quad) {
            draw_fills(pass, fill..fills_below);
            let end = quad + run.len();
            images.unwrap().draw(
                pass,
                self.images.as_ref().unwrap(),
                &run[0].image,
                quad as u32..end as u32,
            );
            (fill, quad) = (fills_below, end);
        }
        draw_fills(pass, fill..scene.fills.len());
        if !scene.glyphs.is_empty() {
            text.draw(self.text.as_ref().unwrap(), pass)?;
        }
        Ok(())
    }
}

fn clear_scene(scene: &Scene) -> wgpu::LoadOp<wgpu::Color> {
    let [r, g, b] = scene.clear.linear().map(f64::from);
    wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 })
}

fn scene_pass<'a>(
    commands: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'a> {
    commands.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

fn validate_panes(panes: &[NativePane], size: [u32; 2]) -> io::Result<()> {
    for pane in panes {
        let Rect {
            x,
            y,
            width,
            height,
        } = pane.destination;
        let valid_axis = |start: u32, length: u32, base, limit: u32| {
            length != 0
                && base != 0
                && length.is_multiple_of(base)
                && length <= limit.saturating_sub(start)
        };
        if !valid_axis(x, width, pane.extent[0], size[0])
            || !valid_axis(y, height, pane.extent[1], size[1])
        {
            return Err(io::Error::other("invalid native pane geometry"));
        }
    }
    Ok(())
}

/// Write `bytes` to the vertex buffer. Replace the buffer when it is too small.
fn write_instances(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    buffer: &mut Option<wgpu::Buffer>,
    bytes: &[u8],
) {
    let len = bytes.len() as u64;
    if buffer.as_ref().is_none_or(|buffer| len > buffer.size()) {
        *buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terminal instances"),
            size: len.next_power_of_two(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        }));
    }
    queue.write_buffer(buffer.as_ref().unwrap(), 0, bytes);
}
