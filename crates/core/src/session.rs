use crate::protocol::Fingerprint;

/// SHA-256 of a certificate's DER bytes, formatted as a fingerprint.
pub fn fingerprint(bytes: &[u8]) -> Fingerprint {
    Fingerprint(omamic_state::sas::fingerprint(bytes).0)
}

pub const MAX_PHONES: usize = omamic_state::trust::MAX_TRUSTED_PHONES;
