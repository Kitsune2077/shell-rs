# 发布

[返回 README](../README.zh-CN.md)

本 fork 的 `.github/workflows/release.yml` 只构建和发布 Windows 版，不需要任何仓库秘密。在 `CHANGELOG.md`（英文）和 `CHANGELOG.zh.md`（中文）里各写好 `## [x.y.z]` 一节，把 `Cargo.toml`（和 `Cargo.lock`）的版本改成 `x.y.z`，提交后推送 tag `vx.y.z`。工作流会：

1. 核对 tag 与 `Cargo.toml` 一致，确认两份更新日志都有这一节，从英文版截出 GitHub Release 的说明；
2. 构建 Windows 安装程序（Inno Setup）和便携版 zip（根上是 `shellrs.exe`、`shellrs-cli.exe`、`conpty.dll`、`OpenConsole.exe` 和空的 `data` 文件夹，用 7-Zip 打包，打完核对正好是这五项）；
3. 在 tag 上创建或更新 GitHub Release，附上两个安装包、`SHA256SUMS` 和说明（`ShellRS-<版本>-windows-x86_64-setup.exe`、`ShellRS-<版本>-windows-x86_64-portable.zip`）。带 `-` 的版本号标为 pre-release。

在 Actions 里手动运行这个 workflow（`workflow_dispatch`）只构建打包、上传构建产物，不创建 Release，用来演练。`.github/workflows/windows-build.yml` 也是手动构建 Windows 包，只上传产物，不再响应 tag。

本 fork 不构建 macOS / Linux 包，也不签名、不上传 `dl.shellrs.com` 的更新清单；客户端应用内更新不会看到从这里发布的版本，请直接从 GitHub Releases 下载。
