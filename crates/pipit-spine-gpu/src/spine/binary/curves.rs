use super::*;

pub(super) fn read_two_color(
    r: &mut Reader<'_>,
    frame_count: i32,
    alpha: bool,
) -> Result<(Curve4, Curve3)> {
    let n = frame_count.max(0) as usize;
    let mut light = Curve4 {
        frames: Vec::new(),
        values: Vec::new(),
        curve_type: vec![0; n],
        bezier: vec![[0.0; 4]; n * 4],
    };
    let mut dark = Curve3 {
        frames: Vec::new(),
        values: Vec::new(),
        curve_type: vec![0; n],
        bezier: vec![[0.0; 4]; n * 3],
    };
    for i in 0..n {
        let time = r.float()?;
        let mut rgba = [1.0; 4];
        for value in &mut rgba[..if alpha { 4 } else { 3 }] {
            *value = r.u8()? as f32 / 255.0;
        }
        let rgb = [
            r.u8()? as f32 / 255.0,
            r.u8()? as f32 / 255.0,
            r.u8()? as f32 / 255.0,
        ];
        light.frames.push(time);
        light.values.push(rgba);
        dark.frames.push(time);
        dark.values.push(rgb);
        if i > 0 {
            let kind = r.u8()?;
            light.curve_type[i - 1] = kind;
            dark.curve_type[i - 1] = kind;
            if kind == CURVE_BEZIER {
                for channel in 0..if alpha { 4 } else { 3 } {
                    light.bezier[(i - 1) * 4 + channel] =
                        [r.float()?, r.float()?, r.float()?, r.float()?];
                }
                for channel in 0..3 {
                    dark.bezier[(i - 1) * 3 + channel] =
                        [r.float()?, r.float()?, r.float()?, r.float()?];
                }
            }
        }
    }
    Ok((light, dark))
}

fn read_bezier(r: &mut Reader<'_>, scale: Option<f32>) -> Result<[f32; 4]> {
    let read_y = |r: &mut Reader<'_>| -> Result<f32> {
        let value = r.float()?;
        Ok(scale.map_or(value, |scale| value * scale))
    };
    Ok([r.float()?, read_y(r)?, r.float()?, read_y(r)?])
}

fn read_norm_u8<const N: usize>(r: &mut Reader<'_>) -> Result<[f32; N]> {
    let mut out = [0.0; N];
    for value in &mut out {
        *value = r.u8()? as f32 / 255.0;
    }
    Ok(out)
}

struct RawCurve<V> {
    frames: Vec<f32>,
    values: Vec<V>,
    curve_type: Vec<u8>,
    bezier: Vec<[f32; 4]>,
}

fn read_curve<const N: usize, V>(
    r: &mut Reader<'_>,
    frame_count: i32,
    scale: Option<f32>,
    mut read_value: impl FnMut(&mut Reader<'_>) -> Result<V>,
) -> Result<RawCurve<V>> {
    let n = frame_count.max(0) as usize;
    let mut curve = RawCurve {
        frames: Vec::with_capacity(n),
        values: Vec::with_capacity(n),
        curve_type: vec![0; n],
        bezier: vec![[0.0; 4]; n * N],
    };
    if n == 0 {
        return Ok(curve);
    }
    let mut time = r.float()?;
    let mut value = read_value(r)?;
    for i in 0..n {
        curve.frames.push(time);
        curve.values.push(value);
        if i == n - 1 {
            break;
        }
        let time2 = r.float()?;
        let value2 = read_value(r)?;
        match r.u8()? {
            CURVE_STEPPED => curve.curve_type[i] = CURVE_STEPPED,
            CURVE_BEZIER => {
                curve.curve_type[i] = CURVE_BEZIER;
                for c in 0..N {
                    curve.bezier[i * N + c] = read_bezier(r, scale)?;
                }
            }
            _ => {}
        }
        time = time2;
        value = value2;
    }
    Ok(curve)
}

pub(super) fn read_curve1(r: &mut Reader<'_>, frame_count: i32, scale: f32) -> Result<Curve1> {
    let c = read_curve::<1, _>(r, frame_count, Some(scale), |r| Ok(r.float()? * scale))?;
    Ok(Curve1 {
        frames: c.frames,
        values: c.values,
        curve_type: c.curve_type,
        bezier: c.bezier,
    })
}

pub(super) fn read_curve2(r: &mut Reader<'_>, frame_count: i32, scale: f32) -> Result<Curve2> {
    let c = read_curve::<2, _>(r, frame_count, Some(scale), |r| {
        Ok([r.float()? * scale, r.float()? * scale])
    })?;
    Ok(Curve2 {
        frames: c.frames,
        values: c.values,
        curve_type: c.curve_type,
        bezier: c.bezier,
    })
}

pub(super) fn read_curve3(r: &mut Reader<'_>, frame_count: i32) -> Result<Curve3> {
    let c = read_curve::<3, _>(r, frame_count, None, read_norm_u8::<3>)?;
    Ok(Curve3 {
        frames: c.frames,
        values: c.values,
        curve_type: c.curve_type,
        bezier: c.bezier,
    })
}

pub(super) fn read_curve4(r: &mut Reader<'_>, frame_count: i32) -> Result<Curve4> {
    let c = read_curve::<4, _>(r, frame_count, None, read_norm_u8::<4>)?;
    Ok(Curve4 {
        frames: c.frames,
        values: c.values,
        curve_type: c.curve_type,
        bezier: c.bezier,
    })
}
