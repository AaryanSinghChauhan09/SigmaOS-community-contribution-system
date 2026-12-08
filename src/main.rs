#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-contrib — contributor attribution and sign-off auditor.
//!
//! Usage:
//!   sigmaos-contrib scan <repo-dir> [--limit N]
//!   sigmaos-contrib check <repo-dir>
//!   sigmaos-contrib contributors <repo-dir> [-o FILE]
//!   sigmaos-contrib stats <repo-dir>
//!
//! Reads `git log` trailers (Signed-off-by, Co-authored-by, Reviewed-by,
//! ...), reports unsigned commits, and renders contributor lists.

use community_contribution_system as lib;
use std::path::Path;
use std::process::Command;

fn usage() -> ! {
    eprintln!("usage: sigmaos-contrib <scan|check|contributors|stats> <repo-dir> [opts]");
    std::process::exit(2);
}

/// Run `git -C <dir> log` with NUL-separated fields and return stdout.
fn git_log(dir: &Path, limit: usize) -> Result<String, String> {
    let out = Command::new("git")
        .args(["-C"])
        .arg(dir)
        .args([
            "log",
            &format!("--max-count={limit}"),
            "--format=%H%x00%an <%ae>%x00%s%x00%b%x00",
        ])
        .output()
        .map_err(|e| format!("git log failed to spawn: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git log failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("git log output not utf-8: {e}"))
}

/// `git log` in the 4-field NUL layout scan_log consumes.
fn scan_repo(dir: &Path, limit: usize) -> Result<lib::Report, String> {
    let raw = git_log(dir, limit)?;
    lib::scan_log(&raw).map_err(|e| e.to_string())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        usage();
    }
    let cmd = args[1].as_str();
    let dir = Path::new(&args[2]);
    let mut limit = 200usize;
    let mut out_file: Option<String> = None;
    let mut i = 3;
    while i < args.len() {
        match args[i].as_str() {
            "--limit" if i + 1 < args.len() => {
                limit = args[i + 1].parse().unwrap_or(200);
                i += 2;
            }
            "-o" | "--output" if i + 1 < args.len() => {
                out_file = Some(args[i + 1].clone());
                i += 2;
            }
            other => {
                eprintln!("unknown option: {other}");
                usage();
            }
        }
    }

    let report = match scan_repo(dir, limit) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };

    match cmd {
        "scan" => {
            println!("commits scanned: {}", report.commits.len());
            println!("sign-off coverage: {:.1}%", lib::signoff_coverage(&report));
            println!("unsigned commits: {}", report.unsigned.len());
            for (key, trailers) in &report.by_key {
                println!("{key}: {}", trailers.len());
            }
        }
        "check" => {
            let mut bad = 0;
            for c in &report.commits {
                for t in &c.trailers {
                    if t.key == "Signed-off-by" {
                        if let Err(e) = lib::validate_signoff(t) {
                            eprintln!("{}: {e}", &c.hash[..c.hash.len().min(12)]);
                            bad += 1;
                        }
                    }
                }
            }
            println!(
                "checked {} commits, {} invalid sign-offs",
                report.commits.len(),
                bad
            );
            if bad > 0 {
                std::process::exit(1);
            }
        }
        "contributors" => {
            let text = lib::render_contributors(&report);
            match out_file {
                Some(path) => {
                    if let Err(e) = std::fs::write(&path, &text) {
                        eprintln!("write {path}: {e}");
                        std::process::exit(1);
                    }
                    println!("wrote {path}");
                }
                None => print!("{text}"),
            }
        }
        "stats" => {
            println!("{:<40} {:>6}", "name", "signed-off commits");
            for (name, count) in &report.authors {
                println!("{name:<40} {count:>6}");
            }
            println!("\ntrailer totals:");
            for (key, trailers) in &report.by_key {
                println!("  {key}: {}", trailers.len());
            }
        }
        _ => usage(),
    }
}
