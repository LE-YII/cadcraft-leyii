//! Resolve vectors at four samples per pixel even while zooming. Reuse the
//! result at 1:1 (never rescale a screenshot), with a pan margin on dense drawings.
//! Paper, images, cursor, selection, and other overlays remain live.
use super::{CanvasCallback, GpuTarget, Resources};
use egui_wgpu::{CallbackResources, CallbackTrait, ScreenDescriptor, wgpu};

const PAD: u32 = 192;
const MAX_PIXELS: u64 = 10_000_000;

pub(crate) struct Pan {
    pub callback: CanvasCallback,
    pub target: GpuTarget,
    pub padded: bool,
    pub dragging: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct View {
    layer: usize,
    key: u64,
    size: [u32; 2],
    pad: u32,
    ppp: f32,
    scale: f32,
    center: [f32; 2],
    offset: [f32; 2],
}

impl View {
    // None means redraw the cache, not stretch or sample beyond its bounds.
    fn translation(self, from: Self) -> Option<[f32; 2]> {
        if (Self { offset: from.offset, ..self }) != from {
            return None;
        }
        let delta = |i: usize| (self.offset[i] - from.offset[i]) * self.scale * self.ppp;
        let d = [delta(0), -delta(1)];
        d.iter().all(|v| v.is_finite() && v.abs() <= self.pad as f32).then_some(d)
    }
}

// Tolerate only f32 noise when converting absolute world offsets into pixels.
fn whole_pixels(d: [f32; 2]) -> bool {
    d.iter().all(|v| (v.round() - v).abs() <= 0.002)
}

// The active viewport and the sheet are painted in the same frame. They can
// share the transient MSAA attachment, but must resolve into distinct textures.
#[derive(Default)]
pub(super) struct Cache {
    layers: [Option<Resolved>; 2],
}

struct Resolved {
    base: View,
    ready: Option<View>,
    color: wgpu::TextureView,
    samples: wgpu::TextureView,
    shift: wgpu::Buffer,
    group: wgpu::BindGroup,
    pipeline: wgpu::RenderPipeline,
}

const BLIT: &str = r#"
@group(0) @binding(0) var sheet: texture_2d<f32>;
@group(0) @binding(1) var<uniform> shift: vec4<i32>;
@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(select(-1.,3.,i==1u),select(-1.,3.,i==2u),0.,1.);
}
@fragment fn pixel(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(sheet,vec2<i32>(p.xy)+shift.xy,0);
}
"#;

// Compile alongside the vector pipelines, never on the first drag event.
pub(super) fn pipeline(device: &wgpu::Device, target: GpuTarget) -> wgpu::RenderPipeline {
    let module =
        device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("cad_pan_blit"), source: wgpu::ShaderSource::Wgsl(BLIT.into()) });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("cad_pan_blit"),
        layout: None,
        vertex: wgpu::VertexState { module: &module, entry_point: Some("vertex"), buffers: &[], compilation_options: Default::default() },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("pixel"),
            targets: &[Some(wgpu::ColorTargetState {
                format: target.format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: Default::default(),
        depth_stencil: target.stencil.map(|format| wgpu::DepthStencilState {
            format,
            depth_compare: None,
            depth_write_enabled: None,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

impl Resolved {
    fn new(device: &wgpu::Device, target: GpuTarget, base: View, pipeline: wgpu::RenderPipeline, samples: Option<wgpu::TextureView>) -> Self {
        let texture = |sample_count, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("cad_pan"),
                    size: wgpu::Extent3d { width: base.size[0], height: base.size[1], depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count,
                    dimension: wgpu::TextureDimension::D2,
                    format: target.format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let color = texture(1, wgpu::TextureUsages::TEXTURE_BINDING);
        let samples = samples.unwrap_or_else(|| texture(4, wgpu::TextureUsages::empty()));
        let shift = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cad_pan_shift"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cad_pan"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&color) },
                wgpu::BindGroupEntry { binding: 1, resource: shift.as_entire_binding() },
            ],
        });
        Self { base, ready: None, color, samples, shift, group, pipeline }
    }
}

impl Pan {
    fn view(&self, size: [u32; 2], ppp: f32) -> View {
        let cb = &self.callback;
        let padded = size.map(|v| v.saturating_add(2 * PAD));
        let pad = if self.padded && u64::from(padded[0]) * u64::from(padded[1]) <= MAX_PIXELS { PAD } else { 0 };
        View {
            layer: cb.layer,
            key: cb.key,
            size: if pad == 0 { size } else { padded },
            pad,
            ppp,
            scale: cb.scale,
            center: cb.center,
            offset: cb.offset,
        }
    }
}

impl CallbackTrait for Pan {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let ppp = screen.pixels_per_point;
        let view = self.view(screen.size_in_pixels, ppp);
        let [w, h] = view.size;
        let fallback = |enc: &mut wgpu::CommandEncoder, res: &mut CallbackResources| self.callback.prepare(device, queue, screen, enc, res);
        if (self.dragging && view.pad == 0)
            || w == 0
            || h == 0
            || resources.get::<Resources>().is_none_or(|r| r.smooth.is_none())
            || u64::from(w) * u64::from(h) > MAX_PIXELS
            || w.max(h) > device.limits().max_texture_dimension_2d
            || !(ppp > 0. && ppp.is_finite())
        {
            return fallback(encoder, resources);
        }
        let index = usize::from(view.layer == super::LAYER_VIEWPORT);
        let old = resources.get::<Cache>().and_then(|c| c.layers[index].as_ref());
        let resident = resources.get::<Resources>().and_then(|r| r.layers.get(self.callback.layer)).is_some_and(|l| l.key == Some(view.key));
        let delta = old.filter(|c| resident && c.ready.is_some()).and_then(|c| view.translation(c.base));
        if self.dragging
            && let Some(d) = delta
            && !whole_pixels(d)
        {
            return fallback(encoder, resources);
        }
        let delta = delta.filter(|&d| whole_pixels(d));
        if old.is_none_or(|c| c.base.size != view.size) {
            let Some(shared) = resources.get::<Resources>() else { return Vec::new() };
            let samples = resources
                .get::<Cache>()
                .and_then(|c| c.layers[1 - index].as_ref())
                .filter(|other| other.base.size == view.size)
                .map(|other| other.samples.clone());
            let layer = Resolved::new(device, self.target, view, shared.blit.clone(), samples);
            let mut cache = resources.remove::<Cache>().unwrap_or_default();
            cache.layers[index] = Some(layer);
            resources.insert(cache);
        }
        if delta.is_none() {
            // Reuse the normal vector renderer and its culling/painter order, only
            // extending the canvas beyond the screen for the next few pans.
            let mut cb = self.callback.clone();
            cb.center = cb.center.map(|c| c + view.pad as f32 / ppp);
            let expanded = ScreenDescriptor { size_in_pixels: view.size, pixels_per_point: ppp };
            cb.prepare(device, queue, &expanded, encoder, resources);
            let Some(shared) = resources.get::<Resources>() else { return Vec::new() };
            let Some(layer) = shared.layers.get(cb.layer).filter(|l| l.key == Some(cb.key)) else { return Vec::new() };
            let Some(pipelines) = &shared.smooth else { return Vec::new() };
            let Some(cache) = resources.get::<Cache>().and_then(|c| c.layers[index].as_ref()) else { return Vec::new() };
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("cad_pan_rebuild"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &cache.samples,
                        resolve_target: Some(&cache.color),
                        depth_slice: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Discard },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32) / ppp);
            cb.draw_batches(
                egui::PaintCallbackInfo { viewport: rect, clip_rect: rect, pixels_per_point: ppp, screen_size_px: view.size },
                &mut pass,
                layer,
                pipelines.each_ref(),
            );
        }
        if let Some(c) = resources.get_mut::<Cache>().and_then(|c| c.layers[index].as_mut()) {
            if delta.is_none() {
                c.base = view;
            }
            let [x, y] = delta.unwrap_or_default().map(|v| view.pad as i32 - v.round() as i32);
            let bytes = [x, y, 0, 0].map(i32::to_le_bytes);
            queue.write_buffer(&c.shift, 0, bytes.as_flattened());
            c.ready = Some(view);
        }
        Vec::new()
    }

    fn paint(&self, info: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, resources: &CallbackResources) {
        let view = self.view(info.screen_size_px, info.pixels_per_point);
        let index = usize::from(view.layer == super::LAYER_VIEWPORT);
        if let Some(c) = resources.get::<Cache>().and_then(|c| c.layers[index].as_ref()).filter(|c| c.ready == Some(view)) {
            let [w, h] = info.screen_size_px;
            pass.set_viewport(0., 0., w as f32, h as f32, 0., 1.);
            pass.set_pipeline(&c.pipeline);
            pass.set_bind_group(0, &c.group, &[]);
            pass.draw(0..3, 0..1);
        } else {
            self.callback.paint(info, pass, resources);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_requires_matching_geometry_scale_and_pixel_grid() {
        let base = View { layer: 0, pad: PAD, key: 7, size: [900, 700], ppp: 1.5, scale: 2., center: [200., 160.], offset: [0., 0.] };
        let moved = View { offset: [-4., 2.], ..base };
        let d = moved.translation(base).unwrap();
        assert_eq!(d, [-12., -6.]);
        assert!(whole_pixels(d));
        assert!(!whole_pixels(View { offset: [0., 0.5], ..base }.translation(base).unwrap()));
        for view in [
            View { scale: 2.1, ..base },
            View { key: 8, ..base },
            View { layer: 1, ..base },
            View { pad: 0, ..base },
            View { ppp: 1., ..base },
            View { offset: [0., 100.], ..base },
            View { size: [901, 700], ..base },
        ] {
            assert!(view.translation(base).is_none());
        }
    }
}
