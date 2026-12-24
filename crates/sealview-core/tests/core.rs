use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};

use sealview_core::container::{inspect_file, seal_file, ContainerSession, SealOptions};
use sealview_core::format::{random_bytes, Manifest, MAX_CHUNK_SIZE, MIN_CHUNK_SIZE};
use sealview_core::keys::{
    fingerprint_hex, generate_identity, unlock_identity, write_identity_file,
    write_public_key_file, IdentityFile, PublicIdentity, Recipient,
};
use sealview_core::{Error, AEAD_TAG_LEN, DEFAULT_CHUNK_SIZE};

fn make_identity(label: &str, passphrase: &str) -> (IdentityFile, Recipient) {
    let (identity, public) = generate_identity(label, passphrase).expect("generate identity");
    let recipient = public.recipient().expect("recipient");
    (identity, recipient)
}

fn open_with(
    identity: &IdentityFile,
    passphrase: &str,
    path: &std::path::Path,
) -> ContainerSession {
    let unlocked = unlock_identity(identity, passphrase).expect("unlock identity");
    ContainerSession::open(path, &unlocked).expect("open container")
}

fn seal(
    input: &std::path::Path,
    output: &std::path::Path,
    recipients: &[Recipient],
    chunk_size: u32,
) {
    let mut options = SealOptions::default();
    options.chunk_size = chunk_size;
    seal_file(input, output, recipients, &options, &mut |_, _| {}).expect("seal");
}

#[test]
fn roundtrip_across_chunk_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let (identity, recipient) = make_identity("Bob", "correct horse battery staple");
    let sizes = [
        0usize,
        1,
        MIN_CHUNK_SIZE as usize - 1,
        MIN_CHUNK_SIZE as usize,
        MIN_CHUNK_SIZE as usize + 1,
        MIN_CHUNK_SIZE as usize * 2,
        MIN_CHUNK_SIZE as usize * 3 + 17,
        MIN_CHUNK_SIZE as usize * 7 + 5,
    ];
    for (n, size) in sizes.into_iter().enumerate() {
        let input = dir.path().join(format!("sample-{n}.bin"));
        let output = dir.path().join(format!("sealed-{n}.svw"));
        let data: Vec<u8> = (0..size)
            .map(|i| (i.wrapping_mul(31) & 0xff) as u8)
            .collect();
        fs::write(&input, &data).unwrap();
        seal(&input, &output, &[recipient.clone()], MIN_CHUNK_SIZE);
        let info = inspect_file(&output).unwrap();
        assert_eq!(info.file_len, fs::metadata(&output).unwrap().len());
        let mut session = open_with(&identity, "correct horse battery staple", &output);
        assert_eq!(session.manifest.size, size as u64);
        assert_eq!(
            session.manifest.chunk_count,
            Manifest::chunk_count(size as u64, MIN_CHUNK_SIZE).unwrap()
        );
        assert_eq!(session.manifest.name, format!("sample-{n}.bin"));
        let plain = session.read_all(1 << 30).unwrap();
        assert_eq!(plain.as_slice(), data.as_slice());
        session.verify_all().unwrap();
    }
}

#[test]
fn multiple_recipients_and_non_recipient_rejection() {
    let dir = tempfile::tempdir().unwrap();
    let (alice_id, alice) = make_identity("Alice", "alice passphrase");
    let (bob_id, bob) = make_identity("Bob", "bob passphrase");
    let (eve_id, _eve) = make_identity("Eve", "eve passphrase");
    let input = dir.path().join("secret.bin");
    let output = dir.path().join("secret.svw");
    fs::write(&input, vec![7u8; 300_000]).unwrap();
    seal(
        &input,
        &output,
        &[alice.clone(), bob.clone()],
        DEFAULT_CHUNK_SIZE,
    );

    for (identity, passphrase) in [(&alice_id, "alice passphrase"), (&bob_id, "bob passphrase")] {
        let mut session = open_with(identity, passphrase, &output);
        assert_eq!(
            session.read_all(1 << 20).unwrap().as_slice(),
            vec![7u8; 300_000].as_slice()
        );
    }
    let eve = unlock_identity(&eve_id, "eve passphrase").unwrap();
    assert!(matches!(
        ContainerSession::open(&output, &eve),
        Err(Error::NoMatchingKey)
    ));
    let info = inspect_file(&output).unwrap();
    assert_eq!(info.header.slots.len(), 2);
    let slots: std::collections::HashSet<_> = info
        .header
        .slots
        .iter()
        .map(|slot| slot.fingerprint)
        .collect();
    assert!(slots.contains(&alice.fingerprint));
    assert!(slots.contains(&bob.fingerprint));
}

#[test]
fn identity_roundtrip_and_wrong_passphrase() {
    let (identity, recipient) = make_identity("测试身份", "口令-测试");
    let bytes = identity.to_json_bytes().unwrap();
    let parsed = IdentityFile::parse(&bytes).unwrap();
    assert_eq!(parsed.label, "测试身份");
    assert_eq!(parsed.fingerprint, fingerprint_hex(&recipient.fingerprint));
    assert!(!String::from_utf8_lossy(&bytes).contains("private_key"));
    let unlocked = unlock_identity(&parsed, "口令-测试").unwrap();
    assert_eq!(unlocked.public_key, recipient.public_key);
    assert!(matches!(
        unlock_identity(&parsed, "wrong passphrase"),
        Err(Error::WrongPassphrase)
    ));
    assert!(matches!(
        unlock_identity(&parsed, ""),
        Err(Error::WrongPassphrase)
    ));
}

#[test]
fn identity_files_on_disk_use_public_and_private_extensions() {
    let dir = tempfile::tempdir().unwrap();
    let (identity, recipient) = make_identity("Bob", "passphrase-1234");
    let private_path = dir.path().join("bob.svwkey");
    let public_path = dir.path().join("bob.svwpub");
    write_identity_file(&private_path, &identity).unwrap();
    write_public_key_file(&public_path, &recipient.public_identity()).unwrap();

    let public_bytes = fs::read(&public_path).unwrap();
    let public = PublicIdentity::parse(&public_bytes).unwrap();
    assert_eq!(
        public.recipient().unwrap().fingerprint,
        recipient.fingerprint
    );
    assert!(!String::from_utf8_lossy(&public_bytes).contains("private"));
    assert!(!fs::read_to_string(&private_path)
        .unwrap()
        .contains("private_key"));
}

#[test]
fn manifest_json_is_encrypted_but_header_is_inspectable() {
    let dir = tempfile::tempdir().unwrap();
    let (identity, recipient) = make_identity("Bob", "passphrase-1234");
    let input = dir.path().join("top-secret-filename.txt");
    let output = dir.path().join("opaque.svw");
    fs::write(&input, b"the quick brown fox").unwrap();
    seal(&input, &output, &[recipient], DEFAULT_CHUNK_SIZE);
    let raw = fs::read(&output).unwrap();
    assert!(raw.starts_with(b"SVW1"));
    assert!(!raw.windows(b"top-secret".len()).any(|w| w == b"top-secret"));
    assert!(!raw
        .windows(b"quick brown".len())
        .any(|w| w == b"quick brown"));
    let mut session = open_with(&identity, "passphrase-1234", &output);
    assert_eq!(session.manifest.name, "top-secret-filename.txt");
    assert_eq!(session.manifest.mime, "text/plain");
    assert_eq!(
        session.read_all(1024).unwrap().as_slice(),
        b"the quick brown fox"
    );
}

#[test]
fn read_range_matches_plaintext_without_decrypting_everything() {
    let dir = tempfile::tempdir().unwrap();
    let (identity, recipient) = make_identity("Bob", "passphrase-1234");
    let input = dir.path().join("range.bin");
    let output = dir.path().join("range.svw");
    let data: Vec<u8> = (0..(MIN_CHUNK_SIZE as usize * 4 + 123))
        .map(|i| (i % 251) as u8)
        .collect();
    fs::write(&input, &data).unwrap();
    seal(&input, &output, &[recipient], MIN_CHUNK_SIZE);
    let mut session = open_with(&identity, "passphrase-1234", &output);
    let cases = [
        (0u64, 0u64),
        (0, 1),
        (1, 10),
        (MIN_CHUNK_SIZE as u64 - 5, 20),
        (MIN_CHUNK_SIZE as u64, MIN_CHUNK_SIZE as u64),
        (data.len() as u64 - 17, 17),
        (data.len() as u64, 0),
    ];
    for (offset, len) in cases {
        let got = session.read_range(offset, len).unwrap();
        assert_eq!(
            got.as_slice(),
            &data[offset as usize..(offset + len) as usize]
        );
    }
    assert!(matches!(
        session.read_range(data.len() as u64, 1),
        Err(Error::InvalidContainer(_))
    ));
    assert!(matches!(session.read_all(10), Err(Error::TooLarge)));
}

fn sealed_fixture() -> (
    tempfile::TempDir,
    IdentityFile,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let dir = tempfile::tempdir().unwrap();
    let (identity, recipient) = make_identity("Bob", "passphrase-1234");
    let input = dir.path().join("doc.bin");
    let output = dir.path().join("doc.svw");
    let data: Vec<u8> = (0..(MIN_CHUNK_SIZE as usize * 3 + 99))
        .map(|i| (i % 253) as u8)
        .collect();
    fs::write(&input, data).unwrap();
    seal(&input, &output, &[recipient], MIN_CHUNK_SIZE);
    let tampered = dir.path().join("tampered.svw");
    (dir, identity, output, tampered)
}

#[test]
fn tampering_is_rejected_everywhere() {
    let (_dir, identity, source, tampered) = sealed_fixture();
    let original = fs::read(&source).unwrap();
    let info = inspect_file(&source).unwrap();
    let header_len = info.header_len;
    let manifest_len = info.manifest_ct_len;
    let body_offset = header_len + 4 + manifest_len;
    let unlocked = unlock_identity(&identity, "passphrase-1234").unwrap();

    // Header magic
    let mut bytes = original.clone();
    bytes[0] ^= 0xff;
    fs::write(&tampered, &bytes).unwrap();
    assert!(matches!(
        ContainerSession::open(&tampered, &unlocked),
        Err(Error::InvalidContainer(_))
    ));

    // Header MAC
    let mut bytes = original.clone();
    bytes[header_len - 1] ^= 0x01;
    fs::write(&tampered, &bytes).unwrap();
    assert!(matches!(
        ContainerSession::open(&tampered, &unlocked),
        Err(Error::Authentication)
    ));

    // Manifest ciphertext
    let mut bytes = original.clone();
    bytes[body_offset - 1] ^= 0x01;
    fs::write(&tampered, &bytes).unwrap();
    assert!(matches!(
        ContainerSession::open(&tampered, &unlocked),
        Err(Error::Authentication)
    ));

    // Body ciphertext: opening only authenticates header + manifest, so the
    // chunk must fail when it is actually read.
    let mut bytes = original.clone();
    bytes[body_offset + 2] ^= 0x02;
    fs::write(&tampered, &bytes).unwrap();
    let mut session = ContainerSession::open(&tampered, &unlocked).unwrap();
    assert!(matches!(session.verify_all(), Err(Error::Authentication)));

    // A body tamper that still opens must fail verify_all.
    let mut bytes = original.clone();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x80;
    fs::write(&tampered, &bytes).unwrap();
    // Last byte is inside the final AEAD tag; manifest length remains consistent.
    // Opening succeeds (only header+manifest are authenticated at open) and verify fails.
    let mut session = ContainerSession::open(&tampered, &unlocked).unwrap();
    assert!(matches!(session.verify_all(), Err(Error::Authentication)));

    // Trailing garbage changes the expected file length.
    let mut bytes = original.clone();
    bytes.extend_from_slice(b"junk");
    fs::write(&tampered, &bytes).unwrap();
    assert!(matches!(
        ContainerSession::open(&tampered, &unlocked),
        Err(Error::InvalidContainer(_))
    ));

    // Truncation
    let mut bytes = original.clone();
    bytes.truncate(bytes.len() - 1);
    fs::write(&tampered, &bytes).unwrap();
    assert!(matches!(
        ContainerSession::open(&tampered, &unlocked),
        Err(Error::InvalidContainer(_))
    ));
}

#[test]
fn file_changed_after_open_is_detected() {
    let (_dir, identity, source, _) = sealed_fixture();
    let unlocked = unlock_identity(&identity, "passphrase-1234").unwrap();
    let mut session = ContainerSession::open(&source, &unlocked).unwrap();
    let len = fs::metadata(&source).unwrap().len();
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&source)
        .unwrap();
    file.seek(SeekFrom::End(-1)).unwrap();
    let mut last = [0u8; 1];
    file.read_exact(&mut last).unwrap();
    // Toggle a bit rather than writing a fixed byte: the original tag byte
    // could already be 0xff, which would leave the container unchanged.
    last[0] ^= 0x01;
    file.seek(SeekFrom::End(-1)).unwrap();
    file.write_all(&last).unwrap();
    drop(file);
    assert_eq!(fs::metadata(&source).unwrap().len(), len);
    assert!(matches!(session.verify_all(), Err(Error::Authentication)));
}

#[test]
fn invalid_options_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let (identity, recipient) = make_identity("Bob", "passphrase-1234");
    let input = dir.path().join("x.bin");
    let output = dir.path().join("x.svw");
    fs::write(&input, b"x").unwrap();
    let mut options = SealOptions::default();
    options.chunk_size = MIN_CHUNK_SIZE - 1;
    assert!(matches!(
        seal_file(
            &input,
            &output,
            &[recipient.clone()],
            &options,
            &mut |_, _| {}
        ),
        Err(Error::InvalidContainer(_))
    ));
    options.chunk_size = MAX_CHUNK_SIZE + 1;
    assert!(matches!(
        seal_file(
            &input,
            &output,
            &[recipient.clone()],
            &options,
            &mut |_, _| {}
        ),
        Err(Error::InvalidContainer(_))
    ));
    options.chunk_size = DEFAULT_CHUNK_SIZE;
    seal_file(&input, &output, &[], &options, &mut |_, _| {}).expect_err("no recipients");
    seal_file(
        &input,
        &output,
        &[recipient.clone()],
        &options,
        &mut |_, _| {},
    )
    .unwrap();
    assert!(matches!(
        seal_file(
            &input,
            &output,
            &[recipient.clone()],
            &options,
            &mut |_, _| {}
        ),
        Err(Error::AlreadyExists)
    ));
    options.overwrite = true;
    seal_file(&input, &output, &[recipient], &options, &mut |_, _| {}).unwrap();
    let mut session = open_with(&identity, "passphrase-1234", &output);
    assert_eq!(session.read_all(10).unwrap().as_slice(), b"x");
}

#[test]
fn duplicate_recipients_are_deduplicated() {
    let dir = tempfile::tempdir().unwrap();
    let (_identity, recipient) = make_identity("Bob", "passphrase-1234");
    let input = dir.path().join("x.bin");
    let output = dir.path().join("x.svw");
    fs::write(&input, b"x").unwrap();
    let options = SealOptions::default();
    let report = seal_file(
        &input,
        &output,
        &[recipient.clone(), recipient],
        &options,
        &mut |_, _| {},
    )
    .unwrap();
    assert_eq!(report.recipient_fingerprints.len(), 1);
    assert_eq!(inspect_file(&output).unwrap().header.slots.len(), 1);
}

#[test]
fn random_helpers_are_distinct() {
    let a = random_bytes::<32>();
    let b = random_bytes::<32>();
    assert_ne!(a, b);
    assert_eq!(AEAD_TAG_LEN, 16);
}
