const WORKGROUP_SIZE: u32 = 64;

/// 层级较深的小骨架在组内共享父级矩阵，每个工作组容纳若干完整姿态。
/// 浅层骨架重复求值少，组内同步和末尾空槽开销可能更大（例如深度为 3 的骨架）。
/// 超过一组或填充后可能超过 WebGPU 的派发上限时，保留原来的逐骨骼父链。
pub fn dispatch_size(poses: u32, bones: u32, levels: u32) -> (u32, u32) {
    if (1..=WORKGROUP_SIZE).contains(&bones) && levels > 3 {
        let groups = poses.div_ceil(WORKGROUP_SIZE / bones);
        if groups <= 65_535 {
            return (groups, levels);
        }
    }
    let threads = poses.checked_mul(bones).expect("姿态数超出 GPU 索引范围");
    (threads.div_ceil(WORKGROUP_SIZE), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_shared_workgroup_covers_only_complete_skeletons() {
        for bones in 1..=WORKGROUP_SIZE {
            let per_group = WORKGROUP_SIZE / bones;
            for poses in [1, per_group, per_group + 1, 101] {
                let (groups, levels) = dispatch_size(poses, bones, 8);
                assert_eq!(levels, 8);
                assert!(groups * per_group >= poses && (groups - 1) * per_group < poses);
                let mut visits = vec![0; (poses * bones) as usize];
                for group in 0..groups {
                    for lane in 0..WORKGROUP_SIZE {
                        let slot = lane / bones;
                        let pose = group * per_group + slot;
                        if slot < per_group && pose < poses {
                            visits[(pose * bones + lane % bones) as usize] += 1;
                        }
                    }
                }
                assert!(visits.iter().all(|&n| n == 1));
            }
        }
        assert_eq!(dispatch_size(5, 28, 8), (3, 8));
        assert_eq!(dispatch_size(5, 65, 8), (6, 0));
        assert_eq!(dispatch_size(65_536, 33, 8), (33_792, 0));
        assert_eq!(dispatch_size(5, 28, 0), (3, 0));
        assert_eq!(dispatch_size(1000, 17, 3), (266, 0));
        assert_eq!(dispatch_size(1000, 17, 4), (334, 4));
    }
}
