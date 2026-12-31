use super::*;
use std::collections::HashMap;

/// 小型真实骨架，供烘焙/播放回归共用，不依赖游戏资产或工作目录。
pub(crate) fn fixture() -> SkeletonData {
    let region = RegionAttachment {
        name: "body".into(),
        path: "body".into(),
        color: [1.0; 4],
        offsets: [-1.0, -1.0, -1.0, 1.0, 1.0, 1.0, 1.0, -1.0],
        uvs: [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0],
    };
    let make_clip = |name: &str, x: f32| Animation {
        name: name.into(),
        duration: 1.0,
        bone_timelines: vec![BoneTimeline::TranslateX {
            bone: 0,
            curve: Curve1 {
                frames: vec![0.0, 1.0],
                values: vec![x, x + 10.0],
                curve_type: vec![0; 2],
                bezier: vec![[0.0; 4]; 2],
            },
        }],
        ..Default::default()
    };
    SkeletonData {
        version: "4.3.23".into(),
        scale: 1.0,
        bones: vec![BoneData {
            name: "root".into(),
            parent: None,
            rotation: 0.0,
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            shear_x: 0.0,
            shear_y: 0.0,
            inherit: Inherit::Normal,
            length: 0.0,
            skin_required: false,
        }],
        slots: vec![SlotData {
            name: "body".into(),
            bone: 0,
            color: [1.0; 4],
            dark_color: [0.0; 4],
            attachment: Some("body".into()),
        }],
        skins: vec![
            Skin {
                name: "default".into(),
                bones: vec![],
                attachments: HashMap::from([((0, "body".into()), region.clone())]),
            },
            Skin {
                name: "red".into(),
                bones: vec![],
                attachments: HashMap::from([(
                    (0, "body".into()),
                    RegionAttachment {
                        color: [1.0, 0.0, 0.0, 1.0],
                        ..region
                    },
                )]),
            },
        ],
        animations: vec![
            make_clip("walk", 0.0),
            make_clip("attack", 20.0),
            make_clip("die", 40.0),
        ],
    }
}
