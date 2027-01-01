//! Immutable rig tables and reusable per-frame buffers.
use crate::gpu::streams::{Mirror, capacities};
use crate::spine::bake::BakedRig;
use pipit_gpu::{BufferKind, Error, GpuBufferId, GpuDevice, GpuFrame};

pub(super) fn upload_tables<G: GpuDevice>(
    gpu: &mut G,
    data: [(BufferKind, &[u8]); 6],
) -> Result<[GpuBufferId; 6], Error> {
    let mut ids = Vec::with_capacity(data.len());
    let result = (|| {
        for (kind, bytes) in data {
            let len = bytes.len().try_into().map_err(|_| Error::InvalidLimits)?;
            ids.push(gpu.gpu_buffer(kind, len)?);
        }
        let tables = ids
            .as_slice()
            .try_into()
            .map_err(|_| Error::InvalidLimits)?;
        let _ = gpu.frame(|frame| {
            for (&id, (_, bytes)) in ids.iter().zip(data) {
                frame.write_buffer(id, 0, bytes)?;
            }
            Ok(())
        })?;
        Ok(tables)
    })();
    if result.is_err() {
        for id in ids {
            let _ = gpu.release_buffer(id);
        }
    }
    result
}

#[derive(Default)]
pub(super) struct Streams {
    // Words and instances have CPU mirrors. Poses are written only by the GPU.
    buffers: [Option<GpuBufferId>; 3],
    inputs: [Mirror; 2],
}

impl Streams {
    pub fn reserve<G: GpuDevice>(
        &mut self,
        gpu: &mut G,
        rig: &BakedRig,
        sizes: [usize; 3],
    ) -> Result<[GpuBufferId; 3], Error> {
        let minimum = capacities(rig);
        let mut reserve = |i: usize, kind| {
            let bytes =
                u32::try_from(sizes[i].max(minimum[i])).map_err(|_| Error::InvalidLimits)?;
            if let Some(id) = self.buffers[i] {
                if id.range().capacity >= bytes {
                    return Ok(id);
                }
                // Invalidate before fallible replacement: a retry could acquire a
                // different handle with exactly the old capacity.
                if let Some(input) = self.inputs.get_mut(i) {
                    *input = Mirror::default();
                }
                gpu.release_buffer(id)?;
                self.buffers[i] = None;
            }
            let id = gpu.gpu_buffer(kind, bytes)?;
            self.buffers[i] = Some(id);
            Ok(id)
        };
        Ok([
            reserve(0, BufferKind::Storage)?,
            reserve(1, BufferKind::Vertex)?,
            reserve(2, BufferKind::Storage)?,
        ])
    }

    pub fn upload(
        &mut self,
        frame: &mut impl GpuFrame,
        inputs: [(GpuBufferId, &[u8]); 2],
    ) -> Result<(), Error> {
        for (mirror, (id, prefix)) in self.inputs.iter_mut().zip(inputs) {
            if let Some(bytes) = mirror.stage(prefix, id.range().capacity as usize) {
                frame.write_buffer(id, 0, bytes)?;
            }
        }
        Ok(())
    }

    // Staged inputs stay invalid until the entire frame has been submitted.
    pub fn commit(&mut self) {
        for mirror in &mut self.inputs {
            mirror.commit();
        }
    }

    pub fn drain(&mut self) -> impl Iterator<Item = GpuBufferId> {
        self.buffers.iter_mut().filter_map(Option::take)
    }
}
