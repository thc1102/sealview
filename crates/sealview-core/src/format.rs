use std::io::Read;

use aes_gcm::aead::rand_core::RngCore;
use hpke::aead::AesGcm256;
use hpke::kdf::HkdfSha256;
use hpke::kem::X25519HkdfSha256;
use hpke::{setup_receiver, setup_sender, Deserializable, Kem, OpModeR, OpModeS, Serializable};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};

use crate::crypto::{header_mac, verify_header_mac};
use crate::error::{Error, Result};
use crate::keys::{Fingerprint, Recipient, UnlockedIdentity};

pub const MAGIC: [u8; 4] = *b"SVW1";
pub const VERSION: u8 = 1;
pub const SUITE_X25519_HPKE_AES256GCM: u8 = 1;
pub const DEFAULT_CHUNK_SIZE: u32 = 256 * 1024;
pub const MIN_CHUNK_SIZE: u32 = 4096;
pub const MAX_CHUNK_SIZE: u32 = 16 * 1024 * 1024;
pub const MAX_SLOTS: u16 = 32;
pub const MAX_FILE_SIZE: u64 = 1024 * 1024 * 1024 * 1024; // 1 TiB
pub const MAX_MANIFEST_SIZE: usize = 1024 * 1024;
pub const AEAD_TAG_LEN: usize = 16;

pub const HEADER_PREFIX_LEN: usize = 40;
pub const HEADER_MAC_LEN: usize = 32;
pub const SLOT_LEN: usize = 16 + 32 + 48;
pub const HEADER_FIXED_LEN: usize = HEADER_PREFIX_LEN + HEADER_MAC_LEN;

const SLOT_INFO: &[u8] = b"SealView/1/recipient-slot";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeySlot {
    pub fingerprint: Fingerprint,
    pub enc: [u8; 32],
    pub wrapped: [u8; 48],
}

impl KeySlot {
    pub fn seal(
        recipient: &Recipient,
        prefix: &[u8; HEADER_PREFIX_LEN],
        cek: &[u8; 32],
    ) -> Result<Self> {
        let public = <X25519HkdfSha256 as Kem>::PublicKey::from_bytes(&recipient.public_key)
            .map_err(|_| Error::InvalidKey("收件人公钥无效"))?;
        let mut rng = OsRng;
        let (enc, mut ctx) = setup_sender::<AesGcm256, HkdfSha256, X25519HkdfSha256, _>(
            &OpModeS::Base,
            &public,
            SLOT_INFO,
            &mut rng,
        )
        .map_err(|_| Error::Authentication)?;
        let enc_bytes: [u8; 32] = enc
            .to_bytes()
            .as_slice()
            .try_into()
            .map_err(|_| Error::InvalidKey("HPKE 封装密钥长度异常"))?;
        let mut aad = Vec::with_capacity(20 + HEADER_PREFIX_LEN + 16);
        aad.extend_from_slice(b"SealView/1/slot|");
        aad.extend_from_slice(prefix);
        aad.extend_from_slice(&recipient.fingerprint);
        let wrapped_vec = ctx.seal(cek, &aad).map_err(|_| Error::Authentication)?;
        let wrapped: [u8; 48] = wrapped_vec
            .try_into()
            .map_err(|_| Error::InvalidKey("HPKE 密文长度异常"))?;
        Ok(Self {
            fingerprint: recipient.fingerprint,
            enc: enc_bytes,
            wrapped,
        })
    }

    pub fn open(
        &self,
        identity: &UnlockedIdentity,
        prefix: &[u8; HEADER_PREFIX_LEN],
    ) -> Result<[u8; 32]> {
        let private =
            <X25519HkdfSha256 as Kem>::PrivateKey::from_bytes(identity.private_key_bytes())
                .map_err(|_| Error::InvalidKey("私钥无效"))?;
        let enc = <X25519HkdfSha256 as Kem>::EncappedKey::from_bytes(&self.enc)
            .map_err(|_| Error::Authentication)?;
        let mut ctx = setup_receiver::<AesGcm256, HkdfSha256, X25519HkdfSha256>(
            &OpModeR::Base,
            &private,
            &enc,
            SLOT_INFO,
        )
        .map_err(|_| Error::Authentication)?;
        let mut aad = Vec::with_capacity(20 + HEADER_PREFIX_LEN + 16);
        aad.extend_from_slice(b"SealView/1/slot|");
        aad.extend_from_slice(prefix);
        aad.extend_from_slice(&self.fingerprint);
        let cek = ctx
            .open(&self.wrapped, &aad)
            .map_err(|_| Error::Authentication)?;
        cek.try_into()
            .map_err(|_| Error::InvalidContainer("密钥槽中的 CEK 长度异常"))
    }
}

#[derive(Clone, Debug)]
pub struct ContainerHeader {
    pub chunk_size: u32,
    pub file_uuid: [u8; 16],
    pub base_nonce: [u8; 12],
    pub slots: Vec<KeySlot>,
}

#[derive(Clone, Debug)]
pub struct ParsedHeader {
    pub header: ContainerHeader,
    pub mac: [u8; HEADER_MAC_LEN],
    pub bytes: Vec<u8>,
}

impl ContainerHeader {
    pub fn new(chunk_size: u32, file_uuid: [u8; 16], base_nonce: [u8; 12]) -> Self {
        Self {
            chunk_size,
            file_uuid,
            base_nonce,
            slots: Vec::new(),
        }
    }

    pub fn header_len(&self) -> usize {
        HEADER_FIXED_LEN + SLOT_LEN * self.slots.len()
    }

    pub fn prefix(&self, slot_count: u16) -> [u8; HEADER_PREFIX_LEN] {
        let mut out = [0u8; HEADER_PREFIX_LEN];
        out[0..4].copy_from_slice(&MAGIC);
        out[4] = VERSION;
        out[5] = SUITE_X25519_HPKE_AES256GCM;
        out[6..10].copy_from_slice(&self.chunk_size.to_le_bytes());
        out[10..12].copy_from_slice(&slot_count.to_le_bytes());
        out[12..28].copy_from_slice(&self.file_uuid);
        out[28..40].copy_from_slice(&self.base_nonce);
        out
    }

    pub fn parsed_prefix(prefix: &[u8; HEADER_PREFIX_LEN]) -> Result<Self> {
        if prefix[0..4] != MAGIC {
            return Err(Error::InvalidContainer("魔数不匹配，不是 SealView 容器"));
        }
        if prefix[4] != VERSION {
            return Err(Error::InvalidContainer("不支持的容器版本"));
        }
        if prefix[5] != SUITE_X25519_HPKE_AES256GCM {
            return Err(Error::InvalidContainer("不支持的加密套件"));
        }
        let chunk_size = u32::from_le_bytes(prefix[6..10].try_into().unwrap());
        if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size) {
            return Err(Error::InvalidContainer("块大小超出允许范围"));
        }
        let slot_count = u16::from_le_bytes(prefix[10..12].try_into().unwrap());
        if slot_count == 0 || slot_count > MAX_SLOTS {
            return Err(Error::InvalidContainer("密钥槽数量超出允许范围"));
        }
        let mut file_uuid = [0u8; 16];
        file_uuid.copy_from_slice(&prefix[12..28]);
        let mut base_nonce = [0u8; 12];
        base_nonce.copy_from_slice(&prefix[28..40]);
        Ok(Self {
            chunk_size,
            file_uuid,
            base_nonce,
            slots: Vec::new(),
        })
    }

    /// Read only the authenticated header structure from a stream.
    pub fn read_from(reader: &mut impl Read) -> Result<ParsedHeader> {
        let mut prefix = [0u8; HEADER_PREFIX_LEN];
        reader
            .read_exact(&mut prefix)
            .map_err(|_| Error::InvalidContainer("文件过短，无法读取头部"))?;
        let mut header = Self::parsed_prefix(&prefix)?;
        let slot_count = u16::from_le_bytes(prefix[10..12].try_into().unwrap()) as usize;
        let mut tail = vec![0u8; HEADER_MAC_LEN + slot_count * SLOT_LEN];
        reader
            .read_exact(&mut tail)
            .map_err(|_| Error::InvalidContainer("文件过短，密钥槽不完整"))?;
        let mut mac = [0u8; HEADER_MAC_LEN];
        mac.copy_from_slice(&tail[..HEADER_MAC_LEN]);
        let mut slots = Vec::with_capacity(slot_count);
        let mut seen = Vec::with_capacity(slot_count);
        for chunk in tail[HEADER_MAC_LEN..].chunks_exact(SLOT_LEN) {
            let mut fingerprint = [0u8; 16];
            fingerprint.copy_from_slice(&chunk[..16]);
            if seen.contains(&fingerprint) {
                return Err(Error::InvalidContainer("容器包含重复的收件人密钥槽"));
            }
            seen.push(fingerprint);
            let mut enc = [0u8; 32];
            enc.copy_from_slice(&chunk[16..48]);
            let mut wrapped = [0u8; 48];
            wrapped.copy_from_slice(&chunk[48..96]);
            slots.push(KeySlot {
                fingerprint,
                enc,
                wrapped,
            });
        }
        header.slots = slots;
        let mut bytes = Vec::with_capacity(header.header_len());
        bytes.extend_from_slice(&prefix);
        bytes.extend_from_slice(&tail[..HEADER_MAC_LEN]);
        for slot in &header.slots {
            bytes.extend_from_slice(&slot.fingerprint);
            bytes.extend_from_slice(&slot.enc);
            bytes.extend_from_slice(&slot.wrapped);
        }
        Ok(ParsedHeader { header, mac, bytes })
    }

    fn authenticated_bytes(&self, prefix: &[u8; HEADER_PREFIX_LEN]) -> Vec<u8> {
        let mut out = Vec::with_capacity(prefix.len() + self.slots.len() * SLOT_LEN);
        out.extend_from_slice(prefix);
        for slot in &self.slots {
            out.extend_from_slice(&slot.fingerprint);
            out.extend_from_slice(&slot.enc);
            out.extend_from_slice(&slot.wrapped);
        }
        out
    }

    pub fn finalize(&self, cek: &[u8; 32]) -> Result<Vec<u8>> {
        if self.slots.is_empty() || self.slots.len() > MAX_SLOTS as usize {
            return Err(Error::InvalidContainer("密钥槽数量无效"));
        }
        let prefix = self.prefix(self.slots.len() as u16);
        let authenticated = self.authenticated_bytes(&prefix);
        let mac = header_mac(cek, &authenticated);
        let mut out = Vec::with_capacity(self.header_len());
        out.extend_from_slice(&prefix);
        out.extend_from_slice(&mac);
        for slot in &self.slots {
            out.extend_from_slice(&slot.fingerprint);
            out.extend_from_slice(&slot.enc);
            out.extend_from_slice(&slot.wrapped);
        }
        Ok(out)
    }

    pub fn verify_mac(&self, parsed: &ParsedHeader, cek: &[u8; 32]) -> Result<()> {
        let prefix = self.prefix(self.slots.len() as u16);
        let authenticated = self.authenticated_bytes(&prefix);
        verify_header_mac(cek, &authenticated, &parsed.mac)
    }

    pub fn file_uuid_hex(&self) -> String {
        hex::encode(self.file_uuid)
    }

    pub fn ensure_slot_capacity(slot_count: usize) -> Result<()> {
        if slot_count == 0 || slot_count > MAX_SLOTS as usize {
            return Err(Error::InvalidContainer("密钥槽数量无效"));
        }
        Ok(())
    }
}

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    OsRng.fill_bytes(&mut out);
    out
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub format: u32,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub chunk_count: u64,
    pub sender: String,
    pub created_at: u64,
    /// Reserved. Bit 0 is reserved for a future explicit "allow copy" policy.
    pub flags: u32,
}

impl Manifest {
    pub fn chunk_count(size: u64, chunk_size: u32) -> Result<u64> {
        if size > MAX_FILE_SIZE {
            return Err(Error::TooLarge);
        }
        let chunk = chunk_size as u64;
        let count = if size == 0 {
            1
        } else {
            size.checked_add(chunk - 1).ok_or(Error::TooLarge)? / chunk
        };
        Ok(count)
    }

    pub fn validate(&self, chunk_size: u32, chunk_count_expected: u64) -> Result<()> {
        if self.format != 1 {
            return Err(Error::InvalidContainer("不支持的清单版本"));
        }
        if self.name.is_empty()
            || self.name.chars().count() > 512
            || self.name.chars().any(|c| c.is_control())
            || self.name.contains('/')
            || self.name.contains('\\')
            || self.name == "."
            || self.name == ".."
        {
            return Err(Error::InvalidContainer("清单中的文件名无效"));
        }
        if self.mime.is_empty()
            || self.mime.len() > 256
            || self.mime.chars().any(|c| c.is_control())
        {
            return Err(Error::InvalidContainer("清单中的 MIME 类型无效"));
        }
        if self.sender.chars().count() > 128 || self.sender.chars().any(|c| c.is_control()) {
            return Err(Error::InvalidContainer("清单中的发送者标识无效"));
        }
        if self.size > MAX_FILE_SIZE {
            return Err(Error::TooLarge);
        }
        let expected = Self::chunk_count(self.size, chunk_size)?;
        if self.chunk_count != chunk_count_expected || self.chunk_count != expected {
            return Err(Error::InvalidContainer("清单块数与头部或文件大小不一致"));
        }
        Ok(())
    }
}

pub fn mime_for_name(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "txt" | "log" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "json" => "application/json",
        "csv" => "text/csv",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "rtf" => "application/rtf",
        _ => "application/octet-stream",
    }
}

pub fn current_unix_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
