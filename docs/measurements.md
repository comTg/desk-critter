# 实测记录

测试环境为 Apple M2 Mac mini（arm64）、macOS 15.7.3（24G419）、Rust 1.95.0。主屏和副屏均为 60 Hz，逻辑分辨率 2048×1152，背板缩放 2×。Release 使用 LTO、单编译单元、`panic = "abort"` 和 strip。表中 MB 按 1,000,000 字节换算。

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

## M4 骨骼动画渲染

按方案启用三节骨骼胶囊体。M2 的 Windows 实机验证顺延到 M6 后。奶娃完成了 M3 的三视图阶段，后续还有三维重建、绑定和动作验收。[奶娃正、侧、背三视图](reference/naiwa-turnaround/README.md)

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

| 项目 | M1（`0239370`） | M4 | 增量 |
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

M5、M6 使用占位模型，活动范围为主屏。按方案顺延 Windows M2 实机验证，奶娃正式模型仍处于独立的 M3 美术流程。
