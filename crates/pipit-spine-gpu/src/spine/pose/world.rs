// 官方算法适配：Copyright (c) 2013-2025, Esoteric Software LLC。
// 适用 Spine Runtimes License Agreement，完整通知与范围见 crate 的 LICENSE / UPSTREAM.md。
use super::{BonePose, Inherit, Pose, SkeletonData};

impl Pose {
    /// 自顶向下求世界变换。
    ///
    /// Spine 二进制保证父骨骼索引小于子骨骼，因此顺序遍历即可保证父先于子。
    pub fn update_world(&mut self, data: &SkeletonData) {
        for (i, bone) in data.bones.iter().enumerate() {
            let parent = bone.parent.map(|p| self.bones[p]);
            update_bone_world(&mut self.bones[i], parent.as_ref());
        }
    }
}

/// 由局部属性与已求出的父世界变换写入其世界变换；GPU 着色器逐行移植此函数。
///
/// 骨架自身的 `scaleX/scaleY` 恒为 1、`x/y` 恒为 0，故公式里已把这些因子省略。
pub(crate) fn update_bone_world(local: &mut BonePose, parent: Option<&BonePose>) {
    let (a, b, c, d, world_x, world_y);
    let Some(parent) = parent else {
        (local.a, local.b, local.c, local.d) = local_linear(*local);
        local.world_x = local.x;
        local.world_y = local.y;
        return;
    };
    let (pa, pb, pc, pd) = (parent.a, parent.b, parent.c, parent.d);
    world_x = pa * local.x + pb * local.y + parent.world_x;
    world_y = pc * local.x + pd * local.y + parent.world_y;

    let (la, lb, lc, ld) = local_linear(*local);
    match local.inherit {
        Inherit::Normal => {
            a = pa * la + pb * lc;
            b = pa * lb + pb * ld;
            c = pc * la + pd * lc;
            d = pc * lb + pd * ld;
        }
        Inherit::OnlyTranslation => {
            a = la;
            b = lb;
            c = lc;
            d = ld;
        }
        Inherit::NoScale | Inherit::NoScaleOrReflection => {
            let r = local.rotation.to_radians();
            let (sin, cos) = r.sin_cos();
            let mut za = pa * cos + pb * sin;
            let mut zc = pc * cos + pd * sin;
            let sq = za * za + zc * zc;
            // 相反缩放跨轨混合到零时父轴会坍缩，回退到局部方向，避免整条子链变成 NaN。
            if sq > 1e-12 {
                let inv = 1.0 / sq.sqrt();
                za *= inv;
                zc *= inv;
            } else {
                (za, zc) = (cos, sin);
            }
            let mut zb = -zc;
            let mut zd = za;
            // 骨架缩放为 1，因此反射判断退化为行列式符号。
            if local.inherit == Inherit::NoScale && (pa * pd - pb * pc) < 0.0 {
                zb = -zb;
                zd = -zd;
            }
            let rx = local.shear_x.to_radians();
            let ry = (90.0 + local.shear_y).to_radians();
            let (sx, cx) = rx.sin_cos();
            let (sy, cy) = ry.sin_cos();
            let nla = cx * local.scale_x;
            let nlb = cy * local.scale_y;
            let nlc = sx * local.scale_x;
            let nld = sy * local.scale_y;
            a = za * nla + zb * nlc;
            b = za * nlb + zb * nld;
            c = zc * nla + zd * nlc;
            d = zc * nlb + zd * nld;
        }
        Inherit::NoRotationOrReflection => {
            let (mut npa, mut npb, mut npc, mut npd) = (pa, pb, pc, pd);
            let s = npa * npa + npc * npc;
            let r;
            // Spine 4.3 MathUtil::EpsilonSq = 0.00001²。
            if s > 0.00001_f32 * 0.00001 {
                let k = (npa * npd - npb * npc).abs() / s;
                npb = npc * k;
                npd = npa * k;
                r = local.rotation - npc.atan2(npa).to_degrees();
            } else {
                npa = 0.0;
                npc = 0.0;
                r = local.rotation - 90.0 + npd.atan2(npb).to_degrees();
            }
            let rx = (r + local.shear_x).to_radians();
            let ry = (r + local.shear_y + 90.0).to_radians();
            let (sx, cx) = rx.sin_cos();
            let (sy, cy) = ry.sin_cos();
            let nla = cx * local.scale_x;
            let nlb = cy * local.scale_y;
            let nlc = sx * local.scale_x;
            let nld = sy * local.scale_y;
            a = npa * nla - npb * nlc;
            b = npa * nlb - npb * nld;
            c = npc * nla + npd * nlc;
            d = npc * nlb + npd * nld;
        }
    }
    local.a = a;
    local.b = b;
    local.c = c;
    local.d = d;
    local.world_x = world_x;
    local.world_y = world_y;
}

/// 局部旋转/shear/scale 组合出的 2x2 线性部分。
fn local_linear(p: BonePose) -> (f32, f32, f32, f32) {
    let rx = (p.rotation + p.shear_x).to_radians();
    let ry = (p.rotation + 90.0 + p.shear_y).to_radians();
    (
        rx.cos() * p.scale_x,
        ry.cos() * p.scale_y,
        rx.sin() * p.scale_x,
        ry.sin() * p.scale_y,
    )
}
