# SealView 密文文档查看器

[![Build](https://github.com/thc1102/sealview/actions/workflows/build.yml/badge.svg)](https://github.com/thc1102/sealview/actions/workflows/build.yml)

SealView 把“加密文件”和“专用查看器”配成一对：A 机器只需要收件人的 X25519 **公钥**就能生成 `.svw` 容器；B 机器使用对应的私钥身份，在 SealView 的**内存中**解密并查看 PDF、图片和文本。本项目是实现这套方案的桌面 MVP：Linux x86_64 已实测，Linux arm64 和 Windows x64 由 GitHub Actions 构建。

![SealView 查看加密 PDF](docs/screenshots/02-pdf.png)

> **当前交付边界**：Linux x86_64 已本机实测；Linux arm64 和 Windows x64 已由 GitHub Actions 原生构建并通过自动化测试，尚未在真实 Windows 桌面做人工 GUI 验收。当前同一 GUI 同时提供“查看”和“打包”两个标签页；生产版本应按规划拆成只含公钥的打包端和只含私钥的查看端，并完成独立安全审计。

## 自动构建

[GitHub Actions](.github/workflows/build.yml) 在每次推送到 `main`、Pull Request 和手动触发时构建并上传三个平台包：

| 平台 | Runner | 产物 |
|---|---|---|
| Linux x86_64 | `ubuntu-22.04` + Debian 10 容器 | `sealview-<version>-linux-x86_64.tar.gz` |
| Linux arm64 | `ubuntu-22.04-arm` + Debian 10 容器 | `sealview-<version>-linux-arm64.tar.gz` |
| Windows x64 | `windows-2022` | `sealview-<version>-windows-x64.zip` |

Linux 任务在 Debian 10（glibc 2.28）容器内构建，并在打包前用 `scripts/check_glibc.py` 拒绝高于 `GLIBC_2.28` 的符号依赖，因此 Linux 发布包最低支持 glibc 2.28。

每个包同时生成 `.sha256` 校验文件。推送 `v*` 标签时，工作流会自动创建 GitHub Release 并附加三个平台的产物；普通推送的包在 Actions 运行的 Artifacts 中下载；最新发布见 [Releases](https://github.com/thc1102/sealview/releases)。PDFium 在 CI 中下载固定版本并由 SHA-256 校验，不依赖工作机构建时临时获取最新版本。

## 已实现

- **非对称混合加密**：X25519 HPKE（RFC 9180，Base 模式）封装每个文件独立的 256 位 CEK；内容使用 AES-256-GCM 分块加密。
- **A → B 工作流**：公钥 `.svwpub` 可交给任意打包方；私钥 `.svwkey` 留在查看端，经 Argon2id（64 MiB、t=3、p=1）+ AES-256-GCM 口令加密保存。
- **多收件人**：一个文件可包含最多 32 个密钥槽，所有收件人共享同一个随机 CEK。
- **认证容器**：头部用 CEK 派生的 HMAC-SHA256 认证；加密清单和每个数据块用 AEAD 认证；篡改、缺块、乱序、截断和追加数据都会被拒绝。
- **运行时内存查看**：PDF 由内嵌 PDFium 在 Rust 侧按页渲染成位图，图片由 Rust 解码后送入 egui 纹理，文本只在原生界面中显示；不调用系统外部查看器，不经过浏览器。
- **PDF 跳页**：PDF 工具栏可输入页码后点击“跳转”或直接回车，一次定位到指定页，并校验页码范围。
- **旧 Mesa 兼容**：Linux 上优先使用 EGL 创建 OpenGL 上下文（`vendor/eframe` 补丁），避开 Mesa 18.3/UOS 上 GLX 的 `GLXBadContextTag`；EGL 不可用时回退 GLX，可用 `SEALVIEW_USE_GLX=1` 强制旧顺序。
- **只读文本复制**：文本查看器保持只读，但允许拖选文本并按 Ctrl+C 复制；PDF 和图片仍只以位图显示，不提供打印或明文导出按钮。
- **不写明文临时文件**：查看路径不创建 `TempDir`/`cacheDir` 明文文件，不维护“最近打开”记录。锁定会丢弃会话、私钥和纹理。
- **流式打包**：分块读取和写入，支持大文件、进度显示和原子输出。
- **自动锁定**：窗口 10 分钟无输入自动锁定。
- **演示与说明**：包含可直接打开的加密 PDF、图片和中文文本样例。

## 图形界面快速开始

如果拿到的是发布包，解压后直接运行：

```bash
./run-viewer.sh
```

从源码运行：

```bash
cd sealview

# 1. 构建（只需 Rust、C 链接器和 PDFium 动态库；见“从源码构建”）
./scripts/build-release.sh

# 2. 启动查看器
./scripts/run-viewer.sh
```

启动后：

1. 在“身份与密钥”页生成自己的身份，设置至少 8 个字符的口令；或导入已有的 `.svwkey`。
2. 把“公钥文件”（默认在身份文件旁，扩展名 `.svwpub`）交给 A 机器。
3. A 机器在“加密打包”页选择源文件、输出 `.svw`、添加公钥后点击“开始加密”。也可以直接用 CLI。
4. B 机器在“查看文档”页选择 `.svw`，输入口令并点击“解密并打开”。
5. 阅读后点击“关闭文档”或“锁定并清除”。

### 演示样例

演示身份为 [bob.svwkey](demo/bob.svwkey)，**仅用于测试**，口令是：

```text
sealview-demo-pass
```

导入后可以打开 `demo/samples/` 中的三个样例：

| 样例 | 加密容器 | 类型 |
|---|---|---|
| [security-briefing.pdf](demo/samples/security-briefing.pdf) | `security-briefing.svw` | 3 页 PDF |
| [roadmap.png](demo/samples/roadmap.png) | `roadmap.svw` | 图片 |
| [notes.txt](demo/samples/notes.txt) | `notes.svw` | UTF-8 文本 |

演示密钥和口令公开，绝不能用于真实数据。

## CLI

CLI 与 GUI 共享同一套格式和密码库。CLI **故意不提供导出明文命令**；`verify` 只校验并打印已认证元数据。

```bash
# B 生成身份和公钥
cargo run --release -p sealview-cli -- \
  keygen --label "Bob 的查看端" --out bob.svwkey --public-out bob.svwpub

# A 只需要公钥
cargo run --release -p sealview-cli -- \
  seal ./contract.pdf --recipient bob.svwpub --output package.svw

# 不带密钥检查头部
cargo run --release -p sealview-cli -- inspect package.svw

# B 校验完整容器（不输出明文）
cargo run --release -p sealview-cli -- \
  verify package.svw --identity bob.svwkey
```

口令优先通过交互终端输入。自动化场景可用 `--passphrase-env VAR` 从环境变量读取，避免把口令放到命令行参数里。`keygen` 默认同时写出 `.svwkey` 和同名 `.svwpub`。

## 从源码构建（Linux）

要求：

- Rust 1.82+（本包锁定在 `Cargo.lock`）
- C 编译器/链接器（`cc` 或 `gcc`）
- Linux 运行库：`libX11`、`libGL`、`libxkbcommon`；X11 下还需要 `libxkbcommon-x11-0`
- 运行时 PDFium 动态库（本仓库已包含 Linux x86_64 版本）

```bash
export http_proxy=http://192.168.2.9:7890
export https_proxy=http://192.168.2.9:7890

cd sealview
# 可选：按当前平台重新下载固定版本的 PDFium（Linux x64 仓库中也自带一份）
python3 scripts/fetch_pdfium.py --platform linux --arch x64
CARGO_BUILD_JOBS=2 cargo build --release -p sealview-gui -p sealview-cli

# 运行：把 PDFium 放到可执行文件旁，或显式指定
SEALVIEW_PDFIUM="$PWD/vendor/pdfium/lib/libpdfium.so" \
  ./target/release/sealview-viewer
```

本机（Debian 12 最小环境）缺少 `libxkbcommon-x11.so.0` 时，winit 会报：

```text
Library libxkbcommon-x11.so could not be loaded
```

安装 `libxkbcommon-x11-0` 即可；发布包里的 `run-viewer.sh` 已尝试附带该运行库。

### PDFium

仓库的 `vendor/pdfium/` 来自 `bblanchon/pdfium-binaries` 的 Linux x64 发行包（版本 161.0.8206.0，MIT/BSD 风格许可，见 [vendor/pdfium/LICENSE](vendor/pdfium/LICENSE)）。程序运行时从以下位置查找：

1. 环境变量 `SEALVIEW_PDFIUM` 指定的文件；
2. 可执行文件同目录、同目录 `lib/`、或向上四层目录中的 `vendor/pdfium/lib/`。

没有 PDFium 时，图片和文本仍可查看，PDF 会给出明确错误，不会静默调用外部应用。

Linux glibc 2.28 兼容性和旧 Mesa 的 `GLXBadContextTag` 修复见 [docs/GLIBC_COMPAT.md](docs/GLIBC_COMPAT.md)。Windows x64 的 MSVC 构建说明见 [docs/WINDOWS_BUILD.md](docs/WINDOWS_BUILD.md)。GitHub Actions 在 `windows-2022` 上原生构建、运行测试并打包；当前 Linux 开发机上也额外通过了 Windows MSVC 目标的 `cargo check`。

## 测试

```bash
cd sealview
CARGO_BUILD_JOBS=2 cargo test -p sealview-core -p sealview-cli -p sealview-gui
```

当前自动化覆盖：

- 0 字节、块边界、跨多个块的文件往返；
- 多收件人、非收件人拒绝、重复收件人去重；
- 错误口令、无匹配密钥；
- 篡改头部、清单、密文块、截断、追加数据和字节翻转；
- 随机读取与整体读取一致；
- 公钥文件不包含私钥、身份文件不包含明文私钥；
- A 机器仅凭公钥完成打包、B 机器复制容器后用私钥校验；
- PDFium 加载与 3 页演示 PDF 渲染；
- 文本 UTF-8/UTF-16 解码、类型识别。

在开发机上执行了以下实测：

- 从 GUI 生成身份、导入公钥、流式打包、打开 PDF/PNG/TXT；
- 用 `xdotool` 在 Xvfb 中操作真实窗口并截图；
- 在文本查看器中拖选中文文本并按 Ctrl+C，用 `xclip` 从系统剪贴板读回所选内容；
- 手动锁定后确认文档会话、路径和口令输入被清空；
- 对查看期间的系统临时目录、配置目录进行明文关键词扫描（详见 [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md)）。

QA 可设置 `SEALVIEW_IDLE_LOCK_SECONDS=5` 把自动锁定缩短到 5 秒（只接受 ≥5 的值；不设置时固定为 600 秒），用于验证自动锁定和 toast 定时器。

## 代码结构

```text
crates/
  sealview-core/    容器格式、HPKE/AEAD、密钥文件、流式打包、随机访问会话
  sealview-cli/     sealview 命令行工具
  sealview-gui/     sealview-viewer 原生桌面程序（eframe/egui）
docs/              格式规范、威胁模型和各类型截图
demo/              公开演示身份、样例源文件和加密容器
scripts/           构建、运行和打包脚本
vendor/pdfium/     PDFium 动态库与许可证
```

核心不依赖 GUI。后续如果拆包，打包端可以直接只链接“公钥解析 + 容器写入”部分，查看端保留“身份解锁 + 容器读取/渲染”部分。

## 安全设计摘要

- **公钥加密、私钥解密**：生成文件只需要 X25519 公钥；查看必须持有对应私钥。公钥不是秘密，任何拿到它的人都能加密——当前没有发送者签名/白名单，只接受可信渠道的 `.svw`。
- **每文件独立密钥**：随机 CEK + 随机 base nonce；HPKE 临时封装密钥绑定头部上下文；清单和块使用不同 nonce 偏移与不同 AAD。
- **头部认证**：CEK 派生 HMAC 密钥覆盖完整头部；清单 AAD 绑定头部哈希；块 AAD 绑定头部哈希、清单密文哈希、块序号和末块标志。
- **隐私**：原文件名、MIME 类型、大小在加密清单里；默认输出文件名不含原文件名；容器大小和密钥槽数量仍可见。
- **不落盘查看**：查看器不把明文交给 `TempDir`、缓存目录或系统查看器。完整威胁边界和已知缺口见 [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md)；字节布局见 [docs/FORMAT.md](docs/FORMAT.md)。

## 明确未完成项

- 尚无发送者签名、可信公钥白名单、收件人撤销/轮换；
- 尚未实现平台级防截屏（Windows `SetWindowDisplayAffinity`、macOS `NSWindow.sharingType`、Android `FLAG_SECURE`）；
- PDF 整文件解密到内存（上限 256 MiB），未切换到 PDFium 自定义按需读取/按页流式解密；核心已提供随机读取，GUI 尚未使用；
- Windows x64 已由 Actions 原生构建并通过自动化测试，但尚未做 Windows GUI 桌面人工验收；macOS 未验证；独立代码审计、模糊测试/跨语言测试向量和硬件密钥支持尚未实施；
- 当前一个 GUI 可执行文件含两种角色，未拆成两个构建产物；
- 未实现安装包、自动更新和系统托盘/文件关联。

这些限制都在 GUI 的“安全边界”页和威胁模型里明确说明。

## 许可证

本仓库未声明开源许可证，默认保留所有权利；是否开源/商业授权由项目方决定。第三方组件的许可证标识见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)，PDFium 许可证见 [vendor/pdfium/LICENSE](vendor/pdfium/LICENSE)，随包中文字体许可证见 [DroidSansFallbackFull.LICENSE.txt](crates/sealview-gui/assets/DroidSansFallbackFull.LICENSE.txt)。
