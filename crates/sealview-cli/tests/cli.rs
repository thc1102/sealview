use std::fs;
use std::process::Command;

fn run(args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sealview"));
    command.args(args);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("run sealview")
}

#[test]
fn a_machine_can_seal_with_only_the_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("A");
    let b = dir.path().join("B");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    let private = b.join("bob.svwkey");
    let public = a.join("bob.svwpub");

    let keygen = run(
        &[
            "keygen",
            "--label",
            "Bob",
            "--out",
            private.to_str().unwrap(),
            "--public-out",
            public.to_str().unwrap(),
            "--passphrase-env",
            "SWV_TEST_PASS",
        ],
        &[("SWV_TEST_PASS", "correct-horse-battery")],
    );
    assert!(
        keygen.status.success(),
        "{}",
        String::from_utf8_lossy(&keygen.stderr)
    );
    assert!(private.is_file());
    assert!(public.is_file());

    // The A side has only the public key. This is the key property of the
    // workflow: sealing must never require the private identity.
    let input = a.join("secret.txt");
    let output = dir.path().join("doc.svw");
    fs::write(&input, "a secret that must not appear at rest").unwrap();
    let seal = run(
        &[
            "seal",
            input.to_str().unwrap(),
            "--recipient",
            public.to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ],
        &[],
    );
    assert!(
        seal.status.success(),
        "{}",
        String::from_utf8_lossy(&seal.stderr)
    );
    let ciphertext = fs::read(&output).unwrap();
    assert!(ciphertext.starts_with(b"SVW1"));
    assert!(!ciphertext
        .windows(b"a secret".len())
        .any(|window| window == b"a secret"));

    let inspect = run(&["inspect", output.to_str().unwrap()], &[]);
    assert!(inspect.status.success());
    let stdout = String::from_utf8_lossy(&inspect.stdout);
    assert!(stdout.contains("密钥槽：1 个"));
    assert!(!stdout.contains("secret.txt"));

    // B side: copy the container and verify it with the private identity.
    let received = b.join("received.svw");
    fs::copy(&output, &received).unwrap();
    let verify = run(
        &[
            "verify",
            received.to_str().unwrap(),
            "--identity",
            private.to_str().unwrap(),
            "--passphrase-env",
            "SWV_TEST_PASS",
        ],
        &[("SWV_TEST_PASS", "correct-horse-battery")],
    );
    assert!(
        verify.status.success(),
        "{}",
        String::from_utf8_lossy(&verify.stderr)
    );
    let stdout = String::from_utf8_lossy(&verify.stdout);
    assert!(stdout.contains("校验通过"));
    assert!(stdout.contains("secret.txt"));
    assert!(!stdout.contains("a secret that must not appear at rest"));

    // Wrong passphrase must fail.
    let wrong = run(
        &[
            "verify",
            received.to_str().unwrap(),
            "--identity",
            private.to_str().unwrap(),
            "--passphrase-env",
            "SWV_TEST_PASS",
        ],
        &[("SWV_TEST_PASS", "wrong-passphrase")],
    );
    assert!(!wrong.status.success());
}
