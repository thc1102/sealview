# Linux glibc 2.28 兼容性说明

SealView 的 Linux 发布包最低支持 **glibc 2.28**（x86_64 和 arm64）。

## 背景

GitHub Actions 的 `ubuntu-22.04` runner 使用 glibc 2.35。直接在 runner 上编译的二进制会引用 `GLIBC_2.29`～`GLIBC_2.35` 的符号，无法在 glibc 2.28 的系统（例如 Debian 10 / 部分 UOS 系统）上启动。

`v0.1.1` 的 Linux 产物实测最高依赖：

```text
sealview-viewer: GLIBC_2.35
sealview:        GLIBC_2.35
libpdfium.so:    GLIBC_2.16
```

## 构建方式

GitHub Actions 的 Linux 构建任务现在运行在 **Debian 10（buster）** 容器中，系统 glibc 为 2.28：

- x86_64：`ubuntu-22.04` runner + `debian:buster-slim`（amd64 容器）
- arm64：`ubuntu-22.04-arm` runner + `debian:buster-slim`（arm64 容器）

容器内使用 Debian 10 归档仓库安装编译工具，安装 Rust 1.100.1，然后正常执行测试和 `cargo build --release`。链接器因此使用 glibc 2.28 的符号版本。

产物仍使用固定版本的 PDFium 161.0.8206.0，PDFium 自身最高只要求 `GLIBC_2.16`，不会抬高最低版本要求。

## 自动校验

CI 在打包前运行：

```bash
python3 scripts/check_glibc.py --max 2.28 \
  target/release/sealview-viewer \
  target/release/sealview \
  vendor/pdfium/lib/libpdfium.so
```

脚本用 `readelf --version-info` 解析每个 ELF 的 `GLIBC_x.y` 符号版本，最高版本一旦超过 2.28 就让流水线失败。这样以后升级 runner、工具链或依赖时不会悄悄抬高最低 glibc。

## 本地验证结果

在 Debian 10.13、glibc 2.28 的用户命名空间 chroot 中：

- `cargo build --locked --release -p sealview-gui -p sealview-cli` 成功；
- `cargo test --locked --release -p sealview-core -p sealview-cli -p sealview-gui` 全部通过（11 + 1 + 3）；
- 生成的 `sealview-viewer` 和 `sealview` 最高要求 `GLIBC_2.28`；
- `libpdfium.so` 最高要求 `GLIBC_2.16`；
- CLI 在该环境内成功执行 `inspect` 和 `verify`（使用演示身份）；
- 同一份二进制在宿主机（较新 glibc/Mesa）上打开加密 PDF、显示中文界面正常。

## UOS / 旧 Mesa 的 GLXBadContextTag 修复

在 Debian 10 自带的 Mesa 18.3 + Xvfb 中，原版 eframe 的 GLX 路径会在创建 OpenGL 3.3 Core 上下文后报：

```text
Failed to call XMapRaised: XError { description: "GLXBadContextTag", ... }
```

`glxinfo`/`glxgears` 和独立的最小 GLX 3.3 Core 程序在该环境都能工作，因此问题出在 eframe/glutin 的 GLX 集成路径；UOS x86 的旧 Mesa 上也能复现同一错误。

修复方式：项目内 `vendor/eframe` 是 eframe 0.31.1 的副本，唯一改动是 Linux 上把 GL 显示创建顺序从 `GlxThenEgl` 改为 `EglThenGlx`（`ApiPreference::PreferEgl`）。如果 EGL 不可用，仍会回退到 GLX。诊断时可用 `SEALVIEW_USE_GLX=1` 恢复上游顺序。

修复后在**同一 Debian 10 / glibc 2.28 / Mesa 18.3 / Xvfb** 环境中，应用能打开窗口、解锁身份、加载加密 PDF 并显示中文界面。因此 UOS x86 上的 `GLXBadContextTag` 应当一起消失。

## 支持边界

- **glibc 2.28+**：支持。
- **比 glibc 2.28 更旧**：未承诺；当前二进制会引用 2.28 的符号，不能保证运行。
- **musl / Alpine**：不支持，需要单独构建。
- **Windows / macOS**：不受此限制；Windows 见 `WINDOWS_BUILD.md`。
