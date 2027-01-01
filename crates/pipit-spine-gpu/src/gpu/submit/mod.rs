//! Backend-independent Region renderer. One reusable batch per baked rig; the caller owns
//! the color target, atlas and sampler. No pose download on the drawing path.
mod pipeline;
mod streams;
pub use pipeline::{Pipelines, Shaders};
use streams::Streams;

use crate::{
    gpu::{
        Batch, PackedPose, SpineInstance, SpineParams, SpineVertex, pack_attachments,
        pack_bone_locals, pack_skeleton, packed_colors, region_mesh,
    },
    playback::Spine,
    spine::bake::{BakedRig, cooked},
};
use bytemuck::{Zeroable, bytes_of, cast_slice};
use pipit_gpu::*;
use std::sync::Arc;

pub struct Draw {
    pub targets: RenderTargets,
    pub size: [u32; 2],
    pub atlas: GpuTextureId,
    pub sampler: GpuSamplerId,
    pub blend: Blend,
}

/// Diagnostic range is the live prefix, valid only until the next submission or release.
pub struct Submission {
    pub poses: BufferRange,
    pub groups: u32,
    pub entry: &'static str,
}

/// Only `push` assigns tags, so an instance cannot index another rig's tables.
pub struct RigBatch {
    owner: DeviceId,
    rig: Arc<BakedRig>,
    batch: Batch,
    instances: Vec<SpineInstance>,
    tables: Option<[GpuBufferId; 6]>,
    indices: Vec<u32>,
    params: SpineParams,
    streams: Streams,
}

impl RigBatch {
    /// Upload immutable rig data and indexed geometry once. Pass a rig from
    /// `bake` or `cooked::decode`; release the batch when unloading it.
    pub fn new<G: GpuDevice>(gpu: &mut G, rig: Arc<BakedRig>) -> Result<Self, Error> {
        cooked::validate(&rig, "atlas.png").map_err(|_| Error::Graphics("invalid baked rig"))?;
        if [rig.attachments.len(), rig.slots.len(), rig.bones.len()]
            .into_iter()
            .any(|n| n >= 1 << 24)
        {
            return Err(Error::InvalidLimits);
        }
        let (skeleton, levels) = pack_skeleton(&rig.bones);
        let locals = pack_bone_locals(&rig.bone_locals);
        let attachments = pack_attachments(&rig);
        let (colors, white) = packed_colors(&rig);
        let (vertices, indices) = region_mesh(rig.slots.len());
        let params = SpineParams {
            bone_count: rig.bones.len() as u32,
            slot_count: rig.slots.len() as u32,
            levels,
            white_slots: white.into(),
        };
        use BufferKind::*;
        let data = [
            (Storage, locals.as_slice()),
            (Storage, cast_slice(&skeleton)),
            (Storage, cast_slice(&attachments)),
            (Storage, cast_slice(&colors)),
            (Vertex, cast_slice(&vertices)),
            (Index32, cast_slice(&indices)),
        ];
        Ok(Self {
            owner: gpu.identity(),
            rig,
            batch: Batch::default(),
            instances: Vec::new(),
            tables: Some(streams::upload_tables(gpu, data)?),
            indices,
            params,
            streams: Streams::default(),
        })
    }

    pub fn clear(&mut self) {
        self.batch.clear();
        self.instances.clear();
    }

    /// Column-major local-to-clip transform. Clear before starting the next frame.
    pub fn push(&mut self, actor: &Spine, matrix: [[f32; 4]; 4], gamma: bool) -> Result<(), Error> {
        if self.tables.is_none() {
            return Err(Error::Graphics("released rig batch"));
        }
        if !Arc::ptr_eq(actor.shared_rig(), &self.rig)
            || !matrix.iter().flatten().all(|x| x.is_finite())
        {
            return Err(Error::Graphics("foreign rig or invalid transform"));
        }
        if self.batch.words().first().is_some_and(|w| w.x != 0.) {
            return Err(Error::Graphics("batch already sealed"));
        }
        self.instances.push(SpineInstance {
            matrix,
            tag: self.batch.push(actor),
            gamma: gamma.into(),
            ..SpineInstance::zeroed()
        });
        Ok(())
    }

    /// One command and one submission fence. The compute output is bound
    /// unchanged to vertex slot zero; an empty batch records nothing.
    pub fn submit<G: GpuDevice>(
        &mut self,
        gpu: &mut G,
        pipes: &Pipelines<'_>,
        draw: &Draw,
    ) -> Result<Option<Submission>, Error> {
        self.owner.check(gpu)?;
        pipes.owner.check(gpu)?;
        let tables = self.tables.ok_or(Error::Graphics("released rig batch"))?;
        if self.instances.is_empty() {
            return Ok(None);
        }
        let &(_, pipeline) = pipes
            .draws
            .iter()
            .find(|(mode, _)| *mode == draw.blend)
            .ok_or(Error::Graphics("unsupported region blend"))?;
        let (bytes, groups, levels) = self.seal()?;
        let (kernel, entry) = if levels == 0 {
            (pipes.chain, "chain_pose_v2")
        } else {
            (pipes.shared, "pose_v2")
        };
        let data = cast_slice(self.batch.words());
        let actors = cast_slice(&self.instances);
        let [words, instances, poses] =
            self.streams
                .reserve(gpu, &self.rig, [data.len(), actors.len(), bytes])?;
        let [locals, skeleton, attachments, colors, vertices, indices] = tables;
        let stream = Self::draw_stream(
            &self.indices,
            vertices,
            indices,
            instances,
            self.instances.len() as u32,
            draw.size,
        )?;
        let inputs = &mut self.streams;
        let read = |slot, id: GpuBufferId| DrawBinding {
            slot,
            resource: Resource::ReadBuffer(id.range()),
        };

        let _ = gpu.frame(|frame| {
            inputs.upload(frame, [(words, data), (instances, actors)])?;
            frame.dispatch(
                kernel,
                &ComputeDispatch {
                    groups: [groups, 1, 1],
                    bindings: &[
                        read(0, words),
                        read(1, locals),
                        read(2, skeleton),
                        DrawBinding {
                            slot: 0,
                            resource: Resource::WriteBuffer(poses.range()),
                        },
                    ],
                },
            )?;
            frame.custom_pass(
                pipeline,
                draw.targets,
                &CustomDrawPass {
                    program: pipes.program,
                    size: draw.size,
                    blend: draw.blend,
                    draws: &[stream],
                    vertex: &[
                        read(0, poses),
                        read(1, attachments),
                        read(2, colors),
                        read(3, words),
                        DrawBinding {
                            slot: 0,
                            resource: Resource::Uniform(bytes_of(&self.params)),
                        },
                    ],
                    fragment: &[DrawBinding {
                        slot: 0,
                        resource: Resource::Sampled {
                            texture: draw.atlas.key(),
                            sampler: draw.sampler.key(),
                        },
                    }],
                },
            )
        })?;
        inputs.commit();
        Ok(Some(Submission {
            poses: BufferRange {
                bytes: bytes as u32,
                ..poses.range()
            },
            groups,
            entry,
        }))
    }

    fn seal(&mut self) -> Result<(usize, u32, u32), Error> {
        let count = self
            .batch
            .pose_count()
            .checked_mul(self.rig.bones.len())
            .ok_or(Error::InvalidLimits)?;
        let words = self.batch.words();
        let needs_directory = words[0].x == 0.;
        if count > 65535 * 64
            || (needs_directory && words.len() + self.batch.pose_count() > 1 << 24)
        {
            return Err(Error::InvalidLimits);
        }
        let (groups, levels) = self.batch.finish(self.params.levels);
        Ok((count * size_of::<PackedPose>(), groups, levels))
    }

    fn draw_stream(
        index_data: &[u32],
        vertices: GpuBufferId,
        indices: GpuBufferId,
        instances: GpuBufferId,
        instance_count: u32,
        size: [u32; 2],
    ) -> Result<DrawStream<'_>, Error> {
        Ok(DrawStream {
            vertices: vertices.range(),
            vertex_stride: size_of::<SpineVertex>() as u32,
            indices: Some(IndexStream::from_buffer(
                cast_slice(index_data),
                indices.range(),
                IndexFormat::U32,
            )?),
            instances: Some(instances.range()),
            instance_stride: size_of::<SpineInstance>() as u32,
            instance_count,
            scissor: Rect::full(size),
        })
    }

    /// A foreign device leaves the batch usable. On the owning device release
    /// is terminal and idempotent, even if an individual handle has expired.
    pub fn release<G: GpuDevice>(&mut self, gpu: &mut G) -> Result<(), Error> {
        release_owned(
            self.owner.check(gpu),
            &mut self.tables,
            self.streams.drain(),
            |id| gpu.release_buffer(id),
        )
    }
}

fn release_owned<T>(
    owner: Result<(), Error>,
    tables: &mut Option<[T; 6]>,
    streams: impl Iterator<Item = T>,
    mut release: impl FnMut(T) -> Result<(), Error>,
) -> Result<(), Error> {
    owner?;
    let Some(ids) = tables.take() else {
        return Ok(());
    };
    let mut result = Ok(());
    for id in ids.into_iter().chain(streams) {
        result = result.and(release(id));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn foreign_release_preserves_all_handles_and_cleanup_keeps_first_error() {
        let mut tables = Some([0, 1, 2, 3, 4, 5]);
        let mut streams = vec![8, 7, 6];
        let mut released = Vec::new();
        let mut attempt = |owner| {
            release_owned(
                owner,
                &mut tables,
                std::iter::from_fn(|| streams.pop()),
                |id| {
                    released.push(id);
                    match id {
                        1 => Err(Error::InvalidLimits),
                        7 => Err(Error::Full),
                        _ => Ok(()),
                    }
                },
            )
        };
        let foreign = Error::Graphics("foreign graphics device");
        assert_eq!(
            attempt(Err(foreign)),
            Err(Error::Graphics("foreign graphics device"))
        );
        assert_eq!(attempt(Ok(())), Err(Error::InvalidLimits));
        assert_eq!(attempt(Ok(())), Ok(()));
        assert_eq!(released, (0..9).collect::<Vec<_>>());
    }
}
