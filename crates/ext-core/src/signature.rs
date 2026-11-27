//! Ed25519 signatures over the exact bytes of the catalogue index.
//!
//! Invariants: the signature file is 64 bytes written as hex (surrounding whitespace allowed); a
//! signature is checked with `verify_strict` against pinned public keys only; nothing is parsed from
//! the index before its signature passes.

use crate::catalogue::{CatalogueError, Index, TRUSTED_KEYS};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use std::fmt;

/// A pinned ed25519 public key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicKey([u8; 32]);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureError {
    BadKey,
    BadSignature,
    Mismatch,
}

impl fmt::Display for SignatureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SignatureError::BadKey => "the public key is not 32 bytes of hex",
            SignatureError::BadSignature => "the signature is not 64 bytes of hex",
            SignatureError::Mismatch => "the catalogue signature does not match a trusted key",
        })
    }
}

impl std::error::Error for SignatureError {}

impl PublicKey {
    pub fn from_hex(text: &str) -> Result<Self, SignatureError> {
        let bytes = decode::<32>(text).ok_or(SignatureError::BadKey)?;
        VerifyingKey::from_bytes(&bytes).map_err(|_| SignatureError::BadKey)?;
        Ok(Self(bytes))
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }
}

/// The compiled-in catalogue keys.
pub fn trusted_keys() -> Vec<PublicKey> {
    TRUSTED_KEYS.iter().filter_map(|k| PublicKey::from_hex(k).ok()).collect()
}

/// Checks `signature` (hex text) over `bytes` against any of `keys`.
pub fn verify(bytes: &[u8], signature: &[u8], keys: &[PublicKey]) -> Result<(), SignatureError> {
    let text = std::str::from_utf8(signature).map_err(|_| SignatureError::BadSignature)?;
    let sig = Signature::from_bytes(&decode::<64>(text).ok_or(SignatureError::BadSignature)?);
    let trusted = keys.iter().filter_map(|k| VerifyingKey::from_bytes(&k.0).ok()).any(|k| k.verify_strict(bytes, &sig).is_ok());
    if trusted { Ok(()) } else { Err(SignatureError::Mismatch) }
}

/// A secret signing key, for the maintainer CLI and tests.
pub struct SecretKey(SigningKey);

impl SecretKey {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&seed))
    }

    /// Reads a 32-byte seed written as hex.
    pub fn from_hex(text: &str) -> Result<Self, SignatureError> {
        decode::<32>(text).map(Self::from_seed).ok_or(SignatureError::BadKey)
    }

    pub fn public(&self) -> PublicKey {
        PublicKey(self.0.verifying_key().to_bytes())
    }

    /// The signature file contents for `bytes`: 128 hex characters.
    pub fn sign(&self, bytes: &[u8]) -> String {
        hex::encode(self.0.sign(bytes).to_bytes())
    }
}

/// Why a signed index was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignedIndexError {
    Signature(SignatureError),
    Index(CatalogueError),
}

impl fmt::Display for SignedIndexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SignedIndexError::Signature(e) => e.fmt(f),
            SignedIndexError::Index(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for SignedIndexError {}

/// Verifies the signature first, then parses with expiry and serial checks.
pub fn open_index(bytes: &[u8], signature: &[u8], keys: &[PublicKey], now: u64, accepted_serial: u64) -> Result<Index, SignedIndexError> {
    verify(bytes, signature, keys).map_err(SignedIndexError::Signature)?;
    Index::parse(bytes, now, accepted_serial).map_err(SignedIndexError::Index)
}

fn decode<const N: usize>(text: &str) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    hex::decode_to_slice(text.trim(), &mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_verifies_only_for_the_same_bytes_and_key() {
        let key = SecretKey::from_seed([7; 32]);
        let other = SecretKey::from_seed([8; 32]);
        let sig = key.sign(b"index bytes");
        assert_eq!(sig.len(), 128);
        assert_eq!(verify(b"index bytes", sig.as_bytes(), &[key.public()]), Ok(()));
        assert_eq!(verify(b"index bytes", format!("{sig}\n").as_bytes(), &[other.public(), key.public()]), Ok(()));
        assert_eq!(verify(b"index bytez", sig.as_bytes(), &[key.public()]), Err(SignatureError::Mismatch));
        assert_eq!(verify(b"index bytes", sig.as_bytes(), &[other.public()]), Err(SignatureError::Mismatch));
        assert_eq!(verify(b"index bytes", sig.as_bytes(), &[]), Err(SignatureError::Mismatch));
        assert_eq!(verify(b"index bytes", &sig.as_bytes()[2..], &[key.public()]), Err(SignatureError::BadSignature));
    }

    #[test]
    fn the_published_catalogue_verifies_with_the_pinned_key_and_a_flipped_byte_does_not() {
        let index = include_bytes!("../tests/fixtures/index.json");
        let sig = include_bytes!("../tests/fixtures/index.json.sig");
        assert_eq!(trusted_keys().len(), TRUSTED_KEYS.len());
        assert_eq!(verify(index, sig, &trusted_keys()), Ok(()));
        let mut tampered = index.to_vec();
        tampered[10] ^= 1;
        assert_eq!(verify(&tampered, sig, &trusted_keys()), Err(SignatureError::Mismatch));
        let parsed = open_index(index, sig, &trusted_keys(), 1_794_600_000, 0).unwrap();
        assert_eq!(parsed.serial, 2);
        assert_eq!(
            open_index(index, sig, &trusted_keys(), 1_794_600_000, 3),
            Err(SignedIndexError::Index(CatalogueError::Rollback { serial: 2, accepted: 3 }))
        );
        assert_eq!(open_index(index, sig, &trusted_keys(), 1_797_135_950, 0), Err(SignedIndexError::Index(CatalogueError::Expired)));
    }

    #[test]
    fn keys_round_trip_through_hex() {
        let public = SecretKey::from_seed([9; 32]).public();
        assert_eq!(PublicKey::from_hex(&public.to_hex()), Ok(public));
        assert_eq!(PublicKey::from_hex("abcd"), Err(SignatureError::BadKey));
        assert!(SecretKey::from_hex(&"0a".repeat(32)).is_ok());
    }
}
