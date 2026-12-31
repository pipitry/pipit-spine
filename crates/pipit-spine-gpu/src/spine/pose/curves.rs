// 官方算法移植：Copyright (c) 2013-2025, Esoteric Software LLC。
// 适用 Spine Runtimes License Agreement，完整通知与范围见 crate 的 LICENSE / UPSTREAM.md。
use crate::spine::{
    CURVE_BEZIER, CURVE_STEPPED,
    data::{Curve1, Curve2, Curve3, Curve4},
};

/// 找到 `time` 落在的关键帧区间起点。
pub(super) fn frame_index(frames: &[f32], time: f32) -> usize {
    frames
        .partition_point(|&frame| frame <= time)
        .saturating_sub(1)
}

/// 对齐 Spine 4.3 CurveTimeline::setBezier/getBezierValue 的十段折线。
/// 控制点使用绝对时间和值；不能换成解析三次曲线，否则与官方运行时的姿态不同。
pub(super) fn curve_value(
    curve_type: u8,
    c: [f32; 4],
    time: f32,
    t0: f32,
    t1: f32,
    v0: f32,
    v1: f32,
) -> f32 {
    match curve_type {
        CURVE_STEPPED => v0,
        CURVE_BEZIER => {
            if t1 <= t0 {
                return v0;
            }
            let tmp_x = (t0 - c[0] * 2.0 + c[2]) * 0.03;
            let tmp_y = (v0 - c[1] * 2.0 + c[3]) * 0.03;
            let ddd_x = ((c[0] - c[2]) * 3.0 - t0 + t1) * 0.006;
            let ddd_y = ((c[1] - c[3]) * 3.0 - v0 + v1) * 0.006;
            let mut dd_x = tmp_x * 2.0 + ddd_x;
            let mut dd_y = tmp_y * 2.0 + ddd_y;
            let mut dx = (c[0] - t0) * 0.3 + tmp_x + ddd_x * 0.16666667;
            let mut dy = (c[1] - v0) * 0.3 + tmp_y + ddd_y * 0.16666667;
            let (mut x, mut y) = (t0 + dx, v0 + dy);
            let (mut previous_x, mut previous_y) = (t0, v0);
            for _ in 0..9 {
                if time <= x {
                    return previous_y + (time - previous_x) / (x - previous_x) * (y - previous_y);
                }
                (previous_x, previous_y) = (x, y);
                dx += dd_x;
                dy += dd_y;
                dd_x += ddd_x;
                dd_y += ddd_y;
                x += dx;
                y += dy;
            }
            previous_y + (time - previous_x) / (t1 - previous_x) * (v1 - previous_y)
        }
        _ => v0 + (v1 - v0) * ((time - t0) / (t1 - t0)),
    }
}

fn sample_curve<const N: usize>(
    frames: &[f32],
    curve_type: &[u8],
    bezier: &[[f32; 4]],
    time: f32,
    empty: [f32; N],
    value: impl Fn(usize) -> [f32; N],
) -> [f32; N] {
    let n = frames.len();
    if n == 0 {
        return empty;
    }
    if time < frames[0] {
        return value(0);
    }
    if time >= frames[n - 1] {
        return value(n - 1);
    }
    let i = frame_index(frames, time);
    if i >= n - 1 {
        return value(n - 1);
    }
    let (a, b) = (value(i), value(i + 1));
    std::array::from_fn(|c| {
        curve_value(
            curve_type[i],
            bezier[i * N + c],
            time,
            frames[i],
            frames[i + 1],
            a[c],
            b[c],
        )
    })
}

pub fn curve1_value(curve: &Curve1, time: f32) -> f32 {
    sample_curve(
        &curve.frames,
        &curve.curve_type,
        &curve.bezier,
        time,
        [0.0],
        |i| [curve.values[i]],
    )[0]
}

pub fn curve2_value(curve: &Curve2, time: f32) -> (f32, f32) {
    let [x, y] = sample_curve(
        &curve.frames,
        &curve.curve_type,
        &curve.bezier,
        time,
        [0.0; 2],
        |i| curve.values[i],
    );
    (x, y)
}

pub fn curve3_value(curve: &Curve3, time: f32) -> [f32; 3] {
    sample_curve(
        &curve.frames,
        &curve.curve_type,
        &curve.bezier,
        time,
        [1.0; 3],
        |i| curve.values[i],
    )
}

pub fn curve4_value(curve: &Curve4, time: f32) -> [f32; 4] {
    sample_curve(
        &curve.frames,
        &curve.curve_type,
        &curve.bezier,
        time,
        [1.0; 4],
        |i| curve.values[i],
    )
}
