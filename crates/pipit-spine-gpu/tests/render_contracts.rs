mod contracts;
#[cfg(test)]
mod tests {
    use super::contracts::{self, Files};
    fn mutate(check: fn(&Files, &Files) -> anyhow::Result<()>, targets: &[(&str, &[&str])]) {
        let mut files = Files::new();
        for path in [
            "src/pose.rs",
            "src/packing.rs",
            "src/playback/mod.rs",
            "src/playback/snapshot.rs",
            "src/spine/bake/mod.rs",
            "shaders/spine_pose.slang",
            "shaders/spine.slang",
        ] {
            files.insert(path.into(), std::fs::read_to_string(path).unwrap());
        }
        check(&files, &contracts::code(&files)).unwrap();
        for &(path, tokens) in targets {
            for &token in tokens {
                let mut bad = files.clone();
                let text = bad.get_mut(path).unwrap();
                assert!(text.contains(token), "missing {token}");
                *text = text.replacen(token, "missing", 1);
                assert!(
                    check(&bad, &contracts::code(&bad)).is_err(),
                    "{path}: {token}"
                );
            }
        }
    }
    #[test]
    fn shader_layout_must_match_host() {
        mutate(
            contracts::layout,
            &[
                ("src/pose.rs", &["WORKGROUP_SIZE", "levels > 3"]),
                ("src/spine/bake/mod.rs", &["MAX_BONE_DEPTH:"]),
                (
                    "shaders/spine_pose.slang",
                    &[
                        "binding(0, 0)",
                        "binding(1, 0)",
                        "binding(2, 0)",
                        "binding(0, 1)",
                        "register(t2, space0)",
                        "register(u0, space1)",
                        "chain[16]",
                        "numthreads(64",
                        "chain_pose_v2(",
                        "void pose_v2(",
                        "count > 64",
                        "64 / count",
                        "matrices[64]",
                        "ready[64]",
                    ],
                ),
            ],
        )
    }
    #[test]
    fn tint_contracts() {
        mutate(
            contracts::tint,
            &[
                ("src/playback/snapshot.rs", &["self.slot_tint(slot)"]),
                (
                    "src/packing.rs",
                    &["secondary || tint_exempt", "channel, exempt"],
                ),
                (
                    "shaders/spine.slang",
                    &[
                        "slot.w > 0",
                        "uint(slot.z)",
                        "linear_to_srgb(tint.rgb)",
                        "tint *= attachments",
                        "o.dark.rgb *= tint.rgb",
                        "srgb_to_linear(lerp",
                        "linear_to_srgb(i.flash.rgb)",
                        "lerp(c.rgb, overlay",
                    ],
                ),
            ],
        )
    }
}
