use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use hpke::kem::X25519HkdfSha256;
use hpke::{Deserializable, Kem, Serializable};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use crate::error::{Error, Result};

pub const PUBLIC_KEY_KIND: &str = "sealview-public-key";
pub const IDENTITY_KIND: &str = "sealview-identity";
pub const ALGORITHM: &str = "X25519-HPKE-AES256GCM";
pub const IDENTITY_CIPHER: &str = "AES-256-GCM";
pub const FINGERPRINT_LEN: usize = 16;

const KDF_ALGORITHM: &str = "argon2id";
const DEFAULT_M_COST_KIB: u32 = 64 * 1024;
const DEFAULT_T_COST: u32 = 3;
const DEFAULT_P_COST: u32 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;

pub type Fingerprint = [u8; FINGERPRINT_LEN];

pub fn fingerprint_bytes(public_key: &[u8; 32]) -> Fingerprint {
    let digest = Sha256::digest(public_key);
    let mut out = [0u8; FINGERPRINT_LEN];
    out.copy_from_slice(&digest[..FINGERPRINT_LEN]);
    out
}

pub fn fingerprint_hex(fingerprint: &Fingerprint) -> String {
    hex::encode(fingerprint)
}

pub fn format_fingerprint(fingerprint: &Fingerprint) -> String {
    let hex = fingerprint_hex(fingerprint);
    hex.as_bytes()
        .chunks(4)
        .map(|chunk| std::str::from_utf8(chunk).unwrap_or("").to_uppercase())
        .collect::<Vec<_>>()
        .join(" ")
}

fn validate_label(label: &str) -> Result<()> {
    if label.trim().is_empty() {
        return Err(Error::InvalidKey("标签不能为空"));
    }
    if label.chars().count() > 64 || label.chars().any(|c| c.is_control()) {
        return Err(Error::InvalidKey("标签过长或包含控制字符"));
    }
    Ok(())
}

fn decode_key32(value: &str, what: &'static str) -> Result<[u8; 32]> {
    let bytes = B64.decode(value).map_err(|_| Error::InvalidKey(what))?;
    bytes.try_into().map_err(|_| Error::InvalidKey(what))
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PublicIdentity {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u8,
    pub algorithm: String,
    pub label: String,
    pub fingerprint: String,
    pub public_key: String,
}

#[derive(Clone, Debug)]
pub struct Recipient {
    pub label: String,
    pub public_key: [u8; 32],
    pub fingerprint: Fingerprint,
}

impl Recipient {
    pub fn from_public_identity(public: &PublicIdentity) -> Result<Self> {
        let public_key = decode_key32(&public.public_key, "公钥不是有效的 32 字节 X25519 密钥")?;
        let fingerprint = fingerprint_bytes(&public_key);
        if public.fingerprint != fingerprint_hex(&fingerprint) {
            return Err(Error::InvalidKey("公钥指纹不匹配"));
        }
        validate_label(&public.label)?;
        Ok(Self {
            label: public.label.clone(),
            public_key,
            fingerprint,
        })
    }

    pub fn fingerprint_display(&self) -> String {
        format_fingerprint(&self.fingerprint)
    }

    pub fn public_identity(&self) -> PublicIdentity {
        PublicIdentity {
            kind: PUBLIC_KEY_KIND.to_string(),
            version: 1,
            algorithm: ALGORITHM.to_string(),
            label: self.label.clone(),
            fingerprint: fingerprint_hex(&self.fingerprint),
            public_key: B64.encode(self.public_key),
        }
    }

    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(&self.public_identity())
            .map_err(|_| Error::InvalidKey("无法序列化公钥"))
    }
}

impl PublicIdentity {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Self =
            serde_json::from_slice(bytes).map_err(|_| Error::InvalidKey("不是有效的公钥文件"))?;
        if value.kind != PUBLIC_KEY_KIND {
            return Err(Error::InvalidKey("文件类型不是 sealview-public-key"));
        }
        if value.version != 1 || value.algorithm != ALGORITHM {
            return Err(Error::InvalidKey("不支持的公钥版本或算法"));
        }
        // Reject malformed public keys immediately.
        Recipient::from_public_identity(&value)?;
        Ok(value)
    }

    pub fn recipient(&self) -> Result<Recipient> {
        Recipient::from_public_identity(self)
    }
}

impl Recipient {
    pub fn parse_file(bytes: &[u8]) -> Result<Self> {
        PublicIdentity::parse(bytes)?.recipient()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct KdfParams {
    pub algorithm: String,
    pub m_cost_kib: u32,
    pub t_cost: u32,
    pub p_cost: u32,
    pub salt: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct IdentityFile {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u8,
    pub algorithm: String,
    pub label: String,
    pub fingerprint: String,
    pub public_key: String,
    pub kdf: KdfParams,
    pub cipher: String,
    pub nonce: String,
    pub ciphertext: String,
}

#[derive(Serialize, Deserialize)]
struct IdentityPayload {
    private_key: String,
}

impl Drop for IdentityPayload {
    fn drop(&mut self) {
        self.private_key.zeroize();
    }
}

impl IdentityFile {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Self =
            serde_json::from_slice(bytes).map_err(|_| Error::InvalidKey("不是有效的身份文件"))?;
        if value.kind != IDENTITY_KIND {
            return Err(Error::InvalidKey("文件类型不是 sealview-identity"));
        }
        if value.version != 1
            || value.algorithm != ALGORITHM
            || value.cipher != IDENTITY_CIPHER
            || value.kdf.algorithm != KDF_ALGORITHM
        {
            return Err(Error::InvalidKey("不支持的身份文件版本、算法或 KDF"));
        }
        validate_kdf(&value.kdf)?;
        validate_label(&value.label)?;
        let public_key = decode_key32(&value.public_key, "身份文件中的公钥无效")?;
        if value.fingerprint != fingerprint_hex(&fingerprint_bytes(&public_key)) {
            return Err(Error::InvalidKey("身份文件中的公钥指纹不匹配"));
        }
        let nonce = B64
            .decode(&value.nonce)
            .map_err(|_| Error::InvalidKey("身份文件 nonce 无效"))?;
        if nonce.len() != NONCE_LEN || value.ciphertext.len() < 32 {
            return Err(Error::InvalidKey("身份文件密文无效"));
        }
        B64.decode(&value.ciphertext)
            .map_err(|_| Error::InvalidKey("身份文件密文无效"))?;
        Ok(value)
    }

    pub fn public_identity(&self) -> PublicIdentity {
        PublicIdentity {
            kind: PUBLIC_KEY_KIND.to_string(),
            version: 1,
            algorithm: self.algorithm.clone(),
            label: self.label.clone(),
            fingerprint: self.fingerprint.clone(),
            public_key: self.public_key.clone(),
        }
    }

    pub fn public_json(&self) -> Result<String> {
        serde_json::to_string_pretty(&self.public_identity())
            .map_err(|_| Error::InvalidKey("无法序列化公钥"))
    }

    pub fn to_json_bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(self).map_err(|_| Error::InvalidKey("无法序列化身份文件"))
    }
}

fn validate_kdf(kdf: &KdfParams) -> Result<()> {
    // Bounds keep a malicious identity file from forcing an absurd amount of work or memory.
    if !(8 * 1024..=1024 * 1024).contains(&kdf.m_cost_kib)
        || !(1..=10).contains(&kdf.t_cost)
        || !(1..=4).contains(&kdf.p_cost)
    {
        return Err(Error::InvalidKey("Argon2id 参数超出允许范围"));
    }
    let salt = B64
        .decode(&kdf.salt)
        .map_err(|_| Error::InvalidKey("KDF salt 无效"))?;
    if salt.len() != SALT_LEN {
        return Err(Error::InvalidKey("KDF salt 长度无效"));
    }
    Ok(())
}

fn identity_aad(file: &IdentityFile) -> Vec<u8> {
    let mut aad = Vec::with_capacity(256);
    aad.extend_from_slice(b"SealView/1/identity|");
    aad.extend_from_slice(file.public_key.as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(file.fingerprint.as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(file.kdf.algorithm.as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(file.kdf.m_cost_kib.to_string().as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(file.kdf.t_cost.to_string().as_bytes());
    aad.push(b'|');
    aad.extend_from_slice(file.kdf.p_cost.to_string().as_bytes());
    aad
}

fn derive_identity_key(file: &IdentityFile, passphrase: &str) -> Result<[u8; 32]> {
    let salt = B64
        .decode(&file.kdf.salt)
        .map_err(|_| Error::InvalidKey("KDF salt 无效"))?;
    let params = Params::new(
        file.kdf.m_cost_kib,
        file.kdf.t_cost,
        file.kdf.p_cost,
        Some(32),
    )
    .map_err(|_| Error::InvalidKey("Argon2id 参数无效"))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    argon
        .hash_password_into(passphrase.as_bytes(), &salt, &mut key)
        .map_err(|_| Error::InvalidKey("密钥派生失败"))?;
    Ok(key)
}

pub struct UnlockedIdentity {
    pub label: String,
    pub public_key: [u8; 32],
    pub fingerprint: Fingerprint,
    private_key: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for UnlockedIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UnlockedIdentity")
            .field("label", &self.label)
            .field("fingerprint", &format_fingerprint(&self.fingerprint))
            .field("private_key", &"<redacted>")
            .finish()
    }
}

impl UnlockedIdentity {
    pub fn private_key_bytes(&self) -> &[u8; 32] {
        &self.private_key
    }

    pub fn fingerprint_display(&self) -> String {
        format_fingerprint(&self.fingerprint)
    }
}

pub fn generate_identity(label: &str, passphrase: &str) -> Result<(IdentityFile, PublicIdentity)> {
    validate_label(label)?;
    if passphrase.is_empty() {
        return Err(Error::Other("口令不能为空"));
    }

    let mut rng = OsRng;
    let (private_key, public_key) = X25519HkdfSha256::gen_keypair(&mut rng);
    let private_bytes = Zeroizing::new(private_key.to_bytes().to_vec());
    let public_bytes: [u8; 32] = public_key
        .to_bytes()
        .as_slice()
        .try_into()
        .map_err(|_| Error::InvalidKey("生成的公钥长度异常"))?;
    let fingerprint = fingerprint_bytes(&public_bytes);

    let mut salt = [0u8; SALT_LEN];
    let mut nonce = [0u8; NONCE_LEN];
    rng.fill_bytes(&mut salt);
    rng.fill_bytes(&mut nonce);

    let kdf = KdfParams {
        algorithm: KDF_ALGORITHM.to_string(),
        m_cost_kib: DEFAULT_M_COST_KIB,
        t_cost: DEFAULT_T_COST,
        p_cost: DEFAULT_P_COST,
        salt: B64.encode(salt),
    };

    let payload = Zeroizing::new(
        serde_json::to_vec(&IdentityPayload {
            private_key: B64.encode(private_bytes.as_slice()),
        })
        .map_err(|_| Error::InvalidKey("无法序列化身份"))?,
    );

    let public_key_b64 = B64.encode(public_bytes);
    let fingerprint_hex_value = fingerprint_hex(&fingerprint);
    let mut file = IdentityFile {
        kind: IDENTITY_KIND.to_string(),
        version: 1,
        algorithm: ALGORITHM.to_string(),
        label: label.to_string(),
        fingerprint: fingerprint_hex_value,
        public_key: public_key_b64,
        kdf,
        cipher: IDENTITY_CIPHER.to_string(),
        nonce: B64.encode(nonce),
        ciphertext: String::new(),
    };

    let key = Zeroizing::new(derive_identity_key(&file, passphrase)?);
    let cipher =
        Aes256Gcm::new_from_slice(key.as_slice()).map_err(|_| Error::InvalidKey("AES 密钥无效"))?;
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: payload.as_slice(),
                aad: &identity_aad(&file),
            },
        )
        .map_err(|_| Error::Authentication)?;
    file.ciphertext = B64.encode(ciphertext);

    let public = PublicIdentity {
        kind: PUBLIC_KEY_KIND.to_string(),
        version: 1,
        algorithm: ALGORITHM.to_string(),
        label: label.to_string(),
        fingerprint: fingerprint_hex(&fingerprint),
        public_key: file.public_key.clone(),
    };

    Ok((file, public))
}

pub fn unlock_identity(file: &IdentityFile, passphrase: &str) -> Result<UnlockedIdentity> {
    // Re-validate even when the caller constructed the struct in memory.
    if file.kind != IDENTITY_KIND || file.version != 1 || file.algorithm != ALGORITHM {
        return Err(Error::InvalidKey("不是受支持的身份文件"));
    }
    validate_kdf(&file.kdf)?;
    let nonce = B64
        .decode(&file.nonce)
        .map_err(|_| Error::InvalidKey("身份文件 nonce 无效"))?;
    if nonce.len() != NONCE_LEN {
        return Err(Error::InvalidKey("身份文件 nonce 长度无效"));
    }
    let ciphertext = B64
        .decode(&file.ciphertext)
        .map_err(|_| Error::InvalidKey("身份文件密文无效"))?;
    let key = Zeroizing::new(derive_identity_key(file, passphrase)?);
    let cipher =
        Aes256Gcm::new_from_slice(key.as_slice()).map_err(|_| Error::InvalidKey("AES 密钥无效"))?;
    let payload = Zeroizing::new(
        cipher
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &ciphertext,
                    aad: &identity_aad(file),
                },
            )
            .map_err(|_| Error::WrongPassphrase)?,
    );
    let payload: IdentityPayload =
        serde_json::from_slice(&payload).map_err(|_| Error::InvalidKey("身份载荷无效"))?;
    let private_key = Zeroizing::new(decode_key32(&payload.private_key, "身份文件中的私钥无效")?);
    let public_key = decode_key32(&file.public_key, "身份文件中的公钥无效")?;
    let private = <X25519HkdfSha256 as Kem>::PrivateKey::from_bytes(private_key.as_slice())
        .map_err(|_| Error::InvalidKey("私钥无效"))?;
    let derived_public: [u8; 32] = X25519HkdfSha256::sk_to_pk(&private)
        .to_bytes()
        .as_slice()
        .try_into()
        .map_err(|_| Error::InvalidKey("派生公钥长度异常"))?;
    if derived_public != public_key {
        return Err(Error::InvalidKey("私钥与公钥不匹配"));
    }
    let fingerprint = fingerprint_bytes(&public_key);
    if file.fingerprint != fingerprint_hex(&fingerprint) {
        return Err(Error::InvalidKey("身份文件指纹不匹配"));
    }
    Ok(UnlockedIdentity {
        label: file.label.clone(),
        public_key,
        fingerprint,
        private_key,
    })
}

pub fn write_identity_file(path: &std::path::Path, file: &IdentityFile) -> Result<()> {
    let bytes = file.to_json_bytes()?;
    let parent = path.parent().unwrap_or_else(|| std::path::Path::new("."));
    let name = path
        .file_name()
        .ok_or(Error::Other("身份文件路径缺少文件名"))?
        .to_string_lossy();
    let mut random = [0u8; 8];
    OsRng.fill_bytes(&mut random);
    let temp = parent.join(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        hex::encode(random)
    ));
    let result = (|| -> Result<()> {
        write_private_file(&temp, &bytes)?;
        #[cfg(windows)]
        if path.exists() {
            let _ = std::fs::remove_file(path);
        }
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

pub fn write_public_key_file(path: &std::path::Path, public: &PublicIdentity) -> Result<()> {
    let json =
        serde_json::to_vec_pretty(public).map_err(|_| Error::InvalidKey("无法序列化公钥"))?;
    std::fs::write(path, json)?;
    Ok(())
}

fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}
