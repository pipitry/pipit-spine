// Instrument the real region vertex function. Each actor draws one pixel.
// Select corner and axis from two unused matrix lanes, export one float as
// four exact UNORM bytes without interpolation, quantization or CPU skinning.
#define spine_vertex_v3 skin
#define spine shade
#include "../../shaders/spine.slang"
#undef spine_vertex_v3
#undef spine
struct Probe {
    float4 position : SV_Position;
    nointerpolation uint value : TEXCOORD0;
    float4 color : TEXCOORD1;
};
[shader("vertex")]
Probe spine_vertex_v3(Input v) {
    uint corner = uint(v.pos.y), axis = uint(v.b.w);
    float2 panel = v.d.xy + v.a.xy * float2(corner >= 2 ? 1 : -1, corner == 1 || corner == 2 ? 1 : -1);
    v.pos.y = v.a.w;
    v.a = float4(1,0,0,0); v.b = float4(0,1,0,0); v.d = float4(0,0,0,1);
    Spine result = skin(v);
    Probe o = {float4(panel,0,1), asuint(result.position[axis]), result.color};
    return o;
}
[shader("fragment")]
float4 spine(Probe p) : SV_Target {
    if (atlas.Sample(float2(0.5)).a * p.color.a == 0) discard;
    return float4((p.value >> uint4(0,8,16,24)) & 255) / 255.0;
}
