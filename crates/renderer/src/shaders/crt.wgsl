@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
struct Crt {
    geometry: vec4<f32>,   // scale x, scale y, curvature, frame number (negative: fixed static CRT)
    glass: vec4<f32>,      // margin, corner radius, frame width (units of half the short side)
    beam: vec4<f32>,       // bloom, burn-in, noise, jitter
    screen: vec4<f32>,     // glow line, curvature, ambient, flicker
    signal: vec4<f32>,     // sync, RGB shift, frame shine, scanlines
    phosphor: vec4<f32>,   // red, green, blue, brightness
    cabinet: vec4<f32>,    // contrast, margin, radius, frame size
    background: vec4<f32>, // background RGB, chroma
    bezel: vec4<f32>,      // frame RGB, saturation lift
    text: vec4<f32>,       // text flash, text scramble, ghost image, glitch
    scenery: vec4<f32>,    // tape noise, digital rain, light grid, padding
}
@group(0) @binding(2) var<uniform> crt: Crt;
@group(0) @binding(3) var history: texture_2d<f32>;
@group(0) @binding(4) var halo: texture_2d<f32>;
@group(0) @binding(5) var rain_glyphs: texture_2d<f32>;

const FRAMES_PER_SECOND: f32 = 30.0;
const TAU: f32 = 6.2831853;
const HEAT_FLOOR: f32 = 0.1;

fn sample_at(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(image, linear_sampler, uv, 0.0).rgb;
}

fn halo_at(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(halo, linear_sampler, uv, 0.0).rgb;
}

fn luma(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

/// White noise in 0..1.
fn hash(point: vec2<f32>) -> f32 {
    var p = fract(point.xyx * 0.1031);
    p += dot(p, p.yzx + 33.33);
    return fract((p.x + p.y) * p.z);
}

/// Smooth one-dimensional noise in 0..1. Each seed gives an independent curve.
fn wave(x: f32, seed: f32) -> f32 {
    let cell = floor(x);
    let t = fract(x);
    return mix(hash(vec2<f32>(cell, seed)), hash(vec2<f32>(cell + 1.0, seed)),
        t * t * (3.0 - 2.0 * t));
}

/// Makes low levels visible while 0 stays off and 1 stays the maximum.
fn lift(level: f32) -> f32 {
    return pow(level, 0.7);
}

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32((index << 1u) & 2u);
    let y = f32(index & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment
fn persistence(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let point = vec2<i32>(pixel.xy);
    let current = textureLoad(image, point, 0).rgb;
    let previous = textureLoad(history, point, 0);
    let decay = 0.7 + crt.beam.y * 0.275;
    // Alpha stores the heat of new light above a floor. Zero marks an empty history, so that
    // the first frame and a resized window do not flash.
    var heat = max((previous.a - HEAT_FLOOR) / (1.0 - HEAT_FLOOR) * 0.9 - 0.006, 0.0);
    if previous.a > 0.0 && luma(current) - luma(previous.rgb) > 0.1 {
        heat = 1.0;
    }
    return vec4<f32>(max(current, previous.rgb * decay - 0.004),
        HEAT_FLOOR + heat * (1.0 - HEAT_FLOOR));
}

/// Shrinks the scene to a quarter of its size and blurs it horizontally.
@fragment
fn blur_across(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(image));
    let center = pixel.xy * 4.0;
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = -12; i <= 12; i++) {
        let x = f32(i) * 2.0;
        let weight = exp(-x * x / 200.0);
        // Two rows of 2x2 samples cover all four source rows of this pixel.
        sum += weight * (sample_at((center + vec2<f32>(x, -1.0)) / size)
            + sample_at((center + vec2<f32>(x, 1.0)) / size));
        total += 2.0 * weight;
    }
    return vec4<f32>(sum / total, 1.0);
}

@fragment
fn blur_down(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(image));
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = -6; i <= 6; i++) {
        let y = f32(i);
        let weight = exp(-y * y / 12.5);
        sum += weight * sample_at((pixel.xy + vec2<f32>(0.0, y)) / size);
        total += weight;
    }
    return vec4<f32>(sum / total, 1.0);
}

/// The fixed look of the default preset. It has no level controls and no animation.
fn static_crt(uv: vec2<f32>, row: f32) -> vec4<f32> {
    if any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let scan = select(1.0, 0.88, u32(row) % 2u == 1u);
    return vec4<f32>(sample_at(uv) * vec3<f32>(0.95, 1.0, 1.0) * scan, 1.0);
}

/// Contrast, brightness and chroma, before the phosphor tint.
fn grade(color: vec3<f32>) -> vec3<f32> {
    let bright = pow(max(color, vec3<f32>(0.0)), vec3<f32>(0.5 + crt.cabinet.x))
        * (0.4 + crt.phosphor.w * 1.2);
    return mix(vec3<f32>(luma(bright)), bright, crt.background.w);
}

/// Horizontal beam displacement in units of the screen height.
fn beam_offset(y: f32, line: f32, frame: f32) -> f32 {
    let time = frame / FRAMES_PER_SECOND;
    var offset = 0.0;
    if crt.beam.w > 0.0 {
        // Every line shakes, and the whole picture sways slowly.
        let shake = hash(vec2<f32>(line, frame)) - 0.5;
        let sway = wave(y * 7.0 + time * 5.0, 3.0) - 0.5;
        offset += (shake * 0.006 + sway * 0.012) * pow(crt.beam.w, 0.85);
    }
    if crt.signal.x > 0.0 {
        let sync = pow(crt.signal.x, 0.85);
        // A torn band rolls down the picture. Irregular bursts bend all lines.
        let behind = fract(time * 0.17 - y);
        let tear = exp(-behind * 30.0) * (0.6 + 0.4 * hash(vec2<f32>(line, frame + 7.0)));
        let burst = smoothstep(0.6, 0.95, wave(time * 1.3, 5.0));
        let bend = sin(y * 9.0 + time * 11.0) + 0.5 * sin(y * 23.0 - time * 17.0);
        offset += (tear * 0.05 + bend * (0.0015 + burst * 0.014)) * sync;
    }
    return offset;
}

/// The refresh beam: a sharp head that moves down and a long phosphor afterglow behind it.
fn glow_line(y: f32, frame: f32) -> vec2<f32> {
    if crt.screen.x == 0.0 {
        return vec2<f32>(0.0);
    }
    // The beam leaves the picture before it starts again at the top.
    let behind = fract(frame / FRAMES_PER_SECOND * 0.16) * 1.5 - 0.05 - y;
    let lit = smoothstep(-0.006, 0.0, behind);
    return vec2<f32>(exp(-abs(behind) * 160.0), lit * exp(-max(behind, 0.0) * 7.0))
        * lift(crt.screen.x);
}

/// Brightness loss (x) and glow of the dark screen (y) of an unstable power supply.
fn flicker(y: f32, frame: f32) -> vec2<f32> {
    if crt.screen.w == 0.0 {
        return vec2<f32>(1.0, 0.0);
    }
    let level = lift(crt.screen.w);
    let time = frame / FRAMES_PER_SECOND;
    let breath = 0.5 + 0.5 * sin(time * 1.9);
    let fast = hash(vec2<f32>(frame, 9.0));
    let sag = smoothstep(0.72, 0.95, wave(time * 2.7, 11.0));
    let hum = 0.5 + 0.5 * sin((y - time * 0.35) * TAU);
    let loss = 0.16 * fast + 0.14 * breath + 0.24 * sag + 0.12 * hum;
    return vec2<f32>(1.0 - loss * level, (0.6 * (1.0 - breath) + 0.4 * fast) * 0.035 * level);
}

/// How recently the text around this point appeared: 1 is new, 0 is old.
fn heat_at(uv: vec2<f32>, size: vec2<f32>) -> f32 {
    if crt.text.x == 0.0 && crt.text.y == 0.0 {
        return 0.0;
    }
    // The taps join the strokes of one character.
    let reach = max(size.y, 480.0) * 0.004 / size;
    var heat = textureSampleLevel(history, linear_sampler, uv, 0.0).a;
    for (var i = 0; i < 4; i++) {
        let side = vec2<f32>(f32(i & 1), f32(i >> 1u)) * 2.0 - 1.0;
        heat = max(heat, textureSampleLevel(history, linear_sampler, uv + side * reach, 0.0).a);
    }
    return clamp((heat - HEAT_FLOOR) / (1.0 - HEAT_FLOOR), 0.0, 1.0);
}

/// Moves blocks of new text to wrong places until the text settles. Unit: pixels.
fn scramble(point: vec2<f32>, heat: f32, frame: f32) -> vec2<f32> {
    let strength = smoothstep(0.15, 0.6, heat) * crt.text.y;
    if strength == 0.0 {
        return vec2<f32>(0.0);
    }
    let unit = max(4.0, round(crt_unit() * 5.0));
    let block = floor(point / unit) + floor(frame / 2.0) * vec2<f32>(17.0, 29.0) % 997.0;
    let jump = vec2<f32>(hash(block), hash(block + 71.0)) - 0.5;
    return round(jump * vec2<f32>(6.0, 2.0) * strength) * unit;
}

/// One pixel at a window height of 900.
fn crt_unit() -> f32 {
    return max(1.0, f32(textureDimensions(image).y) / 900.0);
}

/// Reflected radio signal: weaker copies of the picture to the right of it.
fn ghost_image(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let step = vec2<f32>(max(size.y, 480.0) * 0.014 / size.x, 0.0);
    let near = grade(sample_at(uv - step));
    let far = grade(sample_at(uv - step * 2.6));
    return (near * 0.4 + far * 0.2) * crt.text.z;
}

/// Horizontal jumps of digital picture blocks. They come in short bursts.
fn glitch_offset(uv: vec2<f32>, frame: f32) -> f32 {
    if crt.text.w == 0.0 {
        return 0.0;
    }
    let level = lift(crt.text.w);
    let tick = floor(frame / 3.0);
    let burst = smoothstep(0.62, 0.8, wave(frame / FRAMES_PER_SECOND * 0.9, 17.0));
    let rows = mix(7.0, 38.0, hash(vec2<f32>(tick, 19.0)));
    let band = vec2<f32>(floor(uv.y * rows), tick);
    let hit = step(1.0 - level * mix(0.05, 0.5, burst), hash(band));
    return hit * (hash(band + 43.0) - 0.5) * level * mix(0.05, 0.22, burst);
}

/// The number of picture lines that one pass of a tape head reads.
const TAPE_LINES: f32 = 240.0;

/// Displacement (x) and signal loss (y) of a worn video tape.
fn tape_damage(y: f32, frame: f32) -> vec2<f32> {
    if crt.scenery.x == 0.0 {
        return vec2<f32>(0.0);
    }
    let level = lift(crt.scenery.x);
    let time = frame / FRAMES_PER_SECOND;
    let line = floor(y * TAPE_LINES);
    let rough = hash(vec2<f32>(line, frame)) - 0.5;
    // The tape stretches, so neighboring lines start at slightly different times.
    let stretch = (wave(line * 0.11 + time * 7.0, 23.0) - 0.5) * 0.0022 + rough * 0.0007;
    // The heads change over in the last lines, and the picture bends away there.
    let change = clamp((y - 0.978) / 0.022, 0.0, 1.0);
    let bend = change * change * (0.09 + 0.05 * wave(time * 6.0, 29.0)) + change * rough * 0.02;
    // From time to time the heads leave their track, and a damaged band crosses the picture.
    let crossing = time * 0.11;
    let lost = step(0.5, hash(vec2<f32>(floor(crossing), 31.0)));
    let center = 1.1 - fract(crossing) * 1.2;
    let band = exp(-pow((y - center) * 22.0, 2.0)) * lost;
    let skew = band * ((y - center) * 0.35 + rough * 0.018);
    return vec2<f32>(stretch + bend + skew, clamp(change * 0.8 + band * 0.75, 0.0, 1.0)) * level;
}

/// Tape keeps less detail than the screen: soft brightness with overshoot, and even softer
/// color that arrives late and one line low.
fn tape_picture(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let step = vec2<f32>(max(size.y, 480.0) * 0.0011 / size.x, 0.0);
    let near = grade(sample_at(uv - step)) + grade(sample_at(uv + step));
    let soft = luma(grade(sample_at(uv)) * 0.4 + near * 0.3);
    let wide = luma(grade(sample_at(uv - step * 3.5)) + grade(sample_at(uv + step * 2.5))) * 0.5;
    let sharpened = max(soft + (soft - wide) * 0.45, 0.0);
    var color = vec3<f32>(0.0);
    for (var i = 0; i < 5; i++) {
        let late = step * (f32(i) * 2.6 - 1.0) + vec2<f32>(0.0, 1.0 / TAPE_LINES);
        color += grade(sample_at(uv - late)) * 0.2;
    }
    return max(color - luma(color), vec3<f32>(-sharpened)) + sharpened;
}

/// A dropout: the tape lost its coating, so a line shows a short white streak that fades out.
fn dropout(point: vec2<f32>, chance: f32, frame: f32) -> f32 {
    let line = floor(point.y * TAPE_LINES);
    let spacing = 0.07;
    let cell = floor(point.x / spacing);
    var streak = 0.0;
    // A streak can reach into the next cell.
    for (var i = 0.0; i < 2.0; i += 1.0) {
        let seed = vec2<f32>(cell - i + frame * 3.0 % 811.0, line);
        let start = (cell - i + hash(seed)) * spacing;
        let behind = point.x - start;
        let length = mix(0.003, 0.028, pow(hash(seed + 37.0), 3.0));
        let hit = step(1.0 - chance, hash(seed + 91.0));
        streak += hit * step(0.0, behind) * exp(-behind / length)
            * mix(0.4, 1.0, hash(seed + 57.0));
    }
    // The line is thinner than its spacing and has soft edges.
    let across = abs(fract(point.y * TAPE_LINES) - 0.5) * 2.0;
    return streak * (1.0 - smoothstep(0.35, 1.0, across));
}

fn tape_noise(point: vec2<f32>, luminance: f32, loss: f32, frame: f32) -> vec3<f32> {
    let level = lift(crt.scenery.x);
    let line = floor(point.y * TAPE_LINES);
    // Brightness noise forms short horizontal streaks.
    let streaks = wave(point.x * 170.0, line * 1.7 + frame * 5.0 % 613.0)
        + 0.5 * wave(point.x * 60.0, line * 2.3 + frame * 3.0 % 701.0) - 0.75;
    // Color noise forms larger blotches over a few lines, most visible on bright areas.
    let patch_line = floor(line / 3.0) + floor(frame / 2.0) * 7.0 % 509.0;
    let blotch = vec2<f32>(wave(point.x * 9.0, patch_line), wave(point.x * 9.0, patch_line + 400.0))
        - 0.5;
    var noise = vec3<f32>(streaks * (0.02 + 0.12 * luminance + loss * 0.22));
    noise += paint(vec3<f32>(blotch.x, -0.4 * (blotch.x + blotch.y), blotch.y))
        * (0.012 + 0.16 * luminance);
    // Worn tape has a few dropouts everywhere and many of them where the signal is lost.
    let white = dropout(point, 0.0006 + loss * loss * 0.9, frame);
    return (noise + vec3<f32>(0.006 + white * 0.75)) * level;
}

/// Light in full color, or its brightness in a monochrome preset.
fn paint(color: vec3<f32>) -> vec3<f32> {
    return mix(vec3<f32>(luma(color)), color, crt.background.w);
}

/// The light behind the text. Alpha tells how white the light is, whatever the phosphor color.
fn scenery(uv: vec2<f32>, size: vec2<f32>, frame: f32) -> vec4<f32> {
    let time = frame / FRAMES_PER_SECOND;
    var light = vec4<f32>(0.0);
    if crt.scenery.y > 0.0 {
        let scale = max(1.0, round(size.y / 720.0));
        light += (digital_rain(uv * size, size, scale, time, 0.0)
            + digital_rain(uv * size, size, max(1.0, scale * 0.6), time * 0.6, 200.0) * 0.3)
            * lift(crt.scenery.y);
    }
    if crt.scenery.z > 0.0 {
        light += vec4<f32>(light_grid(uv, size, time) * lift(crt.scenery.z), 0.0);
    }
    return light;
}

/// Size of one character in `rain_glyphs`.
const GLYPH: vec2<f32> = vec2<f32>(8.0, 16.0);

fn rain_glyph(index: f32, inside: vec2<f32>, scale: f32) -> f32 {
    let sheet = vec2<f32>(textureDimensions(rain_glyphs));
    let grid = sheet / GLYPH;
    let number = floor(index * grid.x * grid.y);
    // The film shows mirrored characters.
    let texel = vec2<f32>(1.0 - inside.x, inside.y) * GLYPH;
    // Keeps the pixels of the font sharp at every scale.
    let seam = floor(texel + 0.5);
    let sharp = seam + clamp((texel - seam) * scale, vec2<f32>(-0.5), vec2<f32>(0.5));
    let place = clamp(sharp, vec2<f32>(0.5), GLYPH - 0.5)
        + vec2<f32>(number % grid.x, floor(number / grid.x)) * GLYPH;
    return textureSampleLevel(rain_glyphs, linear_sampler, place / sheet, 0.0).r;
}

/// Columns of characters that a white head writes from top to bottom.
fn digital_rain(point: vec2<f32>, size: vec2<f32>, scale: f32, time: f32, layer: f32) -> vec4<f32> {
    let glyph = GLYPH * scale;
    let cell = floor(point / glyph) + vec2<f32>(layer, 0.0);
    let seed = hash(vec2<f32>(cell.x, 51.0));
    let rows = size.y / glyph.y;
    let span = rows * (1.15 + seed * 0.9);
    let speed = mix(5.0, 15.0, hash(vec2<f32>(cell.x, 53.0)));
    // The head moves in whole steps. The characters stay in place.
    let head = floor(time * speed + seed * 311.0);
    let behind = round(fract((head - cell.y) / span) * span);
    let length = rows * mix(0.15, 0.5, hash(vec2<f32>(cell.x, 57.0)));
    let fade = clamp(1.0 - behind / length, 0.0, 1.0);

    // Each head writes new characters. A few of them keep changing.
    let turn = floor((head - cell.y) / span);
    let restless = step(0.86, hash(cell + 13.0));
    let change = restless * floor(time * 6.0 + hash(cell) * 9.0);
    let index = hash(vec2<f32>(cell.x + turn * 17.0, cell.y + change * 5.0 % 701.0));
    let ink = rain_glyph(index, fract(point / glyph), scale);

    let first = 1.0 - step(0.5, behind);
    let level = pow(fade, 1.4) * mix(0.55, 1.0, hash(cell + 29.0));
    let green = mix(vec3<f32>(0.02, 0.45, 0.12), vec3<f32>(0.25, 1.0, 0.45), level);
    let color = mix(green, vec3<f32>(0.85, 1.0, 0.92), first);
    // A soft light around each column joins its characters.
    let haze = (1.0 - pow(abs(fract(point.x / glyph.x) * 2.0 - 1.0), 2.0)) * level * 0.035;
    let light = ink * (level * 0.65 + first * 0.9) + haze;
    return vec4<f32>(paint(color) * light, ink * first * 0.75);
}

/// A neon floor that moves towards the viewer.
fn light_grid(uv: vec2<f32>, size: vec2<f32>, time: f32) -> vec3<f32> {
    let horizon = 0.58;
    let below = uv.y - horizon;
    let color = vec3<f32>(0.08, 0.65, 1.0);
    let haze = exp(-abs(below) * 26.0) * 0.16;
    if below <= 0.0 {
        return paint(color * haze);
    }
    let depth = 0.35 / max(below, 0.002);
    let floor_point = vec2<f32>((uv.x - 0.5) * size.x / size.y * depth * 2.2, depth * 2.0 + time * 0.9);
    // The width of one screen pixel on the floor keeps far lines smooth.
    let texel = vec2<f32>(depth * 2.2, depth * depth * 2.0 / 0.35) / size.y;
    let line_distance = 0.5 - abs(fract(floor_point) - 0.5);
    let core = 1.0 - smoothstep(texel * 0.6, texel * 1.8, line_distance);
    let soft = exp(-line_distance * 14.0) * 0.18;
    let fade = clamp(1.0 - texel * 2.0, vec2<f32>(0.0), vec2<f32>(1.0));
    let lines = (core + soft) * fade;
    return paint(color * (max(lines.x, lines.y) * 0.5 * smoothstep(0.0, 0.2, below) + haze));
}

fn glass_color(p: vec2<f32>, screen_uv: vec2<f32>, pixel: vec2<f32>, frame: f32) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(image));
    let dot_size = max(1.0, round(size.y / 900.0));
    var uv = screen_uv;
    uv.x += beam_offset(uv.y, floor(pixel.y / dot_size), frame)
        * max(size.y, 480.0) / size.x;
    let glow = glow_line(uv.y, frame);
    uv.x += glow.x * 0.0015;
    let tape = tape_damage(uv.y, frame);
    uv.x += tape.x;
    let tape_point = vec2<f32>(uv.x * size.x / size.y, uv.y);
    let glitch = glitch_offset(uv, frame);
    uv.x += glitch;
    // The flash follows the text to its final place. Only the picture is scrambled.
    let heat = heat_at(uv, size);
    uv += scramble(uv * size, heat, frame) / size;

    let inside = all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0));
    var color = grade(sample_at(uv));
    if crt.signal.y > 0.0 || glitch != 0.0 {
        // The guns miss each other everywhere, and more towards the edges of the tube.
        let miss = lift(crt.signal.y) * max(size.y, 480.0) * 0.0055 + abs(glitch) * size.x * 0.25;
        let shift = (vec2<f32>(miss, 0.0) + p * dot(p, p) * miss * 0.8) / size;
        color.r = grade(sample_at(uv + shift)).r;
        color.b = grade(sample_at(uv - shift)).b;
    }
    if crt.beam.y > 0.0 {
        let trail = grade(textureSampleLevel(history, linear_sampler, uv, 0.0).rgb);
        color = max(color, trail * mix(0.35, 0.9, crt.beam.y));
    }
    if crt.text.z > 0.0 {
        color += ghost_image(uv, size);
    }
    if crt.scenery.x > 0.0 {
        color = mix(color, tape_picture(uv, size), min(lift(crt.scenery.x) * 1.2, 1.0));
    }
    if !inside {
        // Dark backgrounds continue in the margin, bright content does not smear into it.
        color = grade(min(sample_at(uv), vec3<f32>(0.012)));
    }
    let luminance = clamp(luma(color), 0.0, 1.0);

    if crt.signal.w > 0.0 {
        // Lines follow the curved glass. Bright content is wider than the gap between lines.
        let pitch = max(3.0, round(size.y / 480.0));
        let gap = 0.5 - 0.5 * cos(uv.y * size.y / pitch * TAU);
        let depth = crt.signal.w * (1.0 - 0.45 * luminance);
        color *= (1.0 - gap * depth) * (1.0 + 0.35 * depth);
    }
    if crt.beam.x > 0.0 {
        // A dark terminal background does not glow. Large bright areas saturate, so that dark
        // text on them stays readable. The glow ends in the margin around the text.
        let beyond = max(max(-uv.x, uv.x - 1.0), max(-uv.y, uv.y - 1.0));
        let light = grade(max(halo_at(uv) - 0.012, vec3<f32>(0.0))) * crt.beam.x * 2.8;
        color += light / (1.0 + 2.5 * light) * (1.0 - smoothstep(0.0, 0.02, beyond));
        // The core of a hard-driven phosphor turns white.
        color += vec3<f32>(max(luminance - 0.55, 0.0) * crt.beam.x * 0.5);
    }

    var white = 0.0;
    if any(crt.scenery.yz > vec2<f32>(0.0)) {
        // The scenery stays behind the text and dims around it.
        let cover = clamp(luminance * 4.0 + luma(halo_at(uv)) * 5.0, 0.0, 1.0);
        let light = scenery(screen_uv, size, frame) * (1.0 - 0.85 * cover);
        color += light.rgb;
        white = light.a;
    }
    let flash = heat * crt.text.x;
    color += color * flash * 1.6 + luminance * flash * 0.5;
    if crt.scenery.x > 0.0 {
        color = max(color + tape_noise(tape_point, luminance, tape.y, frame), vec3<f32>(0.0));
    }

    let power = flicker(uv.y, frame);
    color = color * (1.0 + glow.y * 1.1 + glow.x * 1.5) + glow.y * 0.045 + glow.x * 0.16 + power.y;
    if crt.beam.z > 0.0 {
        // Analog grain is wider than tall. Some lines carry more of it.
        let grain_size = vec2<f32>(dot_size + 1.0, dot_size);
        let cell = floor(pixel / grain_size);
        let seed = vec2<f32>(frame * 13.0 % 977.0, frame * 7.0 % 991.0);
        let grain = hash(cell + seed);
        let line = hash(vec2<f32>(cell.y, frame + 31.0));
        let snow = grain * grain * (0.6 + 0.8 * line * line);
        let level = lift(crt.beam.z);
        color = color * (1.0 + (grain - 0.5) * level * 0.7) + snow * level * 0.075;
    }

    // New text and the brightest scenery are hotter than their phosphor color.
    let tint = mix(crt.phosphor.rgb, vec3<f32>(1.0), max(max(crt.bezel.w * 0.5, flash * 0.7), white));
    color = color * tint * power.x + crt.background.rgb * (1.0 - luminance);
    // The picture gets darker where the glass turns away from the viewer.
    return color * (1.0 - (0.05 + crt.geometry.z * 0.6) * dot(p, p));
}

/// Room light on the glass: a soft window reflection and a faint overall haze.
fn room_light(p: vec2<f32>) -> vec3<f32> {
    let pane = p - vec2<f32>(-0.45, -0.7);
    let sheen = exp(-dot(pane * vec2<f32>(1.0, 1.5), pane * vec2<f32>(1.0, 1.5)) * 1.6);
    return vec3<f32>(0.85, 0.95, 1.0) * crt.screen.z * (0.006 + 0.035 * sheen);
}

@fragment
fn fragment(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(image));
    let p = pixel.xy / size * 2.0 - 1.0;
    let curved = p * (crt.geometry.xy + crt.geometry.z * dot(p, p));
    let uv = (curved + 1.0) * 0.5;
    let frame = crt.geometry.w;
    if frame < 0.0 {
        return static_crt(uv, pixel.y);
    }

    // Distances use half the short side as unit, so that the frame has one width on all sides.
    let aspect = size / min(size.x, size.y);
    let radius = crt.glass.y;
    let corner = abs(curved) * aspect - (aspect + crt.glass.x - radius);
    let outside = max(corner, vec2<f32>(0.0));
    let distance = length(outside) + min(max(corner.x, corner.y), 0.0) - radius;
    let antialias = 1.5 / min(size.x, size.y);
    let glass = 1.0 - smoothstep(-antialias, antialias, distance);

    var color = vec3<f32>(0.0);
    if glass > 0.0 {
        color = max(glass_color(p, uv, pixel.xy, frame), vec3<f32>(0.0)) + room_light(p);
        // The frame stands in front of the glass and shades its edge.
        let shade = max(crt.glass.z, 0.02) * 0.9;
        color *= mix(0.35, 1.0, smoothstep(0.0, shade, -distance + antialias));
    }
    if glass < 1.0 {
        color = mix(frame_color(p, curved, aspect, pixel.xy, outside, corner, distance), color, glass);
    }
    return vec4<f32>(color, 1.0);
}

/// Moulded plastic: a bevel that falls to the glass, a flat face and a rounded outer edge.
fn frame_color(
    p: vec2<f32>, curved: vec2<f32>, aspect: vec2<f32>, pixel: vec2<f32>,
    outside: vec2<f32>, corner: vec2<f32>, distance: f32,
) -> vec3<f32> {
    let width = crt.glass.z;
    if width == 0.0 {
        return vec3<f32>(0.0);
    }
    var outward = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), corner.x > corner.y);
    if any(outside > vec2<f32>(0.0)) {
        outward = outside / max(length(outside), 0.00001);
    }
    let side = select(vec2<f32>(-1.0), vec2<f32>(1.0), p >= vec2<f32>(0.0));
    outward *= side;

    let bevel = width * 0.6;
    let border = (1.0 - abs(p)) * aspect;
    let slope = 1.0 - smoothstep(bevel * 0.75, bevel, distance);
    let edge = 1.0 - smoothstep(0.0, width * 0.22, min(border.x, border.y));
    let edge_normal = select(vec2<f32>(0.0, side.y), vec2<f32>(side.x, 0.0), border.x < border.y);
    let normal = normalize(vec3<f32>(edge_normal * edge * 1.2 - outward * (slope * 1.3 + 0.15), 1.0));

    let light = normalize(vec3<f32>(-0.3, -0.75, 0.75));
    // The lamp stands above the monitor, so the lower part of the case gets less light.
    let lamp = 1.15 - 0.35 * p.y - 0.12 * p.x;
    let diffuse = (0.2 + 1.1 * max(dot(normal, light), 0.0)) * lamp;
    let grain = 0.94 + 0.12 * hash(floor(pixel));
    // Light does not reach the seam between the frame and the glass.
    let seam = smoothstep(0.0, bevel * 0.35, distance);
    let base = 0.045 + 0.3 * crt.screen.z;
    var color = crt.bezel.rgb * base * diffuse * grain * mix(0.25, 1.0, seam);

    let shine = crt.signal.z;
    if shine > 0.0 {
        let gleam = pow(max(dot(normal, normalize(light + vec3<f32>(0.0, 0.0, 1.0))), 0.0), 40.0);
        color += vec3<f32>(gleam * shine * (0.03 + 0.12 * crt.screen.z));
        // The bevel mirrors the picture that is as far inside the glass edge.
        let mirrored = (curved - outward * (distance * 2.2 + crt.glass.x) / aspect + 1.0) * 0.5;
        let along = vec2<f32>(-outward.y, outward.x) * 0.03 / aspect;
        let picture = 0.4 * halo_at(mirrored) + 0.3 * halo_at(mirrored + along)
            + 0.3 * halo_at(mirrored - along);
        let frame = crt.geometry.w;
        let glow = glow_line(clamp(mirrored.y, 0.0, 1.0), frame);
        let power = flicker(clamp(mirrored.y, 0.0, 1.0), frame);
        let emitted = (grade(picture) * 1.6 + glow.y * 0.1 + glow.x * 0.12 + power.y)
            * crt.phosphor.rgb * power.x + crt.background.rgb;
        let falloff = mix(0.12, 1.0, slope) * exp(-distance / width * 1.5);
        color += emitted * shine * falloff * mix(0.5, 1.0, seam);
    }
    // Small frames fade in, so that a size of 1 does not draw a full bezel in the corners.
    return color * smoothstep(0.0, 0.06, width);
}
