# Desk Critter 发行操作

## 构建和发布

- 试打包时，从 GitHub Actions 的 **Release → Run workflow** 选择分支。运行结束后，从该次运行的 **Artifacts** 下载 macOS ARM64 和 Windows x64 成品。
- 正式发行时，在 `Cargo.toml` 递增版本号，运行 `cargo update --workspace` 同步 `Cargo.lock`，提交这两处版本变更。推送对应的 `vX.Y.Z` 标签会触发 Release workflow。两个平台的包都构建并通过 SHA-256 校验后，workflow 才会发布 Release。

当前版本为 `0.1.4`。发布该版本的标签命令如下，后续发布使用与 `Cargo.toml` 一致的新版本。

```sh
git tag v0.1.4
git push origin v0.1.4
```

Releases 提供 macOS ARM64 `.dmg` 和 Windows x64 `.zip`。应用通过 `desk-critter-update.json` 选择并校验带 `-update` 的文件。每个平台的 `.sha256` 同时包含安装包和更新文件的摘要。

## 应用内更新

macOS 用户将 `.app` 从 DMG 拷到可写的安装位置，Windows 用户将 ZIP 内的 EXE 解压到可写的目录。第一次需要安装带更新功能的发行版。应用在启动后检查 GitHub 上的稳定版。没有待安装版本时，每 24 小时复查一次，也可在托盘 **Updates** 菜单立即检查。下载通过 SHA-256 校验后，点击 **Restart to update** 安装并重新打开应用。安装路径和用户设置会保留。

更新服务读取公开仓库 `comTg/desk-critter`，无需令牌。

## macOS 签名

打包时先给完整的 `.app` 做临时签名（ad hoc），校验通过后用同一份应用生成 DMG 和更新 ZIP。脚本会解压更新 ZIP，重新校验签名并运行 `--version`，以确认打包后的二进制可启动且版本正确。

临时签名只校验应用完整性，不代表经过 Apple Developer ID 签名或公证。从浏览器首次下载后，Gatekeeper 仍可能阻止打开。确认下载自项目正式 Release 后，可在「系统设置 → 隐私与安全性」查看该应用的「仍要打开」选项。Windows 的签名状态不变。
