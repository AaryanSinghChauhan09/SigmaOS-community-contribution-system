#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-community-contribution-system: contributor attribution and
//! sign-off auditing for the SigmaOS fleet.
//!
//! Parses git log / patch trailers (`Signed-off-by`, `Co-authored-by`,
//! `Reviewed-by`, `Reported-by`, `Tested-by`), validates sign-off format,
//! and renders contributor statistics — the machinery behind `git
//! shortlog`, `checkpatch.pl` sign-off checks, and CONTRIBUTORS files.

use std::collections::BTreeMap;
use std::fmt;

/// Git trailer keys recognised as contribution attribution.
pub const TRAILER_KEYS: &[&str] = &[
    "Signed-off-by",
    "Co-authored-by",
    "Co-developed-by",
    "Reviewed-by",
    "Reported-by",
    "Tested-by",
    "Acked-by",
    "Helped-by",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trailer {
    pub key: String,
    pub name: String,
    pub email: String,
    /// Raw trailer line without the trailing newline.
    pub raw: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    /// `Name <email>` author identity from git.
    pub author: String,
    pub subject: String,
    pub trailers: Vec<Trailer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub commits: Vec<Commit>,
    /// Commits lacking a `Signed-off-by` trailer.
    pub unsigned: Vec<String>,
    /// All trailers grouped by key.
    pub by_key: BTreeMap<String, Vec<Trailer>>,
    /// Per-name commit counts (author field).
    pub authors: BTreeMap<String, usize>,
}

#[derive(Debug)]
pub enum Error {
    EmptyInput,
    MalformedTrailer { line: String },
    InvalidSignoff { raw: String, reason: &'static str },
    Io(std::io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyInput => write!(f, "input is empty"),
            Self::MalformedTrailer { line } => write!(f, "malformed trailer: {line:?}"),
            Self::InvalidSignoff { raw, reason } => {
                write!(f, "invalid sign-off {raw:?}: {reason}")
            }
            Self::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// Parse `Key: Value` trailer lines out of free text (commit message or
/// patch body). Lines must match a known attribution key or any
/// `Word-word:` trailer shape; the value must be `Name <email>` or a
/// bare token.
pub fn parse_trailer_line(line: &str) -> Result<Option<Trailer>, Error> {
    let line = line.trim_end();
    if line.is_empty() {
        return Ok(None);
    }
    // Trailer keys are `Token:` followed by space; body prose rarely
    // matches because it lacks the colon+space immediately after a token.
    let Some((key, value)) = line.split_once(':') else {
        return Ok(None);
    };
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Ok(None);
    }
    let value = value.trim_start();
    if value.is_empty() {
        return Err(Error::MalformedTrailer {
            line: line.to_string(),
        });
    }
    let (name, email) = parse_person(value).unwrap_or_else(|| (value.to_string(), String::new()));
    Ok(Some(Trailer {
        key: key.to_string(),
        name,
        email,
        raw: line.to_string(),
    }))
}

/// Split `Name <email>` into (name, email); bare values return empty email.
fn parse_person(value: &str) -> Option<(String, String)> {
    let (name, rest) = value.split_once('<')?;
    let email = rest.strip_suffix('>')?.trim();
    if email.is_empty() || !email.contains('@') {
        return None;
    }
    Some((name.trim().to_string(), email.to_string()))
}

/// Extract all trailers from a commit-message body (lines after the
/// subject). Returns trailers in order; non-trailer lines are skipped.
pub fn extract_trailers(body: &str) -> Result<Vec<Trailer>, Error> {
    let mut out = Vec::new();
    for line in body.lines() {
        if let Some(t) = parse_trailer_line(line)? {
            out.push(t);
        }
    }
    Ok(out)
}

/// Validate a `Signed-off-by` style trailer per the DCO: must be
/// `Name <email>` with a plausible email shape.
pub fn validate_signoff(t: &Trailer) -> Result<(), Error> {
    if t.name.is_empty() {
        return Err(Error::InvalidSignoff {
            raw: t.raw.clone(),
            reason: "missing name",
        });
    }
    if t.email.is_empty() {
        return Err(Error::InvalidSignoff {
            raw: t.raw.clone(),
            reason: "missing <email>",
        });
    }
    let (local, domain) = t.email.split_once('@').ok_or(Error::InvalidSignoff {
        raw: t.raw.clone(),
        reason: "email lacks @",
    })?;
    if local.is_empty()
        || domain.is_empty()
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
    {
        return Err(Error::InvalidSignoff {
            raw: t.raw.clone(),
            reason: "malformed email domain",
        });
    }
    Ok(())
}

/// Scan `git log` output in `--format=%H%x00%an%x00%s%x00%b%x00` record
/// style. Each record is hash NUL author NUL subject NUL body NUL.
/// Empty fields must be preserved — do NOT filter them or alignment
/// breaks.
pub fn scan_log(input: &str) -> Result<Report, Error> {
    let mut commits = Vec::new();
    let mut authors = BTreeMap::new();
    let fields: Vec<&str> = input.split('\0').collect();
    let mut i = 0;
    while i + 3 < fields.len() {
        let hash = fields[i].trim();
        let author = fields[i + 1].trim();
        let subject = fields[i + 2].trim();
        let body = fields[i + 3];
        i += 4;
        if hash.is_empty() {
            continue;
        }
        *authors.entry(author.to_string()).or_insert(0) += 1;
        let trailers = extract_trailers(body)?;
        commits.push(Commit {
            hash: hash.to_string(),
            author: author.to_string(),
            subject: subject.to_string(),
            trailers,
        });
    }
    let unsigned = commits
        .iter()
        .filter(|c| !c.trailers.iter().any(|t| t.key == "Signed-off-by"))
        .map(|c| c.hash.clone())
        .collect();
    let mut by_key: BTreeMap<String, Vec<Trailer>> = BTreeMap::new();
    for c in &commits {
        for t in &c.trailers {
            if TRAILER_KEYS.contains(&t.key.as_str()) {
                by_key.entry(t.key.clone()).or_default().push(t.clone());
            }
        }
    }
    Ok(Report {
        commits,
        unsigned,
        by_key,
        authors,
    })
}

/// Render a CONTRIBUTORS-style file: one `Name <email>` per line,
/// sorted by name, deduplicated.
pub fn render_contributors(report: &Report) -> String {
    let mut seen = std::collections::BTreeSet::new();
    let mut lines = Vec::new();
    for trailers in report.by_key.values() {
        for t in trailers {
            if t.name.is_empty() || t.email.is_empty() {
                continue;
            }
            let line = format!("{} <{}>", t.name, t.email);
            if seen.insert(line.clone()) {
                lines.push(line);
            }
        }
    }
    lines.sort();
    let mut out = String::from("# SigmaOS contributors (generated)\n");
    for l in lines {
        out.push_str(&l);
        out.push('\n');
    }
    out
}

/// Percentage of commits carrying a valid Signed-off-by trailer.
pub fn signoff_coverage(report: &Report) -> f64 {
    if report.commits.is_empty() {
        return 0.0;
    }
    let signed = report
        .commits
        .iter()
        .filter(|c| c.trailers.iter().any(|t| t.key == "Signed-off-by"))
        .count();
    signed as f64 / report.commits.len() as f64 * 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_signed_off_by() {
        let t = parse_trailer_line("Signed-off-by: Jane Doe <jane@example.com>")
            .unwrap()
            .unwrap();
        assert_eq!(t.key, "Signed-off-by");
        assert_eq!(t.name, "Jane Doe");
        assert_eq!(t.email, "jane@example.com");
    }

    #[test]
    fn parse_co_authored_by() {
        let t = parse_trailer_line("Co-authored-by: Bob <bob@x.org>")
            .unwrap()
            .unwrap();
        assert_eq!(t.key, "Co-authored-by");
    }

    #[test]
    fn prose_line_is_not_trailer() {
        assert!(parse_trailer_line("this is just a sentence: with colon")
            .unwrap()
            .is_none());
        // lowercase key is still a valid trailer shape though — keys are
        // case-sensitive in git trailers, accept as-is.
        assert!(parse_trailer_line("no colon here").unwrap().is_none());
    }

    #[test]
    fn malformed_empty_value_errors() {
        assert!(parse_trailer_line("Signed-off-by:").is_err());
    }

    #[test]
    fn validate_good_signoff() {
        let t = Trailer {
            key: "Signed-off-by".into(),
            name: "A U Thor".into(),
            email: "a@b.co".into(),
            raw: "Signed-off-by: A U Thor <a@b.co>".into(),
        };
        assert!(validate_signoff(&t).is_ok());
    }

    #[test]
    fn validate_rejects_bad_domain() {
        let t = Trailer {
            key: "Signed-off-by".into(),
            name: "A".into(),
            email: "a@localhost".into(),
            raw: String::new(),
        };
        assert!(validate_signoff(&t).is_err());
    }

    #[test]
    fn scan_log_report() {
        let log = "abc123\0Alice <a@x.io>\0subject one\0body\nSigned-off-by: A <a@b.co>\nReviewed-by: B <b@c.org>\n\0def456\0Bob <b@x.io>\0subject two\0no trailers\n\0";
        let r = scan_log(log).unwrap();
        assert_eq!(r.commits.len(), 2);
        assert_eq!(r.unsigned, vec!["def456"]);
        assert_eq!(r.by_key.get("Signed-off-by").unwrap().len(), 1);
        assert!((signoff_coverage(&r) - 50.0).abs() < 0.01);
    }

    #[test]
    fn contributors_render_sorted_unique() {
        let log = "h1\0Zed <z@x.io>\0s\0Signed-off-by: Zed <z@x.io>\n\0h2\0Amy <a@x.io>\0s\0Signed-off-by: Amy <a@x.io>\nSigned-off-by: Zed <z@x.io>\n\0";
        let r = scan_log(log).unwrap();
        let out = render_contributors(&r);
        let amy = out.find("Amy").unwrap();
        let zed = out.find("Zed").unwrap();
        assert!(amy < zed);
        assert_eq!(out.matches("Zed <z@x.io>").count(), 1);
    }
}
