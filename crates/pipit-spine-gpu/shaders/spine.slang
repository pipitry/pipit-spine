float3 linear_to_srgb(float3 x) {
    return select(x <= 0.0031308, x * 12.92, 1.055 * pow(max(x, 0), 1.0 / 2.4) - 0.055);
}
float3 srgb_to_linear(float3 x) {
    return select(x <= 0.04045, x / 12.92, pow(max((x + 0.055) / 1.055, 0), 2.4));
}

// Matches the 36-byte mesh and 160-byte instance streams in gpu.rs.
struct Input {
    float3 pos : TEXCOORD0;
    float4 tint : TEXCOORD1;
    float2 tex : TEXCOORD2;
    float4 a : TEXCOORD3;
    float4 b : TEXCOORD4;
    float4 c : TEXCOORD5;
    float4 d : TEXCOORD6;
    float4 color : TEXCOORD7;
    float4 uv : TEXCOORD8;
    float2 size : TEXCOORD9;
    uint tag : TEXCOORD10;
    uint gamma : TEXCOORD11;
    float4 radius : TEXCOORD12;
    float4 extra : TEXCOORD13;
    float4 style : TEXCOORD14;
}
float4 transform(Input v, float3 p) { return v.a * p.x + v.b * p.y + v.c * p.z + v.d; }


[[vk::binding(0, 1)]] cbuffer Rig : register(b0, space1) {
    uint bone_count, slot_count, levels, white_slots;
}
[[vk::binding(0, 0)]] StructuredBuffer<float4> poses : register(t0, space0);
[[vk::binding(1, 0)]] StructuredBuffer<float4> attachments : register(t1, space0);
[[vk::binding(2, 0)]] StructuredBuffer<float4> slot_colors : register(t2, space0);
[[vk::binding(3, 0)]] StructuredBuffer<float4> instances : register(t3, space0);
[[vk::binding(0, 2)]] Sampler2D<float4> atlas : register(t0, space2);
struct Spine {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float4 color : TEXCOORD1;
    float4 flash : TEXCOORD2;
    float4 dark : TEXCOORD3;
    nointerpolation uint gamma : TEXCOORD4;
}
// Region vertex: rows in the storage buffers are float4, not compact cooked values.
[shader("vertex")]
Spine spine_vertex_v3(Input v) {
    Spine o = {};
    o.gamma = v.gamma;
    o.position = float4(0, 0, 2, 1);
    float4 header = instances[v.tag];
    float4 slot = instances[uint(abs(header.z)) + uint(v.pos.x)];
    if (slot.x == 0) return o;
    uint base = (uint(slot.x) - 1) * 6, corner = uint(v.pos.y);
    uint bone = uint(attachments[base + 5].x);
    if (bone >= bone_count || corner >= 4) return o;
    float4 offsets = attachments[base + corner / 2];
    float4 uvs = attachments[base + 2 + corner / 2];
    float2 p = corner % 2 == 1 ? offsets.zw : offsets.xy;
    o.uv = corner % 2 == 1 ? uvs.zw : uvs.xy;
    uint idx = (uint(header.w) * bone_count + bone) * 2;
    float4 m = poses[idx];
    float2 xy = float2(dot(m.xy, p), dot(m.zw, p)) + poses[idx + 1].xy;
    float4 color = 0;
    if (white_slots != 0) color = 1;
    else for (uint i = 0; i < uint(header.y); ++i) {
        float4 key = instances[uint(header.x) + i];
        uint a = (uint(key.x) * slot_count + uint(slot.y)) * 2;
        uint b = (uint(key.y) * slot_count + uint(slot.y)) * 2;
        color += lerp(slot_colors[a], slot_colors[b], key.z) * key.w;
        o.dark += lerp(slot_colors[a + 1], slot_colors[b + 1], key.z) * key.w;
    }
    float4 tint = 1;
    if (header.z < 0) {
        tint = instances[v.tag + 1];
        if (slot.w > 0) tint.rgb = 1;
        o.flash = instances[v.tag + 2 + uint(slot.z)];
    }
    if (o.dark.a > 0) tint.rgb = linear_to_srgb(tint.rgb);
    tint *= attachments[base + 4];
    o.color = color * tint;
    o.dark.rgb *= tint.rgb;
    o.position = transform(v, float3(xy, 0));
    return o;
}
[shader("fragment")]
float4 spine(Spine i) : SV_Target {
    float4 texel = atlas.Sample(i.uv);
    float4 c = texel * i.color;
    if (c.a < 0.001) discard;
    if (i.dark.a > 0) c.rgb = srgb_to_linear(lerp(i.dark.rgb, i.color.rgb, linear_to_srgb(texel.rgb)));
    if (i.gamma != 0) c.rgb = linear_to_srgb(c.rgb);
    if (i.flash.a == 0) return c;
    float3 flash = i.gamma != 0 ? linear_to_srgb(i.flash.rgb) : i.flash.rgb;
    float3 overlay = select(c.rgb >= 0.5, 1 - 2 * (1 - c.rgb) * (1 - flash), 2 * c.rgb * flash);
    return float4(lerp(c.rgb, overlay, i.flash.a), c.a);
}
