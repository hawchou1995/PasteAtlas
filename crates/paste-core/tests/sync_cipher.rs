#![cfg(feature = "encrypted-sync")]
use paste3000_core::sync_cipher::{open_delta, seal_delta, LocalKey};
use paste3000_core::sync_journal::{Delta, Journal};
const A: &str = "ec6d9196-8cf6-486c-ad23-70e243dcb090";
const B: &str = "392cb696-f32e-443f-b276-86166bf2eff5";
const PASS: &str = "synthetic only passphrase";
fn delta() -> Delta {
    Delta {
        device: A.into(),
        seq: 1,
        items: vec!["合成记录 only".into()],
    }
}
#[test]
fn bind_stream_and_enforce_ciphertext_limits() {
    let data = delta();
    let mut bytes = seal_delta(&data, PASS).unwrap();
    assert!(bytes.starts_with(b"PASTE3000DELTA1"));
    assert!(!bytes.windows(A.len()).any(|w| w == A.as_bytes()));
    assert_eq!(open_delta(&bytes, PASS, A, 1).unwrap(), data);
    assert!(open_delta(&bytes, PASS, B, 1).is_err());
    assert!(open_delta(&bytes, PASS, A, 2).is_err());
    assert!(open_delta(&bytes, "wrong synthetic passphrase", A, 1).is_err());
    *bytes.last_mut().unwrap() ^= 1;
    assert!(open_delta(&bytes, PASS, A, 1).is_err());
    assert!(open_delta(&bytes[..24], PASS, A, 1).is_err());
    bytes.resize(65537, 0);
    assert!(open_delta(&bytes, PASS, A, 1).is_err());
}
#[test]
fn queued_text_stays_private_and_recovers_after_restart_only_in_its_scope() {
    let mut state = Journal::new(A).unwrap();
    state.enqueue(delta().items).unwrap();
    let key = LocalKey::new(PASS).unwrap();
    let first = key.seal("provider-A", &state).unwrap();
    let second = key.seal("provider-A", &state).unwrap();
    assert_ne!(first, second);
    assert!(!first.windows(4).any(|w| w == b"only"));
    let (key2, restored) = LocalKey::open::<Journal>(&first, PASS, "provider-A").unwrap();
    restored.validate().unwrap();
    assert_eq!(restored.pending(), state.pending());
    assert_ne!(first, key2.seal("provider-A", &restored).unwrap());
    assert!(LocalKey::open::<Journal>(&first, PASS, "provider-B").is_err());
    assert!(LocalKey::open::<Journal>(&first, "wrong synthetic passphrase", "provider-A").is_err());
    assert!(open_delta(&first, PASS, A, 1).is_err());
}
#[test]
fn refuse_empty_secret_and_unsupported_text_before_transfer() {
    assert!(LocalKey::new("short").is_err());
    for text in [
        " ",
        "password: synthetic",
        "https://example.invalid/path",
        "123456",
        "验证码",
        "\u{202e}example",
    ] {
        let mut d = delta();
        d.items[0] = text.into();
        assert!(seal_delta(&d, PASS).is_err());
    }
}
