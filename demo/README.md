# 演示数据

`bob.svwkey` / `bob.svwpub` 是为了演示而公开的测试身份，口令：

```text
sealview-demo-pass
```

不要用于任何真实数据。

重新生成演示容器（在仓库根目录）：

```bash
cargo run --release -p sealview-cli -- \
  seal demo/samples/security-briefing.pdf \
  --recipient demo/bob.svwpub \
  --output demo/samples/security-briefing.svw --force
```

源文件 `security-briefing.pdf` 由 `scripts/gen_demo_pdf.py` 生成；图片和文本源文件也保留在 `samples/` 中，便于核对查看器显示的内容。
