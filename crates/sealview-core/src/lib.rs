//! SealView core: hybrid public-key encryption with authenticated, chunked,
//! random-access containers.
//!
//! The container format is documented in `docs/FORMAT.md`.

pub mod container;
pub mod crypto;
pub mod error;
pub mod format;
pub mod keys;

pub use container::{
    inspect_file, seal_file, ContainerInfo, ContainerSession, SealOptions, SealReport,
};
pub use error::{Error, Result};
pub use format::{
    current_unix_time, mime_for_name, ContainerHeader, KeySlot, Manifest, AEAD_TAG_LEN,
    DEFAULT_CHUNK_SIZE, HEADER_PREFIX_LEN, MAX_CHUNK_SIZE, MAX_FILE_SIZE, MAX_MANIFEST_SIZE,
    MAX_SLOTS, MIN_CHUNK_SIZE,
};
pub use keys::{
    fingerprint_bytes, fingerprint_hex, format_fingerprint, generate_identity, unlock_identity,
    write_identity_file, write_public_key_file, Fingerprint, IdentityFile, KdfParams,
    PublicIdentity, Recipient, UnlockedIdentity,
};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CONTAINER_EXTENSION: &str = "svw";
pub const PUBLIC_KEY_EXTENSION: &str = "svwpub";
pub const IDENTITY_EXTENSION: &str = "svwkey";
