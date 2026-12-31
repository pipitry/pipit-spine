//! CPU-only Spine 4.3 extension. No I/O or texture ownership in the runtime.
#![forbid(unsafe_code)]

mod batch;
mod compact;
mod compiled;
mod kernels;
mod segments;
mod simd;
pub use compact::{CompactMesh, CompactVertex, DynamicFrame, DynamicSlot, Output, StaticSlot};
pub use compiled::{CompiledLoop, FrameEvent, Track};
mod crowd;
mod geometry;
mod playback;
mod pool;
pub use crowd::{CrowdRuntime, InstanceDrawRef, Phase, Root, Spawn};
pub use pool::{Geometry, Measure, ParallelSolver};
mod render;
mod sampling;
mod world;

pub use batch::{BatchSolver, Instance, UpdatePlan};
pub use playback::{MixBlend, MixDirection, Sample, set_holding_previous};
pub use render::{Batch, Mesh, SkeletonRenderer, Vertex};
pub use sampling::LoopTrack;
pub use spine2d::*;
pub use spine2d::{
    self as core_runtime, BoundingBoxAttachmentData as BoundingBoxAttachment,
    ClippingAttachmentData as ClippingAttachment, MeshAttachmentData as MeshAttachment,
    PathAttachmentData as PathAttachment, PointAttachmentData as PointAttachment,
    RegionAttachmentData as RegionAttachment, SkinData as Skin,
};
