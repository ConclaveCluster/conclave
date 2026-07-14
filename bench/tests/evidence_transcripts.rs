//! L3.C-3 R2 policy mechanism **M1 — THE FF3 EVIDENCE LINT.** Makes CLAUDE.md rule 8 / FF3 TRUE instead of
//! FALSELY ADVERTISED.
//!
//! > Rule 8 / FF3 is claimed *"Enforced in `just test`"* in three durable docs — and **NOTHING in
//! > `bench/tests/` reads `deploy/l3c/evidence/`.** The rule declared to outrank the rest is the only one
//! > with no teeth, and three documents assert it is enforced when it is not. That is a rule-1 violation
//! > about rule 8, in the artifact that created rule 8.
//!
//! FF3: *no factual claim enters a durable artifact without a committed transcript of the exact command, its
//! EXIT STATUS, and its raw output; a claim of ABSENCE additionally requires a positive control.* This file
//! makes four mechanical halves of that true:
//!
//!  * **(a)** every `[E:…]` / `[E-ABSENT:…]` / `[E-CONTROL:…]` citation in the durable docs RESOLVES to a
//!    committed transcript heading in `deploy/l3c/evidence/*.md`;
//!  * **(b)** every `[E-ABSENT:x]` block cites at least one `[E-CONTROL:<id>]` (same-id OR a shared control
//!    in the same block) whose id RESOLVES to a committed transcript;
//!  * **(c)** every transcript block in `evidence/*.md` carries a `$ ` command line AND an exit-status line;
//!  * **(d)** `2>/dev/null` / `|| true` are forbidden on a `$ ` command line inside a `deploy/**/*.md` fence
//!    and on any non-comment line of a `deploy/**/*.yaml` shell block.
//!
//! It is RED at HEAD against the CURRENT evidence, and the RED is a set of REAL FINDINGS, not a scaffolding
//! error — see the report. (The `.sh` half of the `2>/dev/null` lint already lives in
//! `l3c_probe_authentication.rs`; this file extends it to `.md` fences and `.yaml`.)

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The kind of evidence citation. An absence and a positive control are DIFFERENT facts (FF3), so the token
/// carries which one it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// `[E:x]` — an ordinary transcript.
    Plain,
    /// `[E-ABSENT:x]` — a claim that something is NOT there.
    Absent,
    /// `[E-CONTROL:x]` — a positive control that makes a `0`/absence a measurement.
    Control,
}

/// One citation: its kind, its id, and where it was written (for a refusal that shows its work).
#[derive(Debug, Clone)]
struct Citation {
    kind: Kind,
    id: String,
    where_: String,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn evidence_dir() -> PathBuf {
    repo_root().join("deploy/l3c/evidence")
}

/// The durable docs FF3 binds: every `.md` under `deploy/`, plus the four root governance docs.
fn scanned_docs() -> Vec<PathBuf> {
    let mut docs = Vec::new();
    collect_by_ext(&repo_root().join("deploy"), "md", &mut docs);
    for root_doc in ["PLAN.md", "SPEC.md", "CLAUDE.md", "L3C-ROOT-CAUSE.md"] {
        let path = repo_root().join(root_doc);
        if path.is_file() {
            docs.push(path);
        }
    }
    docs.sort();
    docs
}

fn collect_by_ext(dir: &Path, ext: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_by_ext(&path, ext, found);
        } else if path.extension().is_some_and(|e| e == ext) {
            found.push(path);
        }
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()))
}

/// Every `[E…:id]` token in `text`, in order. An `id` is `[A-Za-z0-9._-]+`.
fn citations_in(text: &str, where_: &str) -> Vec<Citation> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'E' {
            let (kind, mut j) = if text[i..].starts_with("[E-ABSENT:") {
                (Kind::Absent, i + "[E-ABSENT:".len())
            } else if text[i..].starts_with("[E-CONTROL:") {
                (Kind::Control, i + "[E-CONTROL:".len())
            } else if text[i..].starts_with("[E:") {
                (Kind::Plain, i + "[E:".len())
            } else {
                i += 1;
                continue;
            };
            let start = j;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'.' | b'_' | b'-')) {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b']' && j > start {
                out.push(Citation {
                    kind,
                    id: text[start..j].to_string(),
                    where_: where_.to_string(),
                });
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// The set of transcript ids DEFINED by a heading in `evidence/*.md` (a line beginning with `#` that carries
/// a citation token). Matched by ID, not by kind: a `[E-ABSENT:m9-03]` heading defines transcript `m9-03`,
/// and `[E:m9-03]` / `[E-CONTROL:m9-03]` all resolve to it.
fn defined_transcript_ids() -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let mut files = Vec::new();
    collect_by_ext(&evidence_dir(), "md", &mut files);
    for file in files {
        let text = read(&file);
        let mut in_fence = false;
        for line in text.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            if in_fence || !trimmed.starts_with('#') {
                continue;
            }
            for c in citations_in(line, "") {
                ids.insert(c.id);
            }
        }
    }
    ids
}

/// PROVES (**FF3 (a)**): every evidence citation in the durable docs resolves to a committed transcript.
///
/// A citation to a transcript that does not exist is a claim with no evidence behind it — the exact shape FF3
/// forbids. (Transcripts the smoke GENERATES at run time, e.g. `[E:smoke-…]`, are cited only from `smoke.sh`,
/// which is the producer and is not a durable doc — so they are correctly out of scope here.)
#[test]
fn every_evidence_citation_resolves_to_a_committed_transcript() {
    let defined = defined_transcript_ids();
    assert!(
        !defined.is_empty(),
        "no transcript headings were found in {} — FF3 has nothing to resolve against",
        evidence_dir().display()
    );

    let mut unresolved: Vec<String> = Vec::new();
    for doc in scanned_docs() {
        let where_ = doc.strip_prefix(repo_root()).unwrap_or(&doc).display().to_string();
        for c in citations_in(&read(&doc), &where_) {
            if !defined.contains(&c.id) {
                unresolved.push(format!("{}: [{:?}:{}]", c.where_, c.kind, c.id));
            }
        }
    }
    unresolved.sort();
    unresolved.dedup();
    assert!(
        unresolved.is_empty(),
        "these evidence citations resolve to NO committed transcript heading in deploy/l3c/evidence/*.md — a \
         claim citing a transcript that does not exist is a claim with no evidence (FF3):\n  {}",
        unresolved.join("\n  ")
    );
}

/// PROVES (**FF3 (b)**): every absence-claim BLOCK carries a positive control.
///
/// *A null result from a probe that has never produced a positive is not a fact — it is the probe's
/// silence.* So an `[E-ABSENT:x]` block is admissible only if it also cites at least one `[E-CONTROL:<id>]`
/// whose id RESOLVES to a committed transcript heading in `evidence/*.md`.
///
/// **Board ruling (R2):** a SHARED positive control is correct and better practice — one control that shows
/// the instrument can see a known-present case, in the SAME context, legitimately backs every absence claim
/// in that block. So the companion control may be same-id OR an explicit cross-reference in the same block
/// (`[E-ABSENT:m9-03]` is backed by `[E-CONTROL:m9-00]`, the shared `find`-locates-a-known-cgroup control).
/// Demanding a per-absence duplicate is ceremony.
#[test]
fn every_absence_claim_block_cites_a_resolving_positive_control() {
    let defined = defined_transcript_ids();
    let mut violations: Vec<String> = Vec::new();
    for doc in scanned_docs() {
        let rel = doc.strip_prefix(repo_root()).unwrap_or(&doc).display().to_string();
        for section in sections(&read(&doc)) {
            let text = format!("{}\n{}", section.heading, section.body.join("\n"));
            let cites = citations_in(&text, &rel);
            let absent: Vec<&Citation> = cites.iter().filter(|c| c.kind == Kind::Absent).collect();
            if absent.is_empty() {
                continue;
            }
            let has_resolving_control = cites.iter().any(|c| c.kind == Kind::Control && defined.contains(&c.id));
            if !has_resolving_control {
                for a in absent {
                    violations.push(format!("{rel} :: {} :: [E-ABSENT:{}]", section.heading, a.id));
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "these absence-claim blocks cite NO positive control [E-CONTROL:<id>] that resolves to a committed \
         transcript — an absence with no positive control in its block is the probe's silence, not a fact \
         (FF3). A SHARED control (same context, a different id) is fine; NONE is not:\n  {}",
        violations.join("\n  ")
    );
}

/// A markdown section: its heading and the body lines beneath it.
struct Section {
    heading: String,
    body: Vec<String>,
}

/// Split a markdown document into heading-delimited sections, FENCE-AWARE (a `#` inside a code fence is a
/// shell comment, not a heading).
fn sections(text: &str) -> Vec<Section> {
    let mut sections: Vec<Section> = vec![Section {
        heading: "(preamble)".to_string(),
        body: Vec::new(),
    }];
    let mut in_fence = false;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            sections.last_mut().unwrap().body.push(line.to_string());
            continue;
        }
        let is_heading =
            !in_fence && trimmed.starts_with('#') && trimmed.trim_start_matches('#').starts_with([' ', '\t']);
        if is_heading {
            sections.push(Section {
                heading: trimmed.to_string(),
                body: Vec::new(),
            });
        } else {
            sections.last_mut().unwrap().body.push(line.to_string());
        }
    }
    sections
}

/// Whether a `$ ` command prompt appears inside a fence in this body (the FF3 transcript marker).
fn has_command_prompt(body: &[String]) -> bool {
    let mut in_fence = false;
    for line in body {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence && (trimmed == "$" || trimmed.starts_with("$ ")) {
            return true;
        }
    }
    false
}

/// Whether the text records an exit status: `exit N`, `EXIT=N`, `exit=N`, `**exit N.**` (case-insensitive).
fn has_exit_status(text: &str) -> bool {
    let low = text.to_lowercase();
    let bytes = low.as_bytes();
    let mut i = 0;
    while i + 4 <= bytes.len() {
        if &bytes[i..i + 4] == b"exit" {
            let mut j = i + 4;
            let mut steps = 0;
            while j < bytes.len() && steps < 4 {
                match bytes[j] {
                    b'0'..=b'9' => return true,
                    b' ' | b'=' | b':' | b'*' | b'.' => {
                        j += 1;
                        steps += 1;
                    }
                    _ => break,
                }
            }
        }
        i += 1;
    }
    false
}

/// PROVES (**FF3 (c)**): every transcript block records its command AND its exit status.
///
/// A block that shows a command (`$ …`) but no exit status is exactly the `[E:m9-04]` arm-A gap the design
/// register flagged (FIND-2-6): an unbacked `world-fact` on its first use. `exit=127` is not a measurement,
/// and neither is a transcript that never says what the exit was.
#[test]
fn every_evidence_transcript_records_its_command_and_exit_status() {
    let mut files = Vec::new();
    collect_by_ext(&evidence_dir(), "md", &mut files);
    files.sort();

    let mut violations: Vec<String> = Vec::new();
    for file in &files {
        let rel = file.strip_prefix(repo_root()).unwrap_or(file).display().to_string();
        for section in sections(&read(file)) {
            if !has_command_prompt(&section.body) {
                continue;
            }
            if !has_exit_status(&section.body.join("\n")) {
                violations.push(format!("{rel} :: {}", section.heading));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "these evidence transcript blocks show a `$ ` command but record NO exit status — a transcript \
         without its exit status is not FF3 evidence (an exit of 127 is not a measurement, and a block that \
         never says its exit could be hiding one):\n  {}",
        violations.join("\n  ")
    );
}

/// Whether a shell line silences stderr or swallows a failure. Mirrors the `.sh` lint in
/// `l3c_probe_authentication.rs` so the two never diverge.
fn silences(line: &str) -> bool {
    line.contains("2>/dev/null")
        || line.contains("&>/dev/null")
        || (line.contains(">/dev/null") && line.contains("2>&1"))
        || line.contains("|| true")
}

/// PROVES (**FF3 (d)**): no evidence-bearing command silences stderr or swallows a failure.
///
/// `2>/dev/null` / `|| true` are how a `127`, an `EACCES` or a missing pod become the empty string, and the
/// empty string becomes a finding. The `.sh` half is enforced in `l3c_probe_authentication.rs`; this extends
/// it to `$ ` command lines inside `deploy/**/*.md` fences (a committed transcript that RAN a stderr-swallow
/// is showing the anti-pattern being used) and to `deploy/**/*.yaml` shell blocks (comment lines exempt — a
/// comment explaining the anti-pattern is not the anti-pattern).
#[test]
fn no_evidence_fence_or_yaml_shell_line_silences_stderr_or_swallows_a_failure() {
    let mut violations: Vec<String> = Vec::new();

    let mut md_files = Vec::new();
    collect_by_ext(&repo_root().join("deploy"), "md", &mut md_files);
    md_files.sort();
    for file in &md_files {
        let rel = file.strip_prefix(repo_root()).unwrap_or(file).display().to_string();
        let mut in_fence = false;
        for (number, line) in read(file).lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("```") {
                in_fence = !in_fence;
                continue;
            }
            // Only a `$ ` command line (not a `$ #` transcript comment) is a command that RAN.
            let Some(command) = trimmed.strip_prefix("$ ") else {
                continue;
            };
            if in_fence && !command.trim_start().starts_with('#') && silences(command) {
                violations.push(format!("{rel}:{}: {}", number + 1, trimmed));
            }
        }
    }

    let mut yaml_files = Vec::new();
    collect_by_ext(&repo_root().join("deploy"), "yaml", &mut yaml_files);
    yaml_files.sort();
    for file in &yaml_files {
        let rel = file.strip_prefix(repo_root()).unwrap_or(file).display().to_string();
        for (number, line) in read(file).lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('#') {
                continue; // a comment about the anti-pattern is not the anti-pattern
            }
            if silences(trimmed) {
                violations.push(format!("{rel}:{}: {}", number + 1, trimmed));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "`2>/dev/null` and `|| true` are FORBIDDEN on an evidence-bearing command: STDOUT may be quiet, but \
         STDERR is EVIDENCE, and a swallowed failure is how a 127 becomes an empty string and an empty string \
         becomes a finding.\n  {}",
        violations.join("\n  ")
    );
}
