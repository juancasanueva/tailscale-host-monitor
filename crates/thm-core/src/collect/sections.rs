//! `@@MARKER@@`-delimited sections of the remote script output, plus the
//! `@@TIMEOUT <probe>@@` lines the script emits when a bounded workload probe
//! was cut off.

use std::collections::HashMap;

/// Ordered map of section name to its non-blank lines (insertion order kept,
/// like a JavaScript `Map`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sections {
    order: Vec<String>,
    lines: HashMap<String, Vec<String>>,
    timeouts: Vec<String>,
}

impl Sections {
    /// Set a section; re-setting an existing one keeps its original position.
    pub fn insert(&mut self, name: impl Into<String>, lines: Vec<String>) {
        let name = name.into();
        if !self.lines.contains_key(&name) {
            self.order.push(name.clone());
        }
        self.lines.insert(name, lines);
    }

    /// Lines of a section; empty when absent.
    pub fn get(&self, name: &str) -> &[String] {
        self.lines.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn contains(&self, name: &str) -> bool {
        self.lines.contains_key(name)
    }

    /// Section names in first-seen order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.order.iter().map(String::as_str)
    }

    /// Probes reported by `@@TIMEOUT <probe>@@` lines (`docker`, `podman`,
    /// `kvm`, `qm`, `pct`), first-seen order, without duplicates.
    pub fn timeouts(&self) -> &[String] {
        &self.timeouts
    }

    fn push_timeout(&mut self, probe: &str) {
        if !self.timeouts.iter().any(|seen| seen == probe) {
            self.timeouts.push(probe.to_owned());
        }
    }

    fn push_line(&mut self, name: &str, line: &str) {
        if let Some(lines) = self.lines.get_mut(name) {
            lines.push(line.to_owned());
        }
    }
}

impl<K: Into<String>> FromIterator<(K, Vec<String>)> for Sections {
    fn from_iter<I: IntoIterator<Item = (K, Vec<String>)>>(iter: I) -> Self {
        let mut sections = Sections::default();
        for (name, lines) in iter {
            sections.insert(name, lines);
        }
        sections
    }
}

fn marker_name(line: &str) -> Option<&str> {
    let name = line.trim().strip_prefix("@@")?.strip_suffix("@@")?;
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')).then_some(name)
}

/// `@@TIMEOUT <probe>@@`: the probe name, lowercase letters, digits, `-`, `_`.
fn timeout_probe(line: &str) -> Option<&str> {
    let probe = line.trim().strip_prefix("@@TIMEOUT ")?.strip_suffix("@@")?;
    let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_';
    (!probe.is_empty() && probe.bytes().all(valid)).then_some(probe)
}

/// Split raw script output into sections. Lines are kept untrimmed; blank
/// lines and anything after `@@END@@` are dropped. `@@TIMEOUT <probe>@@`
/// lines go to [`Sections::timeouts`]: they neither open a section nor
/// become a line of the current one.
pub fn split_sections(raw: &str) -> Sections {
    let mut sections = Sections::default();
    let mut current = String::new();
    for line in raw.split('\n') {
        if let Some(probe) = timeout_probe(line) {
            if current != "END" {
                sections.push_timeout(probe);
            }
            continue;
        }
        if let Some(name) = marker_name(line) {
            current = name.to_owned();
            if current != "END" {
                sections.insert(current.clone(), Vec::new());
            }
            continue;
        }
        if !current.is_empty() && current != "END" && !line.trim().is_empty() {
            sections.push_line(&current, line);
        }
    }
    sections
}
