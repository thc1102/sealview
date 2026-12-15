use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rand::RngCore;
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::{aead_open, aead_seal, chunk_aad, manifest_aad, nonce_for, sha256};
use crate::error::{Error, Result};
use crate::format::{
    current_unix_time, mime_for_name, random_bytes, ContainerHeader, KeySlot, Manifest,
    ParsedHeader, AEAD_TAG_LEN, DEFAULT_CHUNK_SIZE, HEADER_PREFIX_LEN, MAX_CHUNK_SIZE,
    MAX_FILE_SIZE, MAX_MANIFEST_SIZE, MAX_SLOTS, MIN_CHUNK_SIZE,
};
use crate::keys::{Recipient, UnlockedIdentity};

const STREAM_BUFFER_SIZE: usize = 1024 * 1024;

#[derive(Clone, Debug)]
pub struct SealOptions {
    pub chunk_size: u32,
    pub overwrite: bool,
    pub created_at: u64,
}

impl Default for SealOptions {
    fn default() -> Self {
        Self {
            chunk_size: DEFAULT_CHUNK_SIZE,
            overwrite: false,
            created_at: 0,
        }
    }
}

impl SealOptions {
    pub fn validate(&self) -> Result<()> {
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&self.chunk_size) {
            return Err(Error::InvalidContainer("块大小超出允许范围"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct SealReport {
    pub output: PathBuf,
    pub file_uuid: String,
    pub file_size: u64,
    pub chunk_count: u64,
    pub recipient_fingerprints: Vec<String>,
}

fn unique_recipients(recipients: &[Recipient]) -> Result<Vec<Recipient>> {
    let mut out: Vec<Recipient> = Vec::new();
    for recipient in recipients {
        if recipient.public_key.iter().all(|b| *b == 0) {
            return Err(Error::InvalidKey("收件人公钥无效"));
        }
        if !out
            .iter()
            .any(|existing| existing.fingerprint == recipient.fingerprint)
        {
            out.push(recipient.clone());
        }
    }
    if out.is_empty() {
        return Err(Error::InvalidKey("至少需要一个收件人公钥"));
    }
    if out.len() > MAX_SLOTS as usize {
        return Err(Error::InvalidContainer("收件人数量超过最大密钥槽数量"));
    }
    Ok(out)
}

fn same_file(input: &Path, output: &Path) -> bool {
    if input == output {
        return true;
    }
    let Ok(input) = fs::canonicalize(input) else {
        return false;
    };
    if let Ok(output) = fs::canonicalize(output) {
        return input == output;
    }
    if let (Some(parent), Some(name)) = (output.parent(), output.file_name()) {
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        if let Ok(parent) = fs::canonicalize(parent) {
            return input == parent.join(name);
        }
    }
    false
}

fn create_temp_output(output: &Path) -> Result<(PathBuf, File)> {
    let parent = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = output
        .file_name()
        .ok_or(Error::Other("输出路径缺少文件名"))?
        .to_string_lossy();
    for _ in 0..8 {
        let mut random = [0u8; 8];
        rand::rngs::OsRng.fill_bytes(&mut random);
        let temp = parent.join(format!(
            ".{name}.{}.{}.part",
            std::process::id(),
            hex::encode(random)
        ));
        match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => return Ok((temp, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(Error::Io(error)),
        }
    }
    Err(Error::Other("无法创建临时输出文件"))
}

/// Stream-encrypt a file into an authenticated SealView container.
///
/// The input is read one chunk at a time; large files are never loaded wholly into memory.
pub fn seal_file(
    input: &Path,
    output: &Path,
    recipients: &[Recipient],
    options: &SealOptions,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<SealReport> {
    options.validate()?;
    let recipients = unique_recipients(recipients)?;
    if same_file(input, output) {
        return Err(Error::SamePath);
    }
    if output.exists() && !options.overwrite {
        return Err(Error::AlreadyExists);
    }
    let source_metadata = fs::metadata(input)?;
    if !source_metadata.is_file() {
        return Err(Error::Other("输入不是普通文件"));
    }
    let size = source_metadata.len();
    if size > MAX_FILE_SIZE {
        return Err(Error::TooLarge);
    }
    let name = input
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .ok_or(Error::Other("输入文件缺少文件名"))?;
    if name.chars().any(|c| c.is_control()) || name.contains('/') || name.contains('\\') {
        return Err(Error::Other("输入文件名包含不受支持的字符"));
    }
    let mime = mime_for_name(&name).to_string();
    let chunk_size = options.chunk_size;
    let chunk_count = Manifest::chunk_count(size, chunk_size)?;

    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let (temp_path, temp_file) = create_temp_output(output)?;
    let mut writer = BufWriter::with_capacity(STREAM_BUFFER_SIZE, temp_file);

    let cleanup_path = temp_path.clone();
    let result = (move || -> Result<SealReport> {
        let mut input_file = File::open(input)?;
        let cek = Zeroizing::new(random_bytes::<32>());
        let file_uuid = random_bytes::<16>();
        let base_nonce = random_bytes::<12>();
        let mut header = ContainerHeader::new(chunk_size, file_uuid, base_nonce);
        let slot_count = recipients.len() as u16;
        let prefix = header.prefix(slot_count);
        for recipient in &recipients {
            header.slots.push(KeySlot::seal(recipient, &prefix, &cek)?);
        }
        if header.slots.len() != recipients.len() {
            return Err(Error::Other("密钥槽构建失败"));
        }
        let header_bytes = Zeroizing::new(header.finalize(&cek)?);
        let parsed_header = ParsedHeader {
            header: header.clone(),
            mac: header_bytes[HEADER_PREFIX_LEN..HEADER_PREFIX_LEN + 32]
                .try_into()
                .map_err(|_| Error::InvalidContainer("头部 MAC 长度异常"))?,
            bytes: header_bytes.to_vec(),
        };
        header.verify_mac(&parsed_header, &cek)?;
        let header_hash = sha256(header_bytes.as_slice());
        writer.write_all(&header_bytes)?;

        let created_at = if options.created_at == 0 {
            current_unix_time()
        } else {
            options.created_at
        };
        let manifest = Manifest {
            format: 1,
            name,
            mime,
            size,
            chunk_count,
            sender: String::new(),
            created_at,
            flags: 0,
        };
        let manifest_plain = Zeroizing::new(
            serde_json::to_vec(&manifest).map_err(|_| Error::Other("无法序列化清单"))?,
        );
        let manifest_ct = aead_seal(
            &cek,
            &nonce_for(&base_nonce, 0),
            manifest_plain.as_slice(),
            &manifest_aad(&header_hash),
        )?;
        if manifest_ct.len() > MAX_MANIFEST_SIZE {
            return Err(Error::TooLarge);
        }
        let manifest_len = manifest_ct.len() as u32;
        writer.write_all(&manifest_len.to_le_bytes())?;
        writer.write_all(&manifest_ct)?;
        let manifest_hash = sha256(&manifest_ct);
        drop(manifest_plain);

        let mut buffer = Zeroizing::new(vec![0u8; chunk_size as usize]);
        progress(0, size);
        for index in 0..chunk_count {
            let plain_len = if index + 1 == chunk_count {
                (size - index * chunk_size as u64) as usize
            } else {
                chunk_size as usize
            };
            let expected_data = if size == 0 { 0 } else { plain_len };
            if expected_data > 0 {
                input_file
                    .read_exact(&mut buffer[..expected_data])
                    .map_err(|_| Error::Other("读取输入文件失败，文件可能已被修改"))?;
            }
            let is_final = index + 1 == chunk_count;
            let ciphertext = aead_seal(
                &cek,
                &nonce_for(&base_nonce, index + 1),
                &buffer[..expected_data],
                &chunk_aad(&header_hash, &manifest_hash, index, is_final),
            )?;
            writer.write_all(&ciphertext)?;
            progress(
                (index * chunk_size as u64 + expected_data as u64).min(size),
                size,
            );
        }
        let mut extra = [0u8; 1];
        if input_file.read(&mut extra)? != 0 {
            return Err(Error::Other("输入文件在加密期间被修改"));
        }
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);

        #[cfg(windows)]
        if options.overwrite && output.exists() {
            // Windows cannot atomically replace an existing file with rename.
            // Unix uses rename directly, which is atomic.
            let _ = fs::remove_file(output);
        }
        fs::rename(&temp_path, output)?;

        let fingerprint_strings = recipients
            .iter()
            .map(|r| hex::encode(r.fingerprint))
            .collect();
        Ok(SealReport {
            output: output.to_path_buf(),
            file_uuid: hex::encode(file_uuid),
            file_size: size,
            chunk_count,
            recipient_fingerprints: fingerprint_strings,
        })
    })();

    if result.is_err() {
        let _ = fs::remove_file(&cleanup_path);
    }
    result
}

#[derive(Clone, Debug)]
pub struct ContainerInfo {
    pub header: ContainerHeader,
    pub header_len: usize,
    pub manifest_ct_len: usize,
    pub file_len: u64,
}

pub fn inspect_file(path: &Path) -> Result<ContainerInfo> {
    let mut file = File::open(path)?;
    let parsed = ContainerHeader::read_from(&mut file)?;
    let header_len = parsed.bytes.len();
    let file_len = file.metadata()?.len();
    if file_len < (header_len as u64).saturating_add(4 + AEAD_TAG_LEN as u64) {
        return Err(Error::InvalidContainer("文件过短，内容不完整"));
    }
    let mut len_buf = [0u8; 4];
    file.read_exact(&mut len_buf)
        .map_err(|_| Error::InvalidContainer("缺少加密清单长度"))?;
    let manifest_ct_len = u32::from_le_bytes(len_buf) as usize;
    if !(AEAD_TAG_LEN + 2..=MAX_MANIFEST_SIZE + AEAD_TAG_LEN).contains(&manifest_ct_len) {
        return Err(Error::InvalidContainer("加密清单长度无效"));
    }
    let minimum_len = (header_len as u64)
        .saturating_add(4)
        .saturating_add(manifest_ct_len as u64)
        .saturating_add(AEAD_TAG_LEN as u64);
    if file_len < minimum_len {
        return Err(Error::InvalidContainer("文件被截断"));
    }
    Ok(ContainerInfo {
        header: parsed.header,
        header_len,
        manifest_ct_len,
        file_len,
    })
}

pub struct ContainerSession {
    file: File,
    pub header: ContainerHeader,
    pub manifest: Manifest,
    cek: Zeroizing<[u8; 32]>,
    header_hash: [u8; 32],
    manifest_hash: [u8; 32],
    header_len: usize,
    manifest_ct_len: usize,
    body_offset: u64,
    file_len: u64,
}

impl std::fmt::Debug for ContainerSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContainerSession")
            .field("manifest", &self.manifest)
            .field("file_uuid", &self.header.file_uuid_hex())
            .field("cek", &"<redacted>")
            .finish()
    }
}

impl Drop for ContainerSession {
    fn drop(&mut self) {
        self.manifest.name.zeroize();
        self.manifest.mime.zeroize();
        self.manifest.sender.zeroize();
    }
}

impl ContainerSession {
    pub fn open(path: &Path, identity: &UnlockedIdentity) -> Result<Self> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();
        let parsed = ContainerHeader::read_from(&mut file)?;
        let header_len = parsed.bytes.len();
        let matching: Vec<&KeySlot> = parsed
            .header
            .slots
            .iter()
            .filter(|slot| slot.fingerprint == identity.fingerprint)
            .collect();
        if matching.is_empty() {
            return Err(Error::NoMatchingKey);
        }
        let prefix = parsed.header.prefix(parsed.header.slots.len() as u16);
        let mut cek_found: Option<Zeroizing<[u8; 32]>> = None;
        for slot in matching {
            if let Ok(cek) = slot.open(identity, &prefix) {
                cek_found = Some(Zeroizing::new(cek));
                break;
            }
        }
        let cek = cek_found.ok_or(Error::Authentication)?;
        parsed.header.verify_mac(&parsed, &cek)?;
        let header_hash = sha256(&parsed.bytes);

        let mut len_buf = [0u8; 4];
        file.read_exact(&mut len_buf)
            .map_err(|_| Error::InvalidContainer("缺少加密清单长度"))?;
        let manifest_ct_len = u32::from_le_bytes(len_buf) as usize;
        if !(AEAD_TAG_LEN + 2..=MAX_MANIFEST_SIZE + AEAD_TAG_LEN).contains(&manifest_ct_len) {
            return Err(Error::InvalidContainer("加密清单长度无效"));
        }
        let mut manifest_ct = vec![0u8; manifest_ct_len];
        file.read_exact(&mut manifest_ct)
            .map_err(|_| Error::InvalidContainer("加密清单不完整"))?;
        let manifest_hash = sha256(&manifest_ct);
        let manifest_plain = Zeroizing::new(aead_open(
            &cek,
            &nonce_for(&parsed.header.base_nonce, 0),
            &manifest_ct,
            &manifest_aad(&header_hash),
        )?);
        let manifest: Manifest = serde_json::from_slice(&manifest_plain)
            .map_err(|_| Error::InvalidContainer("清单内容无效"))?;
        drop(manifest_plain);
        let expected_chunk_count = Manifest::chunk_count(manifest.size, parsed.header.chunk_size)?;
        manifest.validate(parsed.header.chunk_size, expected_chunk_count)?;
        let body_offset = (header_len as u64)
            .checked_add(4)
            .and_then(|v| v.checked_add(manifest_ct_len as u64))
            .ok_or(Error::InvalidContainer("布局溢出"))?;
        let body_min = manifest
            .chunk_count
            .checked_mul(AEAD_TAG_LEN as u64)
            .ok_or(Error::TooLarge)?;
        let expected_len = body_offset
            .checked_add(manifest.size)
            .and_then(|v| v.checked_add(body_min))
            .ok_or(Error::TooLarge)?;
        if file_len != expected_len {
            return Err(Error::InvalidContainer(
                "文件长度与清单不一致（可能被截断或追加了数据）",
            ));
        }

        Ok(Self {
            file,
            header: parsed.header,
            manifest,
            cek,
            header_hash,
            manifest_hash,
            header_len,
            manifest_ct_len,
            body_offset,
            file_len,
        })
    }

    pub fn file_len(&self) -> u64 {
        self.file_len
    }

    pub fn header_len(&self) -> usize {
        self.header_len
    }

    pub fn manifest_ciphertext_len(&self) -> usize {
        self.manifest_ct_len
    }

    fn chunk_plain_len(&self, index: u64) -> u64 {
        let start = index * self.header.chunk_size as u64;
        if start >= self.manifest.size {
            0
        } else {
            (self.manifest.size - start).min(self.header.chunk_size as u64)
        }
    }

    fn chunk_cipher_offset(&self, index: u64) -> Result<u64> {
        index
            .checked_mul(self.header.chunk_size as u64 + AEAD_TAG_LEN as u64)
            .and_then(|v| self.body_offset.checked_add(v))
            .ok_or(Error::InvalidContainer("块偏移溢出"))
    }

    /// Decrypt a single chunk. Plaintext is returned in a zeroizing buffer.
    pub fn read_chunk(&mut self, index: u64) -> Result<Zeroizing<Vec<u8>>> {
        if index >= self.manifest.chunk_count {
            return Err(Error::InvalidContainer("请求的块序号越界"));
        }
        let plain_len = self.chunk_plain_len(index);
        let cipher_len = plain_len as usize + AEAD_TAG_LEN;
        let offset = self.chunk_cipher_offset(index)?;
        self.file.seek(SeekFrom::Start(offset))?;
        let mut ciphertext = vec![0u8; cipher_len];
        self.file
            .read_exact(&mut ciphertext)
            .map_err(|_| Error::InvalidContainer("密文块不完整"))?;
        let is_final = index + 1 == self.manifest.chunk_count;
        let plaintext = aead_open(
            &self.cek,
            &nonce_for(&self.header.base_nonce, index + 1),
            &ciphertext,
            &chunk_aad(&self.header_hash, &self.manifest_hash, index, is_final),
        )?;
        if plaintext.len() != plain_len as usize {
            return Err(Error::Authentication);
        }
        Ok(Zeroizing::new(plaintext))
    }

    /// Decrypt an arbitrary byte range, touching only the chunks that overlap it.
    pub fn read_range(&mut self, offset: u64, len: u64) -> Result<Zeroizing<Vec<u8>>> {
        if offset > self.manifest.size || len > self.manifest.size.saturating_sub(offset) {
            return Err(Error::InvalidContainer("请求的范围超出文件大小"));
        }
        if len == 0 {
            return Ok(Zeroizing::new(Vec::new()));
        }
        let chunk_size = self.header.chunk_size as u64;
        let first = offset / chunk_size;
        let last = (offset + len - 1) / chunk_size;
        let mut out = Zeroizing::new(Vec::with_capacity(len as usize));
        for index in first..=last {
            let chunk = self.read_chunk(index)?;
            let chunk_start = index * chunk_size;
            let from = offset.saturating_sub(chunk_start) as usize;
            let to = ((offset + len).min(chunk_start + chunk.len() as u64) - chunk_start) as usize;
            out.extend_from_slice(&chunk[from..to]);
        }
        Ok(out)
    }

    /// Return the whole document, enforcing a caller-supplied in-memory size cap.
    pub fn read_all(&mut self, max_bytes: u64) -> Result<Zeroizing<Vec<u8>>> {
        if self.manifest.size > max_bytes {
            return Err(Error::TooLarge);
        }
        self.read_range(0, self.manifest.size)
    }

    pub fn verify_all(&mut self) -> Result<()> {
        for index in 0..self.manifest.chunk_count {
            let _chunk = self.read_chunk(index)?;
        }
        Ok(())
    }

    pub fn file_uuid_hex(&self) -> String {
        self.header.file_uuid_hex()
    }
}

pub fn file_age_seconds(path: &Path) -> Result<u64> {
    let modified = fs::metadata(path)?.modified()?;
    let duration = SystemTime::now()
        .duration_since(modified)
        .unwrap_or_else(|_| std::time::Duration::from_secs(0));
    Ok(duration.as_secs())
}
