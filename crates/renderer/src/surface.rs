//! Owns the GPU device and the window surface, and presents frames to it.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::grid::{GridRenderer, SceneSource};
use crate::scene::{FrameScene, Scene};
use crate::{FontError, Fonts, Instance, RenderMode, RenderResult, SurfaceTarget};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Presented,
    Retry,
    Occluded,
    RecreateSurface,
    RecreateDevice,
}

pub struct SurfaceRenderer {
    instance: Instance,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    grid: GridRenderer,
    family: Option<String>,
    lost: Arc<AtomicBool>,
    size: [u32; 2],
}

impl SurfaceRenderer {
    pub async fn new(
        instance: Instance,
        target: impl Into<SurfaceTarget<'static>>,
    ) -> RenderResult<Self> {
        Self::with_mode(instance, target, RenderMode::Plain).await
    }

    pub async fn with_mode(
        instance: Instance,
        target: impl Into<SurfaceTarget<'static>>,
        mode: RenderMode,
    ) -> RenderResult<Self> {
        Self::with_family(instance, target, mode, None).await
    }

    /// `family: None` selects the system monospace family.
    pub async fn with_family(
        instance: Instance,
        target: impl Into<SurfaceTarget<'static>>,
        mode: RenderMode,
        family: Option<&str>,
    ) -> RenderResult<Self> {
        let fonts = Fonts::system_family(family)?;
        let surface = instance.create_surface(target)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor::default())
            .await?;
        let config = surface_config(&surface, &adapter)?;
        let grid = GridRenderer::with_mode(&device, &queue, config.format, fonts, mode);
        let lost = Arc::new(AtomicBool::new(false));
        let device_lost = lost.clone();
        device.set_device_lost_callback(move |_, _| device_lost.store(true, Ordering::Release));
        Ok(Self {
            instance,
            surface,
            adapter,
            device,
            queue,
            config,
            grid,
            family: family.map(Into::into),
            lost,
            size: [0, 0],
        })
    }

    pub fn mode(&self) -> RenderMode {
        self.grid.mode()
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    pub fn adapter_info(&self) -> wgpu::AdapterInfo {
        self.adapter.get_info()
    }

    pub fn cell_width(&mut self, font_size: u16, line_height: u16) -> u16 {
        self.grid.cell_width(font_size, line_height)
    }

    pub fn native_font_size(&self) -> Option<u16> {
        self.grid.native_font_size()
    }

    pub fn set_animation_frame(&mut self, frame: u32) {
        self.grid.set_animation_frame(frame);
    }

    /// Updates the effect in place. A different family is validated before replacing the grid.
    pub fn reconfigure(&mut self, mode: RenderMode, family: Option<&str>) -> Result<(), FontError> {
        if family == self.family.as_deref() {
            self.grid.set_mode(&self.queue, mode);
            return Ok(());
        }
        let fonts = Fonts::system_family(family)?;
        self.grid =
            GridRenderer::with_mode(&self.device, &self.queue, self.config.format, fonts, mode);
        self.family = family.map(Into::into);
        Ok(())
    }

    pub fn resize(&mut self, size: [u32; 2]) -> RenderResult<()> {
        if size
            .into_iter()
            .any(|side| side > self.device.limits().max_texture_dimension_2d)
        {
            return Err(io::Error::other("window exceeds GPU texture size limit").into());
        }
        if self.size != size {
            self.size = size;
            self.grid.retain_crt_size(size);
            if !size.contains(&0) && !self.lost.load(Ordering::Acquire) {
                self.configure();
            }
        }
        Ok(())
    }

    pub fn recreate_surface(
        &mut self,
        target: impl Into<SurfaceTarget<'static>>,
    ) -> RenderResult<()> {
        let surface = self.instance.create_surface(target)?;
        let config = surface_config(&surface, &self.adapter)?;
        if config.format != self.config.format {
            self.grid = GridRenderer::with_mode(
                &self.device,
                &self.queue,
                config.format,
                Fonts::system_family(self.family.as_deref())?,
                self.mode(),
            );
        } else {
            self.grid.reset_crt_history();
        }
        self.surface = surface;
        self.config = config;
        if !self.size.contains(&0) {
            self.configure();
        }
        Ok(())
    }

    pub fn draw(&mut self, scene: &Scene, before_present: impl FnOnce()) -> RenderResult<Frame> {
        self.present(SceneSource::Scene(scene), before_present)
    }

    pub fn draw_frame(
        &mut self,
        frame: &FrameScene,
        before_present: impl FnOnce(),
    ) -> RenderResult<Frame> {
        self.present(SceneSource::Frame(frame), before_present)
    }

    /// Reuse the CRT source when the same frame is presented again.
    pub fn draw_retained_frame(
        &mut self,
        frame: &Arc<FrameScene>,
        before_present: impl FnOnce(),
    ) -> RenderResult<Frame> {
        self.present(SceneSource::Retained(frame), before_present)
    }

    fn present(
        &mut self,
        source: SceneSource<'_>,
        before_present: impl FnOnce(),
    ) -> RenderResult<Frame> {
        use wgpu::CurrentSurfaceTexture as Texture;
        if self.lost.load(Ordering::Acquire) {
            return Ok(Frame::RecreateDevice);
        }
        if self.size.contains(&0) {
            return Ok(Frame::Occluded);
        }
        let frame = match self.surface.get_current_texture() {
            Texture::Success(frame) | Texture::Suboptimal(frame) => frame,
            Texture::Timeout => return Ok(Frame::Retry),
            Texture::Occluded => return Ok(Frame::Occluded),
            Texture::Lost => return Ok(Frame::RecreateSurface),
            Texture::Outdated => {
                self.configure();
                return Ok(Frame::Retry);
            }
            Texture::Validation => {
                if self.lost.load(Ordering::Acquire) {
                    return Ok(Frame::RecreateDevice);
                }
                return Err(io::Error::other("GPU rejected the surface configuration").into());
            }
        };
        let view = frame.texture.create_view(&Default::default());
        self.grid
            .draw_scenes(&self.device, &self.queue, &view, self.size, source)?;
        before_present();
        self.queue.present(frame);
        Ok(Frame::Presented)
    }

    fn configure(&mut self) {
        self.grid.forget_retained_scene();
        [self.config.width, self.config.height] = self.size;
        self.surface.configure(&self.device, &self.config);
    }
}

fn surface_config(
    surface: &wgpu::Surface<'_>,
    adapter: &wgpu::Adapter,
) -> RenderResult<wgpu::SurfaceConfiguration> {
    let mut config = surface
        .get_default_config(adapter, 1, 1)
        .ok_or_else(|| io::Error::other("GPU cannot present to this Wayland surface"))?;
    config.format = surface
        .get_capabilities(adapter)
        .formats
        .into_iter()
        .find(wgpu::TextureFormat::is_srgb)
        .ok_or_else(|| io::Error::other("Wayland surface has no sRGB format"))?;
    Ok(config)
}
