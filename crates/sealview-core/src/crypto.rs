use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

type HmacSha256 = Hmac<Sha256>;

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// Derive a purpose-specific 32-byte subkey from the content-encryption key.
pub(crate) fn derive_subkey(cek: &[u8; 32], label: &[u8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(b"SealView/1/cek-subkey"), cek);
    let mut out = [0u8; 32];
    hk.expand(label, &mut out)
        .expect("32-byte HKDF output is always valid");
    out
}

pub(crate) fn header_mac(cek: &[u8; 32], authenticated: &[u8]) -> [u8; 32] {
    let key = derive_subkey(cek, b"header-mac");
    let mut mac = <HmacSha256 as Mac>::new_from_slice(&key).expect("HMAC accepts 32-byte keys");
    mac.update(authenticated);
    mac.finalize().into_bytes().into()
}

pub(crate) fn verify_header_mac(
    cek: &[u8; 32],
    authenticated: &[u8],
    expected: &[u8; 32],
) -> Result<()> {
    let key = derive_subkey(cek, b"header-mac");
    let mut mac = <HmacSha256 as Mac>::new_from_slice(&key).expect("HMAC accepts 32-byte keys");
    mac.update(authenticated);
    mac.verify_slice(expected)
        .map_err(|_| Error::Authentication)
}

pub(crate) fn nonce_for(base_nonce: &[u8; 12], index: u64) -> [u8; 12] {
    let mut nonce = *base_nonce;
    for (dst, src) in nonce.iter_mut().zip(index.to_le_bytes()) {
        *dst ^= src;
    }
    nonce
}

pub(crate) fn aead_seal(
    cek: &[u8; 32],
    nonce: &[u8; 12],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(cek).expect("AES-256-GCM accepts 32-byte keys");
    cipher
        .encrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| Error::Authentication)
}

pub(crate) fn aead_open(
    cek: &[u8; 32],
    nonce: &[u8; 12],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(cek).expect("AES-256-GCM accepts 32-byte keys");
    cipher
        .decrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| Error::Authentication)
}

pub(crate) fn manifest_aad(header_hash: &[u8; 32]) -> [u8; 32 + 19] {
    let mut out = [0u8; 32 + 19];
    out[..19].copy_from_slice(b"SealView/1/manifest");
    out[19..].copy_from_slice(header_hash);
    out
}

pub(crate) fn chunk_aad(
    header_hash: &[u8; 32],
    manifest_hash: &[u8; 32],
    index: u64,
    is_final: bool,
) -> [u8; 14 + 32 + 32 + 8 + 1] {
    let mut out = [0u8; 14 + 32 + 32 + 8 + 1];
    out[..14].copy_from_slice(b"SealView/1/chk");
    out[14..46].copy_from_slice(header_hash);
    out[46..78].copy_from_slice(manifest_hash);
    out[78..86].copy_from_slice(&index.to_le_bytes());
    out[86] = u8::from(is_final);
    out
}
