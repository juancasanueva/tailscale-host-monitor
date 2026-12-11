//! `@@MARKER@@`-delimited sections of the remote script output.

use std::collections::HashMap;

/// Ordered map of section name to its non-blank lines (insertion order kept,
/// like a JavaScript `Map`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sections {
    order: Vec<String>,
    lines: HashMap<String, Vec<String>>,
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

/// Split raw script output into sections. Lines are kept untrimmed; blank
/// lines and anything after `@@END@@` are dropped.
pub fn split_sections(raw: &str) -> Sections {
    let mut sections = Sections::default();
    let mut current = String::new();
    for line in raw.split('\n') {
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
