//! Pure registry of the phone's own identity and its pinned desktops.
//! A saved desktop persists only its `verified_endpoint`: an endpoint that
//! was recorded after an exact-DER-pinned handshake succeeded. Discovery
//! candidates are never persisted here.
use crate::types::{CertDer, DisplayName, Fingerprint};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::net::SocketAddr;

/// Maximum pinned desktops (legacy phone registry bound).
pub const MAX_SAVED_DESKTOPS: usize = 16;
/// Private keys are DER blobs like certificates; the same size bound applies.
pub const MAX_PRIVATE_KEY: usize = crate::types::MAX_CERT_DER;

/// A persisted endpoint must name a reachable unicast address with a port:
/// not unspecified (`0.0.0.0`, `::`), not multicast, not broadcast, port != 0.
pub(crate) fn reachable_endpoint(endpoint: SocketAddr) -> bool {
    use std::net::IpAddr;
    if endpoint.port() == 0 {
        return false;
    }
    match endpoint.ip() {
        IpAddr::V4(ip) => !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast(),
        IpAddr::V6(ip) => !ip.is_unspecified() && !ip.is_multicast(),
    }
}

/// A pinned desktop: name, certificate (the pin), and the endpoint that was
/// verified against that exact certificate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedDesktop {
    name: DisplayName,
    certificate: CertDer,
    verified_endpoint: SocketAddr,
}
impl SavedDesktop {
    pub fn new(
        name: DisplayName,
        certificate: CertDer,
        verified_endpoint: SocketAddr,
    ) -> Option<Self> {
        if !reachable_endpoint(verified_endpoint) {
            return None;
        }
        Some(Self {
            name,
            certificate,
            verified_endpoint,
        })
    }
    pub fn name(&self) -> &DisplayName {
        &self.name
    }
    pub fn certificate(&self) -> &CertDer {
        &self.certificate
    }
    pub fn verified_endpoint(&self) -> SocketAddr {
        self.verified_endpoint
    }
    pub fn fingerprint(&self) -> Fingerprint {
        self.certificate.fingerprint()
    }
}
impl<'de> Deserialize<'de> for SavedDesktop {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            name: DisplayName,
            certificate: CertDer,
            verified_endpoint: SocketAddr,
        }
        let raw = Raw::deserialize(deserializer)?;
        SavedDesktop::new(raw.name, raw.certificate, raw.verified_endpoint)
            .ok_or_else(|| de::Error::custom("unreachable verified endpoint"))
    }
}

/// Saved-desktops list with streaming length validation during load.
#[derive(Clone, Debug, PartialEq, Eq)]
struct BoundedSaved(Vec<SavedDesktop>);
impl Serialize for BoundedSaved {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for BoundedSaved {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListVisitor;
        impl<'de> de::Visitor<'de> for ListVisitor {
            type Value = BoundedSaved;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("at most 16 saved desktops")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<BoundedSaved, A::Error> {
                let mut saved = Vec::new();
                while let Some(desktop) = seq.next_element()? {
                    if saved.len() >= MAX_SAVED_DESKTOPS {
                        return Err(de::Error::custom("at most 16 saved desktops"));
                    }
                    saved.push(desktop);
                }
                Ok(BoundedSaved(saved))
            }
        }
        deserializer.deserialize_seq(ListVisitor)
    }
}

fn valid_private_key(key: &[u8]) -> bool {
    !key.is_empty() && key.len() <= MAX_PRIVATE_KEY
}

/// The phone's identity plus pinned desktops. Invariant, enforced by every
/// constructor and by deserialization: `selected`, when set, names an entry
/// in `saved`; fingerprints are unique; the key is non-empty and bounded.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PhoneRegistry {
    certificate: CertDer,
    private_key: Vec<u8>,
    saved: Vec<SavedDesktop>,
    selected: Option<Fingerprint>,
}
impl std::fmt::Debug for PhoneRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PhoneRegistry")
            .field("certificate", &self.certificate)
            .field(
                "private_key",
                &format_args!("<{} bytes>", self.private_key.len()),
            )
            .field("saved", &self.saved)
            .field("selected", &self.selected)
            .finish()
    }
}

impl PhoneRegistry {
    pub fn new(certificate: CertDer, private_key: Vec<u8>) -> Option<Self> {
        if !valid_private_key(&private_key) {
            return None;
        }
        Some(Self {
            certificate,
            private_key,
            saved: Vec::new(),
            selected: None,
        })
    }
    fn from_parts(
        certificate: CertDer,
        private_key: Vec<u8>,
        saved: Vec<SavedDesktop>,
        selected: Option<Fingerprint>,
    ) -> Result<Self, &'static str> {
        if !valid_private_key(&private_key) {
            return Err("invalid private key");
        }
        if saved.len() > MAX_SAVED_DESKTOPS {
            return Err("too many saved desktops");
        }
        let mut fingerprints = std::collections::BTreeSet::new();
        for desktop in &saved {
            if !fingerprints.insert(desktop.fingerprint()) {
                return Err("duplicate desktop fingerprint");
            }
        }
        if let Some(selected) = &selected
            && !fingerprints.contains(selected)
        {
            return Err("selected desktop is not saved");
        }
        Ok(Self {
            certificate,
            private_key,
            saved,
            selected,
        })
    }
    /// Migrates a legacy v2 phone registry (`registry_version`,
    /// `certificate`, `private_key`, `desktop`, `endpoint`,
    /// `known_desktops`): names are sanitized, entries with invalid
    /// certificates or unreachable endpoints are dropped, duplicates
    /// collapse by fingerprint (last wins, as re-pinning), the list is
    /// capped at 16, and a `selected` pointing at a dropped entry clears.
    pub fn from_v2_json(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        #[derive(Deserialize)]
        struct V2Registry {
            certificate: Vec<u8>,
            private_key: Vec<u8>,
            #[serde(default)]
            desktop: Vec<u8>,
            #[serde(default)]
            known_desktops: Vec<V2Computer>,
        }
        #[derive(Deserialize)]
        struct V2Computer {
            name: String,
            certificate: Vec<u8>,
            endpoint: SocketAddr,
        }
        fn invalid(message: &'static str) -> serde_json::Error {
            <serde_json::Error as de::Error>::custom(message)
        }
        let v2: V2Registry = serde_json::from_slice(bytes)?;
        let certificate =
            CertDer::new(v2.certificate).ok_or_else(|| invalid("invalid phone certificate"))?;
        if !valid_private_key(&v2.private_key) {
            return Err(invalid("invalid private key"));
        }
        let mut saved: Vec<SavedDesktop> = Vec::new();
        for computer in v2.known_desktops {
            let Some(cert) = CertDer::new(computer.certificate) else {
                continue;
            };
            if !reachable_endpoint(computer.endpoint) {
                continue;
            }
            let name = crate::types::sanitize_display_name(&computer.name)
                .unwrap_or_else(DisplayName::phone_fallback);
            let Some(desktop) = SavedDesktop::new(name, cert, computer.endpoint) else {
                continue;
            };
            saved.retain(|known| known.fingerprint() != desktop.fingerprint());
            saved.push(desktop);
        }
        saved.truncate(MAX_SAVED_DESKTOPS);
        let selected = if v2.desktop.is_empty() {
            None
        } else {
            CertDer::new(v2.desktop)
                .map(|desktop| desktop.fingerprint())
                .filter(|fingerprint| {
                    saved
                        .iter()
                        .any(|known| known.fingerprint() == *fingerprint)
                })
        };
        Self::from_parts(certificate, v2.private_key, saved, selected).map_err(invalid)
    }
    pub fn certificate(&self) -> &CertDer {
        &self.certificate
    }
    pub fn private_key(&self) -> &[u8] {
        &self.private_key
    }
    pub fn saved(&self) -> &[SavedDesktop] {
        &self.saved
    }
    pub fn selected(&self) -> Option<Fingerprint> {
        self.selected
    }
    pub fn selected_desktop(&self) -> Option<&SavedDesktop> {
        let selected = self.selected?;
        self.saved
            .iter()
            .find(|desktop| desktop.fingerprint() == selected)
    }
    /// Pins (or re-pins) a desktop and selects it.
    pub fn remember(&mut self, desktop: SavedDesktop) -> Result<Fingerprint, &'static str> {
        let fingerprint = desktop.fingerprint();
        self.saved
            .retain(|known| known.fingerprint() != fingerprint);
        if self.saved.len() >= MAX_SAVED_DESKTOPS {
            return Err("saved desktop list is full");
        }
        self.saved.push(desktop);
        self.selected = Some(fingerprint);
        Ok(fingerprint)
    }
    pub fn select(&mut self, fingerprint: &Fingerprint) -> Result<(), &'static str> {
        if self
            .saved
            .iter()
            .any(|desktop| desktop.fingerprint() == *fingerprint)
        {
            self.selected = Some(*fingerprint);
            Ok(())
        } else {
            Err("saved desktop unavailable")
        }
    }
    /// Removes a desktop; forgetting the selected one selects none.
    /// Returns whether anything was removed.
    pub fn forget(&mut self, fingerprint: &Fingerprint) -> bool {
        let before = self.saved.len();
        self.saved
            .retain(|desktop| desktop.fingerprint() != *fingerprint);
        if self.selected == Some(*fingerprint) {
            self.selected = None;
        }
        self.saved.len() != before
    }
    /// The only way a persisted endpoint changes: after a handshake pinned
    /// to the exact certificate succeeded. Returns whether it changed.
    pub fn record_verified_endpoint(
        &mut self,
        fingerprint: &Fingerprint,
        endpoint: SocketAddr,
    ) -> Result<bool, &'static str> {
        if !reachable_endpoint(endpoint) {
            return Err("unreachable endpoint");
        }
        for desktop in &mut self.saved {
            if desktop.fingerprint() == *fingerprint {
                if desktop.verified_endpoint == endpoint {
                    return Ok(false);
                }
                desktop.verified_endpoint = endpoint;
                return Ok(true);
            }
        }
        Err("saved desktop unavailable")
    }
}
impl<'de> Deserialize<'de> for PhoneRegistry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Raw {
            certificate: CertDer,
            private_key: Vec<u8>,
            saved: BoundedSaved,
            #[serde(default)]
            selected: Option<Fingerprint>,
        }
        let raw = Raw::deserialize(deserializer)?;
        PhoneRegistry::from_parts(raw.certificate, raw.private_key, raw.saved.0, raw.selected)
            .map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn cert(byte: u8) -> CertDer {
        CertDer::new(vec![byte]).unwrap()
    }
    fn addr(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }
    fn desktop(byte: u8, endpoint: &str) -> SavedDesktop {
        SavedDesktop::new(
            DisplayName::new("Studio").unwrap(),
            cert(byte),
            addr(endpoint),
        )
        .unwrap()
    }
    fn registry() -> PhoneRegistry {
        PhoneRegistry::new(cert(200), vec![9, 9]).unwrap()
    }
    fn check(registry: &PhoneRegistry) -> Result<(), Box<dyn std::error::Error>> {
        assert!(registry.saved().len() <= MAX_SAVED_DESKTOPS);
        let fingerprints: BTreeSet<Fingerprint> = registry
            .saved()
            .iter()
            .map(SavedDesktop::fingerprint)
            .collect();
        assert_eq!(fingerprints.len(), registry.saved().len());
        if let Some(selected) = registry.selected() {
            assert!(fingerprints.contains(&selected));
            assert_eq!(
                registry.selected_desktop().map(SavedDesktop::fingerprint),
                Some(selected)
            );
        } else {
            assert!(registry.selected_desktop().is_none());
        }
        Ok(())
    }

    #[test]
    fn remember_select_forget_and_verified_endpoint_flow() {
        let mut registry = registry();
        let one = registry.remember(desktop(1, "192.0.2.1:47165")).unwrap();
        let two = registry.remember(desktop(2, "192.0.2.2:47165")).unwrap();
        assert_eq!(registry.selected(), Some(two));
        registry.select(&one).unwrap();
        assert_eq!(
            registry.selected_desktop().unwrap().verified_endpoint(),
            addr("192.0.2.1:47165")
        );
        assert!(
            registry
                .record_verified_endpoint(&one, addr("192.0.2.9:47165"))
                .unwrap()
        );
        assert!(
            !registry
                .record_verified_endpoint(&one, addr("192.0.2.9:47165"))
                .unwrap()
        );
        assert_eq!(
            registry.selected_desktop().unwrap().verified_endpoint(),
            addr("192.0.2.9:47165")
        );
        // Re-pinning replaces, never duplicates.
        registry.remember(desktop(1, "192.0.2.3:47165")).unwrap();
        assert_eq!(registry.saved().len(), 2);
        assert!(registry.forget(&one));
        assert_eq!(registry.selected(), None);
        assert!(!registry.forget(&one));
        check(&registry).unwrap();
    }

    #[test]
    fn unreachable_endpoints_are_rejected_everywhere() {
        for endpoint in [
            "0.0.0.0:47165",
            "[::]:47165",
            "192.0.2.1:0",
            "224.0.0.1:47165",
            "255.255.255.255:47165",
        ] {
            assert!(
                SavedDesktop::new(DisplayName::new("PC").unwrap(), cert(1), addr(endpoint))
                    .is_none(),
                "{endpoint}"
            );
        }
        let mut registry = registry();
        let fingerprint = registry.remember(desktop(1, "192.0.2.1:47165")).unwrap();
        for endpoint in ["0.0.0.0:47165", "[::]:47165", "192.0.2.1:0"] {
            assert!(
                registry
                    .record_verified_endpoint(&fingerprint, addr(endpoint))
                    .is_err()
            );
        }
        assert!(PhoneRegistry::new(cert(1), Vec::new()).is_none());
        assert!(PhoneRegistry::new(cert(1), vec![0u8; MAX_PRIVATE_KEY + 1]).is_none());
    }

    #[test]
    fn corrupted_persistence_is_rejected() {
        let saved = |byte: u8, endpoint: &str| {
            serde_json::json!({
                "name": "Studio",
                "certificate": [byte],
                "verified_endpoint": endpoint,
            })
        };
        let wrap =
            |saved: serde_json::Value, selected: serde_json::Value, key: serde_json::Value| {
                serde_json::json!({
                    "certificate": [200],
                    "private_key": key,
                    "saved": saved,
                    "selected": selected,
                })
                .to_string()
            };
        let fp = |byte: u8| serde_json::to_value(cert(byte).fingerprint()).unwrap();
        // Dangling selected.
        let dangling = wrap(
            serde_json::json!([saved(1, "192.0.2.1:47165")]),
            fp(9),
            serde_json::json!([9]),
        );
        assert!(serde_json::from_str::<PhoneRegistry>(&dangling).is_err());
        // Duplicate fingerprints.
        let dup = wrap(
            serde_json::json!([saved(1, "192.0.2.1:47165"), saved(1, "192.0.2.2:47165")]),
            serde_json::Value::Null,
            serde_json::json!([9]),
        );
        assert!(serde_json::from_str::<PhoneRegistry>(&dup).is_err());
        // Empty key / unreachable persisted endpoint / too many saved.
        assert!(
            serde_json::from_str::<PhoneRegistry>(&wrap(
                serde_json::json!([]),
                serde_json::Value::Null,
                serde_json::json!([])
            ))
            .is_err()
        );
        let unreachable = wrap(
            serde_json::json!([saved(1, "0.0.0.0:47165")]),
            serde_json::Value::Null,
            serde_json::json!([9]),
        );
        assert!(serde_json::from_str::<PhoneRegistry>(&unreachable).is_err());
        let many: Vec<_> = (1..=17u8).map(|b| saved(b, "192.0.2.1:47165")).collect();
        assert!(
            serde_json::from_str::<PhoneRegistry>(&wrap(
                serde_json::json!(many),
                serde_json::Value::Null,
                serde_json::json!([9])
            ))
            .is_err()
        );
        // The well-formed shape loads.
        let good = wrap(
            serde_json::json!([saved(1, "192.0.2.1:47165")]),
            fp(1),
            serde_json::json!([9]),
        );
        assert!(serde_json::from_str::<PhoneRegistry>(&good).is_ok());
    }

    #[derive(Clone, Copy, Debug)]
    enum Op {
        Remember(u8, u8),
        Select(u8),
        Forget(u8),
        Record(u8, u8),
    }

    use proptest::prelude::*;

    fn endpoint_of(index: u8) -> SocketAddr {
        match index {
            0 => addr("192.0.2.1:47165"),
            1 => addr("192.0.2.2:47165"),
            2 => addr("10.0.0.5:9999"),
            3 => addr("0.0.0.0:47165"),
            _ => addr("[::]:0"),
        }
    }

    proptest! {
        #[test]
        fn op_sequences_preserve_registry_invariants(
            ops in prop::collection::vec(
                prop_oneof![
                    (0u8..6, 0u8..5).prop_map(|(cert, ep)| Op::Remember(cert, ep)),
                    (0u8..6).prop_map(Op::Select),
                    (0u8..6).prop_map(Op::Forget),
                    (0u8..6, 0u8..5).prop_map(|(cert, ep)| Op::Record(cert, ep)),
                ],
                0..64,
            )
        ) {
            let mut registry = registry();
            for operation in ops {
                match operation {
                    Op::Remember(byte, ep) => {
                        if let Some(desktop) = SavedDesktop::new(
                            DisplayName::new("Studio").unwrap(),
                            cert(byte + 1),
                            endpoint_of(ep),
                        ) {
                            let _ = registry.remember(desktop);
                        }
                    }
                    Op::Select(byte) => {
                        let _ = registry.select(&cert(byte + 1).fingerprint());
                    }
                    Op::Forget(byte) => {
                        registry.forget(&cert(byte + 1).fingerprint());
                    }
                    Op::Record(byte, ep) => {
                        let _ = registry.record_verified_endpoint(
                            &cert(byte + 1).fingerprint(),
                            endpoint_of(ep),
                        );
                    }
                }
                prop_assert!(check(&registry).is_ok());
            }
            let wire = serde_json::to_vec(&registry).unwrap();
            prop_assert_eq!(serde_json::from_slice::<PhoneRegistry>(&wire).unwrap(), registry);
        }
    }

    #[test]
    fn v2_registry_migration_drops_unreachable_and_unselects() {
        let payload = serde_json::json!({
            "registry_version": 1,
            "certificate": [200],
            "private_key": [9],
            "desktop": [4],
            "endpoint": "0.0.0.0:47165",
            "known_desktops": [
                {
                    "name": "Stale PC",
                    "certificate": [4],
                    "verified_endpoint": null,
                    "endpoint": "0.0.0.0:0",
                },
                {
                    "name": "Good PC",
                    "certificate": [5],
                    "endpoint": "192.0.2.1:47165",
                },
                {
                    "name": "",
                    "certificate": [6],
                    "endpoint": "192.0.2.2:47165",
                },
            ],
        })
        .to_string();
        let registry = PhoneRegistry::from_v2_json(payload.as_bytes()).unwrap();
        let fingerprints: Vec<_> = registry
            .saved()
            .iter()
            .map(SavedDesktop::fingerprint)
            .collect();
        assert_eq!(
            fingerprints,
            vec![cert(5).fingerprint(), cert(6).fingerprint()],
            "unreachable selected entry dropped, reachable ones kept"
        );
        assert_eq!(
            registry.selected(),
            None,
            "selected pointed at the dropped entry"
        );
        assert_eq!(
            registry.saved()[1].name().as_str(),
            "Phone",
            "empty sanitized name falls back"
        );

        // When the selected desktop survives, it stays selected.
        let payload = payload.replace("\"desktop\":[4]", "\"desktop\":[5]");
        let registry = PhoneRegistry::from_v2_json(payload.as_bytes()).unwrap();
        assert_eq!(registry.selected(), Some(cert(5).fingerprint()));
    }
}
