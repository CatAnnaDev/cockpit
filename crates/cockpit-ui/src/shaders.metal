#include <metal_stdlib>
using namespace metal;

struct Vertex {
    packed_float2 position;
    packed_float2 uv;
    packed_float2 half_size;
    float radius;
    uint color;
};

struct Fragment {
    float4 position [[position]];
    float2 uv;
    float4 color;
    float2 half_size [[flat]];
    float radius [[flat]];
};

vertex Fragment vertex_main(uint id [[vertex_id]],
                            const device Vertex *vertices [[buffer(0)]],
                            constant float2 &viewport [[buffer(1)]]) {
    Vertex v = vertices[id];
    float2 ndc = float2(v.position) / viewport * 2.0 - 1.0;
    Fragment out;
    out.position = float4(ndc.x, -ndc.y, 0.0, 1.0);
    out.uv = v.uv;
    out.color = unpack_unorm4x8_to_float(v.color);
    out.half_size = v.half_size;
    out.radius = v.radius;
    return out;
}

fragment float4 fragment_main(Fragment in [[stage_in]], texture2d<float> atlas [[texture(0)]],
                              texture2d<float> artwork [[texture(1)]]) {
    constexpr sampler linear_sampler(filter::linear);
    float3 picture = artwork.sample(linear_sampler, in.uv).rgb;
    float glyph = atlas.sample(linear_sampler, in.uv).r;
    if (in.radius < -1.5) {
        return float4(picture, 1.0);
    }
    float2 corner = abs(in.uv) - in.half_size + in.radius;
    float distance = length(max(corner, 0.0)) + min(max(corner.x, corner.y), 0.0) - in.radius;
    float shape = saturate(0.5 - distance / max(fwidth(distance), 1e-4));
    float coverage = in.radius < 0.0 ? glyph : (in.half_size.x > 0.0 ? shape : 1.0);
    return float4(in.color.rgb, 1.0) * in.color.a * coverage;
}
