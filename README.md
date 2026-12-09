# Desk Critter

![Desk Critter 宣传插画：奶蛙站在两扇叠放的窗口顶边](docs/showcase/hero.webp)

**奶蛙是一只会把你的应用窗口当成窗台的 3D 桌面宠物。** 它会扶着肚子散步、沿窗口边缘爬上爬下，累了就坐一会儿，或者躺下拍拍肚子。

[下载最新版本](https://github.com/comTg/desk-critter/releases/latest) · [看实机演示](#实机演示) · [从源码运行](#从源码运行)

## 下载与安装

支持 **macOS（Apple 芯片）** 和 **Windows（x64）**。从 [GitHub Releases](https://github.com/comTg/desk-critter/releases/latest) 选择对应的安装包：

| 平台 | 下载 | 安装方式 |
| --- | --- | --- |
| macOS（ARM64） | `macos-arm64.dmg` | 打开 DMG，将 **Desk Critter** 拖到「应用程序」，再打开应用。 |
| Windows（x64） | `windows-x86_64.zip` | 先把 ZIP 解压到可写目录，再双击 `desk-critter.exe`。 |

v0.1.3 的 macOS DMG 为 **2.76 MB**，Windows ZIP 为 **2.53 MB**。[查看包体积与性能记录](docs/measurements.md#v013-正式发行包)

macOS 发行包未经过 Apple 公证。如果首次打开被拦截，确认文件来自官方 Release 后，可在「系统设置 → 隐私与安全性」查看「仍要打开」选项。

## 和奶蛙玩

| 操作 | 奶蛙会做什么 |
| --- | --- |
| 轻点一下 | 缩一缩、捂住肚子，再朝鼠标瞥一眼。 |
| 按住拖动，松手 | 把奶蛙拎起来再抛出去。扔准了，它会在窗口顶边坐一会儿。 |
| 拎着使劲来回甩 | 落地后晕乎乎地转一圈，头顶绕着小星星。 |
| 鼠标在它身边慢慢移动 | 它会转头看着鼠标；鼠标飞快掠过时先吓一跳，再扭头看鼠标去了哪儿。 |
| 不按键，用鼠标在它头上来回蹭 | 歪着头往"手"上蹭，再满足地拍拍肚子；一直蹭下去，它会痒得仰面打个滚。 |
| 鼠标 5 分钟没动 | 就地躺下（地方不够就坐着）睡着，头顶飘起 "Z z"；鼠标一动就惊醒、左右张望，再起身伸个懒腰。 |
| 放着不管 | 在桌面和可见窗口之间活动，偶尔回到之前去过的窗台；站着时会打个喷嚏、挠挠肚子或打个哈欠；时不时摸出可乐、放大镜之类的小道具，在窗沿钓起一只雨靴，吹泡泡、追蝴蝶、跳绳翻车，或戴上墨镜在窗台晒太阳；走到窗角时偶尔抓着窗沿荡两下。 |
| 拖动它脚下的窗口 | 慢慢挪窗时，它会张开双手稳住身体，窗口停下再收手。 |
| 右键奶蛙，或打开菜单栏／系统托盘图标 | 切换大小和行为（自由活动、跟随鼠标、原地待着），或暂停、隐藏、退出。 |

只有点中奶蛙才会拦截点击，周围的透明区域仍可操作下面的应用。想让它只陪着不打扰，可以在托盘菜单勾选 **Click through**：奶蛙照常活动，连点在它身上的点击、拖动和右键也都交给下面的应用；只能从托盘取消，每次启动默认关闭。也可以在托盘菜单开启全屏时隐藏、仅在当前显示器活动或登录时启动。发行版可从 **Updates** 检查更新，下载完成后重启安装。

## 实机演示

![Windows 实机对照：左边扔中窗台后坐下，右边没扔中、落回桌面](docs/showcase/naiwa-window-toss-windows.webp)

上面是 Windows 的两次抛掷对照：左边落在窗台上，奶蛙得意地坐下；右边落回桌面，奶蛙站起来。画面来自 M12 的实际桌面窗口，拖放手势由录制脚本回放。

| macOS · 扶肚散步 | Windows · 翻上窗口顶边 |
| --- | --- |
| <img src="docs/showcase/naiwa-walk-macos.gif" height="210" alt="奶蛙扶着肚子，从停驻过渡到走路"> | <img src="docs/evidence/m11/windows-traverse.png" height="210" alt="奶蛙沿真实应用窗口的侧边攀爬，抬手伸向窗口顶边"> |

画面来自早期版本的实机验证：[macOS 原始走路录屏](docs/evidence/m3/idle-walk.mp4) · [Windows 下墙截图](docs/evidence/m11/windows-descend.png)。页首封面是宣传插画，不是应用截图。

## 从源码运行

在 macOS 或 Windows 上使用 Rust stable 工具链，在项目根目录执行：

```sh
cargo run --release --locked
```

应用使用 Rust、winit 和 wgpu，单进程运行在原生透明窗口上，不使用 WebView 或游戏引擎。macOS 使用 Metal，Windows 使用 DirectX 12。奶蛙模型和动画随二进制一起构建，无需另外下载。

[设计与里程碑](docs/plan.md) · [性能实测](docs/measurements.md) · [打包与发行](docs/release.md)
