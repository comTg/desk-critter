# CLAUDE.md

desk-critter：跨平台（macOS / Windows）桌面宠物。宠物在桌面和应用窗口上走动、攀爬。两个硬指标：安装包小、运行内存低。

## 工作方式

- 开发的唯一依据是 `docs/plan.md`。按里程碑顺序做，一个里程碑的通过标准全部满足后才进下一个。
- 要改方案，先改 `docs/plan.md`，再改代码。
- 体积、内存、CPU 的结论只认实测，数据记进 `docs/measurements.md`（写明机器、系统版本、构建参数、测量命令）。
- 每个里程碑结束时，把需要人工确认的项（观感、点击手感）列成清单交给用户，不自己判定通过。

## 技术栈

Rust + winit + wgpu，单进程，原生透明窗口。不引入 WebView，不引入游戏引擎。选型理由见 `docs/plan.md` 第二节。

## 目录约定

| 路径 | 放什么 |
| --- | --- |
| `docs/plan.md` | 方案与里程碑 |
| `docs/measurements.md` | 各里程碑的实测记录，M0 起建 |
| `docs/reference/` | 参考图 |
| `docs/showcase/` | README 用的宣传封面、实机截图和短演示；验收原始素材不放这里 |
| `src/` | 应用代码 |
| `src/platform/` | 所有平台相关代码：`macos.rs`、`windows.rs`。其余模块不出现 `cfg(target_os)` |
| `assets/pets/<名字>/` | 运行时资产，编进二进制：`model.glb`、`pet.toml` |
| `art/` | 美术源文件（生成的原始模型、.blend）。体积大，不入库 |
| `tools/` | 构建期脚本（资产检查、打包） |
| `target/`、`dist/` | 构建产物，不入库 |

`docs/showcase/` 用小写短横线命名，只保留 README 正在引用的轻量成品。宣传插画和实机画面分别标注，旧版录屏标注来源；草稿和抽帧留在临时目录。

## 验证命令

M0 建好工程后生效，每次改完都跑：

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

## 代码约束

- 行为逻辑（物理、状态机、平台几何、动画采样）写成不依赖窗口和 GPU 的纯函数，用 `cargo test` 覆盖。
- 新增依赖前后各量一次 release 二进制体积。单个依赖增量超过 300 KB，要在 `docs/plan.md` 的选型表里写明理由。
- 宠物是数据不是代码：换宠物只换 `assets/pets/<名字>/`，不改 `src/`。

## 需要先问用户的事

除全局红线外，本项目另有：

- 安装全局工具（`cargo install`、`brew install`、`rustup target add`）
- 下载外部资产（示例模型、动作库）
- 代码签名、公证、任何形式的对外分发
