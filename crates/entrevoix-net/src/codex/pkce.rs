use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::seq::IndexedRandom;
use sha2::{Digest, Sha256};

const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";

pub(super) fn verifier() -> String {
    random_value(64)
}

/// `rand::rng()` is a CSPRNG reseeded from the OS, like Swift's `SystemRandomNumberGenerator`.
pub(super) fn random_value(length: usize) -> String {
    let mut rng = rand::rng();
    (0..length)
        .map(|_| char::from(*ALPHABET.choose(&mut rng).expect("non-empty alphabet")))
        .collect()
}

/// RFC 7636 S256: base64url(SHA-256(verifier)) without padding.
pub(super) fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 7636 Appendix B.
    #[test]
    fn challenge_matches_rfc_7636_test_vector() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn random_values_use_unreserved_characters_and_requested_length() {
        let verifier = verifier();
        assert_eq!(verifier.len(), 64);
        assert_eq!(random_value(43).len(), 43);
        assert!(verifier.bytes().all(|byte| ALPHABET.contains(&byte)));
        assert_ne!(verifier, super::verifier());
    }
}
