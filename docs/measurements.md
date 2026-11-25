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

`--mode` 接受 `60`、`200`、`800`、`idle` 和 `still`，默认 200 点/秒。拖动松手后保持在落点。`--duration` 到期后退出并打印提交帧数和光标轮询次数，常驻测试时可以在启动终端按 Ctrl+C 退出。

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
