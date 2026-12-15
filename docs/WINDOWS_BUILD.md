# Windows x64 构建说明

本项目的 GUI（eframe/egui）、CLI 和加密核心都可以用 Windows MSVC 工具链编译。仓库的 GitHub Actions 会在 `windows-2022` runner 上原生构建、运行自动化测试并打包 Windows x64 zip。

当前 Linux 开发机没有 Windows 链接器和 Windows SDK，因此本地只做了交叉目标检查：

```text
cargo check --target x86_64-pc-windows-msvc -p sealview-core -p sealview-cli -p sealview-gui
```

该检查通过。Windows 原生链接、测试和打包由 GitHub Actions 完成；仍建议在真实 Windows 桌面做一次 GUI 人工验收。

## 一、原生 Windows 构建（推荐）

### 1. 准备工具链

安装：

1. [Visual Studio Build Tools 2022](https://visualstudio.microsoft.com/visual-cpp-build-tools/)，勾选 **Desktop development with C++**（包含 MSVC 编译器、Windows SDK、链接器）；
2. [Rustup](https://rustup.rs/)，默认使用 `stable-x86_64-pc-windows-msvc`；
3. Git（或用源码压缩包）。

验证：

```powershell
rustc --version
cargo --version
```

在 PowerShell 中执行 `cargo build` 时，MSVC 工具链会通过 Visual Studio 环境找到链接器。若在普通终端里找不到 `link.exe`，请从“x64 Native Tools Command Prompt for VS 2022”运行，或者先执行对应的 `VsDevCmd.bat`。

### 2. 获取 PDFium

从 [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries/releases) 下载 `pdfium-win-x64.tgz`，解压后把 `bin\pdfium.dll` 复制到 GUI 可执行文件旁。架构必须是 x64，并和运行程序的架构一致。

程序运行时会查找：

1. 环境变量 `SEALVIEW_PDFIUM`；
2. `sealview-viewer.exe` 同目录的 `pdfium.dll`；
3. 同目录 `lib\pdfium.dll`；
4. 向上四层目录中的 `vendor\pdfium\lib\pdfium.dll`。

找不到 PDFium 时，图片和文本仍可打开，PDF 会显示明确错误，不会调用外部查看器。

### 3. 构建

在源码根目录：

```powershell
cargo build --release -p sealview-gui -p sealview-cli
```

产物：

```text
target\release\sealview-viewer.exe
target\release\sealview.exe
```

把 `pdfium.dll` 放到 `target\release\`，然后运行：

```powershell
.\target\release\sealview-viewer.exe
```

CLI：

```powershell
.\target\release\sealview.exe --help
```

### 4. 打包目录

可以构造如下目录：

```text
SealView-<version>-win-x64\
  sealview-viewer.exe
  sealview.exe
  pdfium.dll
  run-viewer.bat
  README.md
  docs\
  demo\
  THIRD_PARTY_NOTICES.md
```

`run-viewer.bat` 示例：

```bat
@echo off
setlocal
set "SEALVIEW_PDFIUM=%~dp0pdfium.dll"
"%~dp0sealview-viewer.exe" %*
```

不需要 `runtime-libs\`（那是 Linux 最小环境的 X11 键盘辅助库），也不需要 GTK/WebView2。

### 5. 运行库依赖

MSVC 工具链通常生成依赖 Visual C++ 运行库的程序。Windows 10/11 上一般已有 UCRT，但 `vcruntime140.dll` 可能来自 VC++ Redistributable。发布前建议：

- 在干净 Windows 10/11 虚机上测试；
- 随包附带 Microsoft Visual C++ Redistributable，或者评估用 `-C target-feature=+crt-static` 静态链接（需要逐项验证所有依赖，不作为默认方案）；
- 用 `signtool` 做代码签名，减少 SmartScreen 警告。

## 二、从 Linux 交叉编译到 Windows

### 方案 A：cargo-xwin

```bash
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin
cargo xwin build --release --target x86_64-pc-windows-msvc \
  -p sealview-gui -p sealview-cli
```

需要系统中存在 clang/LLVM 的 `clang-cl`、`lld-link` 等工具；`cargo-xwin` 会处理 MSVC CRT 和 Windows SDK 头文件/导入库。产物仍在 `target/x86_64-pc-windows-msvc/release/`。

当前开发机没有这些链接工具，所以只完成了 `cargo check`，没有生成 `.exe`。

### 方案 B：MinGW（未验证）

安装 `x86_64-w64-mingw32-gcc` 和 Rust 的 `x86_64-pc-windows-gnu` 目标后：

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu \
  -p sealview-gui -p sealview-cli
```

这条路依赖 MinGW 的 OpenGL/Windows 链接环境，本项目尚未验证，优先推荐原生 MSVC 或 cargo-xwin。

## 三、Windows 上需要注意的差异

- **配置文件位置**：`directories` 会把配置目录放在类似
  `C:\Users\<用户>\AppData\Roaming\sealview\SealView\config\` 下；身份文件显示在“身份与密钥”页。
- **文件权限**：Linux 的 0600 权限设置是空操作。当前 Windows 版没有接入 DPAPI/凭据管理器；私钥文件仍由 Argon2id + AES-256-GCM 保护，但系统 ACL 需要额外处理。
- **原子替换**：`#[cfg(windows)]` 分支已实现（写新文件后替换旧输出），但尚未在真实 Windows 文件系统上做断电/崩溃测试。
- **PDFium**：按平台自动查找 `pdfium.dll`；不要用 Linux 的 `libpdfium.so`。
- **文件对话框**：`rfd` 在 Windows 使用原生对话框，不需要 xdg-desktop-portal。
- **控制台**：release 的 GUI 使用 `windows_subsystem = "windows"`，不会弹黑框；CLI 是独立 exe。
- **剪贴板**：Windows 也会把复制的文本放入系统剪贴板，剪贴板历史（Win+V）或其他软件可能保存它；这是与 Linux 相同的安全边界。
- **测试**：`cargo test -p sealview-core -p sealview-cli` 不需要 PDFium；GUI 的 PDFium smoke test 需要 `SEALVIEW_PDFIUM` 或把 `pdfium.dll` 放到测试可执行文件能找到的位置。

## 四、现有 GitHub Actions

`.github/workflows/build.yml` 中的 `windows-x64` job 使用 `windows-2022` runner：

1. 安装 Rust stable MSVC 工具链和 Python；
2. 下载固定版本的 PDFium 并校验 SHA-256；
3. 运行 `cargo test --release`（核心、CLI 和 GUI/PDFium 测试）；
4. 构建 `.exe` 并生成 Windows x64 zip；
5. 上传 artifact，推送 `v*` 标签时自动附到 GitHub Release。

Windows runner 也可以做启动 smoke test；正式发布前还应在一台干净的 Windows 10/11 机器上做一次人工冒烟测试。
