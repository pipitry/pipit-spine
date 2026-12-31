use super::*;

/// 读取一个皮肤。`is_default` 时没有名称/骨骼/约束前缀，且槽位数为 0 表示「无默认皮肤」。
pub(super) fn read_skin(
    r: &mut Reader<'_>,
    atlas: &Atlas,
    scale: f32,
    is_default: bool,
    slots: &[SlotData],
    nonessential: bool,
) -> Result<Option<Skin>> {
    let mut skin = Skin::default();
    let slot_count;

    if is_default {
        slot_count = r.int()?;
        if slot_count == 0 {
            return Ok(None);
        }
        skin.name = "default".to_string();
    } else {
        skin.name = r.string()?.unwrap_or_default();
        if nonessential {
            let _color = r.int32()?;
        }
        let bone_ref_count = r.int()?;
        for _ in 0..bone_ref_count {
            skin.bones.push(r.int()? as usize);
        }
        let constraint_ref_count = r.int()?;
        for _ in 0..constraint_ref_count {
            r.int()?;
        }
        slot_count = r.int()?;
    }

    for _ in 0..slot_count {
        let slot_index = r.int()? as usize;
        if slot_index >= slots.len() {
            bail!("皮肤引用了越界槽位 {slot_index}");
        }
        let entry_count = r.int()?;
        for _ in 0..entry_count {
            let placeholder = r.string_ref()?.unwrap_or_default();
            if let Some(attachment) = read_attachment(r, atlas, scale, &placeholder, nonessential)?
            {
                skin.attachments
                    .insert((slot_index, placeholder), attachment);
            }
        }
    }

    Ok(Some(skin))
}

/// 读取一个附件。只保留 Region，其余类型读完即丢。
fn read_attachment(
    r: &mut Reader<'_>,
    atlas: &Atlas,
    scale: f32,
    placeholder: &str,
    nonessential: bool,
) -> Result<Option<RegionAttachment>> {
    let flags = r.u8()?;
    let name = if flags & 8 != 0 {
        r.string_ref()?.unwrap_or_default()
    } else {
        placeholder.to_string()
    };

    match flags & 0x7 {
        ATTACHMENT_REGION => read_region_attachment(r, atlas, scale, flags, name).map(Some),
        ATTACHMENT_MESH => skip_mesh_attachment(r, flags, nonessential),
        kind => skip_non_region_attachment(r, kind, flags, nonessential),
    }
}

fn read_region_attachment(
    r: &mut Reader<'_>,
    atlas: &Atlas,
    scale: f32,
    flags: u8,
    name: String,
) -> Result<RegionAttachment> {
    let path = if flags & 16 != 0 {
        r.string_ref()?
    } else {
        None
    };
    let color = if flags & 32 != 0 {
        rgba8888_to_color(r.int32()? as u32)
    } else {
        [1.0; 4]
    };
    if flags & 64 != 0 {
        skip_sequence(r)?;
    }
    let rotation = if flags & 128 != 0 { r.float()? } else { 0.0 };
    let x = r.float()?;
    let y = r.float()?;
    let scale_x = r.float()?;
    let scale_y = r.float()?;
    let width = r.float()?;
    let height = r.float()?;

    let path = path.unwrap_or_else(|| name.clone());
    let region = atlas
        .region(&path)
        .with_context(|| format!("图集中找不到 region {path:?}（附件 {name:?}）"))?;
    let page = atlas.page(region);

    let (offsets, uvs) = compute_region_geometry(
        region,
        page.width,
        page.height,
        x * scale,
        y * scale,
        scale_x,
        scale_y,
        rotation,
        width * scale,
        height * scale,
    );

    Ok(RegionAttachment {
        name,
        path,
        color,
        offsets,
        uvs,
    })
}

fn skip_mesh_attachment(
    r: &mut Reader<'_>,
    flags: u8,
    nonessential: bool,
) -> Result<Option<RegionAttachment>> {
    let _path = if flags & 16 != 0 {
        r.string_ref()?
    } else {
        None
    };
    if flags & 32 != 0 {
        r.int32()?;
    }
    if flags & 64 != 0 {
        skip_sequence(r)?;
    }
    let hull_length = r.int()?;
    let vertex_count = r.int()?;
    if flags & 128 != 0 {
        skip_weighted_vertices(r, vertex_count)?;
    } else {
        r.skip(vertex_count as usize * 8)?;
    }
    let world_vertices = vertex_count * 2;
    r.skip(world_vertices as usize * 4)?; // UV
    r.skip((world_vertices - hull_length - 2) as usize * 3 * 4)?; // 三角形
    let timeline_slots = r.int()?;
    for _ in 0..timeline_slots {
        r.int()?;
    }
    if nonessential {
        // 边数组。
        let edge_count = r.int()?;
        for _ in 0..edge_count {
            r.int()?;
        }
        r.float()?;
        r.float()?;
    }
    bail!("Mesh 附件暂不支持（当前渲染路径仅支持 Region 附件）")
}

fn skip_non_region_attachment(
    r: &mut Reader<'_>,
    kind: u8,
    flags: u8,
    nonessential: bool,
) -> Result<Option<RegionAttachment>> {
    match kind {
        ATTACHMENT_BOUNDINGBOX => {
            let vertex_count = r.int()?;
            if flags & 16 != 0 {
                skip_weighted_vertices(r, vertex_count)?;
            } else {
                r.skip(vertex_count as usize * 8)?;
            }
            if nonessential {
                r.int32()?;
            }
            Ok(None)
        }
        ATTACHMENT_LINKEDMESH => {
            if flags & 16 != 0 {
                r.string_ref()?;
            }
            if flags & 32 != 0 {
                r.int32()?;
            }
            if flags & 64 != 0 {
                skip_sequence(r)?;
            }
            r.int()?;
            r.int()?;
            r.string_ref()?;
            if nonessential {
                r.float()?;
                r.float()?;
            }
            bail!("LinkedMesh 附件暂不支持")
        }
        ATTACHMENT_PATH => {
            let vertex_count = r.int()?;
            if flags & 64 != 0 {
                skip_weighted_vertices(r, vertex_count)?;
            } else {
                r.skip(vertex_count as usize * 8)?;
            }
            r.skip((vertex_count / 3) as usize * 4)?;
            if nonessential {
                r.int32()?;
            }
            Ok(None)
        }
        ATTACHMENT_POINT => {
            r.float()?;
            r.float()?;
            r.float()?;
            if nonessential {
                r.int32()?;
            }
            Ok(None)
        }
        ATTACHMENT_CLIPPING => bail!("尚不支持 Clipping 附件"),
        other => bail!("未知附件类型 {other}"),
    }
}

/// `weighted` 顶点：先 boneCount 数组，再每骨骼 3 个 float 的权重。
fn skip_weighted_vertices(r: &mut Reader<'_>, vertex_count: i32) -> Result<()> {
    let bone_entry_count = r.int()?;
    let mut b = 0;
    while b < bone_entry_count {
        let bone_count = r.int()?;
        b += 1;
        for _ in 0..bone_count {
            r.int()?;
            r.float()?;
            r.float()?;
            r.float()?;
            b += 1;
        }
    }
    let _ = vertex_count;
    Ok(())
}

/// Sequence 描述（4.2+），尚不支持。
fn skip_sequence(_r: &mut Reader<'_>) -> Result<()> {
    bail!("尚不支持 Sequence 附件")
}

/// 复刻 spine-csharp `RegionAttachment.ComputeUVs`，得到局部角点偏移与 UV。
///
/// 角点顺序固定为 BL, UL, UR, BR —— 与 Spine 的 `ComputeWorldVertices` 输出顺序一致。
#[expect(
    clippy::too_many_arguments,
    reason = "几何输入逐项对应 Spine region 解码字段和图集尺寸，保持格式数据与计算对应"
)]
pub(super) fn compute_region_geometry(
    region: &crate::spine::atlas::AtlasRegion,
    page_width: i32,
    page_height: i32,
    x: f32,
    y: f32,
    scale_x: f32,
    scale_y: f32,
    rotation: f32,
    width: f32,
    height: f32,
) -> ([f32; 8], [f32; 8]) {
    // 打包后的尺寸：90° 旋转时宽高互换。
    let (packed_w, packed_h) = if region.rotated {
        (region.height, region.width)
    } else {
        (region.width, region.height)
    };

    let mut local_x2 = width / 2.0;
    let mut local_y2 = height / 2.0;
    let mut local_x = -local_x2;
    let mut local_y = -local_y2;

    let orig_w = region.original_width as f32;
    let orig_h = region.original_height as f32;
    if orig_w != 0.0 && orig_h != 0.0 {
        local_x += region.offset_x as f32 / orig_w * width;
        local_y += region.offset_y as f32 / orig_h * height;
        if region.rotated {
            local_x2 -= (orig_w - region.offset_x as f32 - packed_h as f32) / orig_w * width;
            local_y2 -= (orig_h - region.offset_y as f32 - packed_w as f32) / orig_h * height;
        } else {
            local_x2 -= (orig_w - region.offset_x as f32 - packed_w as f32) / orig_w * width;
            local_y2 -= (orig_h - region.offset_y as f32 - packed_h as f32) / orig_h * height;
        }
    }

    local_x *= scale_x;
    local_y *= scale_y;
    local_x2 *= scale_x;
    local_y2 *= scale_y;

    let rot = rotation.to_radians();
    let (sin, cos) = rot.sin_cos();

    let local_x_cos = local_x * cos + x;
    let local_x_sin = local_x * sin;
    let local_y_cos = local_y * cos + y;
    let local_y_sin = local_y * sin;
    let local_x2_cos = local_x2 * cos + x;
    let local_x2_sin = local_x2 * sin;
    let local_y2_cos = local_y2 * cos + y;
    let local_y2_sin = local_y2 * sin;

    let offsets = [
        local_x_cos - local_y_sin,   // bl.x
        local_y_cos + local_x_sin,   // bl.y
        local_x_cos - local_y2_sin,  // ul.x
        local_y2_cos + local_x_sin,  // ul.y
        local_x2_cos - local_y2_sin, // ur.x
        local_y2_cos + local_x2_sin, // ur.y
        local_x2_cos - local_y_sin,  // br.x
        local_y_cos + local_x2_sin,  // br.y
    ];

    let pw = page_width as f32;
    let ph = page_height as f32;
    let u = region.x as f32 / pw;
    let v = region.y as f32 / ph;
    let (u2, v2) = if region.rotated {
        (
            (region.x + region.height) as f32 / pw,
            (region.y + region.width) as f32 / ph,
        )
    } else {
        (
            (region.x + region.width) as f32 / pw,
            (region.y + region.height) as f32 / ph,
        )
    };

    // 与本实现的 offsets 保持 BL/UL/UR/BR 一一对应，v=0 在图片顶边。
    // Spine C/C# 的 ComputeWorldVertices 输出 BR/BL/UL/UR，其 UV 数组也按该
    // 输出顺序配对，不能直接按 offsets 的索引使用；仅检查长宽比无法发现 180° 翻转。
    let uvs = if region.rotated {
        [u2, v2, u, v2, u, v, u2, v]
    } else {
        [u, v2, u, v, u2, v, u2, v2]
    };

    (offsets, uvs)
}
