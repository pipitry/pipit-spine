//! Check the actual Rust and shader sources without initializing a GPU.
mod source;

use anyhow::{Context, Result, ensure};
use source::{compact, function, masked, require};

pub type Files = std::collections::BTreeMap<String, String>;

pub fn code(files: &Files) -> Files {
    files
        .iter()
        .map(|(p, s)| (p.clone(), source::without_tests(s)))
        .collect()
}

// Rust and Slang share this declaration shape. Compare whole tokens before
// compacting whitespace; suffix matches and partial expressions are not values.
fn constant<'a>(src: &'a str, name: &str, ty: &str) -> Result<&'a str> {
    let words: Vec<_> = source::tokens(src)
        .filter(|(_, k, _)| {
            !matches!(
                k,
                rustc_lexer::TokenKind::Whitespace
                    | rustc_lexer::TokenKind::LineComment
                    | rustc_lexer::TokenKind::BlockComment { .. }
            )
        })
        .map(|(_, _, w)| w)
        .collect();
    let mut decls = words.windows(7).filter(|row| row[..2] == ["const", name]);
    let row = decls.next().with_context(|| format!("missing {name}"))?;
    ensure!(
        decls.next().is_none() && row[2..5] == [":", ty, "="] && row[6] == ";",
        "invalid {name}"
    );
    let value = row[5].strip_suffix('u').unwrap_or(row[5]);
    ensure!(
        !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()),
        "invalid {name} value"
    );
    Ok(value)
}
pub fn layout(files: &Files, src: &Files) -> Result<()> {
    ensure!(
        !compact(&src["src/playback/mod.rs"]).contains("HashMap<(usize,String)"),
        "slot map clones"
    );
    render(files, src)
}
pub fn render(files: &Files, src: &Files) -> Result<()> {
    let pose = compact(&masked(&files["shaders/spine_pose.slang"]));
    let host = &src["src/pose.rs"];
    let depth = constant(&src["src/spine/bake/mod.rs"], "MAX_BONE_DEPTH", "usize")?;
    ensure!(
        constant(host, "WORKGROUP_SIZE", "u32")? == "64"
            && pose.contains(&format!("uintchain[{depth}];")),
        "Spine dispatch/depth"
    );
    require(
        host,
        "dispatch",
        &[
            "(1..=WORKGROUP_SIZE).contains(&bones)&&levels>3",
            "poses.div_ceil(WORKGROUP_SIZE/bones)",
            "threads.div_ceil(WORKGROUP_SIZE)",
        ],
    )?;
    ensure!(
        pose.matches("[[vk::binding(").count() == 4
            && pose.matches("register(").count() == 4
            && pose.matches("[numthreads(").count() == 2,
        "Spine register count"
    );
    require(
        &pose,
        "pose",
        &[
            "[[vk::binding(0,0)]]StructuredBuffer<float4>instances:register(t0,space0);",
            "[[vk::binding(1,0)]]StructuredBuffer<float4>bones:register(t1,space0);",
            "[[vk::binding(2,0)]]StructuredBuffer<uint>skeleton:register(t2,space0);",
            "[[vk::binding(0,1)]]RWStructuredBuffer<float4>poses:register(u0,space1);",
            "[numthreads(64,1,1)]voidchain_pose_v2(uint3id:SV_DispatchThreadID)",
            "[numthreads(64,1,1)]voidpose_v2(uint3group:SV_GroupID,uintlane:SV_GroupIndex)",
            "groupsharedWorldmatrices[64];",
            "groupshareduintready[64];",
            "if(count>64||batch.w==0){solve_chain(group.x*64+lane,batch);",
            "uintper_group=64/count,slot=lane/count,b=lane%count;",
        ],
    )
}
pub fn tint(files: &Files, src: &Files) -> Result<()> {
    let snap = compact(function(
        &src["src/playback/snapshot.rs"],
        "snapshot_slot_indices",
    )?);
    ensure!(
        snap.contains("self.slot_tint(slot)") && !snap.contains("self.tint"),
        "slot tint"
    );
    require(
        function(&src["src/packing.rs"], "push")?,
        "packing",
        &[
            "secondary||tint_exempt",
            "tint_exempt&&spine.is_tint_exempt_slot(slot)",
            "slotasf32,channel,exempt",
        ],
    )?;
    require(
        &masked(&files["shaders/spine.slang"]),
        "shader",
        &[
            "if(slot.w>0)tint.rgb=1;",
            "o.flash=instances[v.tag+2+uint(slot.z)];",
            "if(o.dark.a>0)tint.rgb=linear_to_srgb(tint.rgb);",
            "tint*=attachments[base+4];",
            "o.color=color*tint;",
            "o.dark.rgb*=tint.rgb;",
            "srgb_to_linear(lerp(i.dark.rgb,i.color.rgb,linear_to_srgb(texel.rgb)))",
            "i.gamma!=0?linear_to_srgb(i.flash.rgb):i.flash.rgb",
            "lerp(c.rgb,overlay,i.flash.a)",
        ],
    )
}
