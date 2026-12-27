//! Opt-in, local-only large drawing probe. The worker is the normal isolated CLI.
//! Measures completed offscreen GPU frames, not monitor presentation or device latency.
#![cfg(windows)]
use cadcraft_engine::Session;
use cadcraft_io::dwg_worker;
use cadcraft_ui_egui::{CadApp, Services, framework, gpu};
use egui::{Event, Pos2, Rect, TouchPhase, vec2};
use egui_wgpu::{ScreenDescriptor, wgpu};
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const SIZE: [u32; 2] = [1600, 1000];

fn frame(app: &mut CadApp, ctx: &egui::Context, rs: &egui_wgpu::RenderState, target: &wgpu::TextureView, events: Vec<Event>) -> f64 {
    let t = Instant::now();
    let screen = ScreenDescriptor { size_in_pixels: SIZE, pixels_per_point: 1.0 };
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(SIZE[0] as f32, SIZE[1] as f32));
    static CLOCK: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let mut raw =
        egui::RawInput { time: Some(CLOCK.get_or_init(Instant::now).elapsed().as_secs_f64()), screen_rect: Some(rect), events, ..Default::default() };
    app.raw_input_hook(ctx, &mut raw);
    app.before_input(ctx);
    let mut out = ctx.run_ui(raw, |ui| {
        app.logic(ui.ctx());
        app.ui(ui);
    });
    let jobs = ctx.tessellate(out.shapes, out.pixels_per_point);
    let mut encoder = rs.device.create_command_encoder(&Default::default());
    let mut renderer = rs.renderer.write();
    for (id, delta) in out.textures_delta.set.drain() {
        for patch in delta {
            renderer.update_texture(&rs.device, &rs.queue, id, &patch);
        }
    }
    let mut cmds = renderer.update_buffers(&rs.device, &rs.queue, &mut encoder, &jobs, &screen);
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                    depth_slice: None,
                })],
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, &jobs, &screen);
    }
    cmds.push(encoder.finish());
    rs.queue.submit(cmds);
    for id in out.textures_delta.free.drain() {
        renderer.free_texture(&id);
    }
    drop(renderer);
    rs.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(Duration::from_secs(20)) }).unwrap();
    assert_eq!(app.gpu_faults.take(), None);
    t.elapsed().as_secs_f64() * 1000.
}

fn touch(id: u64, phase: TouchPhase, pos: Pos2) -> Event {
    Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos, force: None }
}

fn report(label: &str, mut samples: Vec<f64>) {
    samples.sort_by(f64::total_cmp);
    println!("{label}: median {:.2} ms, p95 {:.2} ms", samples[samples.len() / 2], samples[(samples.len() * 95).div_ceil(100) - 1]);
}

#[test]
#[ignore = "requires a private local drawing and a built CLI worker"]
fn large_drawing_touch() {
    use TouchPhase::{End, Move, Start};
    let path = std::env::var_os("CADCRAFT_VIEW_SAMPLE").expect("set CADCRAFT_VIEW_SAMPLE");
    let cli = std::env::var_os("CADCRAFT_VIEW_CLI").expect("set CADCRAFT_VIEW_CLI");
    dwg_worker::use_worker(cli.into(), vec![dwg_worker::WORKER_ARG.into()]);
    let setup = egui_wgpu::WgpuSetup::CreateNew(egui_wgpu::WgpuSetupCreateNew::without_display_handle());
    let rs = egui_kittest::wgpu::create_render_state(setup, Default::default());
    let adapter = rs.adapter.get_info();
    println!("adapter: {} {:?} {:?}", adapter.name, adapter.backend, adapter.device_type);
    let target = rs
        .device
        .create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: SIZE[0], height: SIZE[1], depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: rs.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default());
    let ctx = egui::Context::default();
    framework::install_headless(&ctx);
    let mut app = CadApp::new(Session::empty(), Services::default());
    app.set_wgpu(&rs, None);
    let step = |app: &mut CadApp, events| frame(app, &ctx, &rs, &target, events);
    step(&mut app, vec![]);
    let t = Instant::now();
    let doc = cadcraft_io::read_desktop(&std::fs::read(path).unwrap(), "sample.dwg", &Default::default()).unwrap();
    let read = t.elapsed().as_secs_f64();
    app.session.open_drawing(doc, "sample", None);
    app.canvas.zoom_pending = true;
    // Fit to extents even if the source was saved on a detail.
    let first = step(&mut app, vec![]);
    let list = app.canvas.list.as_ref().unwrap();
    assert!(!list.truncated && !list.prims.is_empty());
    println!(
        "open {read:.3} s, through first frame {:.3} s; frame {first:.1} ms, build {:.1} ms, mesh {:.1} ms, prims {}, GPU mesh {} bytes",
        t.elapsed().as_secs_f64(),
        app.canvas.build_ms,
        app.canvas.mesh_ms,
        list.prims.len(),
        gpu::mesh_bytes(&rs)
    );
    assert!(gpu::mesh_bytes(&rs) > 0);
    step(&mut app, vec![]);
    let c = app.canvas.rect.unwrap().center();
    let view = app.session.state().unwrap().view();
    let uploads = gpu::layer_uploads(&rs, gpu::LAYER_DRAWING);
    step(&mut app, vec![touch(1, Start, c)]);
    let p = |i: f32| c + vec2(i * 4., i * 2.);
    report("pan", (1..=32).map(|i| step(&mut app, vec![touch(1, Move, p(i as f32))])).collect());
    let shifted = app.canvas.xf.unwrap().to_screen(view.center);
    assert!(shifted.distance(p(32.)) < 0.1);
    assert_eq!(uploads, gpu::layer_uploads(&rs, gpu::LAYER_DRAWING));
    step(&mut app, vec![touch(1, End, p(32.))]);
    let pair = |phase, dx| vec![touch(1, phase, c - vec2(dx, 0.)), touch(2, phase, c + vec2(dx, 0.))];
    step(&mut app, pair(Start, 60.));
    report("pinch", (1..=32).map(|i| step(&mut app, pair(Move, 60. + i as f32 * 6.))).collect());
    let settle = Instant::now();
    step(&mut app, pair(End, 252.));
    while app.canvas.building() {
        assert!(settle.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(8));
        step(&mut app, vec![]);
    }
    assert!((view.height / app.session.state().unwrap().view().height - 4.2).abs() < 0.001);
    assert!(!app.canvas.list.as_ref().unwrap().truncated);
    println!(
        "settled {:.1} ms, additional mesh uploads {}",
        settle.elapsed().as_secs_f64() * 1000.,
        gpu::layer_uploads(&rs, gpu::LAYER_DRAWING) - uploads
    );
}
