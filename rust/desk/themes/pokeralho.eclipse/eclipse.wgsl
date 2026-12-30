// The wallpaper of the Eclipse theme: the mark of DarkHub as a clock. The bead goes round once every 12 hours, the ring
// is thinnest where the bead is, and each line of the iris around it answers to its own part of the sound: the low notes
// at the bottom, the high ones at the top, the same on both sides. In silence the lines only breathe.
// What moves stays inside `reach` of the theme: the rest of the screen is drawn once.
// Everything that moves repeats after `period` seconds, so the same file can be drawn live or baked into a video.
struct Desk {
    size: vec2f,    // pixels of this monitor
    center: vec2f,  // 0..1, where the theme puts the eclipse on this monitor
    time: f32,      // seconds, 0..period
    period: f32,
    hour: f32,      // 0..12, with minutes
    woke: f32,      // 0 asleep, 1 awake
    bass: f32,      // 0..1, already smoothed
    treble: f32,
    radius: f32,    // of the dark disc, in parts of the smaller side
    dither: f32,    // 1 on 8 bit screens, 0 when baking in 10 bits
    ground: vec4f,  // colours of the theme, linear
    corona: vec4f,
    iris: vec4f,
    bands: array<vec4f, 12>, // 48 parts of the sound, 0..1, from low to high
}
@group(0) @binding(0) var<uniform> desk: Desk;

const TAU = 6.2831853;
const NEEDLES = 250.0;

fn hash(n: f32) -> f32 {
    return fract(sin(n * 127.1) * 43758.5453);
}

fn band(n: f32) -> f32 {
    let i = u32(clamp(n, 0.0, 47.0));
    return desk.bands[i / 4u][i % 4u];
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    // one triangle that covers the screen
    return vec4f(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let side = min(desk.size.x, desk.size.y);
    let px = 1.0 / side;
    let p = (at.xy - desk.center * desk.size) / side;
    let r = length(p);
    let angle = atan2(p.x, -p.y);              // 0 at the top, clockwise
    let bead_at = TAU * desk.hour / 12.0;
    let turn = TAU * desk.time / desk.period;
    let big = desk.radius * (1.0 + 0.012 * desk.bass);
    // half awake it already has its colour; from there on it only gets stronger
    let ink = mix(desk.corona.rgb, desk.iris.rgb, min(desk.woke * 2.0, 1.0));

    // a warm light behind the disc, lost before the edges of the screen
    var c = desk.ground.rgb + ink * 0.032 * exp(-max(r - desk.radius, 0.0) * 5.5);

    // needles of the iris: each one with its own length, its own moment and its own note
    let slot = (angle / TAU + 0.5) * NEEDLES;
    let id = floor(slot);
    let h = hash(id);
    let awake = clamp(desk.woke * 2.0 - 1.0, 0.0, 1.0);
    let note = (1.0 - abs((id + 0.5) / NEEDLES * 2.0 - 1.0)) * 47.0;
    let loud = mix(band(floor(note)), band(floor(note) + 1.0), fract(note));
    let calm = (0.028 + 0.139 * h * h) * (1.0 + 0.10 * sin(turn * (1.0 + floor(h * 3.0)) + h * TAU));
    let long = calm * (1.0 - 0.72 * awake) + 0.185 * pow(loud, 1.4) * (0.62 + 0.38 * h);
    let start = big * 1.16;
    let along = clamp((r - start) / long, 0.0, 1.0);
    let across = abs(fract(slot) - 0.5) / NEEDLES * TAU * r;
    let needle = (1.0 - smoothstep(0.35 * px, 1.35 * px, across - 0.0007 * (1.0 - along))) * step(start, r) * (1.0 - along);
    let round = 0.45 + 0.55 * pow(0.5 + 0.5 * cos(angle - turn), 2.0);
    c += ink * needle * mix(round, 1.0, awake * 0.6) * (0.31 + 0.10 * awake + 0.75 * loud * loud);

    // the disc hides what is behind it
    c = mix(c, desk.ground.rgb * 0.55, 1.0 - smoothstep(big * 1.10 - px, big * 1.10 + px, r));

    // the ring: thick on the other side of the bead, a hair where the bead is
    let thick = mix(0.0012, 0.0095, 0.5 - 0.5 * cos(angle - bead_at));
    let ring = 1.0 - smoothstep(thick - px, thick + px, abs(r - big));
    c = mix(c, desk.corona.rgb, ring);

    let bead = distance(p, big * vec2f(sin(bead_at), -cos(bead_at)));
    c = mix(c, desk.ground.rgb * 0.55, 1.0 - smoothstep(0.0135 - px, 0.0135 + px, bead));
    c = mix(c, ink, 1.0 - smoothstep(0.0085 - px, 0.0085 + px, bead));

    // linear to sRGB, then half a step of noise: a nearly black gradient shows bands without it
    let s = select(1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
    let noise = hash(dot(floor(at.xy), vec2f(0.1031, 0.1130)) + 7.0) - 0.5;
    return vec4f(s + noise * desk.dither / 255.0, 1.0);
}
