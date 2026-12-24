# SealView（Linux）

SealView 是一个“公钥打包、私钥运行时解密查看”的文档查看器：`.svw` 容器中的 PDF、图片和文本只在专用查看器进程内解密，不写明文临时文件。

这是 Linux 可运行 MVP（压缩包文件名会标明 `x86_64` 或 `arm64`）。当前同一个 GUI 同时提供“查看”和“打包”页；生产版本应拆分两个角色并完成独立审计。

![SealView PDF viewer](docs/screenshots/02-pdf.png)

## 立即运行

```bash
./run-viewer.sh
```

`run-viewer.sh` 会自动设置同目录的 `libpdfium.so`；如果 `runtime-libs/` 存在，还会把缺少的 X11 键盘辅助库加入 `LD_LIBRARY_PATH`。普通桌面系统若已有 `libxkbcommon-x11-0`，无需额外安装。

本版本在 Linux 上优先使用 EGL 创建 OpenGL 上下文，修复 UOS/Debian 10（Mesa 18.3）上 GLX 报 `GLXBadContextTag` 的问题。如果 EGL 不可用会自动回退；需要诊断时可设置 `SEALVIEW_USE_GLX=1` 恢复旧顺序。

系统要求：

- Linux，架构与压缩包文件名一致（`x86_64` 或 `arm64`）；
- **glibc 2.28 或更新**（已在 Debian 10 / glibc 2.28 环境构建并校验符号版本）；
- `libX11`、`libGL`、`libxkbcommon`；X11 下还需要 `libxkbcommon-x11-0`（常规桌面系统一般已安装）；
- 一个能解析 `xdg-desktop-portal` 的桌面环境用于文件选择框；也可以直接在界面里输入路径，或把文件拖进窗口。

本发布包只包含 Linux 可执行文件，具体架构见文件名。Windows x64 构建步骤（MSVC、cargo-xwin、PDFium DLL）见 `docs/WINDOWS_BUILD.md`。

## 演示

演示身份 `demo/bob.svwkey` 的口令：

```text
sealview-demo-pass
```

演示样例在 `demo/samples/`：

- `security-briefing.svw`：3 页 PDF；
- `roadmap.svw`：中文图片；
- `notes.svw`：中文文本。

全部是公开测试数据，不可用于真实机密。

## 使用流程

1. 打开“身份与密钥”，生成自己的身份并设置口令，或导入已有 `.svwkey`。
2. 将公钥 `.svwpub` 交给 A 机器。
3. A 机器打开“加密打包”：选择源文件、输出 `.svw`、添加收件人公钥，点击“开始加密”。
4. B 机器在“查看文档”中选择 `.svw`，输入口令，点击“解密并打开”。
5. PDF 查看工具栏支持输入页码后点击“跳转”或按回车，直接跳转到指定页。
6. 阅读后点击“关闭文档”或右上角“锁定并清除”。窗口 10 分钟无操作会自动锁定。

## CLI

同目录的 `sealview` 提供命令行：

```bash
# 生成身份和公钥
./sealview keygen --label "Bob 的查看端" --out bob.svwkey --public-out bob.svwpub

# 只用公钥打包
./sealview seal contract.pdf --recipient bob.svwpub --output package.svw

# 检查头部
./sealview inspect package.svw

# 校验完整容器（不导出明文）
./sealview verify package.svw --identity bob.svwkey
```

CLI 不提供明文导出命令。口令可交互输入，自动化时使用 `--passphrase-env VAR`。

## 安全边界

已实现：

- X25519 HPKE + AES-256-GCM 混合加密，每个文件独立 CEK 和 nonce；
- 多收件人（最多 32 个密钥槽）；
- 头部 MAC、加密清单和分块 AEAD；篡改、截断、追加和缺块都会拒绝；
- PDF/图片/文本的原生内存查看，不调用系统外部查看器；
- 身份文件 Argon2id（64 MiB，t=3）+ AES-256-GCM 加密；
- 不写明文临时文件/缓存，不加“最近打开”，不做网络请求；
- 文本查看器只读但允许拖选/Ctrl+C 复制；复制后的内容会进入系统剪贴板，可能被剪贴板管理器或其他应用保存。PDF/图片没有文本层和导出按钮。

不在保护范围：

- 截屏、翻拍、录屏、内存取证、swap/休眠、GPU 纹理和 egui 文本排版/glyph 缓存中的副本；
- 拥有系统权限的恶意软件；
- 发送者身份认证（没有签名，任何有公钥的人都能加密）；
- 独立安全审计、Windows/macOS 验证、PDFium 沙箱、防截屏。

详细内容见 `docs/THREAT_MODEL.md`，字节格式见 `docs/FORMAT.md`。

## 许可证与第三方组件

本软件未声明开源许可证；版权与授权由项目方决定。第三方组件许可证标识见 `THIRD_PARTY_NOTICES.md`；PDFium 许可证见 `vendor/pdfium/LICENSE`；中文字体 DroidSansFallback 的许可证见 `crates/sealview-gui/assets/DroidSansFallbackFull.LICENSE.txt`。
