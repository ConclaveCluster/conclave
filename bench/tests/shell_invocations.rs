//! L3.C-3 R2 policy mechanism **M2 — SHELL INVOCATIONS ARE EXECUTED AGAINST THE REAL BINARIES.** Makes
//! CLAUDE.md rule 2 (*never write an invocation you have not executed against the binary*) MECHANICAL.
//!
//! > Six defects in one round were flags that did not exist. And FIND-2-1: `run-matrix.sh` and `smoke.sh`
//! > pre-flight the gate with `l3c-verify --help`, which exits 1 (the parser reads `(flag, value)` pairs, so
//! > `--help` has no value) — so the whole campaign aborts at pre-flight on a healthy binary. **A rule-2
//! > violation in the round that headlined rule 2.**
//!
//! Two mechanisms, both driven from the DEPLOY SCRIPTS THEMSELVES (never a hand-written mirror):
//!  * **A — the `--help` existence probes.** Every `<binary> --help` / `-h` the scripts rely on is executed
//!    against the real `CARGO_BIN_EXE_*` and must EXIT 0 + print usage. **Catches FIND-2-1, RED at HEAD.**
//!  * **B — flag recognition.** Every flag NAME the scripts pass the two authenticity binaries (`l3c-verify`,
//!    `l3c-hostfacts`) is executed against the real parser and must be RECOGNISED (not `unexpected
//!    argument`). A green-now guard against the RC2 class on the two binaries whose broken flag silently
//!    aborts the WHOLE campaign at pre-flight (rather than failing one visible cell).
//!
//! ANTI-FAKE: each `--help` arm carries a positive control (a KNOWN-BAD flag on the same binary must exit
//! non-zero); mechanism B carries a positive control (a known-bad flag WITH a value is reported `unexpected
//! argument`), so "recognised" is not a claim about a parser that accepts everything.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The project binaries whose invocations the campaign shells out. Each maps to its real built path.
fn bin_path(name: &str) -> Option<&'static str> {
    match name {
        "l3c-verify" => Some(env!("CARGO_BIN_EXE_l3c-verify")),
        "l3c-hostfacts" => Some(env!("CARGO_BIN_EXE_l3c-hostfacts")),
        "floor" => Some(env!("CARGO_BIN_EXE_floor")),
        "conclave-node" => Some(env!("CARGO_BIN_EXE_conclave-node")),
        "tcp-echo" => Some(env!("CARGO_BIN_EXE_tcp-echo")),
        "shm-echo" => Some(env!("CARGO_BIN_EXE_shm-echo")),
        _ => None,
    }
}

const KNOWN_BINARIES: &[&str] = &[
    "l3c-verify",
    "l3c-hostfacts",
    "floor",
    "conclave-node",
    "tcp-echo",
    "shm-echo",
];

/// The two binaries whose parser wording (`unexpected argument: <flag>`) is confirmed, so a flag-recognition
/// check on them is reliable — and whose broken flag aborts the WHOLE campaign at pre-flight.
const AUTH_BINARIES: &[&str] = &["l3c-verify", "l3c-hostfacts"];

fn deploy_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c")
}

/// Every shell / manifest under the deploy dir, recursively.
fn shell_and_yaml_files() -> Vec<PathBuf> {
    let mut found = Vec::new();
    collect(&deploy_dir(), &mut found);
    found.sort();
    found
}

fn collect(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect(&path, found);
        } else if path.extension().is_some_and(|e| e == "sh" || e == "yaml") {
            found.push(path);
        }
    }
}

/// Join backslash-continued lines into ONE logical line, so a multi-line `l3c-verify \ --cell … \ …` reads as
/// a single command.
fn logical_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        let stripped = line.strip_suffix('\\');
        current.push_str(stripped.unwrap_or(line));
        current.push(' ');
        if stripped.is_none() {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    out
}

fn is_flag(word: &str) -> bool {
    word.len() > 2
        && word.starts_with("--")
        && word[2..]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// Words that end the argument list of a command (a redirect or a chain into another command).
fn ends_command(word: &str) -> bool {
    word.starts_with('>') || word.starts_with("2>") || word.starts_with('|') || matches!(word, ";" | "&&" | "||")
}

// ─── Mechanism A — every `--help` existence probe must exit 0 + print usage ────────────────────────────

/// Run `bin --help` and assert exit 0 + a usage banner, with a KNOWN-BAD-flag positive control.
fn assert_help_ok(name: &str) {
    let path = bin_path(name).unwrap_or_else(|| panic!("no CARGO_BIN_EXE mapping for {name:?}"));
    let bad = Command::new(path).arg("--zzz-not-a-flag").output().expect("invocable");
    assert!(
        !bad.status.success(),
        "{name} --zzz-not-a-flag must exit non-zero — otherwise `--help` exiting 0 proves nothing (the \
         binary would exit 0 for anything)"
    );
    let help = Command::new(path).arg("--help").output().expect("invocable");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&help.stdout),
        String::from_utf8_lossy(&help.stderr)
    );
    assert!(
        help.status.success(),
        "`{name} --help` must EXIT 0: the campaign's pre-flight (run-matrix.sh, smoke.sh) probes it as an \
         existence check, and a non-zero exit aborts the whole campaign under `set -e`, on a healthy binary \
         (FIND-2-1). `--help` must be a fast-path handled BEFORE the (flag, value) loop; got exit {:?}:\n{text}",
        help.status.code()
    );
    assert!(
        text.to_lowercase().contains("usage"),
        "`{name} --help` must print a usage banner; got:\n{text}"
    );
}

/// PROVES (**M2-A / FIND-2-1**): every `<binary> --help` (or `-h`) existence probe the deploy scripts rely
/// on exits 0 and prints usage.
///
/// RED at HEAD: `l3c-verify --help` (smoke.sh:174, run-matrix.sh:635) exits 1 today.
#[test]
fn every_help_probe_the_deploy_scripts_rely_on_exits_zero() {
    let mut probed: BTreeSet<String> = BTreeSet::new();
    for file in shell_and_yaml_files() {
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{} readable: {e}", file.display()));
        for line in logical_lines(&text) {
            let words: Vec<&str> = line.split_whitespace().collect();
            for (i, word) in words.iter().enumerate() {
                if KNOWN_BINARIES.contains(word)
                    && let Some(next) = words.get(i + 1)
                    && (*next == "--help" || *next == "-h")
                {
                    probed.insert((*word).to_string());
                }
            }
        }
    }
    assert!(
        !probed.is_empty(),
        "no `<binary> --help` existence probe was found in the deploy scripts — this mechanism has nothing to \
         bind (the campaign DOES probe `l3c-verify --help`, so an empty result is itself a bug in the scan)"
    );
    for name in &probed {
        assert_help_ok(name);
    }
}

// ─── Mechanism B — every flag the runner passes the authenticity binaries is recognised ────────────────

/// The `(binary, flag)` pairs the deploy scripts pass to the authenticity binaries.
fn extracted_flag_pairs() -> Vec<(String, String)> {
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for file in shell_and_yaml_files() {
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{} readable: {e}", file.display()));
        for line in logical_lines(&text) {
            let words: Vec<&str> = line.split_whitespace().collect();
            for (i, word) in words.iter().enumerate() {
                if !AUTH_BINARIES.contains(word) {
                    continue;
                }
                for next in &words[i + 1..] {
                    if ends_command(next) {
                        break;
                    }
                    // `--help` / `-h` are EXISTENCE probes, not data flags — they are mechanism A's job. This
                    // mechanism guards the flags that CONFIGURE a run.
                    if is_flag(next) && *next != "--help" {
                        pairs.insert(((*word).to_string(), (*next).to_string()));
                    }
                }
            }
        }
    }
    pairs.into_iter().collect()
}

/// Whether `bin` reports `flag` (with a dummy value) as an UNEXPECTED / unknown argument.
fn reports_unexpected(bin: &str, flag: &str) -> bool {
    let path = bin_path(bin).unwrap();
    let output = Command::new(path)
        .args([flag, "__m2_dummy__"])
        .output()
        .expect("invocable");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
    .to_lowercase();
    text.contains("unexpected argument") || text.contains("unknown flag") || text.contains("unrecognized")
}

/// PROVES (**M2-B**): every flag the runner passes `l3c-verify` / `l3c-hostfacts` is RECOGNISED by the real
/// parser — a flag that does not exist is caught offline, not on a paid cluster (RC2 class).
///
/// ANTI-FAKE: the positive control runs a KNOWN-BAD flag (with a value, so it reaches the `other =>` arm) and
/// asserts it IS reported `unexpected argument` — so "recognised" is a claim about a parser that actually
/// discriminates, not one that accepts everything. (Each flag is given a dummy value, so nothing runs a
/// measurement or blocks — every invocation fails fast at parse/validation.)
#[test]
fn every_flag_the_runner_passes_the_authenticity_binaries_is_recognised() {
    for bin in AUTH_BINARIES {
        assert!(
            reports_unexpected(bin, "--zzz-not-a-real-flag"),
            "POSITIVE CONTROL: {bin} must report a known-bad flag as `unexpected argument`, or the recognition \
             check below is vacuous (a parser that never complains about any flag)"
        );
    }
    let pairs = extracted_flag_pairs();
    assert!(
        !pairs.is_empty(),
        "no flags were extracted for the authenticity binaries — the runner DOES pass l3c-verify a full \
         label, so an empty result is a bug in the scan"
    );
    let mut unrecognised: Vec<String> = Vec::new();
    for (bin, flag) in &pairs {
        if reports_unexpected(bin, flag) {
            unrecognised.push(format!("{bin} {flag}"));
        }
    }
    assert!(
        unrecognised.is_empty(),
        "these flags the deploy scripts pass are NOT recognised by the binary's real parser — a flag that \
         does not exist, discovered on a paid cluster instead of offline (RC2):\n  {}",
        unrecognised.join("\n  ")
    );
}
