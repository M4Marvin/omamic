//! Pure short-authentication-string derivation, ported exactly from legacy
//! `omamic_core::session`: a SHA-256 commitment to the phone nonce, then a
//! 6-digit code over both certificates and both nonces, stretched with
//! 65,536 extra SHA-256 rounds so a MITM cannot offline-grind the window.
use crate::types::Fingerprint;
use sha2::{Digest, Sha256};

/// Extra SHA-256 rounds after the initial commitment hash.
pub const SAS_ROUNDS: usize = 65_536;

/// SHA-256 of a certificate's exact DER bytes (legacy `fingerprint`).
pub fn fingerprint(cert: &[u8]) -> Fingerprint {
    Fingerprint(Sha256::digest(cert).into())
}

/// SHA-256 of the domain-separated phone nonce.
pub fn commitment(nonce: &[u8; 32]) -> [u8; 32] {
    Sha256::new()
        .chain_update(b"omamic pairing commitment")
        .chain_update(nonce)
        .finalize()
        .into()
}

/// Constant-time slice equality for secrets (commitments, QR tokens).
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |accumulated, (a, b)| accumulated | (a ^ b))
        == 0
}

/// Checks a revealed nonce against its earlier commitment in constant time.
pub fn commitment_matches(expected: &[u8; 32], nonce: &[u8; 32]) -> bool {
    constant_time_eq(expected, &commitment(nonce))
}

/// The six-digit code both sides show ("123 456"), over the exact DER bytes
/// of both certificates and both nonces, length-prefixed per part.
pub fn verification_code(
    phone: &[u8],
    desktop: &[u8],
    phone_nonce: &[u8; 32],
    desktop_nonce: &[u8; 32],
) -> String {
    let mut hash = Sha256::new().chain_update(b"omamic pairing code");
    for part in [
        phone,
        desktop,
        phone_nonce.as_slice(),
        desktop_nonce.as_slice(),
    ] {
        hash.update((part.len() as u32).to_be_bytes());
        hash.update(part);
    }
    let mut digest = hash.finalize();
    for _ in 0..SAS_ROUNDS {
        digest = Sha256::digest(digest);
    }
    let value = u32::from_be_bytes(digest[..4].try_into().expect("four bytes")) % 1_000_000;
    format!("{:03} {:03}", value / 1000, value % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CertDer;
    use proptest::prelude::*;

    fn cert(bytes: &[u8]) -> CertDer {
        CertDer::new(bytes.to_vec()).expect("test cert")
    }

    #[test]
    fn code_depends_on_every_input() {
        let phone = cert(&[1, 2, 3]);
        let desktop = cert(&[4, 5, 6]);
        let code = verification_code(phone.as_bytes(), desktop.as_bytes(), &[1; 32], &[2; 32]);
        assert_eq!(code.len(), 7);
        assert_eq!(
            code,
            verification_code(phone.as_bytes(), desktop.as_bytes(), &[1; 32], &[2; 32])
        );
        assert_ne!(
            code,
            verification_code(
                cert(&[9]).as_bytes(),
                desktop.as_bytes(),
                &[1; 32],
                &[2; 32]
            )
        );
        assert_ne!(
            code,
            verification_code(phone.as_bytes(), desktop.as_bytes(), &[1; 32], &[3; 32])
        );
        assert_ne!(
            code,
            verification_code(phone.as_bytes(), desktop.as_bytes(), &[2; 32], &[2; 32])
        );
    }

    proptest! {
        #[test]
        fn commitment_check_accepts_only_the_revealed_nonce(
            committed in any::<[u8; 32]>(),
            other in any::<[u8; 32]>()
        ) {
            prop_assert!(commitment_matches(&commitment(&committed), &committed));
            // A different nonce matches only on a SHA-256 collision.
            if other != committed {
                prop_assert!(!commitment_matches(&commitment(&committed), &other));
            }
        }

        #[test]
        fn codes_are_always_six_digits(
            phone in prop::collection::vec(1u8..=9, 1..=16),
            desktop in prop::collection::vec(1u8..=9, 1..=16),
            phone_nonce in any::<[u8; 32]>(),
            desktop_nonce in any::<[u8; 32]>()
        ) {
            let phone_cert = cert(&phone);
            let desktop_cert = cert(&desktop);
            let code = verification_code(
                phone_cert.as_bytes(),
                desktop_cert.as_bytes(),
                &phone_nonce,
                &desktop_nonce,
            );
            prop_assert_eq!(code.len(), 7);
            prop_assert!(code.as_bytes()[3] == b' ');
            prop_assert!(code.bytes().enumerate().all(|(i, b)| i == 3 || b.is_ascii_digit()));
        }
    }
}
