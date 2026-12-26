//! Authenticated storage for paired text streams. No transport, GUI or global paths.
use crate::{detect::detect_text_sub_kind, secrets::contains_secret, sync_journal::Delta};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::{rngs::OsRng, RngCore};
use serde::{de::DeserializeOwned, Serialize};
use std::sync::OnceLock;
use zeroize::Zeroizing;

const STREAM: &[u8] = b"PASTE3000DELTA1";
const STATE: &[u8] = b"PASTE3000QUEUE1";
pub const MAX_STATE: usize = 4 * 1024 * 1024;
const MAX_WIRE: usize = 64 * 1024;
const SALT: usize = 16;
const NONCE: usize = 24;

#[derive(Debug, PartialEq, Eq)]
pub struct Invalid;
type Result<T> = std::result::Result<T, Invalid>;

/// Shared review policy. The caller must also recheck the row and its source.
pub fn safe_text(value: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    if value.trim().is_empty()
        || value.len() > crate::sync_journal::MAX_ITEM_BYTES
        || contains_secret(value)
    {
        return false;
    }
    !RE.get_or_init(|| regex::Regex::new(
        r"(?i)[\x00-\x08\x0b\x0c\x0e-\x1f\x7f\x{200b}-\x{200f}\x{202a}-\x{202e}\x{2060}-\x{206f}\x{feff}]|\b\d{4,8}\b|\b(?:otp|verification code|one[ -]?time|passcode|password|passwd|secret|token|api[ _-]?key|bearer|cookie|authorization|recovery code|pin)\b|验证码|密码|口令|密钥|凭据|authorization|-----BEGIN|\b(?:sk-|ghp_|github_pat_|AKIA|ASIA|xox[baprs]-)[A-Za-z0-9_-]{8,}|\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+"
    ).expect("fixed safe preview pattern")).is_match(value)
}

fn check(delta: &Delta) -> Result<()> {
    delta.validate().map_err(|_| Invalid)?;
    if delta
        .items
        .iter()
        .any(|t| !safe_text(t) || detect_text_sub_kind(t).is_some())
    {
        return Err(Invalid);
    }
    Ok(())
}

pub fn delta_name(device: &str, seq: u64) -> String {
    format!("p3-{device}-{seq}.p3delta")
}

/// A state key is generated once per local journal. Each cloud batch has an independent salt.
pub struct LocalKey {
    salt: [u8; SALT],
    key: Zeroizing<[u8; 32]>,
}
impl LocalKey {
    pub fn new(password: &str) -> Result<Self> {
        let mut salt = [0; SALT];
        OsRng.try_fill_bytes(&mut salt).map_err(|_| Invalid)?;
        Self::derive(password, salt)
    }
    fn derive(password: &str, salt: [u8; SALT]) -> Result<Self> {
        if !(12..=128).contains(&password.len()) || password.chars().any(char::is_control) {
            return Err(Invalid);
        }
        let mut key = Zeroizing::new([0; 32]);
        let params = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|_| Invalid)?;
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password.as_bytes(), &salt, &mut *key)
            .map_err(|_| Invalid)?;
        Ok(Self { salt, key })
    }
    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.key).into())
    }
    fn encode<T: Serialize>(
        &self,
        tag: &[u8],
        scope: &str,
        value: &T,
        limit: usize,
    ) -> Result<Vec<u8>> {
        let src = Zeroizing::new(serde_json::to_vec(value).map_err(|_| Invalid)?);
        let mut nonce = [0; NONCE];
        OsRng.try_fill_bytes(&mut nonce).map_err(|_| Invalid)?;
        let mut data = [tag, &self.salt, &nonce].concat();
        if scope.is_empty() || data.len() + src.len() + 16 > limit {
            return Err(Invalid);
        }
        let aad = [data.as_slice(), scope.as_bytes()].concat();
        let sealed = self
            .cipher()
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &src,
                    aad: &aad,
                },
            )
            .map_err(|_| Invalid)?;
        data.extend_from_slice(&sealed);
        Ok(data)
    }
    fn decode<T: DeserializeOwned>(
        data: &[u8],
        password: &str,
        tag: &[u8],
        scope: &str,
        limit: usize,
    ) -> Result<(Self, T)> {
        let offset = tag.len() + SALT;
        let end = offset + NONCE;
        if scope.is_empty() || !data.starts_with(tag) || !(end + 16..=limit).contains(&data.len()) {
            return Err(Invalid);
        }
        let key = Self::derive(
            password,
            data[tag.len()..offset].try_into().map_err(|_| Invalid)?,
        )?;
        let aad = [&data[..end], scope.as_bytes()].concat();
        let plaintext = Zeroizing::new(
            key.cipher()
                .decrypt(
                    XNonce::from_slice(&data[offset..end]),
                    Payload {
                        msg: &data[end..],
                        aad: &aad,
                    },
                )
                .map_err(|_| Invalid)?,
        );
        let value = serde_json::from_slice(&plaintext).map_err(|_| Invalid)?;
        Ok((key, value))
    }
    pub fn seal<T: Serialize>(&self, scope: &str, value: &T) -> Result<Vec<u8>> {
        self.encode(STATE, scope, value, MAX_STATE)
    }
    pub fn open<T: DeserializeOwned>(
        data: &[u8],
        password: &str,
        scope: &str,
    ) -> Result<(Self, T)> {
        Self::decode(data, password, STATE, scope, MAX_STATE)
    }
}

pub fn seal_delta(delta: &Delta, password: &str) -> Result<Vec<u8>> {
    check(delta)?;
    LocalKey::new(password)?.encode(
        STREAM,
        &delta_name(&delta.device, delta.seq),
        delta,
        MAX_WIRE,
    )
}

pub fn open_delta(data: &[u8], password: &str, device: &str, seq: u64) -> Result<Delta> {
    let (_, delta) =
        LocalKey::decode::<Delta>(data, password, STREAM, &delta_name(device, seq), MAX_WIRE)?;
    check(&delta)?;
    if delta.device != device || delta.seq != seq {
        return Err(Invalid);
    }
    Ok(delta)
}
