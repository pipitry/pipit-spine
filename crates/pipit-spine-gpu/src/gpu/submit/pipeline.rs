use pipit_gpu::{pshd::*, *};

/// Trusted, offline PSHD packages. No reflection-derived host layouts.
pub struct Shaders<'a> {
    shared: ComputeKernel<'a>,
    chain: ComputeKernel<'a>,
    stages: [Shader<'a>; 2],
    layouts: [Layout; 2],
}

impl<'a> Shaders<'a> {
    pub fn parse(
        shared: &'a [u8],
        chain: &'a [u8],
        vertex: &'a [u8],
        fragment: &'a [u8],
    ) -> Result<Self, Error> {
        let read = |slot, bytes| Binding {
            kind: Kind::ReadBuffer,
            slot,
            bytes,
        };
        let compute = Layout::new(
            Stage::Compute,
            [64, 1, 1],
            vec![
                read(0, 16),
                read(1, 16),
                read(2, 4),
                Binding {
                    kind: Kind::WriteBuffer,
                    slot: 0,
                    bytes: 16,
                },
            ],
        )
        .map_err(Error::Shader)?;
        let vertex_abi = Layout::new(
            Stage::Vertex,
            [0; 3],
            vec![
                read(0, 16),
                read(1, 16),
                read(2, 16),
                read(3, 16),
                Binding {
                    kind: Kind::Uniform,
                    slot: 0,
                    bytes: 16,
                },
            ],
        )
        .map_err(Error::Shader)?;
        let sampler = Binding {
            kind: Kind::Sampler,
            slot: 0,
            bytes: 0,
        };
        let fragment_abi =
            Layout::new(Stage::Fragment, [0; 3], vec![sampler]).map_err(Error::Shader)?;
        let shaders = Self {
            shared: ComputeKernel::parse(shared, "pose_v2", &compute)?,
            chain: ComputeKernel::parse(chain, "chain_pose_v2", &compute)?,
            stages: [
                Shader::from_bytes(vertex).map_err(Error::Shader)?,
                Shader::from_bytes(fragment).map_err(Error::Shader)?,
            ],
            layouts: [vertex_abi, fragment_abi],
        };
        shaders.program().select(&FORMATS)?;
        Ok(shaders)
    }

    pub fn program(&self) -> Program<'_> {
        Program {
            vertex: StageSpec {
                entry: "spine_vertex_v3",
                shader: &self.stages[0],
                layout: &self.layouts[0],
            },
            fragment: StageSpec {
                entry: "spine",
                shader: &self.stages[1],
                layout: &self.layouts[1],
            },
        }
    }

    /// Cache one pair of compute kernels and four blend pipelines across rigs.
    pub fn with_pipelines<G: GpuDevice, R>(
        &self,
        gpu: &mut G,
        run: impl FnOnce(&mut G, &Pipelines<'_>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        // Reject incompatible packages before allocating any device resources.
        let program = self.program();
        program.select(gpu.formats())?;
        self.shared.select(gpu.formats())?;
        self.chain.select(gpu.formats())?;
        let owner = gpu.identity();
        let mut kernels = Vec::with_capacity(2);
        let mut draws = Vec::with_capacity(4);
        let result = (|| {
            for kernel in [&self.shared, &self.chain] {
                kernels.push(gpu.compute_pipeline(kernel, &[])?);
            }
            use Attribute::*;
            for blend in [
                Blend::Straight,
                Blend::Premultiplied,
                Blend::Add,
                Blend::Multiply,
            ] {
                let id = gpu.custom_pipeline(
                    &program,
                    PipelineDesc {
                        vertex: &[Float3, Float4, Float2],
                        instance: &[
                            Float4, Float4, Float4, Float4, Float4, Float4, Float2, Uint32, Uint32,
                            Float4, Float4, Float4,
                        ],
                        blend,
                        ..Default::default()
                    },
                )?;
                draws.push((blend, id));
            }
            run(
                gpu,
                &Pipelines {
                    owner,
                    program: &program,
                    shared: kernels[0],
                    chain: kernels[1],
                    draws: &draws,
                },
            )
        })();
        let mut cleanup = Ok(());
        for (_, id) in draws {
            cleanup = cleanup.and(gpu.release_custom_pipeline(id));
        }
        for id in kernels {
            cleanup = cleanup.and(gpu.release_compute_pipeline(id));
        }
        result.and_then(|value| cleanup.map(|()| value))
    }
}

pub struct Pipelines<'p> {
    pub(super) owner: DeviceId,
    pub(super) program: &'p Program<'p>,
    pub(super) shared: ComputePipelineId,
    pub(super) chain: ComputePipelineId,
    pub(super) draws: &'p [(Blend, CustomPipelineId<'p>)],
}
