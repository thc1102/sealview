# SealView（Windows x64）

SealView 是一个“公钥打包、私钥运行时解密查看”的文档查看器：`.svw` 容器中的 PDF、图片和文本只在专用查看器进程内解密，不写明文临时文件。

这是 Windows 10/11 x64 可运行包。当前同一个 GUI 同时提供“查看”和“打包”页；生产版本应拆分两个角色并完成独立审计。

本包由 GitHub Actions 的 `windows-2022` runner 原生构建；核心、CLI 和 PDFium 渲染测试已在 Windows 上通过。正式发布前仍建议在真实 Windows 桌面做一次 GUI 冒烟验收。

![SealView PDF viewer](docs/screenshots/02-pdf.png)

## 立即运行

双击或在 PowerShell 中运行：

```powershell
.\run-viewer.bat
```

`run-viewer.bat` 会把同目录的 `pdfium.dll` 设为 `SEALVIEW_PDFIUM` 并启动 `sealview-viewer.exe`。也可以用 `run-viewer.bat` 直接把参数传给程序。

系统要求：

- Windows 10/11 x64；
- 可能需要 Microsoft Visual C++ 2015–2022 Redistributable（典型桌面系统通常已安装）；若提示缺少运行库，请安装 x64 版 VC++ Redistributable；
- 不需要 GTK、X11、WebView2 或 xdg-desktop-portal。

如果 SmartScreen 提示未知发布者，可在项目启用代码签名后再发布正式版本。

## 演示

演示身份 `demo\bob.svwkey` 的口令：

```text
sealview-demo-pass
```

演示样例在 `demo\samples\`：

- `security-briefing.svw`：3 页 PDF；
- `roadmap.svw`：中文图片；
- `notes.svw`：中文文本。

全部是公开测试数据，不可用于真实机密。

## 使用流程

1. 打开“身份与密钥”，生成自己的身份并设置口令，或导入已有 `.svwkey`。
2. 将公钥 `.svwpub` 交给 A 机器。
3. A 机器打开“加密打包”：选择源文件、输出 `.svw`、添加收件人公钥，点击“开始加密”。
4. B 机器在“查看文档”中选择 `.svw`，输入口令，点击“解密并打开”。
5. 阅读后点击“关闭文档”或右上角“锁定并清除”。窗口 10 分钟无操作会自动锁定。

身份文件通常位于类似 `C:\Users\<用户>\AppData\Roaming\sealview\SealView\config\` 的目录；“身份与密钥”页会显示实际路径。

## CLI

同目录的 `sealview.exe` 提供命令行：

```powershell
# 生成身份和公钥
.\sealview.exe keygen --label "Bob 的查看端" --out bob.svwkey --public-out bob.svwpub

# 只用公钥打包
.\sealview.exe seal contract.pdf --recipient bob.svwpub --output package.svw

# 检查头部
.\sealview.exe inspect package.svw

# 校验完整容器（不导出明文）
.\sealview.exe verify package.svw --identity bob.svwkey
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
- 文本查看器只读但允许拖选/Ctrl+C 复制；复制后的内容会进入系统剪贴板，可能被剪贴板管理器（包括 Win+V 历史）或其他应用保存。PDF/图片没有文本层和导出按钮。

不在保护范围：

- 截屏、翻拍、录屏、内存取证、页面文件、GPU 纹理和 egui 文本排版/glyph 缓存中的副本；
- 拥有系统权限的恶意软件；
- 发送者身份认证（没有签名，任何有公钥的人都能加密）；
- Windows 当前没有接入 DPAPI/凭据管理器，也没有 0600 文件权限语义；
- 独立安全审计、macOS 验证、PDFium 沙箱、防截屏。

详细内容见 `docs\THREAT_MODEL.md`，字节格式见 `docs\FORMAT.md`，Windows 构建方式见 `docs\WINDOWS_BUILD.md`。

## 许可证与第三方组件

本软件未声明开源许可证；版权与授权由项目方决定。第三方组件许可证标识见 `THIRD_PARTY_NOTICES.md`；PDFium 许可证见 `vendor\pdfium\LICENSE`；中文字体 DroidSansFallback 的许可证见 `crates\sealview-gui\assets\DroidSansFallbackFull.LICENSE.txt`。
