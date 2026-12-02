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
