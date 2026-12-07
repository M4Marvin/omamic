/// One line of the verdict. A fix is printed under any non-passing check so
/// the person reading it knows what to do next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub label: &'static str,
    pub verdict: Verdict,
    pub detail: String,
    pub fix: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Warn,
    Fail,
}

impl Check {
    pub fn pass(label: &'static str, detail: impl Into<String>) -> Self {
        Self {
            label,
            verdict: Verdict::Pass,
            detail: detail.into(),
            fix: None,
        }
    }

    pub fn warn(label: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            label,
            verdict: Verdict::Warn,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }

    pub fn fail(label: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            label,
            verdict: Verdict::Fail,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }

    pub fn failed(&self) -> bool {
        matches!(self.verdict, Verdict::Fail)
    }

    /// The worst verdict wins when several firewalls are active at once.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn rank(&self) -> u8 {
        match self.verdict {
            Verdict::Pass => 0,
            Verdict::Warn => 1,
            Verdict::Fail => 2,
        }
    }

    pub fn models() -> Self {
        #[derive(serde::Deserialize)]
        struct ModelSpec {
            label: String,
            file: String,
            sha256: String,
        }
        let label = "noise suppression models";
        let fix = "reinstall omamic from the release page; it bundles the verified models";
        let manifest: std::collections::BTreeMap<String, ModelSpec> =
            serde_json::from_str(include_str!("../../../../packaging/models.json"))
                .expect("packaging/models.json is valid");
        let (mut present, mut missing, mut corrupt) = (Vec::new(), Vec::new(), Vec::new());
        for spec in manifest.values() {
            match crate::audio::voice::model_file(&spec.file) {
                Some(path) => {
                    let verified = std::fs::read(&path)
                        .map(|bytes| sha256_hex(&bytes) == spec.sha256)
                        .unwrap_or(false);
                    if verified {
                        present.push(spec.label.clone());
                    } else {
                        corrupt.push(spec.label.clone());
                    }
                }
                None => missing.push(spec.label.clone()),
            }
        }
        if !corrupt.is_empty() {
            Check::fail(
                label,
                format!(
                    "{} model failed its checksum (corrupt or outdated)",
                    corrupt.join(", ")
                ),
                fix,
            )
        } else if !missing.is_empty() {
            Check::warn(
                label,
                format!(
                    "{} model is not installed; only RNNoise is available",
                    missing.join(", ")
                ),
                fix,
            )
        } else {
            Check::pass(
                label,
                format!("{} installed and verified", present.join(", ")),
            )
        }
    }
    pub fn print(&self) {
        let tag = match self.verdict {
            Verdict::Pass => "[OK]",
            Verdict::Warn => "[WARN]",
            Verdict::Fail => "[FAIL]",
        };
        println!("{tag:<6} {}: {}", self.label, self.detail);
        if let Some(fix) = &self.fix {
            println!("       Fix: {fix}");
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
