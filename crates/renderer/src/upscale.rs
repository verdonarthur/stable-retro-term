use std::collections::HashMap;

use crate::scene::{NativePane, Rect};

pub(crate) struct Upscale {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
    targets: HashMap<[u32; 2], Target>,
}

struct Target {
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

impl Upscale {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("shaders/nearest.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("native pane upscale"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                targets: &[Some(format.into())],
                compilation_options: Default::default(),
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("nearest pane sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        Self {
            pipeline,
            sampler,
            targets: HashMap::new(),
        }
    }

    pub(crate) fn retain_extents(&mut self, panes: &[NativePane]) {
        self.targets
            .retain(|extent, _| panes.iter().any(|pane| pane.extent == *extent));
    }

    pub(crate) fn target(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        extent: [u32; 2],
    ) -> &wgpu::TextureView {
        &self
            .targets
            .entry(extent)
            .or_insert_with(|| {
                let view = crate::target_view(device, format, extent, "native pane");
                let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("native pane"),
                    layout: &self.pipeline.get_bind_group_layout(0),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                });
                Target { view, bind }
            })
            .view
    }

    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pane: &NativePane) {
        let Rect {
            x,
            y,
            width,
            height,
        } = pane.destination;
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.targets[&pane.extent].bind, &[]);
        pass.set_viewport(x as f32, y as f32, width as f32, height as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, width, height);
        pass.draw(0..3, 0..1);
    }
}
