//! L3.C-3 R2 policy mechanism **M2 — SHELL INVOCATIONS ARE EXECUTED AGAINST THE REAL BINARIES.** Makes
//! CLAUDE.md rule 2 (*never write an invocation you have not executed against the binary*) MECHANICAL.
//!
//! > Six defects in one round were flags that did not exist. And FIND-2-1: `run-matrix.sh` and `smoke.sh`
//! > pre-flight the gate with `l3c-verify --help`, which exits 1 (the parser reads `(flag, value)` pairs, so
//! > `--help` has no value) — so the whole campaign aborts at pre-flight on a healthy binary. **A rule-2
//! > violation in the round that headlined rule 2.**
//!
//! # Scope: REPO-WIDE, not just L3.C
//!
//! The scan covers the `justfile`, everything under `scripts/`, and everything under `deploy/` (`.sh` +
//! `.yaml`). A flag that does not exist is the same bullshit whether it lands in the paid L3.C campaign or in
//! `just`. The two mechanisms are driven from THE COMMITTED SCRIPTS THEMSELVES, never a hand-written mirror:
//!  * **A — the `--help` existence probes.** Every `<binary> --help` / `-h` a script relies on is executed
//!    against the real `CARGO_BIN_EXE_*` and must EXIT 0 + print usage. (Only binaries a script actually
//!    probes with `--help` are checked — this does not demand every binary grow a `--help`.)
//!  * **B — flag recognition.** Every flag NAME a script passes a project binary with a RELIABLE
//!    unknown-flag parser is executed against that real parser and must be RECOGNISED (not `unexpected
//!    argument`). A flag that does not exist is caught here — offline — instead of on a paid cluster (RC2).
//!
//! The tokenizer normalises the prefixes real invocations wear (`as_binary`): a `VAR=` assignment
//! (`command="tcp-echo …`), a leading quote from a `printf '<bin> …'` template, and a leading `./`
//! (`measure-cloud.sh`'s remote `./floor`). So `floor`, `conclave-node`, and `tcp-echo`'s flags in the paid
//! runner ARE extracted and executed (each verified non-vacuous by a planted-flag mutation). `--flag=value`
//! is checked as `--flag`. A `#`-comment truncates the line, so an illustrative `# floor --probx` cannot
//! manufacture a false finding.
//!
//! ## What a TOKEN scanner honestly cannot reach (documented, not silently missed — RC8):
//!  * **`assemble-baseline` treats an unknown `--flag` as a POSITIONAL path** (a file to read), so it never
//!    reports "unexpected argument" — it is EXCLUDED from FLAG_CHECK_BINARIES (it would fail its own positive
//!    control). Its flags are unchecked by this mechanism; a known hole, stated here.
//!  * **`shm-echo` is never invoked with flags in any committed script** (floor spawns it as a peer by path,
//!    not via a flagged CLI line) — so its FLAG_CHECK membership contributes only a positive control, no real
//!    coverage. Kept in the list so the day a script DOES pass it a flag, it is checked.
//!  * **A binary reached only through an UNRESOLVED variable expansion** (`$SOMEVAR --flag`, where the binary
//!    name is not a literal token on the line) is not extracted — resolving shell variables is fragile, and
//!    the hole is disclosed rather than papered over with a brittle resolver. (The common `./floor` and
//!    `printf '<bin> …'` forms ARE reached; this covers only the genuinely dynamic case.)
//!
//! ANTI-FAKE: each `--help` arm carries a positive control (a KNOWN-BAD flag on the same binary must exit
//! non-zero); mechanism B asserts a per-binary positive control (a known-bad flag WITH a value is reported
//! `unexpected argument`), so "recognised" is not a claim about a parser that accepts everything.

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
        "drift-gate" => Some(env!("CARGO_BIN_EXE_drift-gate")),
        "assemble-baseline" => Some(env!("CARGO_BIN_EXE_assemble-baseline")),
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
    "drift-gate",
    "assemble-baseline",
];

/// The binaries whose parser reports an unknown flag as `unexpected argument` (verified by the per-binary
/// positive control below), so a flag-recognition check on them is reliable. **`assemble-baseline` is
/// deliberately absent** — it treats an unknown `--flag` as a positional path and never reports it, so it
/// cannot be flag-checked this way (see the module doc).
const FLAG_CHECK_BINARIES: &[&str] = &[
    "l3c-verify",
    "l3c-hostfacts",
    "floor",
    "conclave-node",
    "tcp-echo",
    "shm-echo",
    "drift-gate",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Every committed script/manifest that can shell out to a project binary: the `justfile`, everything under
/// `scripts/`, and everything under `deploy/` (`.sh` + `.yaml`). Repo-wide, not L3.C-only.
fn shell_and_yaml_files() -> Vec<PathBuf> {
    let root = repo_root();
    let mut found = Vec::new();
    let justfile = root.join("justfile");
    if justfile.is_file() {
        found.push(justfile);
    }
    collect(&root.join("scripts"), &mut found);
    collect(&root.join("deploy"), &mut found);
    found.sort();
    found.dedup();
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

/// The binary NAME a token denotes, stripped of the prefixes real invocations wear in `run-matrix.sh` /
/// `measure-cloud.sh`: a leading shell assignment `VAR=` (`command="tcp-echo …`), a leading quote from a
/// `printf '<bin> …'` template, and a leading `./` (the remote `./floor`). Without this, `'floor`,
/// `"tcp-echo`, `'conclave-node`, `command="tcp-echo` and `./floor` never match — the four most
/// safety-critical binaries in the paid runner would be in FLAG_CHECK_BINARIES yet contribute nothing.
fn as_binary(word: &str) -> &str {
    // A leading `VAR=` assignment (identifier + `=`). Guard on the identifier so a `--flag=value` token
    // (lhs contains `-`) is never mistaken for an assignment.
    let word = match word.split_once('=') {
        Some((lhs, rhs)) if !lhs.is_empty() && lhs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => rhs,
        _ => word,
    };
    word.trim_start_matches(['\'', '"']).trim_start_matches("./")
}

/// The tokens of a logical line, with any trailing shell comment dropped. A token that STARTS a comment
/// (`#…`, incl. a `#!` shebang) truncates the line — so an illustrative `# floor --probx` in a comment cannot
/// manufacture a false "unrecognised flag". Approximate (a `#` inside a quoted string is rare and truncating
/// there only UNDER-covers, never false-positives), which is the safe direction for a guardrail.
fn command_tokens(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for word in line.split_whitespace() {
        if word.starts_with('#') {
            break;
        }
        out.push(word);
    }
    out
}

/// The flag NAME a token denotes, or `None` if the token is not a flag. Strips a leading quote and the
/// `=value` of a `--flag=value` form, so `--cell=foo` is checked as `--cell` (not silently dropped).
fn as_flag(word: &str) -> Option<&str> {
    let stem = word.trim_start_matches(['\'', '"']);
    let stem = stem.split('=').next().unwrap_or(stem);
    (stem.len() > 2
        && stem.starts_with("--")
        && stem[2..]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
    .then_some(stem)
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
            let words = command_tokens(&line);
            for (i, word) in words.iter().enumerate() {
                if KNOWN_BINARIES.contains(&as_binary(word))
                    && let Some(next) = words.get(i + 1)
                    && (*next == "--help" || *next == "-h")
                {
                    probed.insert(as_binary(word).to_string());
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

/// The `(binary, flag)` pairs the committed scripts pass to any flag-checkable project binary.
fn extracted_flag_pairs() -> Vec<(String, String)> {
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for file in shell_and_yaml_files() {
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{} readable: {e}", file.display()));
        for line in logical_lines(&text) {
            let words = command_tokens(&line);
            for (i, word) in words.iter().enumerate() {
                let bin = as_binary(word);
                if !FLAG_CHECK_BINARIES.contains(&bin) {
                    continue;
                }
                for next in &words[i + 1..] {
                    if ends_command(next) {
                        break;
                    }
                    // `--help` / `-h` are EXISTENCE probes, not data flags — they are mechanism A's job. This
                    // mechanism guards the flags that CONFIGURE a run.
                    if let Some(flag) = as_flag(next)
                        && flag != "--help"
                    {
                        pairs.insert((bin.to_string(), flag.to_string()));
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
fn every_flag_the_scripts_pass_a_project_binary_is_recognised() {
    for bin in FLAG_CHECK_BINARIES {
        assert!(
            reports_unexpected(bin, "--zzz-not-a-real-flag"),
            "POSITIVE CONTROL: {bin} must report a known-bad flag as `unexpected argument`, or the recognition \
             check below is vacuous for it (a parser that never complains about any flag). If a binary \
             legitimately cannot report unknown flags — like `assemble-baseline`, which treats `--x` as a \
             positional — remove it from FLAG_CHECK_BINARIES and say so in the module doc, never here."
        );
    }
    let pairs = extracted_flag_pairs();
    assert!(
        !pairs.is_empty(),
        "no flags were extracted for any flag-checkable binary — the justfile DOES pass drift-gate flags and \
         the L3.C runner passes l3c-verify a full label, so an empty result is a bug in the scan"
    );
    let mut unrecognised: Vec<String> = Vec::new();
    for (bin, flag) in &pairs {
        if reports_unexpected(bin, flag) {
            unrecognised.push(format!("{bin} {flag}"));
        }
    }
    assert!(
        unrecognised.is_empty(),
        "these flags a committed script passes are NOT recognised by the binary's real parser — a flag that \
         does not exist, caught offline by `just guardrails` instead of on a paid cluster or a broken `just` \
         recipe (RC2):\n  {}",
        unrecognised.join("\n  ")
    );
}
