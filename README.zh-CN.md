# Pipit Spine

[English](README.md) | 简体中文

这里提供两个独立的 **Spine 4.3** 扩展，适用于 [Pipit Engine](https://github.com/pipitry/pipit-engine)。
两个包互不依赖。选用哪一个，主要取决于骨架需要哪些功能，而不只是最终用什么设备绘制。

## 授权须知

> [!IMPORTANT]
> **每位下游用户都必须持有有效的 [Spine Editor 许可](https://esotericsoftware.com/spine-editor-license)。**
> 原创封装、GPU 批处理、SoA/SIMD 求解器和本地新增代码采用 **MITNC-1.0（MIT + NO CLAUDE License）**。
> Spine Runtimes 派生部分以及 `spine2d` / Spine 4.3 运行时集成严格受
> **Esoteric Software Spine Runtimes License Agreement** 约束。两份许可分别适用于不同部分，不能任选其一。再分发时请保留两份完整声明。

正因授权范围不同，这两个扩展独立托管，不放入仅采用 MITNC-1.0 的 Pipit Engine 主仓。接入前请阅读完整 [LICENSE](LICENSE)。

## 选择扩展

| 扩展包 | 适用场景 | 提供给宿主的能力 |
| --- | --- | --- |
| [`pipit-spine-gpu`](crates/pipit-spine-gpu/README.md) | 使用 Region 附件和单页图集的实时 2D 游戏 | 动画烘焙、独立播放、部件查询与 GPU 蒙皮批次；启用 `gpu` 后可通过任一 Pipit 图形后端提交绘制。 |
| [`pipit-spine-standard`](crates/pipit-spine-standard/README.md) | 需要网格、变形、裁切或约束的骨架，采用纯 CPU 全功能求解 | 输出三角网格；适用的负载可用 SoA/SIMD 批处理，固定帧率的 `CrowdRuntime` 可复用姿态。无图形或 SDL 依赖。 |

例如，要按槽位截取角色手中的武器，可使用 GPU 包。如果动作依赖 IK 约束或网格变形，使用标准包求解，再把三角形交给自己的渲染器。两种方式都由宿主管理纹理。

## 通过 Git 标签引入

两个扩展包通过 GitHub 源码分发，不发布到 crates.io。在 `Cargo.toml` 中保留所需的依赖行。`v0.2.1` 标签可用前，请用 `rev = "<提交 SHA>"` 替换 `tag = "v0.2.1"`。

```toml
[dependencies]
pipit-spine-gpu = { git = "https://github.com/pipitry/pipit-spine", tag = "v0.2.1" }
pipit-spine-standard = { git = "https://github.com/pipitry/pipit-spine", tag = "v0.2.1" }
```

## 图形后端

默认的 `pipit_spine_gpu::gpu` 模块只在 CPU 打包数据，无需图形设备。

- 启用 `gpu` 只增加 `pipit-gpu` 契约依赖。宿主可传入 `pipit-wgpu` 设备，或启用了 `gpu` 的 `pipit-sdl` 设备。
- 启用 `sdl` 会同时启用共享提交器和 SDL3 GPU，保留 `sdl::*` 导入路径和 Metal 示例。需安装 SDL3 开发头文件与库。

宿主和图形后端请统一使用 crates.io 上的 Pipit Engine 0.2.0，以便与渲染器共享同一套 GPU 类型。离线编译着色器请使用 `pipit-shaderc` 0.2.0。

## 本地测试

Rustup 会读取仓库固定的 Rust 1.99.1 工具链。在仓库根目录执行：

```sh
unset CARGO_TARGET_DIR
export SDL_AUDIO_DRIVER=dummy
cargo test --locked --workspace
```

完整检查步骤见 [CONTRIBUTING.md](CONTRIBUTING.md)，离线着色器编译方法见 [GPU 包指南](crates/pipit-spine-gpu/README.md)。

## 问题反馈

**当前阶段暂不接受外部 PR，欢迎通过 GitHub Issue 反馈问题与建议**。请前往 [GitHub Issues](https://github.com/pipitry/pipit-spine/issues)。
