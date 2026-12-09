// The field of dots from ryanlatimer.dev: solid along the top, thinning out to nothing, and
// brighter near the pointer. Params: page, dot and lit colours, then the pointer.

const PITCH: f32 = 7.0;
const RADIUS: f32 = 1.1;
const REACH: f32 = 110.0;

fn chance(c: vec2<i32>) -> f32 {
    var h = bitcast<u32>(c.x * 374761393 + c.y * 668265263) ^ 0x5bd1e995u;
    h = (h ^ (h >> 13u)) * 1274126177u;
    return f32((h ^ (h >> 16u)) >> 8u) / 16777215.0;
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let p = in.uv * u_rune.size;
    let cell = floor(p / PITCH);
    let middle = (cell + 0.5) * PITCH;
    let shown = pow(max(1.0 - (cell.y * PITCH) / u_rune.size.y, 0.0), 2.4);
    let edge = 0.5 / max(u_rune.scale, 1.0);
    var ink = 1.0 - smoothstep(RADIUS - edge, RADIUS + edge, distance(p, middle));
    if (chance(vec2<i32>(cell)) > shown) {
        ink = 0.0;
    }
    let near = max(1.0 - distance(middle, u_rune.params[3].xy) / REACH, 0.0);
    let dot = mix(u_rune.params[1], u_rune.params[2], near * near * 0.55);
    // They come up out of nothing under the bar, so there's no edge there.
    let lit = mix(u_rune.params[0], dot, ink * smoothstep(0.0, 56.0, middle.y));
    return rune_from_srgb(vec4<f32>(rune_linear_to_srgb(lit.rgb), 1.0));
}
