//! GPU rendering of terminal content into a texture or window surface.

mod effects;
mod grid;
mod image;
pub mod scene;
mod surface;
mod text;
mod upscale;

use std::error::Error;

pub use effects::{CRT_CONTROLS, CrtLevels, RenderMode};
pub use grid::GridRenderer;
pub use surface::{Frame, SurfaceRenderer};
pub use text::{FontError, Fonts};
pub use wgpu::{Instance, InstanceDescriptor, SurfaceTarget};

type RenderResult<T> = Result<T, Box<dyn Error>>;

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
