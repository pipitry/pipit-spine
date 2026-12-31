use super::curves::curve_value;
use super::*;
use crate::spine::{
    CURVE_BEZIER, CURVE_STEPPED,
    data::{Curve1, Curve2},
};

#[test]
fn frame_index_picks_interval_start() {
    let frames = [0.0, 1.0, 2.0, 3.0];
    assert_eq!(frame_index(&frames, -1.0), 0);
    assert_eq!(frame_index(&frames, 0.0), 0);
    assert_eq!(frame_index(&frames, 0.5), 0);
    assert_eq!(frame_index(&frames, 1.0), 1);
    assert_eq!(frame_index(&frames, 2.5), 2);
    assert_eq!(frame_index(&frames, 99.0), 3);
    // 同时刻多帧必须取最后一个值，与 Spine 的向前搜索一致。
    assert_eq!(frame_index(&[0.0, 0.0, 1.0], 0.0), 1);
    let curve = Curve1 {
        frames: vec![0.0, 0.0, 1.0],
        values: vec![1.0, -1.0, -1.0],
        curve_type: vec![CURVE_STEPPED; 3],
        bezier: vec![[0.0; 4]; 3],
    };
    assert_eq!(curve1_value(&curve, 0.0), -1.0);
}

#[test]
fn curve1_linear_interpolates() {
    let curve = Curve1 {
        frames: vec![0.0, 1.0],
        values: vec![10.0, 20.0],
        curve_type: vec![0, 0],
        bezier: vec![[0.0; 4]; 2],
    };
    assert!((curve1_value(&curve, 0.5) - 15.0).abs() < 1e-5);
    // 超出范围时钳制到端点。
    assert!((curve1_value(&curve, -5.0) - 10.0).abs() < 1e-5);
    assert!((curve1_value(&curve, 5.0) - 20.0).abs() < 1e-5);
}

#[test]
fn curve1_stepped_holds_previous_value() {
    let curve = Curve1 {
        frames: vec![0.0, 1.0],
        values: vec![10.0, 20.0],
        curve_type: vec![CURVE_STEPPED, 0],
        bezier: vec![[0.0; 4]; 2],
    };
    assert!((curve1_value(&curve, 0.99) - 10.0).abs() < 1e-5);
}

#[test]
fn bezier_matches_endpoints_and_is_monotonic() {
    let c = [0.25, 0.1, 0.25, 1.0]; // ease-in-out 风格
    let value = |time| curve_value(CURVE_BEZIER, c, time, 0.0, 1.0, 0.0, 1.0);
    assert!((value(0.0) - 0.0).abs() < 1e-5);
    assert!((value(1.0) - 1.0).abs() < 1e-5);
    let mut prev = -1.0;
    for i in 0..=20 {
        let x = i as f32 / 20.0;
        let y = value(x);
        assert!(y >= prev - 1e-5, "x={x} y={y} prev={prev}");
        prev = y;
    }
}

#[test]
fn bezier_retains_easing_and_equal_endpoint_excursions() {
    let mut curve = Curve1 {
        frames: vec![2.0, 4.0],
        values: vec![10.0, 20.0],
        curve_type: vec![CURVE_BEZIER, 0],
        bezier: vec![[2.0 + 2.0 / 3.0, 10.0, 2.0 + 4.0 / 3.0, 10.0], [0.0; 4]],
    };
    assert!((curve1_value(&curve, 3.0) - 11.25).abs() < 0.0001);
    // 端点值相同不代表没有运动；控制柄仍可产生中途隆起。
    curve.values = vec![2.0, 2.0];
    curve.bezier[0] = [2.0, 6.0, 4.0, 6.0];
    assert!((curve1_value(&curve, 3.0) - 5.0).abs() < 0.0001);
    let xy = Curve2 {
        frames: curve.frames,
        values: vec![[2.0, 2.0]; 2],
        curve_type: curve.curve_type,
        bezier: vec![
            [2.0, 6.0, 4.0, 6.0],
            [2.0, -2.0, 4.0, -2.0],
            [0.0; 4],
            [0.0; 4],
        ],
    };
    let (x, y) = curve2_value(&xy, 3.0);
    assert!((x - 5.0).abs() < 0.0001);
    assert!((y + 1.0).abs() < 0.0001);
}

#[test]
fn root_bone_world_matches_manual_matrix() {
    use crate::spine::data::{BoneData, Inherit};
    let data = SkeletonData {
        version: "4.3.23".into(),
        scale: 1.0,
        bones: vec![BoneData {
            name: "root".into(),
            parent: None,
            rotation: 90.0,
            x: 3.0,
            y: 4.0,
            scale_x: 1.0,
            scale_y: 1.0,
            shear_x: 0.0,
            shear_y: 0.0,
            inherit: Inherit::Normal,
            length: 0.0,
            skin_required: false,
        }],
        slots: vec![],
        skins: vec![],
        animations: vec![],
    };
    let mut pose = Pose::from_setup(&data);
    pose.update_world(&data);
    let p = pose.bones[0];
    // 旋转 90 度：a=cos90=0, c=sin90=1
    assert!(p.a.abs() < 1e-5);
    assert!((p.c - 1.0).abs() < 1e-5);
    assert!((p.world_x - 3.0).abs() < 1e-5);
    assert!((p.world_y - 4.0).abs() < 1e-5);
}
