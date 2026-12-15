# SealView 容器格式 v1（SVW1）

本文描述 `sealview-core` 实际实现的字节布局和密码学上下文，对应 `crates/sealview-core/src/format.rs`、`crypto.rs`、`container.rs`。所有整数均为小端序。

## 1. 总览

```text
Header（明文结构，受密钥 MAC 保护）
  Prefix（40 bytes）
  HeaderMAC（32 bytes）
  Slots[slotCount]（每个 96 bytes）
ManifestCiphertext
  4-byte little-endian length
  ciphertext = AEAD(CEK, manifest JSON)
Chunks[chunkCount]
  每个 = AEAD(CEK, 原文块)
```

容器扩展名为 `.svw`，文件头魔数为 ASCII `SVW1`。

## 2. Header

### 2.1 Prefix（固定 40 字节）

| 偏移 | 长度 | 字段 |
|---:|---:|---|
| 0 | 4 | 魔数 `S V W 1` |
| 4 | 1 | 版本，当前为 `0x01` |
| 5 | 1 | 套件，当前为 `0x01` = X25519-HPKE / HKDF-SHA256 / AES-256-GCM |
| 6 | 4 | `chunkSize`（u32） |
| 10 | 2 | `slotCount`（u16，1..=32） |
| 12 | 16 | 随机 `fileUUID` |
| 28 | 12 | 随机 `baseNonce` |

`chunkSize` 允许范围为 4096..=16777216 字节，默认 262144（256 KiB）。

### 2.2 HeaderMAC（32 字节）

```text
macKey = HKDF-SHA256(
    salt = "SealView/1/cek-subkey",
    ikm  = CEK,
    info = "header-mac"
)
headerMAC = HMAC-SHA256(macKey, prefix || slot0 || ... || slotN)
```

`headerMAC` 不包含在 MAC 输入中。接收端先解开任一匹配密钥槽得到 CEK，再验证 MAC；任何头部字段或槽字节变化都会失败。

### 2.3 Key Slot（每个 96 字节）

| 偏移 | 长度 | 字段 |
|---:|---:|---|
| 0 | 16 | 收件人公钥指纹前 16 字节（SHA-256） |
| 16 | 32 | HPKE 封装密钥 `enc` |
| 48 | 48 | 被封装 CEK：32 字节密文 + 16 字节 GCM tag |

每个槽：

```text
info = "SealView/1/recipient-slot"
aad  = "SealView/1/slot|" || prefix(40) || recipientFingerprint(16)
(enc, ctx) = HPKE.SetupBaseSender(
    kem = X25519-HKDF-SHA256,
    kdf = HKDF-SHA256,
    aead = AES-256-GCM,
    pkR = recipientPublicKey,
    info
)
wrappedCEK = ctx.Seal(CEK, aad)
slot = fingerprint || enc || wrappedCEK
```

HPKE 模式为 Base（0x00），不携带发送方身份。每个槽使用自己的一次性 X25519 封装密钥；同一 CEK 被不同收件人公钥分别封装。相同收件人指纹在写出时去重。

### 2.4 头部长度

```text
headerLen = 40 + 32 + 96 * slotCount = 72 + 96 * slotCount
```

`headerHash = SHA-256(完整 Header 字节)`（含 headerMAC 和所有槽）。

## 3. Manifest

头部之后是 4 字节 `manifestCiphertextLength`，随后是：

```text
nonce = baseNonce XOR 0
aad   = "SealView/1/manifest" || headerHash
manifestCiphertext = AES-256-GCM(CEK, nonce, aad, manifestJSON)
```

注意 `"SealView/1/manifest"` 为 19 字节。明文是 UTF-8 JSON，字段如下：

```json
{
  "format": 1,
  "name": "contract.pdf",
  "mime": "application/pdf",
  "size": 123456,
  "chunk_count": 1,
  "sender": "",
  "created_at": 1760000000,
  "flags": 0
}
```

- `name`：仅文件名，不允许 `/`、`\`、控制字符或 `.`/`..`。
- `mime`：按扩展名推断，存入清单，不在头部暴露。
- `size`：原文字节数；上限 1 TiB。
- `chunk_count`：空文件也计 1 块；`chunk_count = ceil(size / chunkSize)`。
- `sender`：预留的发送者显示标识，当前版本为空。
- `flags`：预留；当前写 0。
- `created_at`：Unix 秒。

`manifestHash = SHA-256(manifestCiphertext)`。

清单认证失败、JSON 无法解析、字段非法、大小与块数不一致都会拒绝。

## 4. 数据块

`chunkCount` 个密文块依次排列，每块原文最多 `chunkSize` 字节，最后一块可更短；空文件写入一个 0 字节原文块（只有 16 字节 tag）。

对第 `i` 块（从 0 开始）：

```text
nonce = baseNonce XOR (i + 1)
aad   = "SealView/1/chk" (14 bytes)
        || headerHash (32)
        || manifestHash (32)
        || i (u64 LE, 8 bytes)
        || is_final (1 byte: 0/1)
ciphertext = AES-256-GCM(CEK, nonce, aad, plaintextChunk)
```

`is_final` 只对最后一块为 1。缺块、重排、替换、截断、末块标志篡改都会失败。

## 5. 布局与长度校验

```text
bodyOffset = headerLen + 4 + manifestCiphertextLength
blockOffset(i) = bodyOffset + i * (chunkSize + 16)
expectedFileLen = bodyOffset + size + chunkCount * 16
```

打开容器时验证实际文件长度等于 `expectedFileLen`；如果多字节、少字节，拒绝。解析时默认先读取 40 字节前缀，再按 `slotCount` 读取完整头部，然后读取清单密文长度和密文。随机读取块时只需要定位该块。

## 6. 身份文件（`.svwkey`）

身份文件是 JSON，不是容器：

```json
{
  "type": "sealview-identity",
  "version": 1,
  "algorithm": "X25519-HPKE-AES256GCM",
  "label": "Bob 的查看端",
  "fingerprint": "2bcd8824...",
  "public_key": "base64(32-byte X25519 public key)",
  "kdf": {
    "algorithm": "argon2id",
    "m_cost_kib": 65536,
    "t_cost": 3,
    "p_cost": 1,
    "salt": "base64(16 bytes)"
  },
  "cipher": "AES-256-GCM",
  "nonce": "base64(12 bytes)",
  "ciphertext": "base64"
}
```

派生与加密：

```text
key = Argon2id(password UTF-8 bytes, salt, m=64 MiB, t=3, p=1, 32 bytes)
aad = "SealView/1/identity|" || public_key_b64 || "|" || fingerprint_hex
      || "|" || kdf.algorithm || "|" || m_cost_kib || "|" || t_cost || "|" || p_cost
plaintext = JSON { "private_key": "base64(32-byte X25519 private key)" }
ciphertext = AES-256-GCM(key, nonce, aad, plaintext)
```

`fingerprint_hex` 是公钥的 SHA-256 前 16 字节小写十六进制；界面显示为大写分组。身份文件在 Unix 上以 0600 权限写出。

## 7. 公钥文件（`.svwpub`）

```json
{
  "type": "sealview-public-key",
  "version": 1,
  "algorithm": "X25519-HPKE-AES256GCM",
  "label": "Bob 的查看端",
  "fingerprint": "2bcd8824e870a3595ddf9c66f032c94f",
  "public_key": "base64(32 bytes)"
}
```

公钥文件不含私钥，可公开传递。

## 8. 资源限制

| 限制 | 值 |
|---|---:|
| `chunkSize` | 4096..=16 MiB |
| `slotCount` | 1..=32 |
| 最大原文 | 1 TiB |
| 最大清单密文 | 1 MiB |
| GUI PDF 解密上限 | 256 MiB（整文件内存） |
| GUI 文本上限 | 2 MiB |
| GUI 图片上限 | 256 MiB / 8000 万像素 / 单边 16384 像素 |
