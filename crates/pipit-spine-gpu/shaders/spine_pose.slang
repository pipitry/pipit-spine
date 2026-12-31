// Spine 4.3 inheritance: Copyright (c) 2013-2025, Esoteric Software LLC.
// Spine Runtimes License Agreement: see LICENSE and UPSTREAM.md.
// SDL GPU: three read-only storage buffers in set 0, one writable in set 1.
[[vk::binding(0, 0)]] StructuredBuffer<float4> instances : register(t0, space0);
[[vk::binding(1, 0)]] StructuredBuffer<float4> bones : register(t1, space0);
[[vk::binding(2, 0)]] StructuredBuffer<uint> skeleton : register(t2, space0);
[[vk::binding(0, 1)]] RWStructuredBuffer<float4> poses : register(u0, space1);

static const uint ROOT = 0xffff;
struct Local { float4 pos; float4 scale; }
struct World { float4 m; float2 xy; }

// In degrees. Blend about the first track's current pose along (-180, 180].
float delta(float a, float b) {
    float d = a - b;
    d -= 360 * floor(d / 360);
    return d > 180 ? d - 360 : d;
}
// v2: one (sample A, sample B, fraction, weight) per track. Interpolate
// unwrapped angles in time before reducing any angle modulo 360.
Local track_pose(uint bone, uint count, float4 key) {
    uint a = (uint(key.x) * count + bone) * 2;
    uint b = (uint(key.y) * count + bone) * 2;
    Local l = { bones[a] + (bones[b] - bones[a]) * key.z,
                bones[a + 1] + (bones[b + 1] - bones[a + 1]) * key.z };
    return l;
}
Local blend(uint bone, uint count, float4 header) {
    uint start = uint(header.x);
    float4 initial = instances[start];
    Local first = track_pose(bone, count, initial);
    Local l = first;
    l.pos.xy *= initial.w;
    l.scale.xy *= initial.w;
    for (uint i = 1; i < uint(header.y); ++i) {
        float4 key = instances[start + i];
        Local t = track_pose(bone, count, key);
        l.pos += float4(t.pos.xy, delta(t.pos.z, first.pos.z), delta(t.pos.w, first.pos.w)) * key.w;
        l.scale += float4(t.scale.xy, delta(t.scale.z, first.scale.z), 0) * key.w;
    }
    return l;
}
float4 axes(Local l, float rotation) {
    float2 angle = radians(float2(l.pos.w, 90 + l.scale.z) + rotation);
    return float4(cos(angle) * l.scale.xy, sin(angle) * l.scale.xy);
}
float2 apply(float4 m, float2 v) { return float2(dot(m.xy, v), dot(m.zw, v)); }
World combine(Local l, uint info, World parent) {
    World w = { axes(l, l.pos.z), l.pos.xy };
    if ((info & ROOT) == ROOT) return w;
    float4 p = parent.m;
    w.xy = apply(p, w.xy) + parent.xy;
    uint mode = (info >> 16) & 255;
    if (mode == 1) return w; // translation only
    float det = p.x * p.w - p.y * p.z;
    if (mode == 3 || mode == 4) { // no scale, optionally keep reflection
        float r = radians(l.pos.z);
        float2 axis = float2(cos(r), sin(r));
        float2 rotated = apply(p, axis);
        float sq = dot(rotated, rotated);
        float2 x = sq > 1e-12 ? rotated / sqrt(sq) : axis;
        float2 y = float2(-x.y, x.x) * ((mode == 3 && det < 0) ? -1 : 1);
        p = float4(x.x, y.x, x.y, y.y);
        w.m = axes(l, 0);
    } else if (mode == 2) { // no rotation or reflection
        float s = dot(p.xz, p.xz);
        float r;
        if (s > 1e-10) {
            p.yw = float2(-p.z, p.x) * (abs(det) / s);
            r = l.pos.z - degrees(atan2(p.z, p.x));
        } else {
            p.xz = 0;
            r = l.pos.z - 90 + degrees(atan2(p.w, p.y));
            p.y = -p.y;
        }
        w.m = axes(l, r);
    }
    w.m = float4(p.x * w.m.xy + p.y * w.m.zw, p.z * w.m.xy + p.w * w.m.zw);
    return w;
}
void store_pose(uint i, World w) {
    poses[2 * i] = w.m;
    poses[2 * i + 1] = float4(w.xy, 0, 0);
}
float4 directory(float4 batch, uint i) { return instances[uint(instances[uint(batch.z) + i].x)]; }

void solve_chain(uint index, float4 batch) {
    uint count = uint(batch.y);
    if (count == 0 || index >= uint(batch.x) * count) return;
    float4 header = directory(batch, index / count);
    uint chain[16]; // validated bake depth limit
    uint n = 0, b = index % count;
    while (n < 16) {
        // ROOT is a sentinel in the parent field, not a forbidden bone ID.
        chain[n++] = b;
        uint parent = skeleton[b] & ROOT;
        if (parent == ROOT) break;
        if (parent >= count || n == 16) return;
        b = parent;
    }
    // Keep loop-carried values scalar/vector: SPIRV-Cross emits an invalid
    // HLSL aggregate assignment for a struct-valued loop phi.
    float4 m = 0;
    float2 xy = 0;
    while (n > 0) {
        b = chain[--n];
        World parent = {m, xy};
        World w = combine(blend(b, count, header), skeleton[b], parent);
        m = w.m;
        xy = w.xy;
    }
    World result = {m, xy};
    store_pose(index, result);
}

[shader("compute")]
[numthreads(64, 1, 1)]
void chain_pose_v2(uint3 id : SV_DispatchThreadID) {
    solve_chain(id.x, instances[0]);
}

groupshared World matrices[64];
groupshared uint ready[64];
[shader("compute")]
[numthreads(64, 1, 1)]
void pose_v2(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    float4 batch = instances[0];
    uint count = uint(batch.y);
    // These exits are uniform for the entire workgroup. Oversize rigs use
    // the same ceil(total_bones / 64) dispatch geometry as chain_pose_v2.
    if (count == 0) return;
    if (count > 64 || batch.w == 0) {
        solve_chain(group.x * 64 + lane, batch);
        return;
    }
    uint per_group = 64 / count, slot = lane / count, b = lane % count;
    uint i = group.x * per_group + slot;
    bool valid = slot < per_group && i < uint(batch.x);
    Local l = {};
    uint info = 0;
    if (valid) {
        l = blend(b, count, directory(batch, i));
        info = skeleton[b];
    }
    World w = {};
    // Only read a parent produced at an earlier barrier. Invalid branches
    // propagate an invalid result without skipping sync or writing output.
    bool solved = false;
    for (uint level = 0; level < uint(batch.w); ++level) {
        if (valid && (info >> 24) == level) {
            uint parent = info & ROOT;
            World p = {};
            solved = parent == ROOT;
            if (parent < count && (skeleton[min(parent, count - 1)] >> 24) < level) {
                uint source = slot * count + parent;
                solved = ready[source] != 0;
                if (solved) p = matrices[source];
            }
            ready[lane] = solved ? 1 : 0;
            if (solved) {
                w = combine(l, info, p);
                matrices[lane] = w;
            }
        }
        GroupMemoryBarrierWithGroupSync();
    }
    if (solved) store_pose(i * count + b, w);
}
