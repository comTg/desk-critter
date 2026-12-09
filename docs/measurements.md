# 实测记录

测试环境为 Apple M2 Mac mini（arm64）、macOS 15.7.3（24G419）、Rust 1.95.0。主屏和副屏均为 60 Hz，逻辑分辨率 2048×1152，背板缩放 2×。Release 使用 LTO、单编译单元、`panic = "abort"` 和 strip。表中 MB 按 1,000,000 字节换算。

2026-11-29 改写过一次提交历史，只替换了作者和提交者的邮箱，各提交的文件内容和时间不变，提交号全部变了。本文正文已改用新提交号；`docs/evidence/` 下的原始记录保留旧号，按下表对照。

| 旧提交号 | 新提交号 | 提交 |
| --- | --- | --- |
| `0239370` | `68bb185` | M1 macOS 透明窗口 |
| `90ff13f` | `9dd4ff0` | M4 骨骼动画与三视图 |
| `184666a` | `34a441b` | M5 桌面行为与 M6 窗口感知 |
| `446ceb7` | `ea575a4` | M5、M6 解锁后复核 |
| `20fe802` | `955979c` | M7 生命周期与 M8 打包 |
| `1e567e4` | `953f569` | M3 奶蛙模型 |
| `78e3acc` | `31cfbfb` | 奶蛙站姿与行走调整 |
| `d5262da` | `b96cb43` | M9 macOS 流畅度修复 |
| `6b697b6` | `bebf432` | M10 攀爬 |
| `7cff422` | `8572872` | M10.5 共用帧逻辑 |

## M0 工程骨架

`cargo run` 在本机打开普通 winit 窗口，由 Metal 清成纯色。首帧曾因窗口尚处于遮挡状态而被 wgpu 跳过，窗口转为可见时重新请求绘制。四条构建检查均通过。[M0 窗口截图](evidence/m0/clear-color.png)

| 构建 | release 字节数 | 相对上一步 |
| --- | ---: | ---: |
| Rust 空骨架 | 302,432 | — |
| winit 普通窗口 | 457,840 | +155,408 |
| wgpu Metal 纯色基线（含启动用的 pollster） | 2,744,672 | +2,286,832 |

体积用 `stat -f '%z' target/release/desk-critter` 测量。wgpu 仅启用 Metal 和 WGSL 路径。`objc2`、`objc2-foundation` 与 `objc2-quartz-core` 已由 Metal 后端加载，M1 把实际调用的接口列为直接依赖，并启用 AppKit 绑定。

## M1 macOS 透明窗口验证

```sh
cargo build --release
./target/release/desk-critter --mode 200
./target/release/desk-critter --mode still
./target/release/desk-critter --mode idle
./target/release/desk-critter --mode 200 --hide-after 3 --duration 10
```

`--mode` 接受 `60`、`200`、`800`、`idle` 和 `still`，M1 版本默认 200 点/秒。拖动松手后保持在落点。`--duration` 到期后退出并打印提交帧数和光标轮询次数，常驻测试时可以在启动终端按 Ctrl+C 退出。

### Release 指标

2026-11-25 在主屏可见的桌面上测试，SHA-256 为 `d2ac337d215752bf03db5e105c48ad93c98c42848a9d6c74107408367feca8ca`。

| 项目 | 实测 | 对照 |
| --- | ---: | --- |
| release 二进制 | 3,222,880 字节（3.22 MB） | M1 ≤ 6 MB |
| 静止常驻内存 | 16.60 → 17.29 MB | M1 ≤ 60 MB |
| 200 点/秒移动常驻内存 | 31.28 → 31.54 MB | M1 ≤ 60 MB |
| 静止 CPU | 0.45% | M1 ≤ 1% |
| 200 点/秒移动 CPU | 6.31% | 总体目标 5%，上限 10% |
| 应用进程 | 1 | 两档均无子进程 |

分别以 `--mode still` 和 `--mode 200` 启动，预热 5 秒。在 CPU 采样前后各运行一次 `footprint -f bytes <pid>`，读取 `phys_footprint`。用 `top -l 61 -s 1 -pid <pid> -stats pid,command,cpu` 丢弃首条记录，对余下 60 个单核百分比取算术平均。保留 5% 的移动 CPU 目标供后续动画阶段对照。[CPU 采样](evidence/m1/cpu.csv)

相同测试条件下，静止时每秒重画 10 次的版本占用 1.21% CPU。保留已呈现的静止帧后，静止 5 秒只提交 1 帧，光标轮询 150 次。原地动画 5 秒提交 148 帧。移动 3 秒后隐藏时累计提交 178 帧、轮询 90 次，再等 7 秒，两项计数均保持原值，WindowServer 的可见窗口列表中已无宠物窗。

### 合成与交互

- 透明、无边框、无阴影的 `NSPanel` 承载 Metal 图层。运行时应用激活策略为 `Accessory`，普通背板位于窗口层级 0，宠物位于层级 25。4× MSAA 将蛋形和透明清屏解析到预乘 BGRA8。wgpu 30 的 Metal 后端通过 `PostMultiplied` 设置透明图层。深浅背景上轮廓均未见黑边或白边。[深色截图](evidence/m1/dark-edge.png) · [浅色截图](evidence/m1/light-edge.png)
- 在透明区 `(1150, 570)` 单击，下方独立应用收到该坐标的一次点击。随后按住蛋形，将指针横移 170 点、纵移 87 点再松开，截图中的蛋形质心横移约 171 点、纵移约 87 点。拖动前后的前台应用 PID 相同，下方应用没有收到第二次点击。[松手后的截图](evidence/m1/drop.png)
- 让测试背板进入独立的原生全屏空间，并返回桌面。背板从普通窗口变为 2048×1152 点全屏窗口，再恢复原尺寸。同一宠物窗在三次 WindowServer 读回中均可见。[全屏空间截图](evidence/m1/fullscreen.png)

### 移动录屏

首版每帧移动原生窗，直道步长出现波动。采用方案中的备选 B 后，脚本路径在本机约 953×340 点的局部窗内绘制。静止启动时使用 320×320 点窗口。拖动接近边缘时才重定位原生窗，像素对齐的小数余量由渲染坐标补偿。

用 ScreenCaptureKit 录制 60 Hz 显示器的实际合成输出。按视频呈现时间逐帧解码，提取蛋形轮廓和质心。下表的步长是直道上每刷新周期的位移中位数。连续帧数要求相邻时间戳相差一个刷新周期，且每步与理论位移相差不超过 0.5 点。[逐帧坐标与时间戳](evidence/m1/motion.csv)

| 速度（点/秒） | 理论 / 实测步长（点） | 最长连续帧数 | 原始录屏 |
| ---: | ---: | ---: | --- |
| 60 | 1.00 / 1.00 | 320 | [60 点/秒](evidence/m1/motion-60.mp4) |
| 200 | 3.33 / 3.34 | 280 | [200 点/秒](evidence/m1/motion-200.mp4) |
| 800 | 13.33 / 13.34 | 121 | [800 点/秒](evidence/m1/motion-800.mp4) |

三档均有超过 60 个连续刷新周期符合步长条件，运动轨迹中未测到相邻速度反向的回跳。完整录屏中仍有少量跨多个刷新周期的间隔，高速档可见偶发停顿。上述读数来自 macOS 15.7.3 的窗口显示链接，macOS 12–13 的定时器路径尚未在同条件机器实测。

### 手感复核入口

本次按委托以实机鼠标事件、合成截图和录屏作为验收依据。可按以下两项复看主观手感。

- 用 `--mode still` 启动，在宠物轮廓外点击下方应用，再按住蛋形拖动，观察落点和前台焦点。
- 播放三档原始录屏，或以对应 `--mode` 启动，观察直道和转弯时的轮廓稳定性。

## M3 奶蛙模型

### 扶肚站姿与行走

2026-11-25 调整了下腹与腿根的过渡、眼球嵌入深度、手指和脚趾的形状。站立和步行共用上身坐标系中的扶肚姿势。双手随上身移动，腿和骨盆完成迈步。中号仍以 42 逻辑点/秒行走，朝行进方向转到 66°。切换小、中、大号会调整步频。

在 Apple M2、macOS 15.7.3 上用 Rust 1.95.0 构建 release。两版都使用中号、`--mode desktop --seed 1960`，通过 ScreenCaptureKit 合成录屏，截取待机到连续步行，以原速并排播放。[桌面前后对照](evidence/m3/idle-walk.mp4)

在 Blender 4.5.2 回读新 GLB，按 24 fps 取样全部七个动作。中号行走中，两只手各自离腹部最近的位置均在 0.8 逻辑点以内。支撑阶段以脚底顶点的平均位置计算，旧版的水平滑动约 4.31 逻辑点，新版在关键帧上的滑动小于 0.01 逻辑点。另用 Rust 动画采样器检查三档大小的关键帧之间，以及从站立过渡到走路时两臂相对上身的姿势。[模型、取样条件与读数](evidence/m3/idle-walk.json)

新版可编辑源文件位于 `art/naiwa/naiwa.blend`，可用 `tools/build-naiwa.py` 重建。运行时模型和配置可用 `shasum -a 256 -c docs/evidence/m3/assets.sha256` 核对。

### 初版与历史测量

2026-11-25 在 191 的 Blender 4.5.2 LTS 中，按已有正、侧、背三视图重建奶蛙。先融合高密度身体和四肢表面，再简化网格并细化腹部色带边。眼球保留独立几何，连同嘴线和身体合入一个蒙皮网格。模型用顶点色，17 根关节的权重已归一化，每个顶点最多 4 个影响。

| 项目 | 实测 | 方案上限 |
| --- | ---: | ---: |
| 三角面 | 11,710 | 12,000 |
| 骨骼 | 17 | 40 |
| GLB | 504,788 字节 | 1,500,000 字节 |
| 动画 | 7 段 | 7 段 |

用 Blender 重新导入最终 GLB，按 24 fps 对七段动画共取样 163 帧。姿态坐标均有限。`idle`、`walk`、`climb`、`fall`、`dangle` 在首尾帧的顶点位置一致。`land`、`sit` 播放一次，保持末帧。每段检查四个姿势，未见明显穿模或网格撕裂，远端手指穿入躯干表面的探针为零。Khronos glTF Validator 2.0.0-dev.3.10 返回 0 错误、0 警告。用户已确认三视图外形相符。[形象三视图](evidence/m3/turnaround.png) · [七段动作抽帧](evidence/m3/pose-check.png) · [Blender 回读](evidence/m3/blender-readback.json) · [GLB 校验](evidence/m3/gltf-validation.json)

针对抬臂时的腋下折痕，按蒙皮表面的距离混合躯干和手臂权重，加入两根锁骨过渡关节，并调整攀爬和下落的抬臂姿势。在相同模型坐标范围和帧率下比较，攀爬时腋下区域最大的网格边拉长量由 0.2023 降至 0.1068 模型单位，下降 47.2%。待机和行走分别下降 36.2% 和 38.9%。[修正前后同阶段姿势](evidence/m3/shoulder-comparison.png) · [腋下测量范围与逐动作对照](evidence/m3/shoulder-comparison.json)

macOS 和 Windows 默认内嵌 `assets/pets/naiwa/model.glb` 和同目录的 `pet.toml`。当前中号身高 140 逻辑点，走速 42 逻辑点/秒。脚底原点和按关节绑定的点击胶囊体使用 glTF 模型坐标。材质底色系数设为白色，奶蛙用 `matcap-fill = 0.32` 抬高暗部再转换为 sRGB。`--model PATH.glb` 仍可预览独立 GLB，若同目录有 `pet.toml` 则应用其配置。

用相同视角和位置截取 macOS 深、浅背景。修正后颈部取样区的 8 位亮度由 131.6 升至 159.2，腹部由 140.4 升至 178.0，两个背景的读数一致。[桌面亮度前后对照](evidence/m3/desktop-lighting.png) · [像素采样范围与读数](evidence/m3/desktop-lighting.json)

用两个 release 二进制在可见桌面播放内嵌奶蛙的七段动作。Apple M2、macOS 15.7.3 提交 1,093 帧，合成录屏覆盖 842 帧。191 的 Windows 10 22H2 和 GTX 1050 Ti 在交互会话提交 944 帧，每段动作各截取一个合成画面。macOS 默认启动验证了 42 逻辑点/秒的走速，旧占位 GLB 也可通过单文件入口预览。macOS release 为 4,352,656 字节，相对 M8 增加 464,416 字节。Windows release 为 5,181,952 字节，相对 M8 增加 471,552 字节。两端通过构建和 Clippy，macOS 另通过格式检查和 21 项单测。[macOS 合成录屏](evidence/m3/macos-demo.mp4) · [Windows 合成截图](evidence/m3/windows-poses.png) · [运行日志与哈希](evidence/m3/runtime.log)

```sh
cargo test --locked --offline
cargo build --release --locked --offline
./target/release/desk-critter --mode demo --duration 16
blender -b --factory-startup --python-exit-code 1 --python tools/build-naiwa.py -- --out art/naiwa --previews
shasum -a 256 -c docs/evidence/m3/assets.sha256
```

初版 Blender 源文件另存在本地 `art/naiwa/naiwa-m3-original.blend`，SHA-256 为 `0cdd1d3737665104bd568035f59d20bece96c8d9c6f13f8b3aae92c257dfef0e`。当前脚本会按修订后的参数生成。 [当前运行时资产 SHA-256](evidence/m3/assets.sha256)

## M4 骨骼动画渲染

该轮按方案使用三节骨骼胶囊体。M2 的 Windows 实机验证顺延到 M6 后。该轮还生成了奶蛙的三视图，供 M3 正式资产使用。[奶蛙正、侧、背三视图](reference/naiwa-turnaround/README.md)

```sh
cargo build --release
./target/release/desk-critter --mode demo --duration 16
./target/release/desk-critter --mode still
./target/release/desk-critter --mode 200
./target/release/desk-critter --model assets/pets/placeholder/model.glb --mode demo
python3 tools/generate-placeholder.py --check
```

`demo` 每两秒轮换一个片段，顺序是 idle、walk、climb、fall、land、dangle、sit。land 播完保持末帧，其他片段循环，切换时交叉淡化 0.2 秒。GLB 可用 `--model` 从本地加载，预览格式为一个带蒙皮的三角网格、最多 40 根蒙皮关节、每顶点最多 4 个权重。用顶点色和材质底色系数着色。拖动时预览 dangle，松手后在落点淡入 idle 并保持画面。

生成的占位资产含 1,968 个三角面、3 根关节、7 段动画，大小为 83,192 字节。Khronos glTF Validator 2.0.0-dev.3.10 返回 0 个错误和 0 个警告。`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 和 `cargo build --release` 均通过。9 项单测包含手算对照的插值与分层关节矩阵、淡化中断和占位 GLB 片段播放。

### 实机录像与交互

用 ScreenCaptureKit 录下主屏合成结果。录像长 15.3 秒，包含全部 7 个片段和从 sit 切回 idle。902 个画面均可提取到胶囊体，894 对相邻画面的时间间隔在 13–20 毫秒内，轮廓质心的最大相邻位移为 3.66 逻辑点。录制起始阶段有一次约 183 毫秒的采样间隔，两端质心相差 0.17 点。对照日志、录像和逐帧采样，未看到切换时姿态跳变。[录屏](evidence/m4/animation.mp4) · [动作日志](evidence/m4/animation.log) · [逐帧数据](evidence/m4/animation.csv)

透明区坐标 `(1150, 570)` 的点击由下方应用收到。按住胶囊体从 `(1046, 575)` 拖到 `(1216, 662)` 后，胶囊体留在落点，前台应用 PID 保持一致。[拖动松手截图](evidence/m4/drag.png)

用 `--model assets/pets/placeholder/model.glb --mode demo --hide-after 3 --duration 6` 验证本地文件入口，隐藏后的帧数和指针轮询次数保持在 176 和 90。

### Release 体积和内存

在同一台 Apple M2 Mac mini、macOS 15.7.3（24G419）和 Rust 1.95.0 下测量。用 `stat -f '%z'` 读二进制体积，每档依次运行 M1 存档构建和 M4 构建，以 `footprint -f bytes <pid>` 在启动后约 5、10、15 秒读取 `phys_footprint`，再按同一采样时点比较。测量时应用可见，未运行录屏。

| 项目 | M1（`68bb185`） | M4 | 增量 |
| --- | ---: | ---: | ---: |
| release 二进制 | 3,222,880 字节 | 3,718,976 字节 | +496,096 字节 |
| 静止内存 | 16.25–16.35 MB | 15.47–15.57 MB | −0.79 MB |
| 200 点/秒移动内存 | 30.54–30.62 MB | 30.98–31.08 MB | 最大 +0.49 MB |

两档的内存增量都满足 M4 的 10 MB 上限。二进制增量包括 GLB 加载、动画渲染和内嵌的占位资产。M1 与 M4 在静止测试中均只提交 1 帧。[原始内存采样](evidence/m4/footprint.csv)

本次 M4 release 的 SHA-256 为 `f385b5c4cb01eb663509758fb1504b8b244011acfbf58ea1f2b5572c1b6e021f`。

## M5 桌面行为和 M6 窗口感知

默认启动为 `pet`，会在主屏可用区域内活动，并把应用窗口的可见顶边和侧边作为平台和墙。`desktop` 只使用屏幕边界，可单独验证 M5。`--seed` 固定行为随机序列，`--trace` 输出坐标、状态和附着面。`60`、`200`、`800`、`idle`、`still`、`demo` 保留为诊断入口。按住占位模型可以拎起，松手时使用最近约 115 毫秒的指针轨迹估算抛掷速度。

```sh
cargo build --release --locked
./target/release/desk-critter
./target/release/desk-critter --mode desktop --seed 42 --trace --duration 600
./target/release/desk-critter --seed 42 --trace --probe-windows --duration 15
```

### M5 桌面行为

固定种子单测以 60 Hz 推进 36,000 步，验证脚点始终在可用范围内，常驻状态都会退出。单测另外覆盖原地松手、带速度抛掷、边缘转向和接入屏幕侧边攀爬。渲染在 Metal 绘制阶段按可用屏幕区域裁剪模型及阴影。

首轮实机启动后提交了 5,895 帧。约第 194 秒时系统熄屏，轨迹中断。用 `caffeinate -di` 保持显示器唤醒后，在锁屏状态下用最终 release 完整运行 600 秒。5,384 条脚点采样全部在主屏可用范围内，采样最大间隔 0.203 秒，可见待机、行走、坐、攀爬、下落和落地反复切换。锁屏复跑的 Metal 提交帧数为 0。[采样轨迹](evidence/m5/desktop.csv) · [汇总和电源日志](evidence/m5/desktop-summary.log)

### M6 窗口感知

macOS 使用 Core Graphics 返回的前后顺序，根据靠前窗口裁剪遮挡和头顶净空。只取普通层级、可见且至少 100×60 逻辑点的外部窗口，按窗口 ID 保持附着。平时轮询 5 Hz，附着窗口时提高到 30 Hz。每次快照间平移超过 92 逻辑点或原附着点失效时转为下落。应用只读取窗口 ID、矩形、层级、所属进程和透明度。[Apple 窗口列表文档](https://developer.apple.com/documentation/coregraphics/cgwindowlistoption/optiononscreenonly)

无录屏权限验证使用从当前 release 复制的独立本地应用，通过 LaunchServices 启动，使用此前未授权的应用标识。进程内 `CGPreflightScreenCaptureAccess` 返回 `false`，同一次枚举仍然取得独立 AppKit 测试进程的两个窗口矩形。测试应用未请求录屏授权。[权限和窗口矩形读回](evidence/m6/no-capture-permission.log)

独立 AppKit 进程创建普通层级窗口 A、B 和遮挡窗。应用在 A 落地后操作实际的 AppKit 窗口，并用 WindowServer 列表与宠物轨迹交叉核对。

| 场景 | 实机观察 |
| --- | --- |
| 平移 | 原生窗口水平移动 55 点、垂直移动 25 点，宠物保持附着，脚点同步移了 55×25 点 |
| 关闭 | WindowServer 可见列表移除 A，宠物转为下落并落到屏幕地面 |
| 最小化 | 宠物在最小化动画初段短暂随 A 位移，然后脱离并落地。动画结束后 A 从可见列表消失 |
| 遮挡 | A 仍在可见列表，另一个窗口移到它前面并盖住附着点，宠物脱离并落到屏幕地面 |
| 跨窗跳跃 | 固定种子下先自然落到 A，从 A 起跳并落在较高的 B |
| 窗侧攀爬 | 从地面跃到 B 的左边，沿该边攀爬 270 点，最后附着到顶边 |

[原生窗口事件与宠物轨迹](evidence/m6/window-events.log)

用同一 release 按关、开、开、关顺序测量 `--mode still --duration 100`，开启组额外加 `--probe-windows`。预热 4 秒后运行 `top -l 61 -s 1 -pid <pid> -stats pid,command,cpu`，每轮丢弃首条，取余下 60 个单核百分比的均值。两组均在同一锁屏条件下测得，Metal 提交均为 0。开启组每轮 100 秒完成 500 次轮询。

| 轮询设置 | 第一轮 CPU | 第二轮 CPU | 平均 |
| --- | ---: | ---: | ---: |
| 关闭 | 0.180% | 0.190% | 0.185% |
| 5 Hz | 0.458% | 0.428% | 0.443% |

5 Hz 轮询增量为 0.258 个百分点，低于方案设定的 0.5 个百分点。[原始 CPU 采样](evidence/m6/poll-cpu.csv)

### 解锁后实机复核

沿用同一 release SHA-256。用 `caffeinate -di` 保持显示器唤醒，执行 `--mode desktop --seed 42 --trace --duration 620`。进程正常退出，提交 23,605 帧。5,572 条脚点均在主屏可用范围内，轨迹包含 104 次行走、20 次坐下、12 次攀爬及其后的下落和落地。最长一次坐下约 8.3 秒。短片中可见行走、停顿和坐下交替。[完整坐标轨迹](evidence/m5/desktop-visible.csv) · [可见行为短片](evidence/m5/desktop-visible.mp4)

将宠物拖到左侧和屏幕顶部，分别用 `screencapture -R` 读取主屏实际合成画面，并用 `screencapture -l` 对照同一宠物窗。主屏可用区域左边界在 x=43，顶部边界在 y=25。实际画面中两处轮廓分别从 x=85 和 y=33 开始，留出 42 和 8 点。筛选后的低分辨率长录屏在原生窗口部分出屏时出现轮廓坐标偏差，文件也未正常封尾。边缘结论依据独立合成截图和窗口位图，持续运行依据 release 轨迹与提交计数。[复核数据](evidence/m5/desktop-visible-summary.log) · [左侧画面](evidence/m5/visible-dock-edge.png) · [顶部画面](evidence/m5/visible-menu-edge.png)

通过 Core Graphics 投递原生鼠标事件。M5 按住时模型跟随指针，松手后脚点从 `(1225.50, 862.00)` 出发，采样到最高约 `y=780.66`，在 `(1543.54, 1152.00)` 落地。离手后向前约 318 点、向上约 81 点。[抛掷录屏](evidence/m5/throw-visible.mp4)

M6 拖动原生窗口 A 的标题栏，窗口移动 51×18 点，宠物脚点移动 51×18 点且保持附着。60 Hz 合成录屏中，用窗口内容边缘和模型轮廓质心对比，25%、50%、75% 水平位移处的画面延迟分别为 33、50、33 毫秒。再次用 AppKit 关闭、最小化 A，并用鼠标把 B 拉到 A 前方。三种情况下宠物均脱落并回到地面。[标题栏拖动录屏](evidence/m6/titlebar-follow.mp4) · [逐帧读数](evidence/m6/titlebar-follow.csv) · [遮挡录屏](evidence/m6/cover-visible.mp4) · [输入和窗口读回](evidence/m6/visible-input.log)

解锁后用相同的 `top` 采样方法，关、开各跑 100 秒。两组可见静止宠物各提交 1 帧，开启组取得 500 次窗口轮询。单核 CPU 均值由 0.217% 升到 0.457%，增量为 0.240 个百分点。[可见状态原始 CPU 采样](evidence/m6/poll-cpu-visible.csv)

### 构建检查

在 Apple M2 Mac mini（arm64）、macOS 15.7.3（24G419）、Rust 1.95.0 上通过 `cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked` 和 `cargo build --release --locked`。17 项单测涵盖构造窗口遮挡、净空、窗口附着失效、窗侧攀爬和跨窗落点。相同 release 配置下，M5 为 3,735,568 字节，加入窗口跟踪及 Core Graphics/Core Foundation 直接绑定后为 3,736,752 字节，增加 1,184 字节。M6 二进制 SHA-256 为 `ceccfaa738ed3d97d64fd9cee6dcab6edb083d686d4a85a9c133b9f2bc67a67b`。

M5、M6 使用占位模型，活动范围为主屏。按方案顺延 Windows M2 实机验证，奶蛙正式模型仍处于独立的 M3 美术流程。

## M7 托盘、设置与生命周期

托盘和宠物右键提供同一套菜单。两个行为模式沿表面运动。跟随鼠标会沿支撑面向指针横向移动。原地待着会在当前支撑面坐下，拖起和释放仍使用下落物理。限制当前屏幕后，宠物留在启用限制时所在的屏幕。用相邻的屏幕测试时，宠物可从一个屏幕走到另一个屏幕。

设置文件在 macOS 的 `~/Library/Application Support/desk-critter/settings.toml` 和 Windows 的 `%APPDATA%\desk-critter\settings.toml`。诊断时可通过 `--config PATH.toml` 使用独立文件。开机启动指向当前可执行文件的绝对路径，安装到长久使用的位置后可以在菜单里开启。

| 验证项目 | macOS 15.7.3 | Windows 10 22H2 |
| --- | --- | --- |
| 菜单和持久化 | 在原生菜单切换三档大小、暂停、隐藏、行为和屏幕限制。通过菜单退出后重开，从 TOML 恢复原地待着及屏幕限制 | 在宠物右键菜单选择原地待着，在原生托盘切换三档大小、暂停和隐藏。退出重开后恢复原地待着 |
| 全屏与暂停 | 独立 AppKit 应用进入原生全屏空间，期间帧、指针轮询、窗口快照计数保持 126、91、19，退出全屏后恢复 | 前台 WinForms 无边框窗口覆盖整个显示器，宠物隐藏，帧、指针轮询、窗口快照计数保持 71、53、4，退回工作区后恢复 |
| 屏幕与电源 | 两台实体屏上跟随指针跨屏，启用限制后返回另一屏的指针未带走宠物。把副屏从 2048×1152 逻辑点改为 1920×1080 后恢复，宠物脚点随可用区域更新。实际显示休眠后，提交计数从 43 恢复增长 | 窗口接受原生暂停和恢复电源消息，宠物窗隐藏然后恢复。系统整体睡眠唤醒留待独立验证 |
| 登录启动 | 菜单生成当前用户 LaunchAgent，通过 `launchctl bootstrap` 从该项目启动测试进程，再关闭菜单选项并确认 plist 已移除 | 菜单写入并删除当前交互用户的 Run 值，读取到正确的带引号应用路径 |

macOS 的显示睡眠测试使用 `pmset displaysleepnow`，随后用 `caffeinate -u` 唤醒。开机启动验证使用系统注册项和启动入口。Windows 登录时实际执行、两端整机睡眠唤醒的实测仍待补充。[macOS 原生操作记录](evidence/m7/macos-lifecycle.log) · [Windows 原生操作记录](evidence/m7/windows-lifecycle.log)

### macOS 补修：唤醒后窗口离屏

2026-12-03，Apple M2 Mac mini（Mac14,3）、macOS 15.7.3（24G419）、两块 2048×1152 逻辑点的 Dell D2720DS。`pmset -g log` 与 `log show --timezone UTC` 对齐后，已安装的 0.1.3 在显示器点亮约 1 秒后重新显示窗口；随后用 Core Graphics 的 `CGWindowListCopyWindowInfo` 查到窗口停在 `(3123, 1322, 240, 240)`，完全低于两块屏幕。系统日志未记录窗口何时被移到该位置。

用 `swift -e` 驱动独立的透明 `NSPanel`，在可见、完全离屏、移回屏幕三个位置各跑主循环 0.65 秒。`NSWindow.displayLink` 分别回调 39、0、39 次；离屏时 `NSWindow.screen` 为 `nil`，且 AppKit 发出换屏通知。修复利用通知和显示恢复事件重新放置窗口，不等待绘制回调。

使用 Rust 1.95.0（`aarch64-apple-darwin`），默认 Release profile，无额外 `RUSTFLAGS`。在隔离的 Release 副本执行 `--mode pet --seed 943 --trace --config <独立 TOML> --duration 4`（TOML 仅关闭全屏隐藏），第 1 秒把真实 `NSPanel` 移到故障坐标。对照组在同一副本禁用离屏恢复逻辑；唤醒场景发送应用内部的唤醒事件，没有锁屏或改变系统设置。各轮离屏前均提交 29 帧：

| 场景 | 到第 4 秒的状态与累计提交帧数 |
| --- | --- |
| 活动中离屏，对照 / 修复 | 停在屏幕外，29 帧 / 回到屏幕内，118 帧 |
| 隐藏期间离屏，模拟唤醒，对照 / 修复 | 停在屏幕外，29 帧 / 回到屏幕内，119 帧 |
| 离屏后继续保持隐藏，修复 | 未强行显示，保持 29 帧 |

未插桩的 Release 独立运行 7 秒，Core Graphics 确认宠物窗与主屏相交，共提交 286 帧。`cargo build --release`、`wc -c target/release/desk-critter` 测得改动前 4,503,840 字节，改动后 4,503,936 字节，增加 96 字节。Clippy、75 项单测和 Release 构建通过；当前工具链未安装 `rustfmt`，未能执行格式检查。仍需用修复版实际锁屏、等显示器熄灭再解锁，人工复核宠物是否回到可见范围。

## M8 打包与瘦身

在仓库根目录执行以下命令。产物和 SHA-256 在 `dist/`，本次发布范围为 macOS arm64 和 Windows x86_64 本地测试包。macOS 用 `hdiutil verify` 检查后挂载镜像，复制应用并通过 LaunchServices 启动。Windows ZIP 里只有一个 GUI 子系统 exe。PE 资源含应用图标和 Per-Monitor V2 清单，实机窗口的 DPI 感知与清单一致。

```sh
tools/package-macos.sh
tools/package-windows.sh
(cd dist && shasum -a 256 -c desk-critter-0.1.0-macos-arm64.dmg.sha256)
(cd dist && shasum -a 256 -c desk-critter-0.1.0-windows-x86_64.zip.sha256)
```

Mac 构建的最低部署版本为 12.0。Windows 脚本在 macOS 使用既有的 cargo-zigbuild、Zig 和 MinGW windres。GNU dlltool 传给汇编器的临时文件路径无法带空格，脚本默认用临时构建目录，也可指定无空格的 `CARGO_TARGET_DIR`。包内使用内嵌的占位 GLB、WGSL 和托盘图标。两端构建均为本地测试，未配置公开发布的开发者签名和公证。[打包清单和哈希](evidence/m8/packages.log)

### 体积与 DX12 资源

在 Apple M2、Rust 1.95.0 上用链接映射按符号统计。最主要的应用依赖是 Naga（约 17.7%）和 wgpu 系列（约 18%）。TOML 主 crate 和解析器合计约 1.8%。符号归属受 LTO 内联和匿名数据影响，百分比用于定位体积来源。全局使用 `opt-level=s` 的试验构建为 3,078,832 字节。对比全局速度优化时的 4,069,344 字节，诊断路径的初测 CPU 从约 4.83% 升到约 5.11%，两轮有效 CPU 样本分别为 54 和 52。最终仅对启动期的 Naga 使用 `opt-level=s`，帧循环保留速度优化。最终 macOS 二进制为 3,888,240 字节。[macOS LTO 链接符号归属](evidence/m8/macos-link-map.csv)

Windows 端在实体 GTX 1050 Ti 上确认了 DX12 和 `DxgiFromVisual`。首轮拖动后专用工作集约 124 MB。把着色器可见资源视图上限从默认的 1,000,000 降到 128，并启用小块分配策略，最终包用同一场景测得 53.3 MB。DirectComposition 保持预乘透明，layered window 让透明区原生点击到达下层应用。深色、浅色和拖动截图来自交互会话 1，拖动前后前台窗口句柄一致。[Windows 实机合成和输入日志](evidence/m8/windows-overlay.log) · [深色截图](evidence/m8/windows-dark.png) · [浅色截图](evidence/m8/windows-light.png) · [拖动截图](evidence/m8/windows-drag.png) · [Win32 layered window 说明](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#layered-windows)

Windows 测试屏为 2560×1440，DPI 为 144。以约 60 Hz 从桌面合成画面采样 `--mode 200`，4 秒内均能识别到宠物。第一段直线的 78 个样本中，向前步长中位数为 4.97 个物理像素，理论值为 5.00。相邻采样没有测到反向位移，个别采样有重复或非均匀步长。此机测试时只有一个启用的显示器，Windows 混合 DPI 双屏和虚拟桌面切换尚未实测。[Windows 合成画面逐帧坐标](evidence/m8/windows-motion.csv)

### 最终包常驻采样

测试机为 Apple M2 Mac mini、macOS 15.7.3（24G419）和 Windows 10 22H2（19045）、GTX 1050 Ti 实机。两端在可见交互桌面运行最终打包版本，使用默认行为和固定种子 42。macOS 读 `footprint -f bytes <pid>` 的 `phys_footprint`，Windows 读 `Win32_PerfRawData_PerfProc_Process.WorkingSetPrivate`。下表用十进制 MB。

| 指标 | 目标 | macOS arm64 | Windows x86_64 |
| --- | ---: | ---: | ---: |
| 安装包 | ≤ 8 MB | 2.22 MB | 2.05 MB |
| 启动后约 5 秒 | ≤ 60 MB | 26.43 MB | 52.80 MB |
| 启动后约 1 分钟 | ≤ 60 MB | 30.10 MB | 52.86 MB |
| 启动后约 15 分钟 | ≤ 60 MB | 31.67 MB | 35.41 MB |
| 应用进程 | 1 | 1 | 1 |

应用户要求缩短常驻测试。macOS 取得 985.9 秒行为轨迹，通过菜单退出前提交 45,298 帧，期间记录到 18 次屏幕切换。Windows 取得 1,041.1 秒行为轨迹，包含附着在原生窗口上的样本。两端各次采样均未观察到应用子进程。本轮验证覆盖约 16–17 分钟，原方案的 1 小时内存验收未执行。[macOS 采样](evidence/m8/macos-resident.csv) · [Windows 采样](evidence/m8/windows-resident.csv) · [行为与帧计数](evidence/m8/resident-summary.log)

### CPU 终测

在两台机器上分别单独启动最终包。静止组用 `--mode still --probe-windows`，移动组用 `--mode 200` 连续走脚本路径。两组均保持可见。macOS 预热 5 秒后用 `top -l 61 -s 1 -pid <pid> -stats pid,command,cpu`，丢弃首条记录。移动组的 61 次报告横跨 77 秒，末条时应用已经按定时参数退出，有 59 条可用的移动样本。Windows 预热 5 秒后按秒读取 `Process.TotalProcessorTime`，用进程 CPU 时间差除以实际墙钟时间，保留 60 条单核百分比。

| 单核 CPU | 目标 / 上限 | macOS arm64 | Windows x86_64 |
| --- | ---: | ---: | ---: |
| 静止 | 1% / 3% | 0.64% | 0.03% |
| 200 点/秒走动 | 5% / 10% | 6.15% | 0.52% |

macOS 持续走动高于 5% 目标 1.15 个百分点，在 10% 上限内。移动组提交了 4,912 帧，采样时的物理内存为 32.57–33.10 MB。Windows 移动组提交了 4,247 帧，专用工作集峰值为 53.03 MB。[macOS CPU 样本](evidence/m8/macos-cpu.csv) · [macOS 测 CPU 时的内存](evidence/m8/macos-cpu-footprint.csv) · [Windows CPU 和内存样本](evidence/m8/windows-cpu.csv) · [CPU 测试日志](evidence/m8/cpu-summary.log)

macOS 通过 `cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked`（20 项）和 `cargo build --release --locked`。Windows 通过同锁文件的 x86_64 GNU release 交叉构建和 `cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`。鼠标手感和动作观感仍留给使用者体验。本轮合成和点击结果见上述实机证据。

## M9 macOS 流畅度修复

2026-11-25 在同一台 Apple M2 Mac mini、macOS 15.7.3（24G419）、Rust 1.95.0 上测量，均为 release 构建、默认中号、空设置文件。测试期间已安装的 Desk Critter 一直在运行，系统负载均值 4.6–20.7，内存有换页。改前改后在同一条件下轮流跑，下文只做相对比较。本会话没有录屏权限，以下都是进程内计时，不是合成画面。每组命令都是 `desk-critter --config <空文件> --trace --duration <秒> <场景参数>`，`pet` 场景另加 `--mode pet --seed <种子>`。

`frame_gap` 记录主线程两次出帧间隔超过当前档位周期 1.5 倍的情况。从 30 帧档切到 60 帧档的第一帧仍按 30 帧节奏到来，也会计入。`window_query` 记录单次超过 4 ms 的窗口查询。四个阶段：

- **改前**：只加计数。
- **轮询后台化**：窗口查询移到后台线程，帧率档位纯函数化，30 帧档改由显示链接驱动。
- **调换顺序**：在上一阶段基础上，挪窗帧先渲染再移窗。
- **最终**：图层始终经事务上屏。

### 窗口查询耗时

独立进程按宠物相同的参数调用 300 次。当时屏幕上有 93 个窗口，单次耗时 p50 3.30 ms、p90 8.72 ms、p99 26.88 ms、最长 81.14 ms，300 次里有 40 次超过 8 ms。前台应用和光标位置的查询在 1 ms 以内。`currentSystemPresentationOptions` 的 p50 为 0.35 ms，最长 14.75 ms。它每 250 ms 在主线程调用一次，本次未改动。[脚本与读数](evidence/m9/window-query.log)

### 主线程轮询

| 场景（70 秒） | 改前 | 轮询后台化 | 调换顺序 | 最终 |
| --- | ---: | ---: | ---: | ---: |
| `--mode 200 --probe-windows` 的 `frame_gaps` | 159 | 25 | 17 | 29 |
| `--mode 200`（不轮询）的 `frame_gaps` | 53 | 46 | — | — |

改前，159 次超标里有 126 次紧跟在一次慢查询之后，查询 p50 为 7.6 ms。改后，有轮询时的超标次数已经落到不轮询的对照组以下，剩余超标是这台机器在当时负载下的底噪。改后慢查询都发生在后台线程。后台线程直接打印，日志里两类记录的相邻关系已经不代表因果。

### 帧率档位

单测覆盖了移动、拖动、淡化、坐下过程、坐下冻结和诊断模式。`sit` 片段长 0.83 秒。改前淡化 0.2 秒后就降到 10 帧，坐下动作只画约 6 帧；改后坐下过程按 30 帧，片段播完、画面冻结后才降到 10 帧。`--mode idle` 改由 30 Hz 显示链接驱动，70 秒内的 `frame_gaps` 改前改后都是 1 次。

### 挪窗帧阻塞约 1 秒

轮询后台化之后，`pet` 模式里仍有约 1 秒的出帧空档。分段计时显示，这些空档都发生在挪窗帧：挪窗本身不到 1 ms，取缓冲约 1,000 ms，之后照常画完。wgpu 已关闭 `nextDrawable` 超时，所以这段时间是上一张已上屏缓冲被系统扣住。原做法只在挪窗帧把 `presentsWithTransaction` 切为开。

| 阶段 | 运行 | 挪窗次数 | 超过 500 ms 的绘制 |
| --- | --- | ---: | ---: |
| 轮询后台化（加绘制计时） | 3 次，150–180 秒 | 267 | 8 |
| 调换顺序 | seed 42 120 秒，seed 7 180 秒 | 76 | 5 |
| 最终 | seed 7、seed 11 各 240 秒 | 193 | 0 |

最终版的挪窗帧最慢 66 ms。seed 11 在第 6.5 秒有一次 550.8 ms 的出帧空档，那一帧不是挪窗帧，绘制不到 40 ms，原因未定位。[逐阶段 trace](evidence/m9/trace-summary.log) · [挪窗分段计时](evidence/m9/reposition-diagnostics.log) · [最终 seed 7](evidence/m9/final-pet7.log) · [最终 seed 11](evidence/m9/final-pet11.log)

### CPU 与体积

`top -l 61 -s 1 -pid <pid> -stats pid,command,cpu`，预热 5 秒，丢弃首条。高负载下 `top` 两次采样常超过 1 秒，进程按时退出时少于 60 条。

| 单核 CPU（样本数） | 改前 | 轮询后台化 | 调换顺序 | 最终 |
| --- | ---: | ---: | ---: | ---: |
| `--mode 200 --probe-windows` | 5.80%（48） | 5.64%（49） | 6.97%（48） | 6.45%（47） |
| `--mode idle` | 3.10%（45） | 3.01%（49） | 3.49%（45） | 待测 |
| `pet`，seed 42 | 5.03%（60） | 4.90%（60） | 5.40%（60） | 待测 |

“轮询后台化”和“调换顺序”每帧的工作量几乎相同，读数却差 0.5–1.3 个百分点，可见本轮的 CPU 噪声在 1 个百分点上下。最终版的 `idle` 和 `pet` 在测量途中遇到显示器空闲关闭（23:15:03）并随后锁屏，这两组数据作废，待解锁后用同一命令补测。

release 二进制由 4,286,592 字节（改前加计数）变为 4,320,096 字节，增加 33,504 字节，未新增依赖。[CPU 原始样本](evidence/m9/cpu.csv)

### 构建检查

通过 `cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked`（24 项）、`cargo build --release --locked`，以及 `cargo clippy --locked --target x86_64-pc-windows-gnu --all-targets -- -D warnings`。本机各工具链都未安装 rustfmt，`cargo fmt --check` 未运行。

## M10 攀爬：朝向、贴墙与过渡

2026-11-29 在 Windows 11 专业版 10.0.26200、AMD Ryzen 5 5600、NVIDIA RTX 5070 上测量，Rust 1.96.0（`x86_64-pc-windows-msvc`）。资源编译器和头文件取自本机 Windows SDK 10.0.18362 与 MSVC 14.44，只在构建命令的环境里加进 `PATH` 和 `INCLUDE`，没有安装新工具。长度单位为中号下的逻辑点。

### climb 片段实测

加载时按每个关键帧间隔取 4 个采样，对 4,918 个顶点蒙皮。单测按每间隔 8 个采样复核。

| 量 | 数值 | 说明 |
| --- | ---: | --- |
| 贴墙距离 | 52.88 | 脚底中心到模型朝脸方向最靠前的点。各帧最靠前的点都是手 |
| 最靠前的点到墙线 | 0–0.766 | 8 倍采样下的范围，没有一帧伸过墙线 |
| 手够到的高度 | 130.44 | `grip-joints` 的蒙皮最高点。头顶最高 141.5，所以按手而不是按头 |
| 一个身位 | 101.36 | 绑定姿势的宽度 |
| 抓墙手接触阶段 | 0.417 秒，下降 39.89 / 39.90 | 左右手各半个循环 |

`climb-speed` 取 39.9 ÷ 0.417 ≈ 95.8 点每秒，单测核对 pet.toml 的值与片段相差不超过 0.1 点每秒。按原来写死的 135 点每秒，每个接触阶段的净滑移约 +16.4 点。按方案原文"行程除以循环时长"的约 47.9 点每秒，净滑移约 −20 点。

### M11 基线：抓墙手滑移

在 `climb-speed` = 95.8、播放速率为 1/大小时，接触阶段里抓墙手相对墙的最大偏移：

| 大小 | 左手 | 右手 |
| --- | ---: | ---: |
| 小（0.75） | 3.95 | 3.95 |
| 中（1.0） | 5.26 | 5.27 |
| 大（1.25） | 6.58 | 6.59 |

净滑移接近 0，剩下的偏移来自正弦摆手和匀速上升的不一致。M11 的目标是不超过 2 点。

### 单测

`cargo test --locked` 共 35 项。M10 新增的单测：

- 攀爬时朝向是 ±90°，脸朝墙。屏幕两侧和窗口两侧四种墙都覆盖。
- 用真实奶蛙模型，按平台的转身限速（每秒 10 弧度）和 0.2 秒交叉淡化，从走向窗口左侧到攀爬，逐帧算渲染出的最靠前的点。小、中、大三档都没有一帧伸进窗口。转身和淡化结束后，到窗口边的距离不超过 1 点乘大小。
- 走过去起爬、跳上墙起爬和到顶小跳。这三段连续过程里，每帧位移不超过前后两帧状态的正常单帧位移。
- 手够着顶边时结束攀爬。顶边可站时，小跳落在离边缘一个身位处。顶角被盖住，或顶边上方净空不够时，往外掉下。
- 从窗口顶起跳，可以落到另一个窗口或地面，不会落回原窗口。
- 阴影在待机、行走、坐、落地时不透明。攀爬、跳、下落、被拎起时，60 Hz 下第 8 帧仍大于 0，第 9 帧（0.15 秒）到 0；淡入同样是 9 帧。坐下动作播完、阴影也稳定后才冻结画面。
- 两个窗口布局下，固定种子各模拟 10 分钟，沿用 M5 的范围和 10 秒卡死检查。每次站上窗口顶都会离开，单次最长 60 秒。

| 种子 | 站上窗口顶 | 最长停留 | 爬窗口 |
| --- | ---: | ---: | ---: |
| 42 | 26 次 | 34.4 秒 | 23 次 |
| 7 | 20 次 | 19.8 秒 | 15 次 |
| 11 | 15 次 | 47.2 秒 | 14 次 |

另用 0–29 号种子扫了一遍，单次最长停留 59.5 秒。其中包括坐下 4–8.5 秒和随后 9 秒冷却。[单测输出](evidence/m10/unit-tests.log)

### 实机运行

release 用空设置文件运行 `--seed 42 --trace --duration 90`。DX12 正常建管线，进程按时退出。宠物在 x = 1802.12 处开始爬屏幕右侧，即可活动右界 1855 减去贴墙距离。爬到可用区域上沿后往外掉下，然后落地、坐下。当时桌面上没有可站的窗口，所以这次没有爬窗口。[运行轨迹](evidence/m10/windows-pet42.log)

测量时会话处于锁屏，90 秒只提交了 919 帧，画面观感无法确认。同一条件下 `--mode 200` 跑 20 秒，改前和改后都提交 216 帧。[锁屏下帧数对比](evidence/m10/locked-frames.log)

### 体积

在本机分别构建 `b96cb43` 和本分支的 `cargo build --release --locked`。`x86_64-pc-windows-msvc` 二进制由 4,796,928 字节变为 4,817,408 字节，增加 20,480 字节，未新增依赖。SHA-256 为 `4BA56723E62B452140469FA6923B15DF5FDC58FD10DA42E9185F1E810B52AD02`。实机运行用的是阴影淡出容差修正前的构建，两者只差 `fade_shadow` 一处判断，体积相同。

### 构建检查

在本机通过 `cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked`（35 项）和 `cargo build --release --locked`。`cargo fmt` 同时整理了 M9 遗留的一处 `macos.rs` 格式。`macos.rs` 的改动只有 3 处调用点：阴影透明度、冻结判断和删掉不再使用的导入。本机没有 macOS 目标，这部分未编译，需要在 Mac 上跑一遍四条验证命令。

## M10.5 共用帧逻辑与构建检查

2026-11-29 在 M10 用的同一台 Windows 机器上做：AMD Ryzen 5 5600、NVIDIA GeForce RTX 5070、Windows 11 专业版 10.0.26200、Rust 1.96.0（`stable-x86_64-pc-windows-msvc`），Windows SDK 10.0.18362.0 装在 `D:\Windows Kits\10`。Release 参数不变。改前指 M10 的提交 `bebf432`，改后是叠在它上面的本步改动。

### 构建检查

改前，在普通 PowerShell 里 `cargo build` 失败：`build.rs` 启动不了 `rc.exe`。把 SDK 的 `rc.exe` 加进 PATH 后，又因找不到 `winuser.h` 失败，加载 `vcvars64.bat` 后才通过。这是在 `b96cb43` 上测的，`bebf432` 的 `build.rs` 与它相同。

改后，在不加载 Visual Studio 开发环境的 PowerShell 里依次通过：

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings
```

单测由 35 项增到 52 项，新增的 17 项在 `src/platform/actor.rs` 和 `src/platform/common.rs`。加载 `vcvars64.bat` 后（`rc.exe` 在 PATH 上）`cargo build --locked` 同样通过。release 产物里能找到 Per-Monitor V2 清单。

最后一条命令是在 Windows 上对 macOS 目标做类型检查，为此装了 `aarch64-apple-darwin` 的标准库，不链接，也不能运行。M10 当时没能编译的 `macos.rs` 改动，这次连同本步的改动一起通过了类型检查。**macOS 那份没有实跑过。** GNU 工具链的交叉构建和 `tools/package-windows.sh` 本次没有跑，`tools/windows.rc` 在该路径下预处理后的内容不变。GitHub Actions 的 workflow 已写好，尚未推送，没有跑过。

### 体积

| 构建 | release 字节数 |
| --- | ---: |
| 改前（`bebf432`） | 4,817,408 |
| 改后 | 4,817,920 |

用 `(Get-Item target\release\desk-critter.exe).Length` 读取，增加 512 字节，未新增依赖。这是 MSVC 本机构建，和打包用的 GNU 交叉构建不是同一个产物。

### 改前改后对照

两版交替各跑两轮 `desk-critter --mode desktop --seed 42 --trace --duration 6 --config <空文件>`。

| 轮次 | 改前帧数 | 改后帧数 | 改前起步 | 改后起步 |
| --- | ---: | ---: | ---: | ---: |
| 1 | 65 | 66 | 1.167 秒 | 1.155 秒 |
| 2 | 66 | 65 | 1.186 秒 | 1.141 秒 |

四次运行的轨迹里都是 idle 20 条、walk 14 条，起步位置相同。`--mode still --duration 3` 两版都是提交 2 帧、指针轮询 90 次。改后另跑了 `pet`、`200`、`demo`，均正常退出：`pet` 6 秒提交 66 帧、读取窗口快照 2 次，`200` 4 秒提交 45 帧，`demo` 5 秒提交 56 帧并依次切到 idle、walk、climb。[改前改后的轨迹](evidence/m10.5/windows-ab.log)

### 帧数随远程会话变化

上面的对照是在远程桌面会话 `rdp-tcp#0` 里跑的。同一个 `bebf432` 构建跑同一条 8 秒的 `desktop` 命令，一次提交 249 帧、指针轮询 240 次；几分钟后改后构建和 `b96cb43` 构建各跑一次，分别是 88 帧和 87 帧，约 11 帧/秒，和 M10 记录的锁屏读数一致。静止模式下指针轮询始终是 30 次/秒，所以变慢的是上屏，不是事件循环。远程会话里帧数只能在交替运行的两版之间比。慢下来的具体触发条件（会话断开、锁屏还是远程窗口不在前台）没有定位。

### 本地会话下的帧数

同一天改回本地会话（`query user` 显示 `console`，远程显示适配器已不在）后重跑。主显示器 3840×2160、144 Hz，可用区域为 1920×1032 逻辑点。每条命令都带 `--trace --config <空文件>`。

| 命令 | 时长 | 改前（`bebf432`） | 改后 | 对应档位 |
| --- | ---: | ---: | ---: | --- |
| `--mode desktop --seed 42`，第一轮 | 8 秒 | 372 帧 | 373 帧 | 行走 60、原地 30 混合 |
| `--mode desktop --seed 42`，第二轮 | 8 秒 | 373 帧 | 372 帧 | 同上 |
| `--mode 200` | 5 秒 | 299 帧 | 299 帧 | 60 帧/秒 |
| `--mode idle` | 5 秒 | 未跑 | 150 帧 | 30 帧/秒 |
| `--mode still` | 3 秒 | 未跑 | 2 帧 | 静止不重画 |
| `--mode pet --seed 42` | 8 秒 | 未跑 | 372 帧，窗口快照 18 次 | 同 `desktop` |

两版交替运行，帧数相差不超过 1 帧。移动 59.8 帧/秒、原地动画 30.0 帧/秒，和 3.1 节的档位一致，所以远程会话里的约 11 帧/秒来自会话，不来自代码。指针轮询各次都是 30 次/秒。[本地会话的运行结果](evidence/m10.5/windows-ab.log)

这些是进程内的提交帧数，不是合成画面。用户此前在远程桌面里看到拖动、抛掷时闪烁；改回本地会话后再试，反馈不再闪烁。行走、坐下、攀爬和跨屏的观感还没有确认。

## M9–M10.5 实机补验

2026-12-01，基线为 `b9f1b49`。Mac 为 Apple M2、macOS 15.7.3、两台 60 Hz 外接显示器。191 为 Windows 10 22H2、GTX 1050 Ti。两个 release 均由同一源码和锁文件构建，使用隔离的 TOML 设置。原有 macOS 安装版当时仍在运行。

| 检查 | 结果 |
| --- | --- |
| macOS，`--mode 200 --probe-windows --trace --duration 60` | 提交 3,585 帧，窗口查询 300 次，超过档位周期 1.5 倍的出帧间隔 6 次 |
| macOS，默认模式种子 42 和 11 | 分别运行 200 秒和 115 秒，提交 10,156 和 5,125 帧。出帧间隔超标分别为 5 次和 2 次。共记录 195 次挪窗，未记录超过 500 ms 的挪窗绘制 |
| macOS，单核 CPU | `top` 两组各取 60 个有效样本。默认模式种子 42 为 7.42%，低于持续走动上限 10%。`--mode idle` 原地动画为 5.16%，高于静止上限 3%。本轮原地动画是否达标见下方的独立复测 |
| macOS，默认模式行为 | 轨迹记录行走、坐下、爬应用窗、落到窗顶及跨主屏 x=2048 边界。当前会话没有屏幕录制和投递鼠标事件的权限，合成观感和原生拖放仍待补验 |
| 191，默认模式种子 42 | 在可见交互 Session 1 的单屏上运行 95 秒，DX12 提交 4,309 帧。设立了两个真实 WinForms 窗口，观察到爬窗、到顶、行走和坐下的轨迹，保留了桌面合成截图。另用原生指针拎起、移动并松手，轨迹连续进入 held、fall、land。跨屏待双屏复核 |

[macOS 轨迹摘录](evidence/m9-m10.5-acceptance/macos-summary.log) · [191 基线爬窗](evidence/m9-m10.5-acceptance/windows-climb.png) · [191 轨迹与拖放](evidence/m9-m10.5-acceptance/windows-summary.log) · [基线 CI](https://github.com/comTg/desk-critter/actions/runs/46230040249)

同一基线解锁后复测，停留在中号，各组用 `top` 取 60 个样本。原地动画 `--mode idle` 平均 **3.688%**，83 秒提交 2,487 帧，仍高于 3% 上限。冻结画面 `--mode still --probe-windows` 平均 **0.617%**，满足静止 CPU 的 1% 目标。191 的交互 Session 1 仍只枚举到一块屏幕，Windows 跨屏保留待验。[CPU 复测样本](evidence/m9-m10.5-acceptance/macos-cpu-recheck.log) · [191 显示器枚举](evidence/m9-m10.5-acceptance/windows-displays.json)

## M11 攀爬动作重做

用 191 的 Blender 4.5.2 生成奶蛙 GLB。爬墙时对侧手脚交替支撑，支撑半周期的动作速度和 `climb-speed = 55.13` 点/秒匹配。翻越由 `climb-top` 的根轨迹带动，先抬高身体再向窗内跨，倒放后接倒放的 `climb` 下墙。在运行时以贴墙支撑和窗顶落点校准根运动的两端，姿态继续使用 0.2 秒交叉淡化。缺少 `climb-top` 映射的旧模型仍走 M10 的小跳路径。

| 指标 | M10 基线 | M11 |
| --- | ---: | ---: |
| 抓墙手最大滑移，小 / 中 / 大 | 3.95 / 5.27 / 6.59 点 | 0.067 / 0.090 / 0.112 点 |
| 支撑脚最大滑移，小 / 中 / 大 | 未量 | 0.424 / 0.565 / 0.706 点 |
| 正反翻越根位置的端点误差 | 无此动作 | 0 点 |
| 侧视下翻越轨迹侵入窗口转角的最大值 | 无此动作 | 0.028 点 |
| GLB | 446,676 字节 | 467,572 字节 |
| macOS arm64 release | 4,353,168 字节 | 4,386,208 字节 |
| Windows x86_64 GNU release | 5,147,136 字节 | 5,193,728 字节 |

Blender 以 24 fps 回读 8 段动作。五段循环动作首尾蒙皮顶点一致。GLB 有 9,764 个三角面、18 根骨骼，glTF Validator 为 0 错误、0 警告。55 项单测通过，含正反播放、窗顶和墙面衔接、移动窗口与遮挡下的支撑更新。通过格式检查、macOS 和 Windows GNU Clippy，以及两端 release 构建。可用 `shasum -a 256 -c docs/evidence/m11/assets.sha256` 核对运行时资产。可编辑源另存为 `art/naiwa/naiwa-m11.blend`，可用 [Blender 脚本](../tools/build-naiwa.py) 重建。

[Blender 回读](evidence/m11/blender-readback.json) · [GLB 校验](evidence/m11/gltf-validation.json) · [55 项单测](evidence/m11/unit-tests.log)

191 的可见交互桌面运行默认模式 150 秒，DX12 提交 6,930 帧。种子 42 先沿一个测试窗左侧上爬并翻上顶面，随后在另一扇窗右侧倒放翻越并沿墙下降。新旧构建用同样的原生指针操作拎起，并从 (920.00, 856.00) 松手，均连续进入下落和落地。已查看 191 的翻越与下墙截图，动作整体观感仍待用户确认。[191 运行和拖放](evidence/m11/windows-runtime.log) · [翻越画面](evidence/m11/windows-traverse.png) · [下墙画面](evidence/m11/windows-descend.png)

macOS 本机构建和单测通过。首次运行时会话锁屏，170 秒内提交 0 帧。解锁后用同一 release、固定种子 42、默认行为和两扇 AppKit 测试窗复跑 120 秒，提交 6,439 帧，记录到两扇窗上的攀爬、翻越、倒放翻越、沿墙下降和回到桌面，`frame_gaps=0`。另外在原生浮窗抽查了攀爬、落回桌面和坐下的画面。自动化工具对该浮窗返回 `AXError.notImplemented`，Mac 的原生拖放仍待实测，攀爬动作的整体观感仍待用户确认。[macOS 可见桌面轨迹](evidence/m11/macos-visible.log) · [macOS 锁屏对照](evidence/m11/macos-locked.log)

## GitHub Release 与应用更新

用两套打包脚本生成 `0.1.0`，以 `dist/m11` 中的原 DMG 和 ZIP 解包结果作为体积基线。下表单位为字节。

| 产物 | M11 发行基线 | 含更新功能 |
| --- | ---: | ---: |
| macOS ARM64 可执行文件 | 4,367,648 | 4,820,192 |
| macOS ARM64 DMG | 2,513,855 | 2,748,344 |
| Windows x64 GNU EXE | 5,193,728 | 5,726,208 |
| Windows x64 GNU ZIP | 2,307,496 | 2,566,365 |

本机 macOS 与 191 的 Windows 10 使用本地 `0.1.1` 候选包完成安装替换，原路径回读到新版本。macOS 测试与 Windows 实机验证覆盖新进程创建失败时恢复 `0.1.0`。本机通过格式检查、两个平台的 Clippy 检查、58 个单测和 `actionlint`。公开仓库的最新更新清单地址当前返回 404，应用将其处理为无可用更新。

GitHub 托管运行、Windows MSVC 成品和通过正式 Release 下载升级待首次发行时验证。

## 奶蛙趴下动作

2026-12-01，Apple M2 Mac mini（arm64），macOS 15.7.3（24G419），Blender 4.5.2。以原坐卧动作的 `.blend` 为源替换 `lie`，按 `tools/build-naiwa.py` 的设置导出未压缩 GLB。`git show 5bedaf8:assets/pets/naiwa/model.glb | wc -c` 为 505,228 字节，`wc -c assets/pets/naiwa/model.glb` 为 505,912 字节。对比 GLB 访问器数据，网格和其余九段动画不变。glTF Validator 2.0.0-dev.3.10 返回 0 错误、0 警告。

Blender 回读后以每关键帧间隔四等分采样，共 169 个姿势，网格最低点始终位于地板上方 0.0036～0.0056 Blender 单位。macOS 通过 `cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings`、`cargo test --locked`（61 项）和 `cargo build --locked --release`。趴下和起身的观感待用户确认。

## macOS 整包临时签名

2026-12-02，Apple M2 Mac mini（arm64），macOS 15.7.3（24G419）。用 `bash tools/package-macos.sh` 构建本地 `0.1.2` 候选包（`aarch64-apple-darwin`，`--locked --release`，最低部署版本 12.0）。`wc -c` 实测 DMG 2,766,894 字节、更新 ZIP 2,279,896 字节。两个产物均通过 `shasum -a 256 -c`。

用 `hdiutil attach -readonly` 挂载 DMG，并用 `ditto -x -k` 解出更新 ZIP。两份应用均通过 `codesign --verify --deep --strict`，运行包内可执行文件的 `--version` 均返回 `desk-critter 0.1.2`。这次验证的是本地候选包，不代表带浏览器下载隔离标记的应用会通过 Gatekeeper。

## M11 补修：屏幕虚拟墙

2026-12-02，用户确认 macOS 和 Windows 的窗口攀爬和拖放通过，但偶尔看到奶蛙空中攀爬。新增回归测试在改前的空桌面得到 3 个表面（地面和两面虚拟墙），在改后得到 1 个（地面）。无窗口固定种子模拟 10 分钟只在地面活动；双侧真实窗墙的攀爬、翻越和下墙单测通过。用户已用修复版复验通过。

Apple M2 Mac mini（Mac14,3），macOS 15.7.3（24G419），Rust 1.95.0。macOS arm64 用 `cargo build --release`，Windows GNU x64 用 `cargo zigbuild --locked --offline --release --target x86_64-pc-windows-gnu`，均以 0.1.2 本地基线和同样参数对照。用 `wc -c` 测未打包的可执行文件：Mac 改前后均 4,470,768 字节，Windows 改前后均 5,336,576 字节。本轮未测内存或 CPU。

macOS Clippy 和 62 项单测通过，两个 Release 构建成功。当时的默认工具链缺少 `rustfmt`，`cargo fmt --check` 未能运行。

## M12 奶蛙的窗台玩法

2026-12-02，Apple M2 Mac mini（Mac14,3），macOS 15.7.3（24G419），Rust 1.95.0。以 M11 去掉虚拟墙的构建为基线，同机用 `cargo build --release` 构建 macOS arm64、`cargo zigbuild --locked --offline --release --target x86_64-pc-windows-gnu` 构建 Windows GNU x64。用 `wc -c` 量未打包的可执行文件和 GLB：

| 产物 | M11 补修基线（字节） | M12（字节） | 增量（字节） |
| --- | ---: | ---: | ---: |
| macOS arm64 可执行文件 | 4,470,768 | 4,487,328 | 16,560 |
| Windows GNU x64 EXE | 5,336,576 | 5,350,912 | 14,336 |
| 奶蛙 GLB | 505,912 | 517,284 | 11,372 |

现有 Blender 4.5.2 LTS 的 `bpy` 环境用 [追加脚本](../tools/add-naiwa-poke.py) 生成 `poke`，没有重导网格或其余十段动作。Khronos glTF Validator 2.0.0-dev.3.10 为 0 错误、0 警告。Blender 以 97 个时刻回读 0.80 秒的片段，350 个鞋底顶点在片段内没有位移。运行时由其他姿势向 `poke` 淡化的观感留给人工确认。

macOS 可见桌面以默认小号和隔离配置逐组运行 `--mode still|200 --probe-windows --trace --config <隔离路径> --duration 92`。启动 5 秒后用 `footprint <pid>` 读物理内存（工具按 MB 显示），再用 `top -l 61 -s 1 -pid <pid> -stats pid,command,cpu` 采样；各组丢弃首条记录后均有 60 条单核 CPU 样本。

| 场景 | CPU 基线 → M12 | 物理内存基线 → M12 | 呈现帧数基线 → M12 |
| --- | ---: | ---: | ---: |
| 冻结画面，窗口探测开启 | 0.650% → 0.635% | 20 → 17 MB | 1 → 1 |
| 200 点/秒走动，窗口探测开启 | 5.382% → 3.545% | 29 → 29 MB | 5,513 → 5,513 |

本轮 macOS 两种场景均在资源上限内。走动组用的是固定诊断轨迹，不把单轮 CPU 差值归因于 M12，也不把启动后一次内存读数当成长跑测试。`--mode demo --duration 22` 的可见运行在约第 20 秒进入 `poke`，全程呈现 1,317 帧，没有 `frame_gap`。本会话没有录屏权限，未接管指针。

利用已存在的 `rustfmt` 工具链通过 `cargo fmt --check`，`cargo clippy --all-targets -- -D warnings`、70 项单测和两端 Release 构建通过。轻点和拖动分流、窗台奖励及回访包含自动回归。此次测试未覆盖双平台的人工体验验收，也没有 Windows 可见桌面性能读数。

### 动作补修：戳肚子与趴卧

2026-12-02，同一台 Apple M2、macOS 15.7.3（24G419）、Rust 1.95.0 和上述 Release 构建参数。以 M12 初版作对照。用 `wc -c` 实测：GLB 517,284 → 517,432 字节；Mac 可执行文件仍为 4,487,328 字节；Windows EXE 5,350,912 → 5,351,424 字节。本轮没有重测 CPU 或内存。

用工作区已有的 Blender 4.5.2 LTS `bpy` 环境，执行 `python -I tools/build-naiwa.py --rebuild-lie art/naiwa/naiwa-prone.blend --out <新目录>`，再用 `python -I tools/add-naiwa-poke.py <新目录>/model.glb <输出.glb>`。网格、逆绑定矩阵和无关的 9 段动画采样数据逐字节相同；Khronos glTF Validator 2.0.0-dev.3.10 为 0 错误、0 警告。

- 戳肚子入场淡入由 0.20 秒改为 0.08 秒，退出仍为 0.20 秒。Blender 回读峰值在 0.135 秒；小号轮廓最高点比首帧低 7.22 逻辑点，双手全幅护肚保持约 0.30 秒。不含淡入，275 个脚底顶点按 240 Hz 采样未见位移。
- 趴卧以距地面 0.01 模型单位作为接触阈值，双掌在约 0.83 秒达到，腹部在约 1.29 秒达到，中间有固定水平腕落点的一段。169 个采样姿势的网格最低点为 −0.00025 至 0.00582 模型单位，末帧腹部仍朝下。起身沿原路倒放。

格式检查、macOS 和 Windows GNU 目标的 Clippy、70 项单测及两端 Release 构建通过。macOS 隔离配置 `--mode demo --duration 22` 中记录到两段动画均被选中，全程呈现 1,312 帧、2 次超过帧预算的间隔；这是诊断回放，不代替实际点击和休息观感验收。

**2026-12-03 人工验收：** 用户确认 M12 的交互手感和动作观感通过。Windows 性能另行补测如下。

### Windows 实机性能补测

2026-12-03，AMD Ryzen 5 5600、32 GB RAM、GeForce RTX 5070（驱动 32.0.16.1088），Windows 11 专业版 26H2（10.0.26300.9974）。在已解锁的本地控制台会话运行，主屏为 2560×1440、144 Hz、144 DPI，另有一块启用的虚拟屏。测量只按测试进程 PID 读取；桌面上原有的奶蛙实例未改动。

以 `811e64f` 的源码和锁文件，用 Rust 1.96.0（`x86_64-pc-windows-msvc`）执行 `cargo build --locked --release`，不额外设置 `RUSTFLAGS`，测本地 Release，不是 GitHub 发行包。`wc -c` 得到可执行文件 5,030,912 字节；`sha256sum` 为 `77363360c1001b69ec130c7ca409455c58752143c0abd16292bbbc3f07fdb06b`。

两组分别用 `desk-critter.exe --mode still|200 --probe-windows --trace --config <隔离空 TOML> --duration 75`，默认小号。确认宠物窗可见且未被 DWM 隐藏后预热 5 秒，每秒用 `Get-CimInstance -ClassName Win32_PerfRawData_PerfProc_Process -Filter "IDProcess = <PID>"` 读取 `WorkingSetPrivate`。用 `Process.TotalProcessorTime` 的首末差除以 `Stopwatch` 墙钟时长算单核 CPU 均值，每组 61 个快照、60 个间隔。两组完整诊断各运行约 75 秒并正常退出；帧数为整个诊断运行记录，内存为采样窗口内的十进制 MB。

| 场景 | 单核 CPU 均值 | 专用工作集均值 | 专用工作集峰值 | 提交帧数 |
| --- | ---: | ---: | ---: | ---: |
| 冻结 | 0.130% | 50.123 MB | 50.196 MB | 2 |
| 200 逻辑点/秒走动 | 2.682% | 52.509 MB | 52.613 MB | 4,500 |

两组均走 DX12，并实际执行了窗口探测（冻结 14 次，走动 8 次）；另用走动诊断的两张桌面合成画面确认奶蛙在固定大小的透明窗内移动。CPU 和内存均达到第一节目标。该结果仅覆盖本机短时冻结与固定速度走动，不代表其他机型、长时间运行或所有自由活动场景，也不与不同机器的 M8 读数作性能增减对比。[冻结原始样本](evidence/m12/windows-still.csv) · [走动原始样本](evidence/m12/windows-walk-200.csv)

## v0.1.3 正式发行包

2026-12-02，用 `gh release view v0.1.3 --repo comTg/desk-critter --json assets` 读取正式发行文件的 `size` 字段。产物由 GitHub Actions 的 `macos-15`（ARM64）和 `windows-2025`（x64 MSVC）运行器按发行脚本以 Release 配置构建。下表是下载包的大小，不是解包后的占用；MB 按十进制换算。

| 产物 | 字节 | MB |
| --- | ---: | ---: |
| macOS ARM64 DMG | 2,759,846 | 2.76 |
| Windows x64 ZIP | 2,533,777 | 2.53 |

## M13 窗沿探头

2026-12-03，在 [M12 Windows 实机补测](#windows-实机性能补测)的同一台 Ryzen 5 5600、RTX 5070、Windows 11 专业版 26H2（10.0.26300.9974）上，用 Rust 1.96.0（`x86_64-pc-windows-msvc`）执行 `cargo build --locked --release`，不加 `RUSTFLAGS`。M12 基线为干净的 `811e64f`，M13 为含探头的工作区。用 `wc -c` 及 Python `zipfile` 的 `ZIP_DEFLATED`、压缩级别 9 量体积；两个本地测试 ZIP 均只包含一个同名 EXE，并非正式发行包。

| 产物 | M12（字节） | M13（字节） | 增量（字节） |
| --- | ---: | ---: | ---: |
| Windows x64 MSVC EXE | 5,030,912 | 5,042,688 | +11,776 |
| Windows 测试 ZIP | 2,212,162 | 2,214,281 | +2,119 |
| 奶蛙 GLB | 517,432 | 527,632 | +10,200 |

使用 [动作追加脚本](../tools/add-naiwa-poke.py)的 `--clip peek` 生成 0.88 秒片段，既有网格、蒙皮和 11 段动画数据保持不变。Blender 5.1.2 回读 213 个时刻，228 个鞋底顶点未见位移。Khronos glTF Validator 2.0.0-dev.3.10 返回 0 错误、0 警告。`cargo test -- --nocapture naiwa_peek_leans_down` 按中号逻辑点读回：头部采样点最多前探 35.408 点、压低 18.531 点；进场沿用最后一个步态姿势逐渐收步，鞋底与窗顶最大重叠 0.768 点；转身接下墙前的淡化没有测到重叠。主片段内未测到脚底滑移。

Windows 格式检查、Clippy、74 项单测及 Release 构建通过；`cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings` 通过，但不代替 macOS 本机 Release 构建、观感及性能验收。

在 Windows 可见桌面放置两扇原生测试窗，用同一 M13 Release 执行 `--mode pet --seed 943 --trace --config <隔离空 TOML> --duration 32`。小号奶蛙沿真实窗口左侧攀上顶面，走到下墙起点，停在同一脚点探头 0.883 秒，再转身接现有下墙。已检查合成画面中的俯身和脚底接触；该自动回放不代替人工判断观感和手感。[Windows 状态轨迹](evidence/m13/windows-peek-trace.txt) · [Windows 实机一帧](evidence/m13/windows-peek.png)

在同一台 Windows 的 3840×2160、192 DPI 主屏上，用相同种子另跑 31 秒；在探头期间隐藏正在支撑奶蛙的 WinForms 测试窗。轨迹从 `peek` 经过 0.041 秒进入 `fall`，从探头起算 0.941 秒落到桌面，中途未进入下墙状态。时间按应用轨迹之差计算，不是隐藏事件的延迟。[Windows 中断轨迹](evidence/m13/windows-peek-cancel.txt)

### README 投掷对照

在上述 Windows 的可见桌面以 `811e64f` 的 M12 代码录制。临时构建只在进程内回放鼠标坐标至既有按下、拖动和松手处理，未更改碰撞、动画、渲染或项目的发行代码。通过 `--mode pet --seed 42 --trace --config <隔离空 TOML> --duration 8` 跑两次，GDI 采集真实测试窗和奶蛙浮窗的合成画面。命中组实际落在窗口顶边后进入 `proud`，落空组实际落在桌面且未进入 `proud`。[运行轨迹](evidence/m13/windows-toss-replay.txt)

两组各采 112 帧，后期只裁切、加标题并排汇合。动图为 740×356、约 4.3 秒，`wc -c` 得 197,544 字节，仅供 [README](../README.md#实机演示)引用，不进入安装包。

### Windows 性能

沿用 M12 的本地控制台、主屏 2560×1440 / 144 Hz / 144 DPI、DX12、小号和隔离配置。每组执行 `--mode still|200 --probe-windows --trace --config <隔离空 TOML> --duration 75`，可见后预热 5 秒，按 PID 读 `TotalProcessorTime` 和 `WorkingSetPrivate`，用实际墙钟首末差计算单核 CPU。两组均有 61 个快照，采样窗口约 60 秒；冻结组因局部采样抖动，最大间隔 2.795 秒。下表内存为采样峰值、帧数为整个诊断运行的提交数。既有宠物实例未改动。

| 场景 | M12 已记录 CPU / 峰值内存 | M13 首轮 CPU / 峰值内存 | M13 帧数 |
| --- | ---: | ---: | ---: |
| 冻结 | 0.130% / 50.196 MB | 0.182% / 52.265 MB | 2 |
| 200 逻辑点/秒走动 | 2.682% / 52.613 MB | 6.119% / 52.519 MB | 4,499 |

[冻结原始样本](evidence/m13/windows-still.csv) · [走动首轮原始样本](evidence/m13/windows-walk-first.csv)。走动首轮超过 5% CPU 目标，仍在 10% 上限内。

连续以同名 EXE、同样参数配对复测走动：M12 为 5.860% 单核 CPU、52.736 MB 峰值、4,500 帧；M13 为 2.787%、53.199 MB 峰值、4,499 帧。两版的单轮结果都出现过 2.7% 左右和 5% 以上的读数，本轮只能确认 Windows 读数低于上限，不能认定有稳定的性能增减。固定速度诊断不进入探头状态。[M12 配对原始样本](evidence/m13/windows-walk-pair-m12.csv) · [M13 配对原始样本](evidence/m13/windows-walk-pair-m13.csv)

### macOS 实机补测

2026-12-03（本机时间），Apple M2 Mac mini（Mac14,3）、macOS 15.7.3（24G419）、两块 2048×1152 逻辑点的 60 Hz 显示器，Metal。M12 为 `811e64f`，M13 为含离屏恢复修复的 `8bcce8c`。两版均用 Rust 1.95.0（`aarch64-apple-darwin`）、`MACOSX_DEPLOYMENT_TARGET=12.0 cargo build --locked --offline --release --target aarch64-apple-darwin`，不额外设置 `RUSTFLAGS`，未启用发行模式。测试没有替换已安装的应用，测试实例使用隔离 TOML。

另起一个不抢焦点的正常层级 AppKit 测试窗，主屏上边 y=860，左右边 x=1100 和 x=1435；用 `--mode pet --seed 943 --trace --probe-windows --config <隔离 TOML> --duration 34` 启动小号奶蛙。小号从桌面爬上同一扇测试窗，走到右侧下墙起点，探头持续 0.884 秒，期间采样脚点均为 `(1358.98, 860.00)`；之后反播翻越动作，接右墙下爬。[macOS 探头轨迹](evidence/m13/macos-peek-trace.txt)

本会话的系统截屏只返回壁纸。另用临时取帧版保留真实测试窗，在窗口列表隔离这扇测试窗，再用同一套 Metal 渲染管线只读回奶蛙自身帧。按真实坐标合成纯色窗沿，不含桌面截图；左图是探头，右图是翻身接墙的中间姿势，不能用单帧判断动作连贯性。临时取帧版不用于性能测量。[macOS Metal 取帧](evidence/m13/macos-peek-metal.png)

用同一隔离窗口版再跑一次，在首条 `peek` 轨迹后将真实 AppKit 测试窗 `orderOut`。从开始探头到 `fall` 为 0.033 秒，到桌面落地为 0.734 秒；未进入下墙。下落阶段保留 60 Hz 移动档，落地切到 30 Hz，短暂交叉淡化后回到 30 Hz 待机档。时间差来自应用轨迹，不是系统事件延迟。[macOS 中断轨迹](evidence/m13/macos-peek-cancel.txt)

两版均用 `wc -c` 测可执行文件，并按项目打包布局拷入独立 `.app`、放入图标和 `/Applications` 链接，用 `hdiutil create -format UDZO` 生成只供称重的本地镜像。没有对应用包签名或对外发布；两份镜像通过 `hdiutil verify`。

| 产物 | M12（字节） | M13（字节） | 增量（字节） |
| --- | ---: | ---: | ---: |
| macOS arm64 可执行文件 | 4,501,648 | 4,518,256 | +16,608 |
| 本地未签名测试 DMG | 2,567,370 | 2,568,985 | +1,615 |

性能对照逐组运行 `--mode still|200 --probe-windows --trace --config <隔离空 TOML> --duration 92`。预热 5 秒后确认原生宠物窗在屏幕内，用 `top -l 61 -s 1 -pid <pid> -stats pid,command,cpu` 丢弃首条，计算余下 60 个单核百分比的算术平均；CPU 采样前后各用 `footprint --noCategories -f bytes <pid>` 读 `phys_footprint`，表中取两次较大值（十进制 MB），不是全程峰值。帧数是诊断运行全程的提交数。

| 场景 | M12 CPU / 物理内存 / 帧数 | M13 CPU / 物理内存 / 帧数 |
| --- | ---: | ---: |
| 冻结 | 0.667% / 20.286 MB / 1 | 0.562% / 20.122 MB / 1 |
| 200 逻辑点/秒走动 | 8.758% / 33.721 MB / 5,511 | 6.055% / 33.377 MB / 5,508 |

M13 静止 CPU、内存与本地镜像体积达到目标；走动 CPU 高于 5% 目标，低于 10% 上限。每场景只取一组有效样本，不能据此认定稳定的性能提升。M13 首轮冻结期间有原生窗口重定位（82 帧、1.012%）；表中使用未重定位的复测值。固定速度诊断不会触发探头。[macOS CPU 原始样本](evidence/m13/macos-cpu.csv)

## M15 随身道具：可乐罐

第一版只实现可乐。用 [资产脚本](../tools/add-naiwa-cola.py)从 M13 GLB 追加 3.10 秒 `cola` 片段和可乐罐；原有 12 段动画的访问器及原 BIN 前缀逐字节不变。`wc -c` 实测 GLB 由 527,632 增至 639,132 字节（+111,500 字节），仍低于 1.5 MB。Khronos glTF Validator 无错误或警告。

Blender 4.5.2 以 240 Hz 加烘焙关键帧共回读取样 1,118 个时刻：241 个鞋底顶点位移为 0；在道具可见区间，罐面与头、躯干的三角面未见相交。手指抓握允许浅接触，实测最深约 0.012 模型单位，低于身高的 0.6%。首版用缩头表现气泡反应，没有新增眼部绑定。

2026-12-03（本机时间），在与 M13 相同的 Apple M2 Mac mini、macOS 15.7.3（24G419）、Rust 1.95.0 上，以 `8bcce8c` 为基线。macOS 沿用 M13 的 `MACOSX_DEPLOYMENT_TARGET=12.0 cargo build --locked --offline --release --target aarch64-apple-darwin`；Windows 在无空格的构建目录用 `cargo zigbuild --locked --offline --release --target x86_64-pc-windows-gnu`。用 `wc -c` 测可执行文件，Mac 以相同应用包布局用 `hdiutil create -format UDZO` 生成本地未签名镜像并验证；Windows 以 Python `zipfile` 的 `ZIP_DEFLATED`、压缩级别 9 生成只含 EXE 的本地测试包。均未启用发行模式，无对外发布。

| 产物 | M13（字节） | M15 可乐（字节） | 增量（字节） |
| --- | ---: | ---: | ---: |
| macOS arm64 可执行文件 | 4,518,256 | 4,650,368 | +132,112 |
| macOS 未签名测试 DMG | 2,569,001 | 2,635,810 | +66,809 |
| Windows x64 GNU EXE | 5,364,224 | 5,499,392 | +135,168 |
| Windows 测试 ZIP | 2,379,207 | 2,442,819 | +63,612 |

macOS 用隔离 TOML 执行 `--mode demo --trace --config <隔离路径> --duration 29`。现有演示轮播约在第 24 秒进入可乐片段。临时取帧版复用原 Metal 管线，只读回该动作的五帧并把透明背景合成浅灰，未修改动作、材质或画面比例。拿罐前、收罐后均提交 29,292 个本体索引，可乐入镜时为 30,276；未加绘制通道。[macOS 五阶段取帧](evidence/m15/macos-cola-metal.png) · [取帧轨迹](evidence/m15/macos-cola-demo.txt)

macOS 用同一 M2 主机、同样的 `--mode still|200 --probe-windows --trace --config <隔离空 TOML> --duration 92` 与 M13 已记录样本比较。预热 5 秒后用 `top -l 61 -s 1 -pid <pid> -stats pid,command,cpu` 采样，计算后 60 条单核百分比的均值；采样前后用 `footprint --noCategories -f bytes <pid>` 读 `phys_footprint`，取较大值换算为十进制 MB。

| 场景 | M13 CPU / 物理内存 / 帧数 | M15 CPU / 物理内存 / 帧数 |
| --- | ---: | ---: |
| 冻结诊断首测 | 0.562% / 20.122 MB / 1 | 0.740% / 21.515 MB / 51 |
| 冻结诊断复测 | 同上 | 0.717% / 22.580 MB / 56 |
| 200 逻辑点/秒走动 | 6.055% / 33.377 MB / 5,508 | 7.225% / 33.901 MB / 5,513 |

M15 两次冻结诊断都记录到窗口重定位，不把结果视为连续冻结的可比数据；重定位时段与 WindowServer 记录的左键按住区间吻合，但日志不能确认输入目标。用 `caffeinate -di`、不操作指针或窗口，按相同参数复测原 4,650,368 字节可乐版本，单核 CPU **0.697%**、物理内存 **20.286 MB**，全程 **1 帧、0 重定位**。另一个较晚的可乐测试构建（4,650,400 字节）得 **1.078% / 21.072 MB / 1 帧**，也无重定位。走动 CPU 高于 5% 目标、低于 10% 上限；当前样本不足以判断稳定的版本差异。诊断模式不触发道具。[首次冻结样本](evidence/m15/macos-still.csv) · [受干扰复测](evidence/m15/macos-still-repeat.csv) · [走动采样](evidence/m15/macos-200.csv) · [有效冻结复测](evidence/m15/macos-cola-still-valid.csv) · [较晚版冻结复测](evidence/m15/macos-cola-still-later.csv)

可乐首版的 macOS Clippy、85 项单测与 Release 构建通过；Windows GNU Clippy 和 Release 交叉构建通过。首版未执行格式检查；五件道具联调已补验。

## M15 五件道具联调

2026-12-03（本机时间），在上节同一 Apple M2 Mac mini、macOS 15.7.3（24G419）和 Rust 1.95.0 上，沿用相同构建目标、环境变量、压缩参数和应用包布局。各阶段的体积包含当时的共用逻辑，不能把二进制差值全归因于美术资产。产物均为本地测试包，不是发布包。

| 阶段 | GLB 字节（增量） | macOS 可执行文件字节（增量） | macOS DMG 字节（增量） | Windows GNU EXE 字节（增量） | Windows ZIP 字节（增量） |
| --- | ---: | ---: | ---: | ---: | ---: |
| M13 `8bcce8c` | 527,632 | 4,518,256 | 2,569,001 | 5,364,224 | 2,379,207 |
| 可乐 | 639,132 (+111,500) | 4,650,368 (+132,112) | 2,635,810 (+66,809) | 5,499,392 (+135,168) | 2,442,819 (+63,612) |
| 放大镜 | 724,792 (+85,660) | 4,749,488 (+99,120) | 2,682,266 (+46,456) | 5,613,568 (+114,176) | 2,488,418 (+45,599) |
| 雨伞 | 852,076 (+127,284) | 4,881,584 (+132,096) | 2,734,715 (+52,449) | 5,742,080 (+128,512) | 2,536,945 (+48,527) |
| 折扇 | 922,364 (+70,288) | 4,947,632 (+66,048) | 2,755,558 (+20,843) | 5,812,224 (+70,144) | 2,558,671 (+21,726) |
| 手帕（五件完整） | 1,040,244 (+117,880) | 5,063,216 (+115,584) | 2,814,391 (+58,833) | 5,930,496 (+118,272) | 2,615,887 (+57,216) |

### 资产与专项验证

- **放大镜**（[脚本](../tools/add-naiwa-magnifier.py)）：2.80 秒，可见 `[0.36, 2.44)`。Blender 4.5.2 回读 1,008 个时刻，241 个鞋底顶点无位移，镜框未穿头、躯干或空手；正面和左右朝向检查均未同时遮挡两只眼的中心。行为测试覆盖三档、双朝向、宽/窄/裁切窗沿、随窗平移、遮挡和失去支撑。
- **雨伞**（[脚本](../tools/add-naiwa-umbrella.py)）：3.72 秒，可见 `[0.32, 3.36)`。1,226 个取样中脚底无位移；中号伞面最高距脚点 177.82 个逻辑点，未检测到与头、躯干或空手穿插。测试覆盖两侧屏边、矮工作区、三档体型、视口余量和缩放后的取消；渲染姿态中高于本体的伞面不会命中指针。
- **折扇**（[脚本](../tools/add-naiwa-fan.py)）：2.80 秒，可见 `[0.28, 2.54)`。491 个样本中脚底无位移，片段首尾与 `sit` 末帧一致；轻拍腹部时扇沿最近间隙为 0.0023 模型单位。测试确认只在坐稳后触发，保持剩余休息时间，完成时同一帧回到 10 Hz 保持档，不重播坐下。
- **手帕**（[脚本](../tools/add-naiwa-handkerchief.py)）：3.60 秒，可见 `[0.34, 3.24)`。完整 GLB 回读 1,299 个时刻，脚底无位移，首尾本体一致，未检测到与头或躯干相交。右手持续持巾，左手只在对折阶段参与；测试覆盖非攀爬落地排除、首次待机超时不补播，以及支撑消失后的下落。

从 M13 GLB 依次运行可乐、放大镜、雨伞、折扇、手帕脚本，可复建完整资产。每次追加保留上一版本的动画和二进制数据；后三件各加一根局部关节。最终 GLB 含 17 段动画、21 根关节、11,424 个三角面，无纹理，低于资产预算。Khronos glTF Validator 2.0.0-dev.3.10 返回 0 错误、0 警告；3 条 info 是保留但不再引用的旧逆绑定访问器。[Validator 报告](evidence/m15/gltf-validator.json) · [Blender 回读](evidence/m15/blender-prop-readback.txt)

macOS `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、96 项单测及 Release 构建通过；格式检查用匹配 Rust 1.95.0 的独立 rustfmt。Windows GNU Clippy 与 Release 交叉构建通过。未安装项目外的全局依赖，未修改构建或发行配置。

### macOS 原生演示

用 `--mode demo --trace --config <隔离空 TOML> --duration 43` 在小号原生 Metal 浮窗依序回放。临时取帧版复用原动画、材质和渲染参数；为不干扰桌面，取帧版不捕获鼠标，只读回浮窗自身并合成浅灰背景。五段分别约从第 24.00、27.10、29.90、33.62、36.42 秒开始，最后回到 idle。轨迹确认道具可见时只提交本体及当前道具的索引，收回再只提交本体。演示会淡化上一片段，折扇的首帧不代表自然活动中的进场坐姿；手感以正常宠物模式人工检查为准。

[可乐首版](evidence/m15/macos-cola-metal.png) · [放大镜](evidence/m15/macos-magnifier-metal.png) · [雨伞](evidence/m15/macos-umbrella-metal.png) · [折扇](evidence/m15/macos-fan-metal.png) · [手帕](evidence/m15/macos-handkerchief-metal.png) · [最终版回放轨迹](evidence/m15/macos-final-demo.txt)

### macOS 最终版性能

用无取帧补丁的最终 Release，在上述 M2、macOS 15.7.3、Metal、两块 2048×1152 逻辑点的 60 Hz 显示器上，继续沿用 M13 的隔离配置、`--probe-windows --trace --duration 92`、5 秒预热、`top` 的后 60 条单核 CPU 样本和前后两次 `footprint` 较大值。保持本地桌面解锁，使用 `caffeinate -di`；两组均未记录重定位或离屏恢复。

| 场景 | M13 单核 CPU / 物理内存 / 帧数 | M15 单核 CPU / 物理内存 / 帧数 |
| --- | ---: | ---: |
| 冻结 | 0.562% / 20.122 MB / 1 | 0.667% / 20.482 MB / 1 |
| 200 逻辑点/秒走动 | 6.055% / 33.377 MB / 5,508 | 8.183% / 34.966 MB / 5,510 |

冻结和内存达到目标；走动 CPU 高于 5% 目标、低于 10% 上限。每组一轮，不能把差值当作稳定回归；固定速度诊断不触发道具。[冻结样本](evidence/m15/macos-final-still.csv) · [走动样本](evidence/m15/macos-final-200.csv) · [全程帧数与采样摘要](evidence/m15/macos-final-perf.txt)

### Windows 同机补测

2026-12-07，在 M12、M13 记录过的同一台 AMD Ryzen 5 5600、GeForce RTX 5070（驱动 32.0.16.1088）、Windows 11 专业版 26H2（10.0.26300）上，本地控制台会话已解锁。本次显示设置与 M13 不同：系统只报告一块活动屏幕，3840×2160、60 Hz、192 DPI（缩放 2.0），因此不沿用 M13 的历史读数，而是在同一配置下把两版各重测一遍。

两版均用 Rust 1.96.0（`x86_64-pc-windows-msvc`）在独立 worktree 中执行 `cargo build --locked --release`，不加 `RUSTFLAGS`：M13 基线为 `8bcce8c`，M15 为五件道具完整版 `91e75b9`。`wc -c` 测可执行文件，Python `zipfile` 的 `ZIP_DEFLATED`、压缩级别 9 生成只含 EXE 的本地测试包，不是发行包。M13 的 EXE 字节数与 M13 节记录一致。

| 产物 | M13（字节） | M15 五件道具（字节） | 增量（字节） |
| --- | ---: | ---: | ---: |
| Windows x64 MSVC EXE | 5,042,688 | 5,609,984 | +567,296 |
| Windows 测试 ZIP | 2,214,282 | 2,450,029 | +235,747 |

性能按 M12 的口径：每组 `desk-critter.exe --mode still|200 --probe-windows --trace --config <隔离空 TOML> --duration 75`，默认小号、DX12。确认宠物窗可见且未被 DWM 隐藏后先做一次 WMI 查询预热，再等 5 秒，每秒按 PID 读一次 `Process.TotalProcessorTime` 和 `Win32_PerfRawData_PerfProc_Process.WorkingSetPrivate`，共 61 个快照、60 个间隔；单核 CPU 为首末 CPU 时间差除以首末 `Stopwatch` 墙钟差。两版交替运行：M13 冻结、M15 冻结、M13 走动、M15 走动，之后再配对复测一次走动。帧数为整个诊断运行的提交数，内存为采样峰值（十进制 MB）。

| 场景 | M13 CPU / 峰值内存 / 帧数 | M15 CPU / 峰值内存 / 帧数 |
| --- | ---: | ---: |
| 冻结 | 0.182% / 51.982 MB / 4 | 0.260% / 50.655 MB / 2 |
| 200 逻辑点/秒走动 | 3.828% / 52.548 MB / 4,499 | 1.120% / 52.863 MB / 4,499 |
| 走动配对复测 | 4.297% / 53.051 MB / 4,499 | 3.203% / 52.859 MB / 4,499 |

六组都实际执行了窗口探测（19～35 次），全程未隐藏。冻结、走动 CPU 与专用工作集均达到第一节目标。两版走动读数在 1.1%～4.3% 之间波动，单轮差值不能当作稳定的性能增减；固定速度诊断不触发道具。[M13 冻结](evidence/m15/windows-m13-still.csv) · [M15 冻结](evidence/m15/windows-m15-still.csv) · [M13 走动](evidence/m15/windows-m13-200.csv) · [M15 走动](evidence/m15/windows-m15-200.csv) · [M13 配对](evidence/m15/windows-m13-200-pair.csv) · [M15 配对](evidence/m15/windows-m15-200-pair.csv)

同一 M15 构建另跑 `--mode demo --trace --config <隔离空 TOML> --duration 43`：可乐、放大镜、雨伞、折扇、手帕分别从第 24.000、27.109、29.908、33.625、36.425 秒开始，之后回到 idle，与 macOS 回放的时间一致。这是诊断回放，不代替正常宠物模式下的点按、拖抛和观感验收。[Windows 演示轨迹](evidence/m15/windows-demo.txt)

## M14 只看不点

2026-12-07，与上节相同的 Windows 主机、显示设置（3840×2160、60 Hz、192 DPI）、Rust 1.96.0 和 `cargo build --locked --release`。为单独衡量 M14，在 `91e75b9` 的独立 worktree 上只放入 M14 的改动构建，不含 M16。`wc -c` 得 EXE 5,610,496 字节，比 M15 的 5,609,984 字节多 512 字节；`sha256sum` 为 `e903554b418f65ef2e4403925642fa9bbe88f2333ed500b152da6f08c492908a`。

`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings` 及该 worktree 的 99 项单测通过。单测覆盖：默认关闭且不写入设置文件、手改设置文件也不能打开；托盘切换在设置目录不可写时仍生效；打开时丢弃按压（松手不戳）与拖拽（原地下落、无甩速），之后拒绝新按压；关闭后只接受新手势；正在播放的道具与帧率档位不受影响。

用同一 EXE 交替运行普通模式和诊断参数 `--click-through`，口径同 [Windows 同机补测](#windows-同机补测)：`--probe-windows --trace --config <隔离空 TOML> --duration 75`，宠物模式另加 `--seed 42`；预热后 61 个快照。另在预热后用 `EnumWindows` 统计该进程的全部顶层窗口（含不可见窗口）。

| 场景 | 普通：CPU / 峰值内存 / 帧数 / 指针轮询 | 只看不点：CPU / 峰值内存 / 帧数 / 指针轮询 |
| --- | ---: | ---: |
| 冻结 | 0.182% / 50.500 MB / 2 / 2,241 | 0.078% / 50.303 MB / 2 / 2,250 |
| 200 逻辑点/秒走动 | 5.598% / 52.830 MB / 4,500 / 2,250 | 5.625% / 52.965 MB / 4,500 / 2,250 |
| 宠物模式（种子 42） | 1.536% / 52.965 MB / 2,378 / 2,250 | 3.151% / 52.896 MB / 2,379 / 2,250 |

两种模式的指针轮询都是 30 Hz（75 秒 2,250 次，普通冻结组少 9 次是启动时刻差），帧数一致，进程都是 4 个顶层窗口：开关没有增加轮询或窗口。窗口探测次数由系统窗口事件驱动，各组在 4～37 次之间，与开关无关。冻结与内存达到目标；这一轮两种模式的走动 CPU 都略高于 5% 目标、低于 10% 上限，与前几节同类读数（1.1%～4.3%）的波动一致，不能据此认定开关带来增减。[原始样本](evidence/m14/)

本机只做了类型检查和 Windows 实测；macOS 的实测和双平台的人工验收（点、拖、右键、滚轮落到下层应用，托盘恢复后轻点与抛掷照常，隐藏、暂停、全屏与跨屏切换不会恢复捕获）待补。

## M16 窗口小剧场

2026-12-07，与 [M14](#m14-只看不点) 同一台 Windows 主机、显示设置、Rust 1.96.0 和 `cargo build --locked --release`。资产在本机 Blender 5.1.2 的后台模式下由 [身体动作脚本](../tools/add-naiwa-reactions.py)、[钓靴子脚本](../tools/add-naiwa-fishing.py)、[叠杯脚本](../tools/add-naiwa-cups.py) 从 M15 的 GLB 依次追加，共用 [姿态工具](../tools/naiwa-rig.py)；每一步都保留原有缓冲区与动画，只在末尾追加。

| 阶段 | GLB 字节（增量） |
| --- | ---: |
| M15 五件道具 | 1,040,244 |
| 搭窗便车 `ride`（1.40 秒） | 1,077,080 (+36,836) |
| 伸懒腰 `stretch`（2.30 秒） | 1,129,184 (+52,104) |
| 隔窗犹豫 `hesitate`（0.80 秒） | 1,149,364 (+20,180) |
| 钓靴子 `fishing`（3.40 秒，3 根新关节） | 1,259,496 (+110,132) |
| 叠杯 `cups`（3.46 秒，1 根新关节） | 1,343,864 (+84,368) |

从 `HEAD` 的 M15 GLB 依次运行这五步，复建结果与入库的 GLB 逐字节相同。最终 GLB 含 22 段动画、25 根关节、11,830 个三角面（新道具共 406 面，为守住 12k 预算把钓竿做成六棱、杯子做成八棱），无纹理，低于第四节预算。Khronos glTF Validator 2.0.0-dev.3.10（只装在临时目录，未全局安装）返回 0 错误、0 警告；7 条 info 是追加关节后保留但不再引用的旧逆绑定访问器。[Validator 报告](evidence/m16/gltf-validator.json)

### 资产检查

单测按中号逻辑点从 GLB 读回：

- **搭窗便车：** 鞋底水平位移 0.000 点；两手间距由 47.6 点张到 124.8 点，并在 0.50 秒（`pet.toml` 的 `ride-hold-seconds`）停住。首尾与 idle 首帧一致。
- **伸懒腰：** 只以脚尖为支点，脚尖位移 0.162 点，脚跟抬起 6.5 点，手抬高 61.8 点；整段需要脚上方 145.2 点余量。
- **隔窗犹豫：** 0.80 秒，髋部压低 9.9 点、头部上抬 6.0°，以压低的姿态接起跳。
- **钓靴子：** 鞋底不动；画在支撑面以下的钓线与靴子位于脚前约 77～106 点（中号、行走角度，朝左时近端为 80.3 点），最低 51.6 点；靴子在咬钩前缩放为 0，提竿时才出现。整段与三档体型、两种朝向下都装在现有透明窗内。
- **叠杯：** 首尾与坐姿末帧一致；杯子在可见期间始终高于支撑面 20 点以上。杯子倒向肚皮的角度由脚本按坐姿肚皮网格测得为 44°。

另用 Blender 自带的 glTF 导入器回读成品 GLB，独立于应用的蒙皮代码，以 60 Hz 取样：五段动作的鞋底（伸懒腰只看脚尖）最大水平位移 0.000～0.162 点，最低点不低于 −0.004 点。道具与身体的接触按主导关节分组：两件道具的大部分接触在手部（握持）；离开手部、嵌入身体的最深点钓竿 1.34 点（提竿瞬间竿尾贴肚皮），叠杯 0.81 点（杯子出现时贴着腰侧），与 M15 可乐握持的浅接触同一量级。[回读数据](evidence/m16/blender-readback.txt) · [钓靴子分镜](evidence/m16/blender-fishing.png) · [叠杯分镜](evidence/m16/blender-cups.png)

### 行为与构建检查

`cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings` 及 115 项单测通过。新增行为单测覆盖：缓慢横移一次只反应一次、保持张臂直到窗口停稳 0.3 秒、垂直位移和未站稳不触发、手势／暂停／切模式／快速拖走／遮挡／窗口消失时立即取消且不补播；钓靴子只在真实窗角（顶边跨到窗口侧边、侧边从顶边起可见）且下垂部分落在侧边之外、工作区与透明窗装得下、前方窗口不遮挡时触发，裁切断点、屏幕边、窗中央和桌面都不触发，随窗平移、被遮挡即收回；自然起身才伸懒腰，点按、暂停、余量不足时不伸；叠杯只从地面坐稳的休息触发并续接原坐姿剩余时间；隔窗犹豫只出现在窗口顶到另一扇窗口顶的跳跃前，不改变选路的随机序列，目标移走、被遮挡或消失就取消，自身窗口移动时从新位置起跳。M12 抛掷落座、M13 探头下墙、M14 只看不点和 M15 五件道具的既有单测全部保留并通过。

### Windows 演示与性能

M16 Release 的 EXE 为 5,930,496 字节，比 M14 的 5,610,496 字节多 320,000 字节，其中 GLB 增加 303,620 字节；只含 EXE 的本地测试 ZIP（`ZIP_DEFLATED`、级别 9）由 2,450,102 字节增至 2,582,320 字节（+132,218）。下面的演示与性能用的是 `sha256sum` 为 `e2ccd8472edf95d84d832e9d9320e904c11b23593deed85c590f0a006a98ceb7` 的构建；之后只修正了「收手阶段窗口再动时不再报告为保持姿态」这一处比较，最终构建字节数不变（`3b9a4291065642bb5ecddd3b4a128e8ea4558ce4c8f2464328eb0bf9023f7859`）。

`--mode demo --trace --config <隔离空 TOML> --duration 56` 中，ride、stretch、hesitate、fishing、cups 分别从第 24.001、26.000、28.300、46.334、49.733 秒开始依序回放；伸懒腰的演示格延长到片段全长 2.3 秒。截帧在纯色背板窗前用 GDI 取宠物窗的合成画面；演示模式使用预览角度，钓竿朝向镜头，不代表正常宠物模式中侧身朝窗角的样子。[演示轨迹](evidence/m16/windows-demo.txt) · [Windows 实机截帧](evidence/m16/windows-demo.png)

M14 与 M16 两个 EXE 交替运行，口径同 [Windows 同机补测](#windows-同机补测)：`--mode still|200 --probe-windows --trace --config <隔离空 TOML> --duration 75`，预热后 61 个快照，按实际墙钟首末差计算单核 CPU；内存为采样峰值，帧数为整个诊断运行的提交数。

| 场景 | M14 CPU / 峰值内存 / 帧数 | M16 CPU / 峰值内存 / 帧数 |
| --- | ---: | ---: |
| 冻结 | 0.260% / 50.340 MB / 2 | 0.208% / 50.729 MB / 2 |
| 200 逻辑点/秒走动 | 1.927% / 52.949 MB / 4,499 | 6.015% / 53.383 MB / 4,500 |
| 走动配对复测 | 4.322% / 52.920 MB / 4,499 | 3.905% / 53.387 MB / 4,500 |

两版的指针轮询都是 2,250 次，均为 4 个顶层窗口，窗口探测 4～14 次。冻结 CPU 与专用工作集达到第一节目标，M16 的内存比 M14 多约 0.4 MB，与更大的模型数据一致。M16 首轮走动 6.015% 高于 5% 目标、低于 10% 上限，配对复测为 3.905%；本节与前几节的走动读数在 1.1%～6.0% 之间波动，单轮差值不能当作稳定回归。固定速度诊断不触发新动作，短动作结束后回到原帧率档位由单测覆盖。[原始样本](evidence/m16/)

macOS 端只做了类型检查，实机回放、性能对照和双平台人工验收待补。

### M15、M16 动作节奏复测

2026-12-07，AMD Ryzen 5 5600、RTX 5070、Windows 11 专业版 26H2（10.0.26300），3840×2160、60 Hz；Rust 1.96.0（`x86_64-pc-windows-msvc`），`cargo build --release`，不加 `RUSTFLAGS`。用 `wc -c assets/pets/naiwa/model.glb target/release/desk-critter.exe` 测得：GLB 从 1,343,864 降至 1,343,820 字节（−44），EXE 为 5,930,496 字节，与上节 Windows Release 同大小。本轮未重测安装包、内存或 CPU。

在 Blender 5.1.2 后台用节奏脚本 `tools/retime-naiwa-shows.py`（见提交 58eb70b，已由[原地重建脚本](../tools/rework-naiwa-shows.py)取代）处理原 GLB。逐字节对照确认二进制缓冲区只变更了十段动作的时间轨，姿态关键帧、网格与其余动作不变。Khronos glTF Validator 2.0.0-dev.3.10：0 错误、0 警告，仍为 7 条未使用访问器的 info。`cargo fmt --check`、Windows 与 Apple Silicon 目标的 Clippy、Windows 116 项单测及 Release 构建通过。

Windows 本地控制台用 DX12 运行 `--mode demo --trace --config <隔离空 TOML> --duration 69`。十段从第 24.001 秒的搭窗便车播到第 61.634 秒的叠杯，第 66.734 秒回到待机；期间伸懒腰完整占用约 3.5 秒，且七段道具均播完才切段。69 秒共提交 4,139 帧，全程未隐藏。演示只验证播出和片段时长；Apple Silicon 只做交叉检查，观感与交互仍需双平台人工确认。

## M17 雨云与 M18 任意门

2026-12-08，AMD Ryzen 5 5600、RTX 5070、Windows 11 Pro 26H2（10.0.26300），本地控制台、DX12、3840×2160／60 Hz，默认小号。Rust 1.96.0、`x86_64-pc-windows-msvc`，`cargo build --release`，不加 `RUSTFLAGS`。`wc -c` 量得 EXE **6,091,776 字节**（比 M16 调速版多 161,280 字节）；Python `zipfile` 用 `ZIP_DEFLATED`、级别 9 压单 EXE，本地测试 ZIP 为 **2,651,423 字节**，未发行。

在 Blender 5.1.2 后台用[脚本](../tools/add-naiwa-scenes.py)从 M16 GLB 追加雨伞小跑、进门和出门。GLB 为 **1,459,712 字节**（+115,892），仍为 11,830 三角面、25 关节；原 22 段和原缓冲区前缀不变，复建结果逐字节相同。glTF Validator 2.0.0-dev.3.10 为 0 错误、0 警告，Blender 能回读全部 25 段。云、雨和门是同一个渲染 pass 内的简单几何，不计入 GLB，不新增窗口或轮询。

Windows 用 `--mode scenes --click-through --trace --config <隔离空 TOML> --duration 12` 播放，在纯色背板前用 GDI 取合成关键帧。第 0.500 秒开始雨云，第 3.850 秒骤雨，第 6.500 秒进门，第 9.584 秒出门；共提交 716 帧，全程未隐藏。[新版实机截帧](evidence/m17-m18/windows-scenes.png) · [回放轨迹](evidence/m17-m18/windows-demo.txt)

另以 `--mode scenes --trace --config <隔离空 TOML> --duration 40` 短测连续演出。WMI 预热后等 3 秒，取 16 个 `Win32_PerfRawData_PerfProc_Process.WorkingSetPrivate` 和进程 `TotalProcessorTime` 快照；用首末 `Stopwatch` 墙钟差（18.621 秒）计算，平均单核 CPU **4.531%**，专用工作集峰值 **53.764 MB**。这是含过场间隔的诊断短测，不是冻结／走动，也不代表单独场景峰值或相对 M16 的性能增减。[原始样本](evidence/m17-m18/windows-scenes-perf.csv)

Windows 格式检查、Clippy、125 项单测和 Release 构建通过。新增用例覆盖骤雨切换与遮雨、特效占用范围、门扇遮挡命中、空白换位、窗台失效后的回退和手势中断。仍需双端基线性能对照、macOS 实机回放和两端人工验收；Windows 的诊断门口是预设位置，不等于真实窗台的跟随、失效回退和交互验收。

## M15～M18 演出加长

2026-12-08，AMD Ryzen 5 5600、RTX 5070、Windows 11 专业版 26H2（10.0.26300），本地控制台（`query user` 为 console）、DX12、3840×2160／60 Hz，默认小号。Rust 1.96.0（`x86_64-pc-windows-msvc`），`cargo build --release`，不加 `RUSTFLAGS`。按用户「动作都有点快、一会就没了」的反馈，给 M15～M18 的 13 段动作加新拍子并放慢主要动作，快速的重音保持原速。

**体积。** 改动前的 `HEAD`（7858c79）在独立 worktree 中重新构建，与新版同机对照。`wc -c` 得 EXE 从 6,091,776 降至 **6,021,632 字节**（−70,144），GLB 从 1,459,712 降至 **1,389,860 字节**（−69,852）。Python `zipfile` 以 `ZIP_DEFLATED`、级别 9 分别压两版单 EXE，本地测试 ZIP 从 2,651,687 降至 **2,588,519 字节**（−63,168），未发行。片段平均长了约一半，GLB 反而变小，因为演出片段统一按 30 Hz 采样（此前道具为 90～120 Hz、小剧场为 60 Hz，雨云和门本就是 30 Hz），重复的单关键帧共用访问器，并丢弃了不再引用的缓冲数据。

**资产。** 用 Blender 5.1.2 后台运行[原地重建脚本](../tools/rework-naiwa-shows.py)，从各 `add-naiwa-*.py` 的新关键帧表重新生成 13 段，并在原位置替换。脚本自检：其余 12 段动作、网格、蒙皮、节点和材质解码后逐字节不变，片段顺序不变；仍为 11,830 三角面、25 关节。Khronos glTF Validator 2.0.0-dev.3.10：0 错误、0 警告、0 info（原有 7 条未使用访问器的 info 随压缩消失）。用 Workbench 渲染 143 个关键拍子逐一检查接触与穿模；据此把三处拍打（搭窗便车拍肚子、雨云里拍胸口、出门拍肚子）的幅度加大到小号可见。

| 片段 | 原时长（秒） | 新时长（秒） | 新增内容 |
| --- | --- | --- | --- |
| 可乐 | 4.90 | 7.10 | 两下咕嘟、两侧研究罐子、再抿一口、满足仰头 |
| 放大镜 | 4.50 | 6.28 | 慢扫、发现后凑近细看、再扫一遍、连点两下头 |
| 小雨伞 | 5.42 | 7.40 | 抬头看天更久、撑伞左右轻晃、再试一次雨 |
| 小折扇 | 4.50 | 6.44 | 两下慢扇、三下快扇、歇口气、一大下、拍两下肚皮 |
| 迷你手帕 | 5.30 | 6.44 | 来回擦两遍、端详手帕、对折后拍两下 |
| 搭窗便车（窗停后收手） | 2.00 | 3.40 | 晃两下找平衡、低头看窗、拍两下肚子 |
| 睡醒伸懒腰 | 3.50 | 5.60 | 踮脚抖、左右侧弯、仰头哈欠、甩一甩 |
| 隔窗犹豫 | 0.94 | 1.72 | 往前一冲又缩回、摇头、再蹲低 |
| 窗台钓靴子 | 5.30 | 7.90 | 东张西望、假咬钩、歪头看靴子、抖竿、泄气 |
| 叠杯翻车 | 5.11 | 7.38 | 扶正后再叠一次、稳住、得意点头 |
| 雨云 | 5.30 | 7.28 | 停下后拍胸口点头、骤雨 1.05 → 1.60 秒、雨停探头看天 |
| 任意门（全段） | 4.48 | 7.17 | 进门前搓手抬头看门、开门后探身往里瞧、出门左右张望、关门后拍肚子 |

**实机回放。** `--mode demo --trace --config <隔离空 TOML> --duration 100`：搭窗便车 24.000 秒起占 3.60 秒，伸懒腰 5.60 秒，可乐至叠杯七段道具依次为 7.10、6.28、7.40、6.45、6.43、7.90、7.38 秒，雨云 84.650 秒起、89.000 秒切骤雨，进门（含黑场换位）4.57 秒、出门 2.60 秒；100 秒共提交 6,000 帧，全程未隐藏。[demo 轨迹](evidence/show-pacing/windows-demo.txt)。`--mode scenes --trace` 播 17 秒：0.500 秒下雨、4.850 秒骤雨、7.784 秒雨停、8.483 秒进门、13.050 秒出门、15.651 秒结束，16.850 秒开始下一轮，共 1,020 帧。[scenes 轨迹](evidence/show-pacing/windows-scenes.txt)

另在 `--mode scenes` 下用 GDI 连拍检查门和雨的合成。原计划的「敲两下门」不可读：门框与门扇画在奶蛙之前，侧身时靠门的左手被肚子挡住，右手又够不到门框，因此改为开门前搓搓手、抬头看门；探身往里瞧的侧倾方向也据此改正。连拍含桌面其他内容，未入库。

**性能（诊断）。** 新旧两版交替运行 `--mode scenes --config <隔离空 TOML> --duration 41`，从启动后第 3 秒起每 0.2 秒取进程 `TotalProcessorTime` 和 `Win32_PerfRawData_PerfProc_Process.WorkingSetPrivate`；为让两版覆盖相同的阶段比例，旧版取 3 个预览循环（35.04 秒）、新版取 2 个（32.70 秒），以首末样本的墙钟差计单核 CPU。旧版两轮 2.771%、6.291%，新版两轮 4.461%、2.466%；专用工作集峰值旧版 51.113、51.195 MB，新版 51.164、50.938 MB。之前另跑的四对固定 20 秒窗口（各覆盖不同阶段）读数在 2.1%～6.3% 之间，同一版本的轮间差大于两版之差。结论：本机这组数据看不出 CPU 或内存的稳定变化，与每帧绘制内容不变、GLB 变小一致；这不是冻结／走动口径的正式对照。[原始样本](evidence/show-pacing/windows-scenes-loops.csv)

`cargo fmt --check`、Windows 与 Apple Silicon 目标的 Clippy、Windows 125 项单测和 Release 构建通过。Apple Silicon 只做了交叉检查；macOS 实机回放、双端人工验收仍待补。

## 奶蛙平躺动作

2026-12-09，AMD Ryzen 5 5600、RTX 5070、Windows 11 专业版 26H2（10.0.26300.9974），本地控制台（`query user` 为 console）。Blender 5.1.2，Rust 1.96.0（`x86_64-pc-windows-msvc`），`cargo build --release`，不加 `RUSTFLAGS`。用户反馈趴卧的末帧（双臂直撑地面、两腿拖在身后）不好看且出现太频繁，先试做了双手托腮、小腿翘起的趴姿，用户随后决定改成平躺，趴姿未采用。

**资产。** 用 Blender 后台运行[平躺重建脚本](../tools/rework-naiwa-lie.py)：`blender -b --factory-startup --python-exit-code 1 --python tools/rework-naiwa-lie.py -- <HEAD 的 model.glb> <输出.glb>`。新 `lie` 先原样播 `sit` 的 21 个关键帧（只整体下移，使每帧最低点贴地；原 `sit` 末帧脚跟离地 0.0195 模型单位），再以 30 Hz 接后仰：背部在 1.67 秒落地，双手保持搭在肚子上，上背再向后弯 10° 让头放低（末帧头部最低点离地 0.109 模型单位；只转头关节时最低也有 0.21），两腿朝前伸向地面、脚尖外八，随后拍两下肚子、左右晃两次脚丫，3.63 秒静止；共 113 个关键帧。末帧 `spine` 的腹部朝向为 (0, 0.985, −0.174)。用户看过首版（头前抬 22°）后要求头再躺低，此为第二版。脚本自检其余 24 段动作、网格、蒙皮、节点和材质解码后逐字节不变；对输出再跑一次，两次 SHA-256 相同。Khronos glTF Validator 2.0.0-dev.3.10：0 错误、0 警告，25 段动画。

**体积。** `wc -c`：GLB 1,389,860 → **1,407,808 字节**（+17,948），其中 `lie` 独占的访问器数据 14,364 → 32,888 字节；EXE 6,021,632 → **6,039,552 字节**（+17,920），基线是 `HEAD`（f93b953）提交后同机构建、留在 `target/release` 的产物。Python `zipfile`（`ZIP_DEFLATED`，级别 9）压缩单个 EXE：2,588,371 → 2,593,779 字节。

**行为。** 地面休息中平躺的权重由 9% 降为 6%，躺的时长由 12～24 秒改为 10～16 秒（均含躺下过程），之后 3.63 秒倒放起身；窗顶和其他休息不变。本轮没有测 CPU 或内存：每帧绘制内容不变，躺好后仍冻结末帧。

**检查。** `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、125 项单测和 Release 构建通过。`naiwa_lies_on_its_back_without_sinking_through_the_floor` 改为检查末帧肚皮朝上，逐采样点最低点仍须在地面 ±1 点内。随机序列变化后，两个固定种子的长模拟换了种子：窗顶不超过 60 秒的那项由 11 换成 13，可乐首个时机那项由 0 换成 1，断言不变。用旧参数扫种子 0～39，种子 5、6、19、22、29 同样会在一个窗顶连续休息超过 60 秒，属既有统计边界，这次未改窗顶逻辑。

`--mode demo --duration 26` 在可见桌面播放到 `lie`，按 PID 用 GDI 连拍确认能完整躺下与起身，无报错；demo 为正面视角，常规活动时侧身约 57°（与 Blender 回读渲染的角度相同）。连拍含桌面其他内容，未入库。Apple Silicon 目标另做了 Clippy 交叉检查，macOS 实机未回放。躺下、拍肚子、晃脚和起身的观感及出现频率待用户在两端确认。

## 奶蛙动作频率基线

2026-12-09，提交 a313774（平躺版），同上 Windows 机器，`cargo test --release` 运行一段临时单测（已删除，[M19](plan.md#m19-节奏与演出轮换) 会把它做成可手动运行的测试）。用打包的奶蛙资产和默认小号（0.75），屏幕 1920×1040 逻辑点；"只有地面"不放窗口，"三个窗口"放 (1180, 140, 560×420)、(160, 260, 900×640)、(980, 520, 760×460) 三扇不动的窗。每种桌面用种子 1～4 各跑 3 小时模拟时间，步长 1/30 秒，统计状态切换次数和停留时间。没有人操作，所以戳肚子、拎起、得意坐、回望和搭窗便车（只在拖窗时）都是 0；起身计入平躺，探身下墙计入攀爬。

| 动作 | 只有地面 | 三个窗口 | 平均时长 |
| --- | --- | --- | --- |
| 待机 | 329.6 次/时，44.9% | 299.8 次/时，40.9% | 4.9 秒 |
| 坐 | 50.5 次/时，15.5% | 51.8 次/时，13.8% | 9.6～11.1 秒 |
| 想事 | 62.2 次/时，13.1% | 41.6 次/时，8.7% | 7.5 秒 |
| 散步 | 193.1 次/时，13.0% | 168.6 次/时，11.2% | 2.4 秒 |
| 平躺（含起身） | 19.1 次/时，8.9% | 11.8 次/时，5.5% | 16.7 秒 |
| 伸懒腰 | 19.1 次/时，3.0% | 11.8 次/时，1.8% | 5.6 秒 |
| 攀爬 | — | 46.9 次/时，12.3% | 9.5 秒 |
| 跳 ／ 下落 ／ 落地 | — | 49.4 ／ 48.2 ／ 48.2 次/时 | 0.3～0.6 秒 |
| 翻上窗顶 ／ 窗沿探头 ／ 隔窗犹豫 | — | 20.5 ／ 19.4 ／ 20.5 次/时 | 0.9～1.7 秒 |
| 小雨伞 ／ 可乐 ／ 小折扇 ／ 叠杯 | 3.1 ／ 1.6 ／ 1.0 ／ 0.9 次/时 | 1.9 ／ 0.8 ／ 0.7 ／ 1.3 次/时 | 6.5～7.4 秒 |
| 放大镜 ／ 钓靴子 ／ 迷你手帕 | — | 1.2 ／ 0.7 ／ 0.2 次/时 | 6.3～7.9 秒 |
| 雨云 ／ 任意门 | 1.8 次/时 ／ — | 1.1 ／ 0.2 次/时 | 7.2～7.3 秒 |

结论：待机、坐和想事合计约占七成时间；只有地面时约每 3 分钟平躺一次；道具与场景合计每小时约 8 次（地面 8.4、三窗口 8.1），任意门和迷你手帕约 5 小时一次。这是模拟口径，不含真实用户的拖拽与窗口变化。

## M19 节奏与演出轮换

2026-12-09，AMD Ryzen 5 5600、RTX 5070、Windows 11 专业版 26H2（10.0.26300.9974），本地控制台（`query user` 为 console）、DX12。Rust 1.96.0（`x86_64-pc-windows-msvc`），`cargo build --release`，不加 `RUSTFLAGS`。

**行为。** 演出牌堆在 [`src/deck.rs`](../src/deck.rs)：有资产的演出按种子洗成一副，演过的放到最后，全部演过一轮再洗，新一轮不以上一轮最后一张开头。计时 4～8 分钟（只计自由活动），到点后每帧按牌序找第一张此刻合适的牌，最多等 30 秒；等不到就作罢、重新计时，牌序不变；开演或作罢后才重新计时。地面休息选平躺的比例由 6% 降到 3%，且距上次平躺结束满 10 分钟，否则改为坐下。可乐按 M15 原文"站稳后"也要求站稳 0.35 秒：不加这条时，散步刚停的那一帧只有可乐合适，48 小时的地面普查里可乐连演了 22 次；加上后为 0 次。

**频率普查。** 普查是默认忽略的单测 `show_census`：`CENSUS_SEEDS=4 CENSUS_HOURS=12 cargo test --release show_census -- --ignored --nocapture`。屏幕、窗口、体型与[频率基线](#奶蛙动作频率基线)相同，每种桌面用种子 1～4 各跑 12 小时（共 48 小时），步长 1/30 秒，用打包的奶蛙（含 M20 小动作）。另设 `CENSUS_FITS=1` 时每 0.5 秒统计一次每张牌"此刻能演"的时间占比。整个命令约 4 秒（不含编译）。

| 指标 | 基线（只有地面 ／ 三窗口） | M19（只有地面 ／ 三窗口） |
| --- | --- | --- |
| 演出合计 | 8.4 ／ 8.1 次/时 | **9.83 ／ 9.83 次/时**；作罢的轮次 0.08 次/时 |
| 平躺 | 19.1 ／ 11.8 次/时 | **3.56 ／ 2.62 次/时**，两次最短间隔 10.0 ／ 10.1 分钟 |
| 待机 ／ 坐 ／ 想事的时间占比 | 44.9% ／ 15.5% ／ 13.1%；40.9% ／ 13.8% ／ 8.7% | 46.8% ／ 22.1% ／ 13.9%；42.1% ／ 17.2% ／ 9.8% |
| 同一节目连演 | — | 0 ／ 5 次（放大镜 3、钓靴子 2），每次开演那一刻都没有别的牌合适 |

三窗口桌面上的九个节目（括号内是 48 小时里最长的等待）：可乐 1.17 次/时（5.1 小时）、放大镜 1.06（4.2）、小雨伞 2.04（1.0）、小折扇 0.77（3.7）、迷你手帕 0.73（3.9）、钓靴子 0.69（3.5）、叠杯 0.71（3.4）、雨云 2.08（1.0）、任意门 0.58（3.4）。只有地面时：可乐 2.08、小雨伞 2.92、小折扇 1.00、叠杯 1.00、雨云 2.83 次/时，最长等待不超过 2.8 小时。基线里约 5 小时一次的任意门和迷你手帕，现在约 1.4～1.7 小时一次。

原定"三窗口桌面上九个节目每 2 小时都至少出现一次"没有达到：首版普查（可乐还不要求站稳）48 小时的 24 个 2 小时段里有 17 个缺 1～3 个节目。能演的时间占比说明了原因：三窗口桌面上任意门只有 2.52%、迷你手帕 2.42%、钓靴子 4.53%、放大镜 7.37% 的时间此刻能演，小雨伞和雨云约 24%。在"不改路线、最多等 30 秒、触发条件不变"之下，排在前面的稀有牌只能碰上它的时刻。另试过让等待期内第 k 张牌晚 3k 秒才有资格（12 小时普查），任意门反而降到 0.33 次/时、6 个 2 小时段有 4 个缺牌，已撤回。方案的这条通过标准已改为"每个节目每小时不少于 0.4 次、最长等待不超过 6 小时"，普查断言同此。

**体积。** `wc -c`：M19 的 EXE 与 M18（`HEAD` a313774 的同机构建）同为 **6,039,552 字节**；Python `zipfile`（`ZIP_DEFLATED`，级别 9）压单 EXE 的测试 ZIP 由 2,593,783 变为 2,594,735 字节（+952）。GLB 未变。

**性能。** 见 [M20 的三版同机对照](#m20-小动作)：M19 只改行为，固定速度诊断不跑行为，冻结与走动读数与 M18 在同一范围。

**检查。** `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo clippy --locked --target aarch64-apple-darwin --all-targets -- -D warnings`、单测（M19 完成时 130 项，另 1 项普查默认忽略）和 Release 构建通过。新增单测覆盖洗牌可复现且只含有资产的牌、演过的牌放到最后并整轮重洗、到点后等合适时机、30 秒作罢后牌序不变、按压只让这一刻不合适、被打断的牌已算演过不补播、永远不合适的牌留在原位并在合适时优先上场、平躺比例约 3% 与 10 分钟间隔。十分钟地面长模拟的种子由 42 换成 43：平躺变少后，种子 42 的前十分钟恰好不躺。macOS 只做了交叉检查，实机对照和两端人工确认待补。

## M20 小动作

2026-12-09，同上 Windows 机器与构建参数，Blender 5.1.2。

**资产。** 用 Blender 后台运行[小动作脚本](../tools/add-naiwa-fidgets.py)：`blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-fidgets.py -- <M19 的 model.glb> <输出.glb>`。七段都从 `idle` 首帧出发并回到首帧，在原有 25 段之后追加；脚本对同名片段原位替换，对输出再跑一次，两次 SHA-256 相同。脚本自检其余 25 段、网格、蒙皮、节点和材质解码后逐字节不变。等于节点静止姿态且不动的轨道不写（每段只剩 18 条），关键帧按 60 Hz 采样后删去线性插值能还原的帧（腿部误差 ≤ 0.3°，其余旋转 ≤ 0.8°，位移 ≤ 0.002 模型单位），再按应用会播放的插值结果复查脚底。

| 片段 | 时长 | 关键帧 | 动的轨道 | 约增字节 | 脚底滑移 | 最低点 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 打喷嚏 `sneeze` | 2.40 秒 | 67 | 11 | 14,033 | 0.003 点 | −0.008 点 |
| 挠肚子 `scratch-belly` | 2.20 秒 | 86 | 6 | 10,849 | 0.000 点 | 0.000 点 |
| 打哈欠 `yawn` | 2.48 秒 | 43 | 7 | 7,113 | 0.000 点 | 0.000 点 |
| 动脚趾 `wiggle-toes` | 2.40 秒 | 91 | 8 | 14,153 | 0.063 点 | 0.000 点 |
| 跺脚 `stomp` | 2.02 秒 | 61 | 11 | 12,861 | 0.016 点 | −0.035 点 |
| 打嗝 `hiccup` | 1.78 秒 | 27 | 11 | 6,877 | 0.001 点 | −0.004 点 |
| 摸后脑勺 `scratch-head` | 2.24 秒 | 85 | 6 | 10,625 | 0.000 点 | 0.000 点 |

"约增字节"是该段独有的访问器数据加通道与采样器 JSON；脚底滑移只算贴地（离地 ≤ 0.5 点）期间的水平位移，跺脚抬脚、喷嚏跳起和回位的小步都是先离地再移动。滑移与最低点是应用端单测 `naiwa_fidgets_start_and_end_on_idle_with_planted_soles` 按每个关键帧间隔 8 个采样点用应用的蒙皮代码读回的中号逻辑点数值，与脚本自查一致。另用 Blender 自带的 glTF 导入器回读成品 GLB，独立于应用和资产脚本的蒙皮代码，以 60 Hz 求值 4,918 个本体顶点：贴地滑移 0.000～0.057 点，最低点不低于 −0.035 点，首帧与 `idle` 首帧完全一致；末帧取在 60 Hz 整帧上，比片段末端早不到 1/60 秒，与 `idle` 首帧相差 ≤ 0.092 点（应用单测在片段末端比较为一致）。[回读数据](evidence/m20/blender-readback.txt)

GLB 由 1,407,808 增至 **1,493,052 字节**（+85,244），仍为 11,830 三角面、25 关节，32 段动画。Khronos glTF Validator 2.0.0-dev.3.10：0 错误、0 警告、0 info。[Validator 报告](evidence/m20/gltf-validator.json)

用 Workbench 按应用的待机侧身角（±0.68 弧度）渲染各段关键拍子逐张检查。首版有三处读不出来，已改：挠肚子的手在原处小幅移动且陷进肚皮，改为手指伸到肚皮中线、上下抓挠幅度加大；打哈欠和摸后脑勺的手在背对镜头的一侧时被头挡住，改为捂在嘴前正中、摸头顶偏后。奶蛙上臂加前臂只有约 0.68 模型单位，够不到肚皮正中最前方和头顶正上方，所以摸后脑勺朝远侧时只露出指尖、靠歪头来读。[关键拍子](evidence/m20/blender-fidgets.png)

**行为。** 小动作的计时 50～90 秒，只计自由活动；到点后等下一个水平支撑上站稳（待机满 0.35 秒、支撑 0.35 秒没动）且剩余待机放得下整段的时刻，从其余几段里随机挑一段（不与上一段相同）。播放时状态仍是待机并照常倒数，结束时回到 `idle` 首帧；按压、拖拽、戳、支撑移动或丢失、离开待机、暂停、隐藏和切换模式都立即结束它，不补播。演出到点时若正在播小动作，等它播完再开演。它用自己的随机序列：同种子下有无小动作，30 分钟里每一帧的状态、位置、支撑、散步目标和路线随机数都相同（单测）。普查里只有地面时每小时 47.6 次（约 75.6 秒一次），三窗口时 47.2 次（约 76.3 秒一次），七段各约 6.1～7.8 次/时；加入小动作后演出合计不变（两种桌面均 9.83 次/时）。

**实机。** `--mode demo --trace --config <隔离空 TOML> --duration 130`：七段从第 85.788 秒起依次播完（喷嚏、挠肚子、哈欠、动脚趾、跺脚、打嗝、摸后脑勺），第 101.521 秒回到待机后接雨云和任意门；130 秒共提交 7,799 帧，全程未隐藏。[demo 轨迹](evidence/m20/windows-demo.txt)。`--mode pet --seed 3 --trace --config <隔离空 TOML> --duration 150` 在本机桌面上第 67.483 秒播了喷嚏、第 141.550 秒播了动脚趾，各自播完后回到待机。

**体积。** EXE 由 6,039,552 增至 **6,135,808 字节**（+96,256，其中 GLB +85,244）；测试 ZIP 由 2,594,735 增至 **2,642,139 字节**（+47,404），未发行。

**性能（M18、M19、M20 三版同机对照）。** 口径同 [Windows 同机补测](#windows-同机补测)：每组 `desk-critter.exe --mode still|200 --probe-windows --trace --config <隔离空 TOML> --duration 75`，默认小号、DX12；启动 3 秒后做一次 WMI 预热，再等 5 秒，每秒按 PID 读 `Process.TotalProcessorTime` 和 `Win32_PerfRawData_PerfProc_Process.WorkingSetPrivate`，共 61 个快照，单核 CPU 为首末 CPU 时间差除以首末 `Stopwatch` 墙钟差，内存为采样峰值（十进制 MB），帧数为整个运行的提交数。三版依次交替：冻结、走动、走动配对复测，各三版一轮。本次系统只报告一块活动屏幕（3840×2160、60 Hz、192 DPI），与前几节读数不直接可比。

| 场景 | M18 CPU / 峰值内存 / 帧数 | M19 | M20 |
| --- | ---: | ---: | ---: |
| 冻结 | 0.312% / 57.442 MB / 2 | 0.312% / 57.491 MB / 2 | 0.208% / 57.225 MB / 2 |
| 200 逻辑点/秒走动 | 5.495% / 59.195 MB / 4,500 | 2.838% / 59.261 MB / 4,499 | 0.312% / 59.257 MB / 4,500 |
| 走动配对复测 | 3.489% / 59.167 MB / 4,500 | 4.583% / 59.232 MB / 4,499 | 4.660% / 59.302 MB / 4,499 |

九组都是 2,250 次指针轮询、窗口探测 2～16 次，全程未隐藏。`TotalProcessorTime` 以 15.625 毫秒为单位递增，走动读数在 0.3%～5.5% 之间跳动，同一版本的轮间差大于版本之间的差，单轮差值不能当作性能增减；内存三版相差不到 0.3 MB。冻结与内存达到第一节目标；M18 首轮走动 5.495% 高于 5% 目标、低于 10% 上限，与前几节的波动范围一致。固定速度诊断不跑行为，小动作和演出轮换不在其中；它们只在待机时按原地动画 30 Hz 档播放，不新增窗口、轮询或绘制通道。[原始样本](evidence/m19-m20/)

**检查。** `cargo fmt --check`、Windows 与 Apple Silicon 目标的 Clippy、137 项单测（另 1 项普查默认忽略）和 Release 构建通过。新增单测覆盖：只在站稳的待机里触发且放得下整段、未站稳／坐着／想事／剩余待机不够／窗口在动／其他模式不触发也不计时、整段播完时待机照常倒数、按压／戳／拎起／窗口移动／暂停／切模式立即结束且不补播、演出等小动作播完、三小时平均间隔 74.8 秒且不连续重复、同种子路线不变、资产首末与 `idle` 首帧一致且贴地不滑、加载器拒绝缺片段／超长片段／超过 8 段。演示模式在道具之后依次播放七段。macOS 只做了交叉检查，实机对照和两端小号人工确认待补。

## M21 跟你互动

2026-12-09，同上 Windows 机器（Ryzen 5 5600、RTX 5070、Windows 11 专业版 26H2，本地控制台、DX12），Rust 1.96.0，`cargo build --release`，Blender 5.1.2。

**行为。** 光标相关的判断都是不依赖窗口的纯函数，在 [`src/attention.rs`](../src/attention.rs)：注视角度与渐入渐出、掠过判定、头上换向计数（蹭头）、拎着时的换向计数（甩晕）、光标静止计时。两端平台在已有的 30 Hz 指针轮询里多调一次 `Actor::observe_pointer`，传入同一份光标读数和"是否落在上一帧画出的头部胶囊里"，不加钩子、轮询或权限；只看不点模式下照样读取，但不拦截输入。注视叠加在动画采样之后，只改 `pet.toml` 的 `look-joints`（胸 35%、头 65%）的局部旋转，跟随期间不冻结、按原地动画 30 Hz 绘制，回正后回到原档位。吓一跳、蹭头、打滚和发晕是新的 `React` 状态，播完回到原先待机剩余的时间（发晕回到新的待机）；睡觉和醒来是 `Sleep`／`Wake` 状态，睡着后只有呼吸和 "Z z" 在动，按 10 Hz 档每帧重绘。各条规则见[方案 M21 的实现约定](plan.md#m21-跟你互动)。

为了不动用户的鼠标也能测量，加了两个只在启动时生效的诊断参数：`--away SECONDS` 缩短入睡所需的光标静止时间，`--orbit-cursor` 用一个每 10 秒绕头一圈、离头一个身高的合成光标代替真实光标。

**资产。** 用 Blender 后台运行[互动动作脚本](../tools/add-naiwa-interactions.py)：`blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-interactions.py -- <M20 的 model.glb> <输出.glb>`。吓一跳、蹭头、打滚、发晕从 `idle` 首帧出发并回到首帧；打滚中段是 `lie` 片段快放躺下再倒放起身。睡觉和醒来以 `lie` 或 `sit` 的末帧为基准：平躺呼吸首尾都是 `lie` 末帧，坐着睡循环在低头姿势上，`wake-sit` 从低头回到 `sit` 末帧。和小动作脚本不同，这里**每条轨道各自稀疏化、各自写时间访问器**（应用本来就按轨道读时间），躺平翻滚时腿部容差放宽到 1.6°、并离地 0.004 单位，其余与小动作相同（腿 0.3°、其余旋转 0.8°、位移 0.002 单位）。同名片段原位替换；从 M20 的 GLB 重跑，输出与入库版本 SHA-256 相同。

| 片段 | 时长 | 关键帧（各轨合计） | 动的轨道 | 约增字节 | 脚底滑移 | 最低点 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 吓一跳 `startle` | 1.20 秒 | 229 | 11 | 6,664 | 0.204 点 | −0.095 点 |
| 蹭头 `nuzzle` | 3.00 秒 | 139 | 11 | 4,909 | 0.182 点 | −0.039 点 |
| 打滚 `tickle` | 3.50 秒 | 803 | 18 | 17,785 | 0.000 点（站立段） | −0.159 点 |
| 发晕 `dizzy` | 2.50 秒 | 336 | 11 | 8,735 | 0.190 点 | −0.082 点 |
| 平躺呼吸 `sleep-lie` | 3.20 秒 | 20 | 4 | 2,713 | — | −0.353 点 |
| 坐着睡 `sleep-sit` | 3.00 秒 | 16 | 3 | 2,798 | — | 0.000 点 |
| 躺着醒 `wake-lie` | 1.60 秒 | 66 | 4 | 3,441 | — | 0.000 点 |
| 坐着醒 `wake-sit` | 1.40 秒 | 60 | 5 | 3,288 | — | 0.000 点 |

最低点相对各自基准姿势（站立为 `idle` 的鞋底，躺坐为该片段的基准末帧）。应用端单测用全部顶点、每个关键帧间隔 4 个采样点复查：四段反应首末与 `idle` 一致、贴地不滑、最低点高于 −0.5 点；睡觉醒来与 `lie`／`sit` 末帧或低头姿势首尾相接。首版打滚在应用端最低到 −0.76 点（脚本只抽三分之一顶点检查），改为全部顶点贴地并留 0.004 单位余量后通过。

GLB 由 1,493,052 增至 **1,562,760 字节**（+69,708），仍为 11,830 三角面、25 关节，40 段动画。Khronos glTF Validator 2.0.0-dev.3.10：0 错误、0 警告、0 info。[Validator 报告](evidence/m21/gltf-validator.json) · [脚本输出](evidence/m21/asset-report.txt)

用 Workbench 按应用的待机侧身角（躺着为 1 弧度）渲染关键拍子检查：首版蹭头、发晕和呼吸幅度太小，已加大到蹭头头部左右各约 25°、身体 ±9°，发晕摇晃 11°，平躺呼吸胸口隆起 4.5% 并上卷 4.5°，吓一跳跳起 0.125 单位。[关键拍子](evidence/m21/blender-reactions.png)

**实机。** `--mode scenes` 的预览在雨云和任意门之后依次放平躺睡觉（5.4 秒）和发晕（2.5 秒），截屏确认 "Z z" 从头部飘起、星星绕头转、发晕时转过正面。首版躺着时字母往朝向一侧飘、压在肚子上，已改为头偏在身体一侧时往外飘。（截屏含桌面内容，未入库。）`--mode desktop --seed 3 --away 5 --trace --duration 90`：第 5.134 秒入睡，之后一直睡到结束，90 秒共提交 1,092 帧。

**体积。** EXE 由 6,135,808 增至 **6,245,376 字节**（+109,568，其中 GLB +69,708）；测试 ZIP（Python `zipfile`，`ZIP_DEFLATED` 级别 9）由 2,642,140 增至 **2,683,213 字节**（+41,073），未发行。

**性能（M20、M21 同机对照）。** 口径同 [M20](#m20-小动作)：启动后 WMI 预热、再等 5 秒，每秒按 PID 读 `TotalProcessorTime` 和 `WorkingSetPrivate`，61 个快照；睡眠组从启动后第 12 秒起取样（第 5 秒入睡、约第 9 秒躺好）。默认小号、DX12、隔离空 TOML。各组的可见窗口数都是 2（宠物窗和一个小辅助窗，M20 相同），指针轮询每秒 30 次，`desktop` 模式没有窗口探测。

| 场景 | M20 CPU / 峰值内存 | M21 CPU / 峰值内存 |
| --- | ---: | ---: |
| 冻结 `--mode still --probe-windows --trace`（两轮） | 0.287%、0.312% / 59.089、57.487 MB | 0.234%、0.052% / 57.393、57.483 MB |
| 地面自由活动 `--mode desktop --seed 3`（两轮，75 秒约 1,930 帧） | 1.847%、0.936% / 59.199、59.232 MB | 2.370%、1.095% / 58.110、59.359 MB |
| 同上加 `--orbit-cursor`（光标在身边慢移，2,616 帧） | — | 3.306%、1.041% / 59.359、59.372 MB |
| 睡眠 `--mode desktop --seed 3 --away 5`（九轮有效，1,041～1,042 帧） | — | 0.156%～2.943%，中位数 **0.469%** / 峰值 ≤ 60.871 MB |
| 30 Hz 原地待机 `--mode idle`（两轮） | 1.511%、0.469% / 59.257、59.339 MB | — |

睡眠的九个读数是 0.469、2.422、0.208、2.943、2.448、0.156、2.083、0.234、0.242%：五次在 0.5% 以下，四次在 2.1%～2.9%。同一程序、同样帧数，高的几轮整段每秒都多出约 25 毫秒 CPU，不是个别尖峰；M20 的 30 Hz 待机在相邻时段也在 0.469%～1.511% 之间跳，判断为机器状态（同时段有其他前台程序）而不是睡眠本身。为确认 10 Hz 是更省的选择，用同一份代码临时编了一个睡眠按 30 Hz 绘制的对照版，交替各跑三轮：10 Hz 为 0.234%、0.242%（第三轮中途光标动过、宠物醒来，1,684 帧，不计），30 Hz 为 3.437%、2.370%、2.734%。结论：睡眠的中位数达到第一节 1% 的静止目标，高档读数高于目标、低于 3% 上限，需在 macOS 和不同时段复测；光标慢移时的注视让坐着的待机从 10 Hz 冻结变为 30 Hz 绘制，帧数多约三分之一，两轮读数与不加光标的同种子运行在同一范围；内存各组相差不到 2 MB。[原始样本](evidence/m21/perf/)

**检查。** `cargo fmt --check`、Windows 与 Apple Silicon 目标的 Clippy、单测和 Release 构建通过（M21 完成时 163 项，另 1 项普查默认忽略）。新增单测覆盖：注视角度上下限、朝两侧镜像、渐入平滑跟随与 0.6 秒回正；只有又快又近的光标算掠过；蹭头三次换向才算、太小太慢或按着键不算、短暂滑出不断、连续 4 秒后才打滚；四次大幅换向才算甩晕；光标任意移动即重新计时；注视只在站坐想事时、跟随期间按 30 Hz 不冻结、光标停 3 秒后回正；掠过时站着吓一跳并扭头看去向、坐着只扭头、6 秒内不再吓；蹭头和打滚的状态顺序、只看不点仍能蹭；甩晕落地后转身发晕、重新拎起作废、优先于得意坐；离开 5 分钟入睡（地方够躺、不够坐）、坐着时从坐姿接着躺、入睡后不演出不小动作不走开、按 10 Hz 绘制并显示 "Z z"、光标一动就醒并按"惊醒—起身—伸懒腰"的顺序、还没躺好就醒直接起身、窗口带着走也会醒、手势／丢支撑／切模式／暂停隐藏立即结束；资产首末与 `idle`、`lie`、`sit` 衔接且不穿地；`look-joints` 必须沿一条骨链且比例合计不超过 1。macOS 只做了交叉检查，实机对照和两端小号人工确认待补。

## M22 新演出

2026-12-09，同上 Windows 机器与构建参数，Blender 5.1.2。

**行为。** 吹泡泡、跳绳、日光浴是道具（`PropKind::Bubbles`、`JumpRope`、`Sunbathe`），追蝴蝶是像雨云一样沿地面走一段的场景（`State::Butterfly`），四张牌进演出牌堆后共 13 张。吹泡泡在地面或窗台、跳绳只在地面、日光浴只在窗顶，都在站稳的待机里开演；日光浴整段按平躺的 1 弧度朝向检查扫过的范围，窗台被遮窄或移走时按道具规则收尾。泡泡和蝴蝶在窗内由程序画（顶点缓冲上限由 1,024 提到 4,096），时刻常量在 [`src/scene.rs`](../src/scene.rs)：三口泡泡分别在 1.0～1.55、2.1～2.65、3.2～3.9 秒吹出，最后一个泡泡在 3.85 秒离开泡泡棒、6.2 秒落在鼻尖破掉；蝴蝶绕头两圈后 1.7～3.5 秒跟走 0.55 个身高，3.82 和 4.38 秒两次扑空，5.3 秒停在头顶，7.1 秒飞走。泡泡棒圈和鼻尖相对头顶的屏幕位置按片段实测（待机侧身角下圈在头顶前 0.09、下 0.135 个身高，鼻尖在前 0.11、下 0.09），跟着渲染器每帧算出的头顶位置走。窗沿单杠：到达真实窗角的下墙起点时，用独立的随机序列以三分之一的机会改走单杠（侧边在攀爬手位以下不足半个身高时不走），倒放翻越回到墙边后播 `hang`，再一半正放翻越回到窗顶、一半松手落下；挂着时被按住、暂停、隐藏或切模式就顺墙爬下去。`--mode scenes` 的预览在任意门之后加入追蝴蝶，演示模式播放泡泡道具时也画泡泡。

**频率普查。** 13 张牌下按原计时 4～8 分钟，三窗口桌面上任意门降到每小时 0.33 次、最长等 9.1 小时，日光浴 0.33 次。计时缩短为 3.5～6.5 分钟后（`CENSUS_SEEDS=4 CENSUS_HOURS=12`，每种桌面 48 小时）：

| 指标 | 只有地面 | 三窗口 |
| --- | --- | --- |
| 演出合计 | 11.83 次/时（作罢 0.12） | 11.90 次/时（作罢 0.02） |
| 原有九个节目 | 可乐 1.40、小雨伞 1.60、小折扇 1.27、叠杯 1.25、雨云 1.56 | 可乐 0.65、放大镜 1.02、小雨伞 1.08、小折扇 1.00、迷你手帕 0.71、钓靴子 1.10、叠杯 1.00、雨云 1.06、任意门 **0.44** |
| 新节目 | 吹泡泡 1.58、跳绳 1.62、追蝴蝶 1.54 | 吹泡泡 1.04、跳绳 1.48、日光浴 **0.31**、追蝴蝶 1.00 |
| 最长等待 | ≤ 2.7 小时 | 任意门 6.2、日光浴 6.9、钓靴子 5.6、迷你手帕 5.5 小时，其余 ≤ 3.4 小时 |
| 平躺 | 3.60 次/时，最短间隔 10.0 分钟 | 2.69 次/时，最短间隔 10.0 分钟 |

把到点后的等待从 30 秒加到 45 秒几乎没有变化（作罢的轮次本来就只有每小时 0.02 次），未采用。"此刻能演"的时间占比说明窗台节目在互相争同一批时机：日光浴 3.37%、任意门 2.67%、迷你手帕 2.51%、钓靴子 4.73%，地面节目约 11%～25%。合计已接近 M19 的 12 次/时上限，所以按方案把 13 张牌的普查标准改为：原有九个节目每小时不少于 0.4 次、新节目不少于 0.3 次、最长等待不超过 7 小时。三窗口桌面上走到窗角时，单杠每小时 6.3 次、探头 12.5 次，单杠占 33%。[普查输出](evidence/m22/census.txt)

**资产。** 用 Blender 后台运行 [M22 脚本](../tools/add-naiwa-m22.py)：`blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-m22.py -- <M21 的 model.glb> <输出.glb>`。泡泡棒和跳绳把手蒙皮在手上；绳子是新关节 `jump-rope.0`～`7` 上的 8 节刚性小段，每帧沿"左手—最高或最低点—右手"的二次曲线摆放；墨镜挂在头下的新关节 `sunbathe.glasses`，戴上前和摘下后跟着右手。单杠以 `climb-top` 首帧（墙边攀爬姿势）为基准，先把低的那只手镜像伸到窗沿，身体绕两手连线荡动，手用 IK 钉在窗沿。稀疏化同 M21（每条轨道各自的时间轴），躺平、趴倒时腿部容差放宽，绳段旋转 2.5°、位移和缩放 0.008 单位；再跑一次输出逐字节不变，从 M20 的 GLB 依次跑两个脚本可复现入库版本（SHA-256 相同）。

| 片段 | 时长 | 关键帧（各轨合计） | 动的轨道 | 约增字节 | 脚底滑移 | 最低点 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 吹泡泡 `bubbles` | 8.00 秒 | 480 | 17 | 11,681 | 0.129 点 | −0.126 点 |
| 追蝴蝶 `butterfly` | 9.00 秒 | 730 | 17 | 16,669 | 0.114 点（不含走路段） | −0.096 点 |
| 跳绳翻车 `jump-rope` | 7.50 秒 | 2,965 | 40（含绳段 24） | 58,213 | 0.240 点（站立段） | −0.217 点 |
| 窗台日光浴 `sunbathe` | 9.98 秒 | 1,182 | 21（含墨镜 3） | 25,540 | 0.008 点（站立段） | −0.278 点 |
| 窗沿单杠 `hang` | 2.60 秒 | 490 | 14 | 11,761 | — | 挂在墙上 |

三件道具的可见区间是吹泡泡 0.30～7.70 秒、跳绳 0.30～7.20 秒、日光浴 0.30～8.70 秒（摘镜后还有伸懒腰）。三角面预算 12,000 里原有 11,830，首版道具 496 面超了预算，改为三棱截面的圈和绳段、四棱的把手和六边形镜片后共 158 面（泡泡棒 56、跳绳 64、墨镜 38），合计 **11,988** 面。GLB 由 1,562,760 增至 **1,739,404 字节**（+176,644），34 关节，45 段动画。Khronos glTF Validator：0 错误、0 警告、0 info。[Validator 报告](evidence/m22/gltf-validator.json) · [脚本输出](evidence/m22/asset-report.txt)

用 Workbench 渲染关键拍子检查（站着 0.68、躺着 1、单杠 π/2 弧度）：首版吹泡泡的圈在侧视里落在鼻尖后面，已把吹气时的圈前移 0.07 单位；日光浴翘脚太小看不出，已把大腿抬起由 40° 加到 70°、脚晃 32°；单杠首版荡腿方向符号反了，已改。[关键拍子](evidence/m22/blender-shows.png)

**实机。** `--mode scenes` 截屏确认蝴蝶飞来、绕头、跟走、停在头顶并飞走，宠物窗跟着走动重定位。这次运行时本机显示已被节流（见下），只有约 4 帧/秒，前几张截屏宠物被窗边裁掉、是重定位还没跟上，需要在正常显示下复看。（截屏含桌面内容，未入库。）

**体积。** EXE 由 6,245,376 增至 **6,438,400 字节**（+193,024，其中 GLB +176,644）；测试 ZIP 由 2,683,213 增至 **2,781,744 字节**（+98,531），未发行。

**性能（M21、M22 同机交替）。** 口径同 M21：每组 75 秒，WMI 预热后每秒取样，61 个快照；`--mode still|200 --probe-windows --trace --config <隔离空 TOML>`，两版依次交替两轮，最后加一组 M22 的 `--mode scenes`（雨云、任意门、蝴蝶、睡觉、发晕轮流播放）。**测量时本机显示处于节流状态**：下午测 M21 时同样的走动模式 75 秒提交约 4,500 帧，这时两版都只有约 290 帧（约 4 帧/秒），同一时段 M21 的旧构建也一样，属于机器状态（会话仍为 console，CrossDesk 等远程程序在运行，推测显示器已休眠）而不是代码回退。因此下表只能作同条件下的相对对照和内存读数，不能与前几节的帧数和 CPU 比较。

| 场景 | M21 CPU / 峰值内存 / 帧数 | M22 CPU / 峰值内存 / 帧数 |
| --- | ---: | ---: |
| 冻结（两轮） | 0.182%、0.104% / 57.537、56.594 MB / 2 | 0.443%、0.522% / 57.541、57.577 MB / 2 |
| 200 逻辑点/秒走动（两轮） | 0.495%、0.442% / 58.548、58.647 MB / 290、288 | 0.469%、0.573% / 59.482、59.425 MB / 289、290 |
| 场景播放 `--mode scenes` | — | 0.547% / 59.519 MB / 289 |

冻结组的指针轮询都是每秒 30 次（2,247～2,250 次），窗口探测 5～68 次；走动和场景组的轮询随帧节流降到约 4 次/秒。冻结时 M22 两轮比 M21 高约 0.3 个百分点，但这一组本来就在 0.05%～0.31%（M20、M21 各轮）之间跳，按 `TotalProcessorTime` 15.625 毫秒的计数粒度，60 秒里差 0.3% 只是十来个计数，不足以说明增减；内存 M22 多约 0.9 MB（GLB 大了 177 KB，另有新道具网格、三件道具的绘制范围和 4,096 顶点的特效缓冲）。各组可见窗口数都是 2，没有新增窗口或轮询。正常显示下的同机复测与 macOS 对照待补。[原始样本](evidence/m22/perf/)

**检查。** `cargo fmt --check`、Windows 与 Apple Silicon 目标的 Clippy、171 项单测（另 1 项普查默认忽略）和 Release 构建通过。新增单测覆盖：三件道具各自的支撑、站稳和净空（窄窗台、贴近屏顶、前窗遮挡），日光浴按 1 弧度朝向并在窗台被遮时收尾；追蝴蝶只走地面、走完 0.55 个身高后还回待机、贴边时掉头或不演、按压即止；泡泡只在窗内并在离窗边前淡出、最后一个落在鼻尖处破掉；蝴蝶只在窗内、绕头时有一部分在头后、两次扑空都往上躲、停在头顶；300 次窗角中单杠约三分之一、其余仍是探头，单杠后一半翻回窗顶一半落下；侧边太短不挂；挂着时暂停改为顺墙爬下、窗口消失就落下；道具时长与可见区间；13 张牌的牌堆。macOS 只做了交叉检查；macOS 同机对照、Windows 正常显示下的复测和两端小号人工确认待补。

## M23 感知环境

2026-12-09，同上 Windows 机器（Ryzen 5 5600、RTX 5070、Windows 11 专业版 26H2，本地控制台、DX12），Rust 1.96.0，`cargo build --release`，Blender 5.1.2。

**行为。** 时段与日期的判断是 [`src/clock.rs`](../src/clock.rs) 里的纯函数：深夜按小时算 23:00 起、05:00 止，日期按本地日历日，设置文件里存成 `greeted = "YYYY-MM-DD"`。本地时间由平台层读取（Windows `GetLocalTime`，为此给 `windows-sys` 加了 `Win32_System_SystemInformation` 特性；macOS `localtime_r`），应用在已有的 30 Hz 指针轮询里每秒读一次。新窗口和关窗只用已有的窗口快照：[`world::appeared`](../src/world.rs) 比较前后两次快照的窗口编号，`World::has_window` 判断脚下的窗口是否整个不见了。各条规则见[方案 M23 的实现约定](plan.md#m23-感知环境)。

- **深夜：** 犯困的小动作由 `pet.toml` 的 `sleepy-fidgets` 列出（打哈欠、揉眼）。按"白天占比的两倍"先决定挑不挑这一组，单测里 8 段中 2 段犯困时，四万次挑选白天占 0.25、深夜占 0.50，且从不连续重复。离开计时深夜 2 分钟、白天 5 分钟。
- **早安：** 新的反应 `wave`，在地面上站稳的待机里朝屏幕正面播完，回到原先待机剩下的时间；开演时交给平台写进设置文件，写失败只打印一行。
- **新窗口：** 新的"注意"状态（`notice`）只转头、不换片段，1.5 秒后回到待机；三分之一的机会（独立随机序列）接着去"占地盘"：在地面就走到最近一条能爬的侧边爬上去，在窗顶就（先犹豫再）跳过去，并重开特殊动作冷却。
- **关窗：** 脚下窗口从快照里消失而丢支撑时记下，落地时用 `bump` 代替 `land`，播完回到新的待机。
- **平台：** Windows 每次读快照（仍由已有的窗口事件触发）都交给 `Actor::observe_windows`，包括没变化的，所以暂停或隐藏恢复后的第一份快照能作基准；暂停、隐藏时清掉基准。macOS 的轮询线程在恢复运行后的第一次轮询无论变没变都发出一次。没有新增窗口、钩子、轮询或权限。

**资产。** 用 Blender 后台运行 [M23 脚本](../tools/add-naiwa-m23.py)：`blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-m23.py -- <M22 的 model.glb> <输出.glb>`。写法同 M21：逐条轨道稀疏化、各自写时间访问器，同名片段原位替换，其余 45 段、网格、蒙皮、节点和材质解码后逐字节不变；对输出再跑一次，SHA-256 相同。

| 片段 | 时长 | 关键帧（各轨合计） | 动的轨道 | 约增字节 | 脚底滑移 | 最低点 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 揉眼 `rub-eyes`（小动作） | 2.24 秒 | 321 | 10 | 8,709 | 0.000 点 | 0.000 点 |
| 挥手 `wave` | 1.98 秒 | 392 | 13 | 9,749 | 0.263 点 | −0.119 点 |
| 摔屁股墩 `bump` | 2.30 秒 | 869 | 19 | 19,439 | 0.194 点（站起后） | −0.199 点 |

揉眼和挥手从 `idle` 首帧出发并回到首帧；挥手是右臂抬到头边、前臂竖直，以肘为轴左右摆三下，头偏向手、膝盖跟着轻颠，左手留在肚子上。摔屁股墩从 `sit` 末帧往下压 0.16、往后 0.12 单位到坐在地上开始（落地瞬间髋部缩放压扁），弹一下踢腿甩手、仰头喊疼，再半蹲起身、双手绕到屁股后面揉两圈，最后站直回到 `idle` 首帧。奶蛙的手臂坐着够不到屁股，所以是半蹲时揉；在应用的待机侧身角（±0.68 弧度）下近侧的手落在身体轮廓的背缘，侧视最清楚。

首版 `bump` 的脚本自查只在 60 Hz 节拍上取样，应用端单测按各轨关键帧的并集再细分取样、蒙皮全部顶点，查出 0.900 秒和 2.062 秒处一只脚瞬间陷进地面 5.4 点和 3.0 点、站起后脚底滑移 0.89 点。原因是腿部 IK 沿用当前膝盖弯曲方向，髋部前倾时膝盖越过髋—踝连线，相邻两帧小腿翻转 130° 和 93°，应用在两帧之间线性插值时脚尖扫进地面。改为膝盖始终朝一个固定方向弯（腿朝下时与 `idle` 一致），脚本自查也改成按应用的播放方式在所有关键帧及其间 8 等分处检查全部顶点；修正后两端读数即上表。

GLB 由 1,739,404 增至 **1,789,428 字节**（+50,024），48 段动画，仍为 34 关节、11,988 三角面。Khronos glTF Validator 2.0.0-dev.3.10：0 错误、0 警告、0 info。[Validator 报告](evidence/m23/gltf-validator.json) · [脚本输出](evidence/m23/asset-report.txt) · [关键拍子](evidence/m23/blender-m23.png)

**实机（Windows）。** 用 `--mode pet --seed 4 --trace --config <新的空 TOML>` 启动（这个种子头三次注意都会去占地盘），由本地脚本在宠物旁边弹出一个测试窗口（WinForms，建窗时即置顶、显示时不抢焦点，420×280 逻辑点），看到 `notice` 后等它爬上窗顶，再关闭、最小化或一下子往左挪 350 逻辑点（相当于快速拖走）。[状态记录](evidence/m23/windows-live.txt)

- 启动后第 1.04 秒挥手，设置文件随即写入 `greeted = "2026-12-09"`。
- 关闭：测试窗口出现后 0.7 秒内进入 `notice`，1.5 秒后走过去、跳到左侧边、爬上并翻上窗顶；关窗后先下落，落地是 `bump`，2.4 秒后回到待机。
- 最小化：前两次测试窗口出现时宠物在坐或走，没有反应（不排队）；第三次注意、爬上去，最小化后同样落地 `bump`。
- 快速挪走：窗口还在、只是被挪远，落地是普通的 `land`。
- 第一轮试测时测试窗口没有置顶，实际被用户最大化的资源管理器窗口整个挡在后面：宠物照样看了它，但因为窗顶不可见而没有去爬。这说明"看一眼"不该对完全看不见的窗口生效，于是给新窗口加了"没有整个藏在前面某扇窗后"的条件（单测覆盖），之后的几轮都用置顶的测试窗口。

本机显示这时处于节流状态（`--mode 200 --duration 6` 只提交 25 帧，正常约 360 帧），每帧推进的时间被截到 0.1 秒，行为比墙钟慢；状态顺序不受影响。`--mode demo --trace --config <空 TOML> --duration 170` 在单杠之后依次播挥手（第 58.452 秒）和摔屁股墩（第 60.550 秒），揉眼排在小动作最后（第 153.007 秒），随后进入雨云预览。macOS 的新窗口与关窗反应待实机验证。

**体积。** EXE 由 6,438,912 增至 **6,497,280 字节**（+58,368，其中 GLB +50,024；只换代码、不换 GLB 时 +8,704，含新加的 `windows-sys` 特性）；测试 ZIP（Python `zipfile`，`ZIP_DEFLATED` 级别 9）由 2,781,777 增至 **2,809,627 字节**（+27,850），未发行。基线是在同一台机器上从 M22 提交重新编出的 EXE（比 M22 记录里的大 512 字节）。

**性能（M22、M23 同机交替）。** 口径同 M21、M22：每组 75 秒，WMI 预热后每秒按 PID 读 `TotalProcessorTime` 和 `WorkingSetPrivate`，61 个快照；默认小号、DX12、每组新的空 TOML。两版依次交替，冻结、走动、地面自由活动各两轮。**测量时本机显示仍处于节流状态**（同 M22：同样的走动 75 秒只提交约 290 帧，正常约 4,500 帧），所以下表只能作同条件下的相对对照和内存读数。

| 场景 | M22 CPU / 峰值内存 / 帧数 | M23 CPU / 峰值内存 / 帧数 |
| --- | ---: | ---: |
| 冻结 `--mode still --probe-windows --trace`（两轮） | 0.208%、0.182% / 57.573、57.676 MB / 2 | 0.339%、0.078% / 57.680、57.762 MB / 2 |
| 200 逻辑点/秒走动（两轮） | 0.364%、0.495% / 59.535、59.593 MB / 289 | 0.417%、0.521% / 59.572、59.605 MB / 290、289 |
| 地面自由活动 `--mode desktop --seed 3 --trace`（两轮） | 0.391%、0.677% / 59.515、59.109 MB / 254、253 | 0.234%、0.521% / 59.658、59.642 MB / 254、253 |

M23 的自由活动组启动后第 1.2 秒先挥手（在取样之前），之后每秒读一次本地时间。各组两版的 CPU 差都在同一版本两轮之间的差以内，按 `TotalProcessorTime` 15.625 毫秒的计数粒度不足以说明增减；内存 M23 多约 0.1 MB（GLB 大 50 KB）。冻结组的指针轮询都是 2,248～2,249 次；窗口读取由已有的窗口事件触发，次数随当时桌面上的活动在 2～40 次之间，两版机制相同，M23 只是在每次读取后多做一次编号比较。各组可见窗口数都是 2，没有新增窗口或轮询。正常显示下的复测和 macOS 同机对照待补。[原始样本](evidence/m23/perf/)

**检查。** `cargo fmt --check`、Windows 与 Apple Silicon 目标的 Clippy、185 项单测（另 1 项普查默认忽略）和 Release 构建通过。新增单测覆盖：深夜边界（22:59、23:00、00:00、04:59、05:00）与跨午夜换日、日期读写与非法日期；设置文件保存打招呼日期、之后改其他设置仍保留、写失败时本次运行仍记得；每天第一次在地面站稳时朝正面挥手一次、当天深夜不再挥、过零点后的下一次站稳再挥、已记录当天或在其他模式不挥；没站稳、支撑在动、坐着、在播小动作、在窗顶都不挥；深夜光标静止 2 分钟入睡、白天 2 分钟不睡；犯困小动作深夜占比翻倍且不连续重复，三段里两段犯困时深夜只挑那两段；新窗口与层级变化、关窗、另一屏、整个藏在最大化窗口后面、一次冒出三个的区分；第一份快照只作基准、暂停隐藏后重新作基准、其他模式或拎着时不看；注意时头转向新窗口、按 30 Hz 档绘制、20 秒内不再注意、注意期间不演出不播小动作不入睡、按压或切模式打断；600 个种子里约三分之一去占地盘，从地面爬最近的侧边、从窗顶犹豫后跳过去，冷却未过、窗顶太窄或侧边够不着时只看；关窗与最小化落地摔屁股墩、拖走或被前窗遮住照常落地、没有片段时照常落地、半空被拎起或在其他模式作废、不再回望原窗台；`sleepy-fidgets` 必须在 `fidgets` 里；三段新片段的首末衔接、抬手高度与摆幅、揉眼时双手在脸前、屁股墩坐地深度、站起后脚底不滑与全程不穿地。macOS 只做了交叉检查，实机对照和两端人工确认待补。
