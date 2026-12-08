use std::sync::{Arc, mpsc};
use std::time::Duration;

use retro_renderer::scene::{Cluster, FrameScene, Glyph, NativePane, Rect, Rgb, Scene};
use retro_renderer::{
    CRT_CONTROLS, CrtLevels, FLICKER_GAINS, Fonts, GridRenderer, RenderMode, flicker_gain,
};
use wgpu::{
    BufferDescriptor, BufferUsages, Extent3d, Instance, MapMode, PollType, TexelCopyBufferInfo,
    TexelCopyBufferLayout, TextureDescriptor, TextureDimension, TextureFormat, TextureUsages,
};

const SIZE: [u32; 2] = [128, 64];
const FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;
const CLEAR: Rgb = Rgb(8, 10, 12);
const INK: Rgb = Rgb(240, 240, 240);

#[test]
#[ignore = "needs display"]
fn fixed_grid_readback() {
    let software = std::env::var_os("RETRO_TERM_TEST_SOFTWARE_GPU").is_some();
    let native_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
        || std::env::var_os("WAYLAND_SOCKET").is_some_and(|value| !value.is_empty());
    assert!(
        software || native_wayland,
        "unsupported: native Wayland session required"
    );

    let instance = Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        force_fallback_adapter: software,
        ..Default::default()
    }))
    .expect("unsupported: no Vulkan adapter available");
    let info = adapter.get_info();
    eprintln!(
        "Render adapter: {} ({:?}, {:?}) {} {}",
        info.name, info.device_type, info.backend, info.driver, info.driver_info
    );
    assert!(
        software || info.device_type != wgpu::DeviceType::Cpu,
        "unsupported: only a software adapter is visible"
    );
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .expect("unsupported: the adapter could not create a device");

    let fonts = || {
        Fonts::from_data(
            "Source Code Pro",
            &[
                include_bytes!("fixtures/SourceCodePro-Regular.otf"),
                include_bytes!("fixtures/DroidSansJapanese-subset.ttf"),
            ],
        )
    };
    let mut renderer = GridRenderer::new(&device, &queue, FORMAT, fonts());
    let mut scene = Scene::new(CLEAR, 24, 32);
    let background = Rgb(49, 90, 130);
    let cursor = Rgb(90, 190, 32);
    scene.fill(rect(100, 0, 16, 32), background);
    scene.fill(rect(100, 0, 2, 32), cursor);
    assert!(scene.box_drawing('┌', rect(16, 32, 16, 32), INK));
    assert!(scene.box_drawing('─', rect(32, 32, 16, 32), INK));
    for (text, bounds) in [
        ("a", rect(0, 0, 16, 32)),
        ("a\u{0301}", rect(16, 0, 16, 32)),
        ("界", rect(32, 0, 32, 32)),
    ] {
        scene.glyphs.push(Glyph {
            bounds,
            cluster: Cluster {
                text: text.into(),
                bold: false,
                italic: false,
            },
            color: INK,
        });
    }

    let rendered = readback(&device, &queue, &mut renderer, SIZE, &scene);
    let pixel = |x, y| at(&rendered, SIZE, x, y);
    let ink_top = |x: u32, width: u32| {
        (0..32)
            .find(|&y| (x..x + width).any(|column| pixel(column, y).0 > 96))
            .unwrap_or_else(|| panic!("no glyph ink in cells {x}..{}", x + width))
    };
    assert!(
        ink_top(16, 16) < ink_top(0, 16),
        "combining acute must add ink above plain a"
    );
    ink_top(32, 32);
    assert!(
        (0..32).any(|y| (48..64).any(|x| pixel(x, y).0 > 96)),
        "wide fallback glyph must extend into its second cell"
    );
    assert!(
        (0..32).all(|y| (64..100).all(|x| pixel(x, y) == CLEAR)),
        "glyphs must remain in their cells"
    );
    for x in 24..48 {
        assert_eq!(pixel(x, 48), INK, "box drawing has a gap at x={x}");
    }
    assert_eq!(pixel(24, 63), INK);
    assert_eq!(pixel(23, 48), CLEAR);
    assert_eq!(pixel(100, 15), cursor);
    assert_eq!(pixel(103, 15), background);
    check_native_panes(&device, &queue);

    let plain_rendered = rendered;
    let mode = RenderMode::StaticCrt;
    let mut crt = GridRenderer::with_mode(&device, &queue, FORMAT, fonts(), mode);
    let mut effect_scene = Scene::new(Rgb(96, 96, 96), 24, 32);
    effect_scene.fill(rect(0, 0, 12, 20), Rgb(200, 40, 40));
    let rendered = readback(&device, &queue, &mut crt, SIZE, &effect_scene);
    assert_eq!(at(&rendered, SIZE, 0, 0), Rgb(0, 0, 0));
    let bright = at(&rendered, SIZE, 64, 32);
    let dark = at(&rendered, SIZE, 64, 33);
    assert!(bright.0 < bright.1 && bright.1 == 96 && dark.1 < bright.1);
    let [x, y] = mode
        .display_point([6.0, 10.0], SIZE)
        .map(|value| value as u32);
    assert!(at(&rendered, SIZE, x, y).0 > 175);
    let static_rendered = rendered;

    renderer.set_mode(&queue, mode);
    assert!(static_rendered == readback(&device, &queue, &mut renderer, SIZE, &effect_scene));
    renderer.set_mode(&queue, RenderMode::Plain);
    assert!(plain_rendered == readback(&device, &queue, &mut renderer, SIZE, &scene));
    renderer.set_mode(&queue, mode);
    assert!(static_rendered == readback(&device, &queue, &mut renderer, SIZE, &effect_scene));

    let animated_mode = RenderMode::AnimatedCrt;
    let mut animated = GridRenderer::with_mode(&device, &queue, FORMAT, fonts(), animated_mode);
    let frame_with_gain = |gain: f32| (0..64).find(|&frame| flicker_gain(frame) == gain).unwrap();
    animated.set_animation_frame(frame_with_gain(1.0));
    let rendered = readback(&device, &queue, &mut animated, SIZE, &effect_scene);
    assert!(
        rendered == static_rendered,
        "gain 1.0 must equal static CRT"
    );

    let darkest = FLICKER_GAINS[FLICKER_GAINS.len() - 1];
    animated.set_animation_frame(frame_with_gain(darkest));
    let rendered = readback(&device, &queue, &mut animated, SIZE, &effect_scene);
    assert!(
        rendered
            .iter()
            .zip(&static_rendered)
            .all(|(flicker, fixed)| flicker <= fixed),
        "flicker must not brighten any channel"
    );
    assert!(at(&rendered, SIZE, 64, 32).1 < bright.1);
    assert_eq!(at(&rendered, SIZE, 0, 0), Rgb(0, 0, 0));
    assert!(rendered == readback(&device, &queue, &mut animated, SIZE, &effect_scene));
    let [x, y] = animated_mode
        .display_point([6.0, 10.0], SIZE)
        .map(|value| value as u32);
    assert!(at(&rendered, SIZE, x, y).0 > 150);
    renderer.set_animation_frame(frame_with_gain(darkest));
    renderer.set_mode(&queue, RenderMode::Plain);
    renderer.set_mode(&queue, animated_mode);
    assert!(rendered == readback(&device, &queue, &mut renderer, SIZE, &effect_scene));
    check_custom_crt_controls(&device, &queue, &mut renderer, &scene);

    let resized = [192, 96];
    effect_scene.fills.clear();
    effect_scene.fill(rect(0, 0, 12, 20), Rgb(40, 180, 40));
    effect_scene.fill(rect(150, 60, 12, 20), Rgb(40, 40, 180));
    let rendered = readback(&device, &queue, &mut crt, resized, &effect_scene);
    let [x, y] = mode
        .display_point([6.0, 10.0], resized)
        .map(|value| value as u32);
    assert!(at(&rendered, resized, x, y).1 > 155);
    let [x, y] = mode
        .display_point([156.0, 70.0], resized)
        .map(|value| value as u32);
    assert!(at(&rendered, resized, x, y).2 > 155);

    let levels = CrtLevels(CRT_CONTROLS.map(|(key, _, default)| match key {
        "burn_in" => 90,
        "green" | "blue" => 0,
        _ => default,
    }));
    let mut custom = GridRenderer::with_mode(
        &device,
        &queue,
        FORMAT,
        fonts(),
        RenderMode::CustomCrt(levels, false),
    );
    let mut white = Scene::new(Rgb(255, 255, 255), 24, 32);
    let center = |frame: &[u8]| at(frame, SIZE, 64, 32);
    let bright = center(&readback(&device, &queue, &mut custom, SIZE, &white));
    assert!(bright.0 > 200);
    assert_eq!((bright.1, bright.2), (0, 0));
    white.clear = Rgb(0, 0, 0);
    let trail = center(&readback(&device, &queue, &mut custom, SIZE, &white));
    let mut updated = levels;
    let red = CRT_CONTROLS
        .iter()
        .position(|(key, _, _)| *key == "red")
        .unwrap();
    updated.0[red] = 60;
    assert!(custom.update_crt(&queue, RenderMode::CustomCrt(updated, false)));
    let faded = center(&readback(&device, &queue, &mut custom, SIZE, &white));
    assert!(faded.0 > 0 && faded.0 < trail.0 && trail.0 < bright.0);
    assert!(!custom.update_crt(&queue, RenderMode::StaticCrt));
    assert!(!custom.update_crt(&queue, RenderMode::Plain));
    check_history_resets(
        &device,
        &queue,
        &mut custom,
        RenderMode::CustomCrt(updated, false),
    );
    check_retained_scene(&device, &queue, fonts);

    let levels = CrtLevels(CRT_CONTROLS.map(|(key, _, default)| match key {
        "margin" | "frame_size" | "radius" => 100,
        _ => default,
    }));
    let mode = RenderMode::CustomCrt(levels, false);
    assert!(crt.update_crt(&queue, mode));
    white.clear = Rgb(255, 255, 255);
    let rendered = readback(&device, &queue, &mut crt, resized, &white);
    let mut rebuilt = GridRenderer::with_mode(&device, &queue, FORMAT, fonts(), mode);
    assert!(rendered == readback(&device, &queue, &mut rebuilt, resized, &white));
    let rendered = readback(&device, &queue, &mut crt, SIZE, &white);
    for point in [[3.0, 3.0], [125.0, 3.0], [3.0, 61.0], [125.0, 61.0]] {
        let [x, y] = mode.display_point(point, SIZE);
        assert!(at(&rendered, SIZE, x as u32, y as u32).0 > 200);
    }
    assert!(at(&rendered, SIZE, 0, 0).0 < 100);
}

fn check_retained_scene(device: &wgpu::Device, queue: &wgpu::Queue, fonts: impl Fn() -> Fonts) {
    let levels = CrtLevels(CRT_CONTROLS.map(|(key, _, default)| match key {
        "burn_in" => 90,
        "flicker" => 100,
        _ => default,
    }));
    let mode = RenderMode::CustomCrt(levels, false);
    let mut retained = GridRenderer::with_mode(device, queue, FORMAT, fonts(), mode);
    let mut fresh = GridRenderer::with_mode(device, queue, FORMAT, fonts(), mode);
    let mut bright = FrameScene::new(Scene::new(CLEAR, 16, 16));
    bright.panes.push(NativePane {
        scene: Scene::new(INK, 8, 8),
        extent: [32, 16],
        destination: rect(32, 16, 64, 32),
    });
    let bright = Arc::new(bright);
    let dark = Arc::new(FrameScene::new(Scene::new(CLEAR, 16, 16)));
    let resized = [192, 96];
    for (number, (size, scene, reuse)) in [
        (SIZE, &bright, true),
        (SIZE, &bright, true),
        (SIZE, &dark, true),
        (SIZE, &dark, true),
        (resized, &dark, true),
        (resized, &bright, false),
        (resized, &dark, true),
    ]
    .into_iter()
    .enumerate()
    {
        retained.set_animation_frame(number as u32);
        fresh.set_animation_frame(number as u32);
        let actual = read_pixels(device, queue, size, |view| {
            if reuse {
                retained.draw_retained_frame(device, queue, view, size, scene)
            } else {
                retained.draw_frame(device, queue, view, size, scene)
            }
            .unwrap();
        });
        let expected = read_pixels(device, queue, size, |view| {
            fresh.draw_frame(device, queue, view, size, scene).unwrap();
        });
        assert!(
            actual == expected,
            "frame {number} differs from a full draw"
        );
    }
}

fn check_native_panes(device: &wgpu::Device, queue: &wgpu::Queue) {
    let fonts = Fonts::system_family(Some("unscii-8")).unwrap();
    let mut renderer = GridRenderer::new(device, queue, FORMAT, fonts);
    let extent = [64, 8];
    let size = [192, 64];
    let [left, top] = [5, 7];
    let mut native = Scene::new(Rgb(25, 45, 65), 8, 8);
    native.fill(rect(12, 0, 3, 8), Rgb(175, 85, 30));
    native.glyphs.push(Glyph {
        bounds: rect(0, 0, 8, 8),
        cluster: Cluster {
            text: "M".into(),
            bold: false,
            italic: false,
        },
        color: INK,
    });
    let source = readback(device, queue, &mut renderer, extent, &native);
    assert!((0..8).any(|y| (0..8).any(|x| at(&source, extent, x, y) != native.clear)));
    check_synthetic_bold(device, queue, &mut renderer, &native, extent);

    let second_color = Rgb(30, 110, 90);
    let mut frame = FrameScene::new(Scene::new(CLEAR, 16, 20));
    frame.panes.extend([
        NativePane {
            scene: native,
            extent,
            destination: rect(left, top, 128, 24),
        },
        NativePane {
            scene: Scene::new(second_color, 8, 8),
            extent,
            destination: rect(9, 35, 128, 24),
        },
    ]);
    let cover = rect(6, 8, 13, 1);
    frame.chrome.fill(cover, INK);
    let draw = |renderer: &mut GridRenderer, size, frame: &FrameScene| {
        read_pixels(device, queue, size, |view| {
            renderer
                .draw_frame(device, queue, view, size, frame)
                .unwrap();
        })
    };
    let plain = draw(&mut renderer, size, &frame);
    for y in top..top + 24 {
        for x in left..left + 128 {
            let expected = if y == cover.y && (cover.x..cover.x + cover.width).contains(&x) {
                INK
            } else {
                at(&source, extent, (x - left) / 2, (y - top) / 3)
            };
            assert_eq!(at(&plain, size, x, y), expected, "pixel ({x}, {y})");
        }
    }
    assert_eq!(at(&plain, size, left + 128, top), CLEAR);
    assert_eq!(at(&plain, size, left, top + 24), CLEAR);
    assert_eq!(at(&plain, size, 10, 38), second_color);

    let resized = [256, 96];
    frame.panes[1].extent = [32, 8];
    frame.panes[1].destination.width = 64;
    let larger = draw(&mut renderer, resized, &frame);
    assert_eq!(at(&larger, resized, 10, 38), second_color);
    assert_eq!(at(&larger, resized, 73, 38), CLEAR);
    assert_eq!(at(&larger, resized, 30, 9), at(&plain, size, 30, 9));

    let mut reference = Scene::new(CLEAR, 16, 20);
    for y in 0..extent[1] {
        for x in 0..extent[0] {
            reference.fill(
                rect(left + 2 * x, top + 3 * y, 2, 3),
                at(&source, extent, x, y),
            );
        }
    }
    reference.fill(frame.panes[1].destination, second_color);
    reference.fill(cover, INK);
    let mode = RenderMode::StaticCrt;
    renderer.set_mode(queue, mode);
    let crt = draw(&mut renderer, resized, &frame);
    assert!(crt == readback(device, queue, &mut renderer, resized, &reference));
    // The solid second pane spans both scanline phases within one source texel.
    assert!(at(&crt, resized, 49, 40).1 > at(&crt, resized, 49, 41).1);
}

fn check_synthetic_bold(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut GridRenderer,
    regular: &Scene,
    extent: [u32; 2],
) {
    let mut bold = Scene::new(regular.clear, regular.font_size, regular.line_height);
    let mut glyph = regular.glyphs[0].clone();
    glyph.cluster.bold = true;
    bold.glyphs.push(glyph);
    let mut regular_only = Scene::new(regular.clear, regular.font_size, regular.line_height);
    regular_only.glyphs = regular.glyphs.clone();
    let mut ink = |scene: &Scene, columns: std::ops::Range<u32>| {
        let rendered = readback(device, queue, renderer, extent, scene);
        (0..extent[1])
            .flat_map(|y| columns.clone().map(move |x| (x, y)))
            .filter(|&(x, y)| at(&rendered, extent, x, y) != scene.clear)
            .count()
    };
    assert!(ink(&bold, 0..8) > ink(&regular_only, 0..8));
    assert_eq!(ink(&bold, 8..extent[0]), 0, "bold must stay in its cell");
}

fn check_custom_crt_controls(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut GridRenderer,
    scene: &Scene,
) {
    let defaults = CrtLevels::default();
    let controls = [
        "jitter",
        "horizontal_sync",
        "glow_line",
        "flicker",
        "static_noise",
    ]
    .map(|key| {
        CRT_CONTROLS
            .iter()
            .position(|(name, _, _)| *name == key)
            .unwrap()
    });
    let first_frame = 23;
    let later_frame = (73..)
        .find(|&frame| flicker_gain(frame) == flicker_gain(first_frame))
        .unwrap();
    for animated in [false, true] {
        renderer.set_mode(queue, RenderMode::CustomCrt(defaults, animated));
        let mut draw = |levels, frame| {
            assert!(renderer.update_crt(queue, RenderMode::CustomCrt(levels, animated)));
            renderer.set_animation_frame(frame);
            readback(device, queue, renderer, SIZE, scene)
        };
        let disabled = draw(defaults, first_frame);
        assert!(disabled == draw(defaults, later_frame));
        for index in controls {
            let mut levels = defaults;
            levels.0[index] = 1;
            let low = draw(levels, first_frame);
            levels.0[index] = 100;
            let high = draw(levels, first_frame);
            let key = CRT_CONTROLS[index].0;
            assert!(high != disabled, "{key} at 100 must affect a frame");
            assert!(high != low, "{key} must distinguish levels 1 and 100");
        }
        let mut mixed = defaults;
        mixed.0[controls[0]] = 100;
        mixed.0[controls[2]] = 1;
        mixed.0[controls[4]] = 100;
        assert!(draw(mixed, first_frame) != draw(mixed, later_frame));
        assert!(disabled == draw(defaults, first_frame));
    }
}

fn check_history_resets(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut GridRenderer,
    burn_in: RenderMode,
) {
    let black = Scene::new(Rgb(0, 0, 0), 24, 32);
    let white = Scene::new(Rgb(255, 255, 255), 24, 32);
    let resized = [192, 96];
    let center =
        |frame: &[u8], [width, height]: [u32; 2]| at(frame, [width, height], width / 2, height / 2);
    let mut disabled_levels = match burn_in {
        RenderMode::CustomCrt(levels, _) => levels,
        _ => unreachable!(),
    };
    let burn_in_index = CRT_CONTROLS
        .iter()
        .position(|(key, _, _)| *key == "burn_in")
        .unwrap();
    disabled_levels.0[burn_in_index] = 0;

    for mode in [
        RenderMode::Plain,
        RenderMode::CustomCrt(disabled_levels, false),
    ] {
        readback(device, queue, renderer, SIZE, &white);
        assert!(center(&readback(device, queue, renderer, SIZE, &black), SIZE).0 > 0);
        renderer.set_mode(queue, mode);
        assert_eq!(
            center(&readback(device, queue, renderer, SIZE, &black), SIZE),
            black.clear
        );
        renderer.set_mode(queue, burn_in);
        assert_eq!(
            center(&readback(device, queue, renderer, SIZE, &black), SIZE),
            black.clear
        );
    }

    readback(device, queue, renderer, SIZE, &white);
    assert_eq!(
        center(&readback(device, queue, renderer, resized, &black), resized),
        black.clear
    );
    assert_eq!(
        center(&readback(device, queue, renderer, SIZE, &black), SIZE),
        black.clear
    );

    readback(device, queue, renderer, SIZE, &white);
    renderer.set_mode(queue, RenderMode::Plain);
    readback(device, queue, renderer, resized, &black);
    renderer.set_mode(queue, burn_in);
    assert_eq!(
        center(&readback(device, queue, renderer, resized, &black), resized),
        black.clear
    );
}

fn at(rendered: &[u8], size: [u32; 2], x: u32, y: u32) -> Rgb {
    let offset = ((y * size[0] + x) * 4) as usize;
    Rgb(rendered[offset], rendered[offset + 1], rendered[offset + 2])
}

fn readback(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    renderer: &mut GridRenderer,
    size: [u32; 2],
    scene: &Scene,
) -> Vec<u8> {
    read_pixels(device, queue, size, |view| {
        renderer.draw(device, queue, view, size, scene).unwrap();
    })
}

fn read_pixels(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    size: [u32; 2],
    draw: impl FnOnce(&wgpu::TextureView),
) -> Vec<u8> {
    let extent = Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("grid correctness target"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    draw(&texture.create_view(&Default::default()));
    let stride = size[0] * 4;
    assert_eq!(stride % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
    let readback = device.create_buffer(&BufferDescriptor {
        label: Some("grid pixel readback"),
        size: u64::from(stride * size[1]),
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut commands = device.create_command_encoder(&Default::default());
    commands.copy_texture_to_buffer(
        texture.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &readback,
            layout: TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: Some(size[1]),
            },
        },
        extent,
    );
    let submission = queue.submit([commands.finish()]);
    let (send, recv) = mpsc::channel();
    readback
        .slice(..)
        .map_async(MapMode::Read, move |result| send.send(result).unwrap());
    device
        .poll(PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(15)),
        })
        .unwrap();
    recv.recv_timeout(Duration::from_secs(1)).unwrap().unwrap();
    let rendered = readback.slice(..).get_mapped_range().unwrap();
    rendered.to_vec()
}

fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}
