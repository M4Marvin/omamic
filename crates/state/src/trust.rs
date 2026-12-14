//! Pure store of trusted phones, ported from legacy `Trust` with the
//! eviction tie-break made deterministic: peers compare by
//! `(last_seen, fingerprint)`, never by insertion order.
use crate::types::{CertDer, Code, DisplayName, Fingerprint, UnixSecs};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// Maximum phones the desktop trusts (legacy bound).
pub const MAX_TRUSTED_PHONES: usize = 16;
/// Recording every connection would rewrite the registry constantly.
pub const TOUCH_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// One trusted phone: its certificate, shown name, and last-seen time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPeer {
    certificate: CertDer,
    name: DisplayName,
    #[serde(default)]
    last_seen: UnixSecs,
}
impl SavedPeer {
    pub fn new(certificate: CertDer, name: DisplayName, last_seen: UnixSecs) -> Self {
        Self {
            certificate,
            name,
            last_seen,
        }
    }
    pub fn certificate(&self) -> &CertDer {
        &self.certificate
    }
    pub fn name(&self) -> &DisplayName {
        &self.name
    }
    pub fn last_seen(&self) -> UnixSecs {
        self.last_seen
    }
    pub fn fingerprint(&self) -> Fingerprint {
        self.certificate.fingerprint()
    }
}

/// The encapsulated set of trusted phones. Construction from persisted data
/// revalidates every invariant: at most 16 phones, no duplicate
/// certificates or fingerprints, and every field already validated by its
/// type's `Deserialize`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustStore {
    phones: Vec<SavedPeer>,
}
impl TrustStore {
    pub fn new() -> Self {
        Self { phones: Vec::new() }
    }
    pub fn from_persisted(phones: Vec<SavedPeer>) -> Result<Self, &'static str> {
        if phones.len() > MAX_TRUSTED_PHONES {
            return Err("too many trusted phones");
        }
        let mut certificates = std::collections::BTreeSet::new();
        let mut fingerprints = std::collections::BTreeSet::new();
        for peer in &phones {
            if !certificates.insert(peer.certificate().as_bytes()) {
                return Err("duplicate phone certificate");
            }
            if !fingerprints.insert(peer.fingerprint()) {
                return Err("duplicate phone fingerprint");
            }
        }
        Ok(Self { phones })
    }
    pub fn phones(&self) -> &[SavedPeer] {
        &self.phones
    }
    pub fn len(&self) -> usize {
        self.phones.len()
    }
    pub fn is_empty(&self) -> bool {
        self.phones.is_empty()
    }
    pub fn contains(&self, cert: &CertDer) -> bool {
        self.phones.iter().any(|known| known.certificate == *cert)
    }
    /// The phone's name and short fingerprint id, for logs and prompts.
    pub fn describe(&self, cert: &CertDer) -> String {
        let fingerprint = cert.fingerprint().to_string();
        let short = &fingerprint[..8];
        match self.phones.iter().find(|peer| peer.certificate == *cert) {
            Some(phone) => format!("\"{}\" ({short})", phone.name),
            None => format!("an unpaired phone ({short})"),
        }
    }
    /// The phone a new pairing would replace. `None` until the store is
    /// full, matching legacy semantics.
    pub fn least_recent(&self) -> Option<&SavedPeer> {
        if self.phones.len() < MAX_TRUSTED_PHONES {
            return None;
        }
        self.phones
            .iter()
            .min_by_key(|phone| (phone.last_seen, phone.fingerprint()))
    }
    /// Adds `cert` as trusted at `now`. `replace` must name the phone the
    /// person agreed to forget when full. Approving a known phone is a
    /// no-op returning an unchanged store, as in legacy.
    pub fn approve(
        &self,
        cert: &CertDer,
        name: &DisplayName,
        now: UnixSecs,
        replace: Option<&CertDer>,
    ) -> Result<Self, Code> {
        if self.contains(cert) {
            return Ok(self.clone());
        }
        let mut next = self.clone();
        if next.phones.len() >= MAX_TRUSTED_PHONES {
            let replace = replace.ok_or(Code::Busy)?;
            let before = next.phones.len();
            next.phones.retain(|phone| phone.certificate != *replace);
            if next.phones.len() == before {
                return Err(Code::Busy);
            }
        }
        next.phones
            .push(SavedPeer::new(cert.clone(), name.clone(), now));
        Ok(next)
    }
    pub fn forget(&self, cert: &CertDer) -> Self {
        let mut next = self.clone();
        next.phones.retain(|phone| phone.certificate != *cert);
        next
    }
    /// Forgets every phone; pure, returning the empty store.
    pub fn forget_all(&self) -> Self {
        Self::new()
    }
    /// Merge-only last_seen update by fingerprint (touch acknowledgements):
    /// never resurrects a peer that is no longer trusted.
    pub fn set_last_seen(&self, fingerprint: &Fingerprint, seen: UnixSecs) -> Option<Self> {
        let index = self
            .phones
            .iter()
            .position(|phone| phone.fingerprint() == *fingerprint)?;
        let mut next = self.clone();
        next.phones[index].last_seen = seen;
        Some(next)
    }
    /// Updates `last_seen` to `now`, returning `None` when the phone is
    /// unknown or was touched within the last day. A backwards clock jump
    /// saturates the subtraction and counts as too recent.
    pub fn touch(&self, cert: &CertDer, now: UnixSecs) -> Option<Self> {
        let index = self
            .phones
            .iter()
            .position(|phone| phone.certificate == *cert)?;
        if now.0.saturating_sub(self.phones[index].last_seen.0) < TOUCH_INTERVAL_SECS {
            return None;
        }
        let mut next = self.clone();
        next.phones[index].last_seen = now;
        Some(next)
    }
}

/// Phones list with streaming length validation: rejects the 17th peer
/// during iteration instead of allocating an unbounded vector first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct BoundedPeers(Vec<SavedPeer>);
impl<'de> Deserialize<'de> for BoundedPeers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListVisitor;
        impl<'de> de::Visitor<'de> for ListVisitor {
            type Value = BoundedPeers;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("at most 16 trusted phones")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<BoundedPeers, A::Error> {
                let mut phones = Vec::new();
                while let Some(peer) = seq.next_element()? {
                    if phones.len() >= MAX_TRUSTED_PHONES {
                        return Err(de::Error::custom("at most 16 trusted phones"));
                    }
                    phones.push(peer);
                }
                Ok(BoundedPeers(phones))
            }
        }
        deserializer.deserialize_seq(ListVisitor)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersistedTrust {
    phones: BoundedPeers,
}
impl Serialize for TrustStore {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PersistedTrust {
            phones: BoundedPeers(self.phones.clone()),
        }
        .serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for TrustStore {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let persisted = PersistedTrust::deserialize(deserializer)?;
        TrustStore::from_persisted(persisted.phones.0).map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn cert(byte: u8) -> CertDer {
        CertDer::new(vec![byte]).unwrap()
    }
    fn name(text: &str) -> DisplayName {
        DisplayName::new(text).unwrap()
    }

    #[test]
    fn approve_touch_forget_match_legacy_semantics() {
        let mut store = TrustStore::new();
        for byte in 1..=MAX_TRUSTED_PHONES as u8 {
            store = store
                .approve(
                    &cert(byte),
                    &name("Phone"),
                    UnixSecs(100 + u64::from(byte)),
                    None,
                )
                .unwrap();
        }
        store = store.touch(&cert(1), UnixSecs(1_000_000)).unwrap();
        assert_eq!(store.least_recent().unwrap().certificate(), &cert(2));
        assert_eq!(
            store.approve(&cert(17), &name("Phone"), UnixSecs(0), None),
            Err(Code::Busy)
        );
        assert_eq!(
            store.approve(&cert(17), &name("Phone"), UnixSecs(0), Some(&cert(99))),
            Err(Code::Busy)
        );
        let next = store
            .approve(&cert(17), &name("Phone"), UnixSecs(0), Some(&cert(2)))
            .unwrap();
        assert!(next.contains(&cert(17)) && !next.contains(&cert(2)));
        assert_eq!(next.len(), MAX_TRUSTED_PHONES);
        assert!(store.touch(&cert(1), UnixSecs(1_000_001)).is_none());
        assert!(!store.forget(&cert(1)).contains(&cert(1)));
        assert!(store.forget_all().is_empty());
        // Re-approving a known cert never changes the store.
        assert_eq!(
            store
                .approve(&cert(1), &name("Other"), UnixSecs(0), None)
                .unwrap(),
            store
        );
    }

    #[test]
    fn eviction_tie_break_is_insertion_order_independent() {
        let build = |order: Vec<u8>| {
            let mut store = TrustStore::new();
            for byte in order {
                store = store
                    .approve(&cert(byte), &name("Phone"), UnixSecs(500), None)
                    .unwrap();
            }
            store
        };
        let forward: Vec<u8> = (1..=16).collect();
        let mut backward = forward.clone();
        backward.reverse();
        let expected = forward
            .iter()
            .map(|&byte| cert(byte).fingerprint())
            .min()
            .unwrap();
        assert_eq!(
            build(forward).least_recent().unwrap().fingerprint(),
            expected
        );
        assert_eq!(
            build(backward).least_recent().unwrap().fingerprint(),
            expected
        );
    }

    #[test]
    fn corrupted_persistence_is_rejected() {
        let peer =
            |byte: u8| serde_json::json!({"certificate": [byte], "name": "Phone", "last_seen": 7});
        let wrap = |phones: serde_json::Value| serde_json::json!({"phones": phones}).to_string();
        let seventeen: Vec<_> = (1..=17).map(peer).collect();
        assert!(serde_json::from_str::<TrustStore>(&wrap(serde_json::json!(seventeen))).is_err());
        let dup: Vec<_> = (0..2).map(|_| peer(1)).collect();
        assert!(serde_json::from_str::<TrustStore>(&wrap(serde_json::json!(dup))).is_err());
        let empty_cert = serde_json::json!([{"certificate": [], "name": "Phone", "last_seen": 0}]);
        assert!(serde_json::from_str::<TrustStore>(&wrap(empty_cert)).is_err());
        let long_name =
            serde_json::json!([{"certificate": [1], "name": "x".repeat(65), "last_seen": 0}]);
        assert!(serde_json::from_str::<TrustStore>(&wrap(long_name)).is_err());
        let control_name =
            serde_json::json!([{"certificate": [1], "name": "bad\nname", "last_seen": 0}]);
        assert!(serde_json::from_str::<TrustStore>(&wrap(control_name)).is_err());
        assert!(serde_json::from_str::<TrustStore>(&wrap(serde_json::json!([peer(1)]))).is_ok());
    }

    #[derive(Clone, Copy, Debug)]
    enum Op {
        Approve(u8, u64),
        Touch(u8, u64),
        Forget(u8),
        ForgetAll,
    }

    use proptest::prelude::*;

    fn op() -> impl Strategy<Value = Op> {
        fn time() -> impl Strategy<Value = u64> {
            prop_oneof![
                Just(0u64),
                Just(1),
                Just(86_399),
                Just(86_400),
                Just(86_401),
                Just(1_000_000),
                Just(u64::MAX),
                any::<u64>()
            ]
        }
        prop_oneof![
            (0u8..6, time()).prop_map(|(byte, now)| Op::Approve(byte, now)),
            (0u8..6, time()).prop_map(|(byte, now)| Op::Touch(byte, now)),
            (0u8..6).prop_map(Op::Forget),
            Just(Op::ForgetAll),
        ]
    }

    fn check_invariants(store: &TrustStore) -> Result<(), TestCaseError> {
        prop_assert!(store.len() <= MAX_TRUSTED_PHONES);
        let fingerprints: BTreeSet<Fingerprint> =
            store.phones().iter().map(SavedPeer::fingerprint).collect();
        prop_assert_eq!(fingerprints.len(), store.len());
        let certificates: BTreeSet<&[u8]> = store
            .phones()
            .iter()
            .map(|peer| peer.certificate().as_bytes())
            .collect();
        prop_assert_eq!(certificates.len(), store.len());
        if store.len() == MAX_TRUSTED_PHONES {
            let expected = store
                .phones()
                .iter()
                .min_by_key(|peer| (peer.last_seen(), peer.fingerprint()))
                .unwrap();
            prop_assert_eq!(store.least_recent().unwrap(), expected);
        } else {
            prop_assert!(store.least_recent().is_none());
        }
        Ok(())
    }

    proptest! {
        #[test]
        fn op_sequences_preserve_trust_invariants(ops in prop::collection::vec(op(), 0..80)) {
            let mut store = TrustStore::new();
            for operation in ops {
                match operation {
                    Op::Approve(byte, now) => {
                        let cert = cert(byte + 1);
                        match store.approve(&cert, &name("Phone"), UnixSecs(now), None) {
                            Ok(next) => store = next,
                            Err(Code::Busy) => {
                                if let Some(victim) = store.least_recent().map(|p| p.certificate().clone()) {
                                    store = store
                                        .approve(&cert, &name("Phone"), UnixSecs(now), Some(&victim))
                                        .expect("approving with the least-recent victim succeeds");
                                }
                            }
                            Err(other) => prop_assert!(false, "unexpected approve error: {other:?}"),
                        }
                    }
                    Op::Touch(byte, now) => {
                        if let Some(next) = store.touch(&cert(byte + 1), UnixSecs(now)) {
                            store = next;
                        }
                    }
                    Op::Forget(byte) => store = store.forget(&cert(byte + 1)),
                    Op::ForgetAll => store = store.forget_all(),
                }
                check_invariants(&store)?;
            }
            let wire = serde_json::to_vec(&store).unwrap();
            prop_assert_eq!(serde_json::from_slice::<TrustStore>(&wire).unwrap(), store);
        }
    }
}
