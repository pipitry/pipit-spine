use super::*;

#[test]
fn two_color_timelines_keep_all_channels_curves_and_reader_alignment() {
    for alpha in [false, true] {
        for kind in [0, CURVE_STEPPED, CURVE_BEZIER] {
            let channels = if alpha { 4 } else { 3 };
            let mut bytes = Vec::new();
            for (time, light, dark) in [(0.25_f32, 255_u8, 0_u8), (0.75, 51, 102)] {
                bytes.extend(time.to_be_bytes());
                bytes.extend(vec![light; channels]);
                bytes.extend([dark; 3]);
            }
            bytes.push(kind);
            if kind == CURVE_BEZIER {
                for channel in 0..channels + 3 {
                    for value in [0.3, channel as f32 / 10.0, 0.6, 0.4] {
                        bytes.extend(value.to_be_bytes());
                    }
                }
            }
            bytes.push(173);
            let mut reader = Reader::new(&bytes);
            let (light, dark) = super::curves::read_two_color(&mut reader, 2, alpha).unwrap();
            assert_eq!(
                reader.u8().unwrap(),
                173,
                "RGB2/RGBA2 must consume exactly their own bytes"
            );
            assert_eq!(light.frames, dark.frames);
            assert_eq!(light.values[1][0], 0.2);
            assert_eq!(light.values[1][3], if alpha { 0.2 } else { 1.0 });
            assert_eq!(dark.values[1], [0.4; 3]);
            assert_eq!(light.curve_type[0], kind);
            assert_eq!(dark.curve_type[0], kind);
            if kind == CURVE_BEZIER {
                assert_eq!(dark.bezier[0][1], channels as f32 / 10.0);
            }
        }
    }
}

#[test]
fn truncated_input_keeps_exact_reader_offset() {
    let mut reader = Reader::new(&[1, 2, 3]);
    assert_eq!(reader.u8().unwrap(), 1);
    let error = reader.float().unwrap_err().to_string();
    assert!(error.contains("偏移 1"), "{error}");
    assert!(error.contains("4 字节"), "{error}");
    assert_eq!(reader.pos(), 1);
}
use super::{attachments::compute_region_geometry, timelines::read_draw_order};

#[test]
fn region_corners_keep_texture_orientation_after_packing() {
    // 非对称、带裁边的区域：长宽比相同仍可能上下颠倒，必须逐角检查 UV。
    for rotated in [false, true] {
        let region = crate::spine::atlas::AtlasRegion {
            name: "trimmed".into(),
            page: 0,
            x: 10,
            y: 20,
            width: 30,
            height: 50,
            rotated,
            original_width: 40,
            original_height: 80,
            offset_x: 5,
            offset_y: 10,
            index: -1,
        };
        let (offsets, uvs) =
            compute_region_geometry(&region, 100, 200, 3.0, 4.0, 2.0, 0.5, 90.0, 8.0, 16.0);
        let expected_offsets = [6.0, -2.0, 1.0, -2.0, 1.0, 10.0, 6.0, 10.0];
        // BL/UL/UR/BR；v=0 在图片顶边。旋转打包只改变纹理位置。
        let expected_uvs = if rotated {
            [0.6, 0.25, 0.1, 0.25, 0.1, 0.1, 0.6, 0.1]
        } else {
            [0.1, 0.35, 0.1, 0.1, 0.4, 0.1, 0.4, 0.35]
        };
        for i in 0..8 {
            assert!((offsets[i] - expected_offsets[i]).abs() < 1e-5);
            assert!(
                (uvs[i] - expected_uvs[i]).abs() < 1e-6,
                "rotated={rotated} UV[{i}]={} expected={}",
                uvs[i],
                expected_uvs[i]
            );
        }
    }
}

#[test]
fn rgba8888_unpacks_channels() {
    assert_eq!(rgba8888_to_color(0xffffffff), [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(rgba8888_to_color(0xff000000), [1.0, 0.0, 0.0, 0.0]);
    let c = rgba8888_to_color(0x80402010);
    assert!((c[0] - 128.0 / 255.0).abs() < 1e-6);
    assert!((c[1] - 64.0 / 255.0).abs() < 1e-6);
    assert!((c[2] - 32.0 / 255.0).abs() < 1e-6);
    assert!((c[3] - 16.0 / 255.0).abs() < 1e-6);
}

#[test]
fn varint_reads_single_byte() {
    let buf = [0x05u8, 0x7f];
    let mut r = Reader::new(&buf);
    assert_eq!(r.varint(true).unwrap(), 5);
    assert_eq!(r.varint(true).unwrap(), 127);
}

#[test]
fn varint_reads_multibyte() {
    // 0x80,0x01 -> 0 | (1 << 7) = 128
    let buf = [0x80u8, 0x01];
    let mut r = Reader::new(&buf);
    assert_eq!(r.varint(true).unwrap(), 128);
}

#[test]
fn draw_order_identity_when_no_change() {
    let buf = [0u8];
    let mut r = Reader::new(&buf);
    assert_eq!(read_draw_order(&mut r, 3).unwrap(), vec![0, 1, 2]);
}

#[test]
fn animation_event_retains_payload_defaults_and_audio_alignment() {
    let definition = AnimationEvent {
        time: 0.0,
        name: "shoot".into(),
        int_value: 0,
        float_value: 0.0,
        string_value: Some("default".into()),
        audio: Some(EventAudio {
            path: "shot.wav".into(),
            volume: 1.0,
            balance: 0.0,
        }),
    };
    // 空时间轴容量/槽位/骨骼/五种约束/附件/绘制顺序/folder，后接一个事件。
    let mut bytes = vec![0; 11];
    bytes.push(1);
    bytes.extend(0.25f32.to_be_bytes());
    bytes.extend([0, 3]); // 定义索引 0，zigzag -2。
    bytes.extend(1.5f32.to_be_bytes());
    bytes.push(0); // null 字符串复用定义的默认值。
    bytes.extend(0.7f32.to_be_bytes());
    bytes.extend((-0.3f32).to_be_bytes());
    let mut reader = Reader::new(&bytes);
    let animation =
        read_animation(&mut reader, "attack".into(), 1.0, &[], &[definition], false).unwrap();
    assert_eq!(reader.pos(), bytes.len());
    assert_eq!(animation.duration, 0.25);
    let event = &animation.events[0];
    assert_eq!(event.name, "shoot");
    assert_eq!(event.int_value, -2);
    assert_eq!(event.float_value, 1.5);
    assert_eq!(event.string_value.as_deref(), Some("default"));
    assert_eq!(event.audio.as_ref().unwrap().volume, 0.7);
    assert_eq!(event.audio.as_ref().unwrap().balance, -0.3);
}
