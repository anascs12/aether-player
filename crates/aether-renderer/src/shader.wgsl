// Video presentation shader (common part). The texture bindings and the
// sample_* functions are prepended per variant by `lib.rs`:
//  - float: 8-bit planes (R8/RG8/RGBA8 unorm), hardware bilinear filtering;
//  - uint:  10/16-bit planes (R16/RG16 uint), manual bilinear filtering, so
//           no optional GPU feature (16-bit unorm) is required.

struct Uniforms {
    // Rows of the 3×4 YUV→RGB matrix acting on (Y', Cb', Cr', 1); range
    // expansion and offsets are folded in.
    m0: vec4<f32>,
    m1: vec4<f32>,
    m2: vec4<f32>,
    // Output (u, v) → texture coordinate rows (rotation, flips, crop).
    uv0: vec4<f32>,
    uv1: vec4<f32>,
    // brightness, contrast, saturation, 1/gamma
    adj: vec4<f32>,
    // hue cos, hue sin, integer sample scale, adjustments enabled (0/1)
    adj2: vec4<f32>,
    // layout (0 planar YUV, 1 semi-planar YUV, 2 RGBA), transfer (0 SDR, 1 PQ,
    // 2 HLG), BT.2020 primaries (0/1), sRGB render target (0/1)
    modes: vec4<u32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VOut {
    var p = array<vec2<f32>, 4>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0));
    let xy = p[i];
    var o: VOut;
    o.pos = vec4(xy, 0.0, 1.0);
    o.uv = vec2((xy.x + 1.0) * 0.5, (1.0 - xy.y) * 0.5);
    return o;
}

// SMPTE ST 2084 EOTF: non-linear signal → linear light relative to 10000 cd/m².
fn pq_eotf(e: vec3<f32>) -> vec3<f32> {
    let m1 = 0.1593017578125;
    let m2 = 78.84375;
    let c1 = 0.8359375;
    let c2 = 18.8515625;
    let c3 = 18.6875;
    let p = pow(max(e, vec3(0.0)), vec3(1.0 / m2));
    return pow(max(p - c1, vec3(0.0)) / (c2 - c3 * p), vec3(1.0 / m1));
}

// ARIB STD-B67 (HLG) inverse OETF: signal → normalised scene light.
fn hlg_inv_oetf(e: vec3<f32>) -> vec3<f32> {
    let a = 0.17883277;
    let b = 0.28466892;
    let c = 0.55991073;
    let low = e * e / 3.0;
    let high = (exp((e - c) / a) + b) / 12.0;
    return select(high, low, e <= vec3(0.5));
}

// Minimal HDR → SDR path: linearise, convert BT.2020 → BT.709 primaries,
// compress highlights (extended Reinhard on the max channel, reference
// white 203 cd/m², peak 1000 cd/m²), re-encode with a 2.2 gamma.
fn to_sdr(rgb: vec3<f32>) -> vec3<f32> {
    var lin: vec3<f32>;
    if (u.modes.y == 1u) {
        lin = pq_eotf(rgb) * (10000.0 / 203.0);
    } else {
        let scene = hlg_inv_oetf(rgb);
        let y = dot(scene, vec3(0.2627, 0.6780, 0.0593));
        lin = scene * pow(max(y, 1e-6), 0.2) * (1000.0 / 203.0);
    }
    if (u.modes.z == 1u) {
        let to709 = mat3x3<f32>(
            vec3(1.6605, -0.1246, -0.0182),
            vec3(-0.5876, 1.1329, -0.1006),
            vec3(-0.0728, -0.0083, 1.1187),
        );
        lin = to709 * lin;
    }
    let peak = 1000.0 / 203.0;
    let m = max(max(lin.r, lin.g), lin.b);
    if (m > 0.0) {
        let mapped = m * (1.0 + m / (peak * peak)) / (1.0 + m);
        lin = lin * (mapped / m);
    }
    return pow(clamp(lin, vec3(0.0), vec3(1.0)), vec3(1.0 / 2.2));
}

fn adjust(c0: vec3<f32>) -> vec3<f32> {
    var c = (c0 - 0.5) * u.adj.y + 0.5 + u.adj.x;
    let l = dot(c, vec3(0.2126, 0.7152, 0.0722));
    c = mix(vec3(l), c, u.adj.z);
    // Hue rotation about the grey axis (Rodrigues' formula).
    let k = vec3(0.57735027);
    let cs = u.adj2.x;
    let sn = u.adj2.y;
    c = c * cs + cross(k, c) * sn + k * dot(k, c) * (1.0 - cs);
    return pow(max(c, vec3(0.0)), vec3(u.adj.w));
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3(2.4));
    return select(hi, lo, c <= vec3(0.04045));
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4<f32> {
    let p = vec3(in.uv, 1.0);
    let tc = vec2(dot(u.uv0.xyz, p), dot(u.uv1.xyz, p));
    var rgb: vec3<f32>;
    if (u.modes.x == 2u) {
        rgb = sample_rgba(tc);
    } else {
        var yuv = vec3(sample_y(tc), 0.0, 0.0);
        if (u.modes.x == 1u) {
            let c = sample_uv(tc);
            yuv.y = c.x;
            yuv.z = c.y;
        } else {
            yuv.y = sample_u(tc);
            yuv.z = sample_v(tc);
        }
        let v4 = vec4(yuv, 1.0);
        rgb = vec3(dot(u.m0, v4), dot(u.m1, v4), dot(u.m2, v4));
    }
    if (u.modes.y != 0u) {
        rgb = to_sdr(rgb);
    }
    if (u.adj2.w > 0.5) {
        rgb = adjust(rgb);
    }
    rgb = clamp(rgb, vec3(0.0), vec3(1.0));
    if (u.modes.w == 1u) {
        rgb = srgb_to_linear(rgb);
    }
    return vec4(rgb, 1.0);
}
