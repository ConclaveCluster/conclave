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
        "conclave-follower" => Some(env!("CARGO_BIN_EXE_conclave-follower")),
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
    // L4.1b box B — the STATEFUL follower peer the replication pair launcher ships and invokes.
    "conclave-follower",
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
    "conclave-follower",
    "tcp-echo",
    "shm-echo",
    "drift-gate",
];

/// ★ L4.1b (rule 2) — every flag the replication slice INTRODUCES, checked against the real parser. ★
///
/// Mechanism B below is driven by the committed scripts, so it covers a new flag only ONCE the launcher
/// passes it. This list is the complement: it binds the flags the L4.1b design specifies REGARDLESS of
/// whether the launcher arm has been wired yet, so "the design says X" and "the binary does X" are
/// checked against each other (rule 7) before any paid execution. A flag that does not exist fails HERE,
/// offline — never on a paid pair.
const L41B_NEW_FLAGS: &[(&str, &str)] = &[
    // Cell 2, the DRIVER side: `floor` forwards this to the spawned `conclave-node`. Listed here and not
    // left to mechanism B, because mechanism B only covers a flag WHILE the launcher passes it — which is
    // exactly the dependency this list exists to remove (rule 7: the design specifies it regardless).
    ("floor", "--follower-peer"),
    // Cell 2: the leader child's ONE new flag (design §F2 — a separate leader binary is rejected).
    ("conclave-node", "--follower-peer"),
    // Box B: the stateful follower peer (design §4).
    ("conclave-follower", "--listen"),
    ("conclave-follower", "--count"),
    ("conclave-follower", "--log-capacity"),
    ("conclave-follower", "--accept-timeout"),
    // Box B's WAIT REGIME (fix round B1). The D4 basis `tcp-crossnode-rt`'s peer blocks in `read_exact`
    // and is kernel-woken; a peer parking on the arrival-blind backoff ladder (up to 1 ms) would add
    // that park to the gated percentiles while being invisible to both D4 axes. It defaults to spin and
    // the launcher passes it EXPLICITLY, so the regime is stamped in provenance rather than inherited.
    ("conclave-follower", "--idle"),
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

// ─── L4.1b — the flags and the PROBE VALUE the replication slice introduces (rule 2) ───────────────────

/// PROVES (**L4.1b rule-2 coverage**): every flag the replication slice's design specifies is RECOGNISED
/// by the real parser of the binary that must accept it — checked offline, before any paid pair.
///
/// ANTI-FAKE: the per-binary POSITIVE CONTROL runs a known-bad flag on the same binary and requires it to
/// be reported `unexpected argument`, so "recognised" is a claim about a parser that discriminates rather
/// than one that accepts everything. Unlike mechanism B this list does not depend on the launcher having
/// been wired yet, so a flag the design ratified but the binary never grew is caught here — the exact
/// class of defect (six in one round) that rule 2 exists to make mechanical.
#[test]
fn every_flag_the_l41b_replication_slice_introduces_is_recognised_by_the_real_parser() {
    let mut binaries: BTreeSet<&str> = BTreeSet::new();
    for (bin, _flag) in L41B_NEW_FLAGS {
        binaries.insert(bin);
    }
    for bin in &binaries {
        assert!(
            reports_unexpected(bin, "--zzz-not-a-real-flag"),
            "POSITIVE CONTROL: {bin} must report a known-bad flag as `unexpected argument`, or the \
             recognition check below is vacuous for it"
        );
    }
    let mut missing: Vec<String> = Vec::new();
    for (bin, flag) in L41B_NEW_FLAGS {
        if reports_unexpected(bin, flag) {
            missing.push(format!("{bin} {flag}"));
        }
    }
    assert!(
        missing.is_empty(),
        "these L4.1b flags do NOT exist on the binary the design says must accept them (design \
         `deploy/l4/L4.1b-RIG-DESIGN.md` §F2/§4). A flag that does not exist must fail offline, not on a \
         paid cluster (rule 2):\n  {}",
        missing.join("\n  ")
    );
}

/// PROVES (**L4.1b rule-2 coverage**, the hole a TOKEN scanner cannot reach): `floor --probe repl` names a
/// probe the binary actually has.
///
/// ANTI-FAKE: `--probe <name>` is a VALUE, not a flag, so mechanism B is structurally blind to it — a
/// launcher arm selecting a probe the binary does not have would parse fine and die only when the cell
/// ran. The DIFFERENTIAL CONTROL is in the same test: a deliberately misspelt probe MUST be reported as
/// an unknown probe, so "recognised" is not a claim about a dispatcher that accepts anything. Both arms
/// point at `127.0.0.1:1` with a one-second connect deadline, so neither can start a measurement or
/// block.
#[test]
fn floor_recognises_the_repl_probe_value_the_replication_launcher_selects() {
    fn probe_output(name: &str) -> String {
        let out = std::env::temp_dir().join(format!("conclave-l41b-probe-{}-{name}.json", std::process::id()));
        let output = Command::new(bin_path("floor").expect("floor"))
            .args([
                "--probe",
                name,
                "--peer",
                "127.0.0.1:1",
                "--out",
                out.to_str().unwrap(),
                "--n",
                "1",
                "--rates",
                "1",
                "--listen-timeout",
                "1",
                "--env-note",
                "l41b-probe-existence",
                "--run",
                "l41b-probe-existence",
            ])
            .output()
            .expect("floor must be invocable");
        let _ = std::fs::remove_file(&out);
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    let misspelt = probe_output("reppl");
    assert!(
        misspelt.to_lowercase().contains("unknown probe"),
        "DIFFERENTIAL CONTROL: a misspelt probe must be reported as an UNKNOWN PROBE, or the check below \
         is vacuous (a dispatcher that accepts any name). Got:\n{misspelt}"
    );
    let repl = probe_output("repl");
    assert!(
        !repl.to_lowercase().contains("unknown probe"),
        "`floor --probe repl` is the arm the replication pair launcher selects (design §F1/§7 step 2); it \
         must be a KNOWN probe. Got:\n{repl}"
    );
}

// ─── L4.1b — the launcher's $0 PRE-FLIGHT REFUSALS (B3 + N3), executed against the real script ────────

/// The pair launcher's repo-relative path — the SINGLE place under `bench/tests/` where it may be
/// named. `assert_no_test_can_launch_a_paid_pair` enforces that, because this script LAUNCHES PAID EC2
/// INSTANCES and a `cargo test` run that reaches its paid section creates them.
const LAUNCHER_REL: &str = "scripts/measure-cloud-pair.sh";

/// `floor`'s per-rate warmup — the RATIFIED value, and the ONE place this test file states it.
///
/// ★ Why a named const and a source scan, when the capacity binder already compares two computed totals
/// (FIND-N-6). ★ `512` is a THREE-WAY literal: `floor.rs`'s `const WARMUP`, the launcher's
/// `FLOOR_WARMUP`, and this file's expectation. The binder puts the launcher on one side of an equality
/// and this file's copy on the OTHER, so the two mirrors can agree with each other while BOTH diverge
/// from the authority — `floor` uses `cli.warmup`, so a moved `WARMUP` would make the paid-box refusal
/// and the `$0` pre-flight disagree, which is precisely the disagreement FIND-N-4 added the pre-flight to
/// prevent. The equality is therefore blind to this one constant, and only a scan of the two SOURCES can
/// see it. [`the_ratified_floor_warmup_is_the_same_number_in_all_three_places`] is that scan.
const RATIFIED_FLOOR_WARMUP: u64 = 512;

/// The wait regime the design ratified as box B's MEASUREMENT default, and that the launcher must pass.
/// A LITERAL here, not a value read back from the thing it pins (rule 7).
const RATIFIED_PEER_IDLE: &str = "spin";

/// Run `measure-cloud-pair.sh --validate-only` with `args` and return `(exit-success, stdout+stderr)`.
///
/// ★ `--validate-only` IS APPENDED HERE, UNCONDITIONALLY, AND THAT IS LOAD-BEARING. ★ This launcher
/// LAUNCHES PAID EC2 INSTANCES. A refusal arm is safe by accident (it exits during validation), but its
/// DIFFERENTIAL CONTROL — the arm that must be ACCEPTED — is not: without this flag the control runs a
/// cross-build and then creates a key pair, a security group, a placement group and TWO c7g.xlarge
/// instances. That is not hypothetical; it happened once while this test was being written, and the pair
/// had to be terminated by hand. The flag makes the script exit 0 immediately after every LOCAL check,
/// before anything is built or created, so both arms of every differential below cost `$0`.
///
/// `assert_no_test_can_launch_a_paid_pair` holds this helper to that contract structurally.
fn measure_pair(args: &[&str]) -> (bool, String) {
    let output = Command::new("bash")
        .arg(repo_root().join(LAUNCHER_REL))
        .args(args)
        .arg("--validate-only")
        .current_dir(repo_root())
        .output()
        .expect("measure-cloud-pair.sh must be invocable");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

/// PROVES (**B3**): the launcher REFUSES a replication arm whose `--rates` does not intersect the cell's
/// D4 basis grid — before any cloud resource exists.
///
/// ANTI-FAKE: a DIFFERENTIAL over the grid alone. `drift-gate` compares only the offered rates a
/// candidate and its basis SHARE, so a grid sharing none returns `DisjointGrid` and an entire 7-pair
/// paid arm produces a curve nothing can score. The fixed-grid probes get the shared-rate guarantee for
/// free (a layer reuses its floor's committed grid); `--probe repl` has no committed grid by design, so
/// this is the executable replacement. The control arm uses rates drawn FROM the basis, so a launcher
/// that refused everything fails it — and both arms are validated before the script builds or launches
/// anything, which is what makes the check free.
#[test]
fn the_pair_launcher_refuses_a_replication_grid_disjoint_from_its_d4_basis() {
    // `repl-ack`'s basis is the committed `tcp-crossnode-rt` grid {1000, 3000, 6000, 10000}.
    let (ok, text) = measure_pair(&["--cell", "repl-ack", "--out", "/dev/null", "--rates", "111,222,333"]);
    assert!(
        !ok,
        "a repl-ack arm whose grid shares NO rate with tcp-crossnode-rt must be refused: drift-gate would \
         return DisjointGrid and the whole paid arm would be ungatable.\n{text}"
    );
    assert!(
        text.contains("DisjointGrid") || text.contains("shares only"),
        "the refusal must NAME the disjoint-grid hazard so an operator can fix the grid without \
         guessing.\n{text}"
    );

    // The DIFFERENTIAL CONTROL: rates drawn from the basis pass the grid check (the run then proceeds to
    // the cloud, so this arm is only ever reached far enough to prove the grid check did not fire).
    let (_ok, text) = measure_pair(&["--cell", "repl-ack", "--out", "/dev/null", "--rates", "1000,3000,6000"]);
    assert!(
        !text.contains("shares only"),
        "a grid drawn FROM the basis must PASS the intersection check — otherwise the refusal above is a \
         launcher that refuses everything.\n{text}"
    );
}

/// PROVES (**N3**): the launcher REFUSES a grid whose projected wall-clock overruns the cloud-init
/// self-destruct backstop — computed from the harness's real per-rate sample arithmetic, before any
/// cloud resource exists.
///
/// ANTI-FAKE: the refused grid is the one the old "~30-50 s/rate" cost model hid. Per-rate cost is
/// `samples_for_rate(rate, n)/rate`, which is ~30 s above ~1667/s but grows as `50000/rate` BELOW it —
/// so a 100/s bracketing anchor costs 500 s on its own, and three sweeps of it blow a 40-minute window.
/// The control uses the same cell and the same `--runs` with a grid inside the basis band, so only the
/// projected cost differs.
#[test]
fn the_pair_launcher_refuses_a_grid_that_overruns_the_selfdestruct_backstop() {
    // 100/s costs 50000/100 = 500 s per rate; with the basis rates alongside it and 3+1 sweeps that is
    // far past the budget. (The grid still intersects the basis, so this is the WALL-CLOCK check firing.)
    let (ok, text) = measure_pair(&[
        "--cell",
        "repl-ack",
        "--out",
        "/dev/null",
        "--runs",
        "3",
        "--rates",
        "100,1000,3000,6000,10000",
    ]);
    assert!(
        !ok,
        "a grid whose projected sweep wall-clock exceeds the backstop budget must be refused BEFORE any \
         paid resource exists — a run that overruns `shutdown -h +40` is terminated mid-campaign and the \
         pair is wasted.\n{text}"
    );
    assert!(
        text.contains("projected sweep wall-clock"),
        "the refusal must name the projection so an operator can see WHICH way to fix it.\n{text}"
    );

    // The DIFFERENTIAL CONTROL: the same cell and `--runs`, a grid that fits.
    let (_ok, text) = measure_pair(&[
        "--cell",
        "repl-ack",
        "--out",
        "/dev/null",
        "--runs",
        "3",
        "--rates",
        "1000,3000,6000,10000",
    ]);
    assert!(
        !text.contains("projected sweep wall-clock is"),
        "a grid that FITS must pass the projection — otherwise the refusal above is a launcher that \
         refuses everything.\n{text}"
    );
}

/// PROVES (design §F4, the launcher half): the replication cells have NO cross-AZ arm, and asking for one
/// is refused for `$0` rather than after two paid boxes exist.
///
/// ANTI-FAKE: the control is the SAME `--arm cross-az` on the `tcp-floor` cell, which is a ratified,
/// committed arm (`tcp-crossaz-rt`) and must NOT be refused — so this is a claim about a launcher that
/// discriminates per cell, not one that rejects the flag outright.
#[test]
fn the_pair_launcher_refuses_a_cross_az_replication_arm_but_not_the_cross_az_floor() {
    let (ok, text) = measure_pair(&[
        "--cell",
        "repl-ack",
        "--arm",
        "cross-az",
        "--out",
        "/dev/null",
        "--rates",
        "1000,3000,6000",
    ]);
    assert!(
        !ok,
        "the replication cells are SAME-AZ only at L4.1b: `repl-ack-crossaz-rt` is a RESERVED name with \
         no ratified D4 basis, and the cell-2 child refuses a cross-AZ venue outright — so a cross-AZ \
         replication pair would burn two paid boxes to produce a refusal.\n{text}"
    );
    assert!(
        text.contains("no cross-AZ arm"),
        "the refusal must say WHY, and point at the design row.\n{text}"
    );

    let (_ok, text) = measure_pair(&[
        "--cell",
        "tcp-floor",
        "--arm",
        "cross-az",
        "--out",
        "/dev/null",
        "--rates",
        "1000,2000",
    ]);
    assert!(
        !text.contains("no cross-AZ arm"),
        "the FLOOR's cross-AZ arm is ratified and committed (`tcp-crossaz-rt`) — refusing it would break \
         the L4.0 recording path.\n{text}"
    );
}

/// PROVES (the guard on the guard): NO test in this repo can reach `measure-cloud-pair.sh`'s paid
/// section — every invocation goes through [`measure_pair`], which appends `--validate-only`, and the
/// script really does exit before its first build or cloud call under that flag.
///
/// ★ Why this exists. ★ A test that exercises a "this is REFUSED" arm must also exercise the control arm
/// that is ACCEPTED, or it proves nothing. The accepted arm of a launcher test is, by construction, an
/// invocation that would otherwise run the whole campaign — and during this slice's fix round exactly
/// that happened: two `c7g.xlarge` instances, a security group, a placement group and a key pair were
/// created by a `cargo test` run and had to be terminated by hand. `--validate-only` is the root-cause
/// fix; this test is what keeps it applied.
///
/// ANTI-FAKE: it asserts BOTH halves. (a) The script under `--validate-only` prints its acceptance line
/// and NONE of the step markers that precede a build (`[1/8]`) or a cloud call (`[2/8]`) — so the exit
/// really is before the paid section, not merely before a failure. (b) Every `measure-cloud-pair.sh`
/// invocation ANYWHERE IN THE WORKSPACE goes through `measure_pair`, so a future test cannot quietly add
/// a raw one — not in this file, not in a new file, and not in `conclave-core`, which are the cases a
/// narrower scan would miss while still reading as a proof of the headline claim. The walk covers both
/// integration-test roots AND both `src/` trees, because `cargo test` runs `#[cfg(test)]` unit tests too.
#[test]
fn assert_no_test_can_launch_a_paid_pair() {
    // (a) The flag's own behaviour, against the real script.
    let (ok, text) = measure_pair(&["--cell", "repl-ack", "--out", "/dev/null", "--rates", "1000,3000,6000"]);
    assert!(ok, "an accepted arm under --validate-only must exit 0.\n{text}");
    assert!(
        text.contains("NOTHING built, NOTHING launched"),
        "--validate-only must announce that it stopped before the paid section.\n{text}"
    );
    for marker in ["[1/8]", "[2/8]", "[3/8]"] {
        assert!(
            !text.contains(marker),
            "--validate-only reached step {marker}, which is at or past the cross-build and the first AWS \
             call — the exit must precede BOTH.\n{text}"
        );
    }

    // (b) No raw invocation can bypass the helper, ANYWHERE IN THE WORKSPACE. The headline of this test
    //     is "NO test in this repo", so the scan has to be every Rust source a `cargo test` run can
    //     execute — a guard that inspected only its own file would leave the claim true by luck and false
    //     the moment someone adds a launcher test in a new file, which is precisely the mistake that
    //     created it. WIDENED past `bench/tests/` (FIND-10-3): `conclave-core/tests/` is a second
    //     integration-test root, and BOTH crates' `src/` carry `#[cfg(test)]` unit tests that `cargo test`
    //     runs too — an invocation in any of them satisfied a `bench/tests`-only walk while re-opening the
    //     exact hazard this guard exists for. The needle is assembled from pieces so that THIS check's own
    //     source lines cannot match it, leaving exactly one legitimate site: `measure_pair`'s.
    //
    //     DISCLOSED RESIDUAL (FIND-38): this counts ONE literal spelling. A path assembled at runtime —
    //     `repo_root().join("scripts").join("measure-cloud-pair.sh")` — carries no matching literal and is
    //     invisible to it. Scanning the bare STEM as well was TRIED and rejected: the stem matches two
    //     unavoidable self-references in this very file (a diagnostic message, and the fragments this
    //     check assembles its own needle from), so it would need an allowlist — and an allowlist to dodge
    //     a guard is the suppression pattern, not a fix. The residual is stated instead. It is bounded by
    //     the OTHER half of this test: `--validate-only` is appended by `measure_pair` and the script
    //     exits before any build or cloud call under it, so reaching the paid section takes a deliberate
    //     re-implementation of the invocation, not an accident.
    let needle = concat!("scripts/", "measure-cloud-pair", ".sh");
    let mut sites: Vec<String> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    let bench = Path::new(env!("CARGO_MANIFEST_DIR"));
    let core = bench
        .parent()
        .expect("the bench crate has a workspace parent")
        .join("conclave-core");
    for root in [
        bench.join("tests"),
        bench.join("src"),
        core.join("tests"),
        core.join("src"),
    ] {
        collect_rust_sources(&root, &mut files);
    }
    assert!(
        files.len() > 100,
        "the scan found only {} Rust sources across bench/{{tests,src}} and conclave-core/{{tests,src}} — \
         an empty or truncated walk (a moved crate, a renamed directory) would make this guard vacuous, \
         and it must fail LOUDLY rather than pass over nothing",
        files.len()
    );
    for file in &files {
        let source = std::fs::read_to_string(file).unwrap_or_else(|e| panic!("{} readable: {e}", file.display()));
        for (index, line) in source.lines().enumerate() {
            if !line.trim_start().starts_with("//") && line.contains(needle) {
                sites.push(format!("{}:{}", file.display(), index + 1));
            }
        }
    }
    assert_eq!(
        sites.len(),
        1,
        "the launcher script path must be NAMED at exactly ONE code site in the whole workspace — the \
         `LAUNCHER_REL` const, which only `measure_pair` reads and which appends --validate-only. Any \
         other site could invoke the script's PAID section from a plain `cargo test`, which is how two \
         c7g.xlarge instances, a security group, a placement group and a key pair got created during \
         this slice. Sites found:\n  {}",
        sites.join("\n  ")
    );
}

/// Every `.rs` source under `dir`, recursively — the walk [`assert_no_test_can_launch_a_paid_pair`]
/// scans. A separate function so the scan's own body carries no literal that could self-match.
fn collect_rust_sources(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_rust_sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// PROVES (**rule 7, the third bind on box B's wait regime**): the committed pair launcher PINS box B's
/// wait regime to the ratified value and passes it EXPLICITLY on the peer's command line.
///
/// This is the bind the peer's own two tests (`l41b_follower_peer.rs`: the default regime, and the
/// fail-closed value) cannot make. Both could be correct while the LAUNCHER passed `backoff` — or passed
/// nothing at all and inherited a default that a later edit moves. It lives in THIS file because it is a
/// claim about a committed script, and because only this file may name the launcher's path (see
/// [`LAUNCHER_REL`]).
///
/// ANTI-FAKE: the expected value is [`RATIFIED_PEER_IDLE`], a literal in this file, so the launcher is
/// held against the DESIGN rather than against whatever it currently says. Mutation-proven: pinning
/// `backoff` reds it, and deleting the `--idle` argument from box B's invocation reds it.
#[test]
fn the_pair_launcher_pins_and_passes_the_ratified_peer_idle_regime() {
    let text = std::fs::read_to_string(repo_root().join(LAUNCHER_REL)).expect("the launcher must be readable");

    assert!(
        text.contains(&format!("PEER_IDLE=\"{RATIFIED_PEER_IDLE}\"")),
        "the launcher must PIN box B's wait regime to the ratified `{RATIFIED_PEER_IDLE}`: the campaign's \
         D4 basis `tcp-crossnode-rt` has a peer that blocks in `read_exact` and is kernel-woken, so a \
         parked peer would add up to 1 ms of arrival-blind park to a p99.9 of 68-86 us — invisibly to \
         both D4 axes, since at saturation the ladder never escalates"
    );
    // ★ The two halves must be JOINED. ★ Asserting "PEER_IDLE is pinned" and "some line passes --idle"
    // separately leaves a hard-coded `--idle backoff` on box B's line passing both: the pin would be
    // decorative and the invocation would contradict it. So the invocation must pass the VARIABLE.
    assert!(
        text.lines()
            .any(|line| line.contains("./conclave-follower") && line.contains("--idle \"$peer_idle\"")),
        "the launcher must pass `--idle \"$peer_idle\"` EXPLICITLY on box B's command line — the forwarded \
         VARIABLE, not a literal — rather than rely on the binary's default. The regime a curve was \
         recorded under has to be stamped in the invocation (and hence in provenance), or a later change \
         to the default silently re-labels every past recording; and a hard-coded literal there would \
         make the `PEER_IDLE` pin above decorative"
    );
    // …and the third link: `$peer_idle` inside the remote heredoc must be the PINNED `$PEER_IDLE`, quoted
    // through `printf %q`. Without this the chain is pin -> ??? -> invocation, and the middle could carry
    // anything.
    assert!(
        text.contains("q_pidle=\"$(printf %q \"$PEER_IDLE\")\""),
        "the launcher must forward the PINNED `$PEER_IDLE` into box B's remote heredoc via `printf %q`, so \
         the variable the invocation reads is the variable the pin sets"
    );
}

// ─── L41B-010 — a committed baseline may not land WITHOUT a `just ci` gate line ──────────────────────

/// PROVES (**forbidden-pattern 7, made executable**): every LIVE committed baseline is named as a
/// `--candidate` by a `drift-gate` invocation in the `ci:` recipe.
///
/// # The hole this closes
///
/// `l41b_committed_baselines_untouched.rs::every_drift_gate_invocation_the_ci_recipe_names_passes…`
/// EXECUTES whatever gate lines the recipe contains, so a line that is added is checked. Nothing asserted
/// that a baseline **has** one. A recorded curve landing in `bench/baselines/` with no gate line is
/// SPEC §11's definitional non-goal — a layer published without its drift verdict — and the whole suite
/// stays green, because there is simply one fewer invocation to run. That is exactly the shape Commit B
/// will be in a position to create: it lands `repl-ack-rt.json` and `session-tcp-repl-rt.json`, and if it
/// forgets their `--prior-layer` lines the campaign publishes two ungated layers.
///
/// # What counts as LIVE
///
/// A baseline whose filename has exactly ONE `.` (`tcp-crossnode-rt.json`). The preserved historical
/// artifacts carry a slice tag before the extension (`session-tcp-rt.L3.1a-session1.json`,
/// `framed-ring-rt.L1-session1-prefind19-breach.json`) — they are kept for D3 traceability and are
/// deliberately NOT gated, since each is a superseded recording of a metric whose live file IS gated.
///
/// ANTI-FAKE: the recipe is READ, never mirrored, so the rule binds whatever `ci:` actually says; and the
/// non-vacuity assertions (at least eight live baselines, at least eight `--candidate` names) mean an
/// empty or truncated extraction fails loudly instead of passing with nothing to check.
#[test]
fn every_live_committed_baseline_is_gated_by_a_ci_recipe_invocation() {
    let justfile = repo_root().join("justfile");
    let recipe = std::fs::read_to_string(&justfile)
        .unwrap_or_else(|error| panic!("{} must be readable: {error}", justfile.display()));

    // Every `--candidate <path>` the `ci:` recipe names, as a bare file name.
    let mut candidates: BTreeSet<String> = BTreeSet::new();
    let mut in_ci = false;
    for line in logical_lines(&recipe) {
        let trimmed = line.trim_end();
        if trimmed.trim_start().is_empty() {
            continue;
        }
        if !(trimmed.starts_with(' ') || trimmed.starts_with('\t')) {
            in_ci = trimmed.trim_start().starts_with("ci:");
            continue;
        }
        if !in_ci {
            continue;
        }
        let words: Vec<&str> = trimmed.split_whitespace().collect();
        for (index, word) in words.iter().enumerate() {
            if *word == "--candidate"
                && let Some(path) = words.get(index + 1)
                && let Some(name) = path.rsplit('/').next()
            {
                candidates.insert(name.to_string());
            }
        }
    }
    assert!(
        candidates.len() >= 8,
        "only {} `--candidate` names were extracted from the `ci:` recipe — the extraction, not the \
         recipe, is what is broken",
        candidates.len()
    );

    let dir = repo_root().join("bench/baselines");
    let mut live: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{} readable: {e}", dir.display())) {
        let name = entry.expect("dir entry").file_name().to_string_lossy().into_owned();
        if name.ends_with(".json") && name.matches('.').count() == 1 {
            live.push(name);
        }
    }
    live.sort();
    assert!(
        live.len() >= 8,
        "only {} live baselines were found under bench/baselines/ — the scan is broken",
        live.len()
    );

    let ungated: Vec<&String> = live.iter().filter(|name| !candidates.contains(*name)).collect();
    assert!(
        ungated.is_empty(),
        "these committed baselines have NO `drift-gate --candidate` line in the `ci:` recipe, so they are \
         published with no drift verdict — SPEC §11's definitional non-goal, and the suite would stay \
         green because there is simply one fewer invocation to run. Add the layer's gate line (a LAYER \
         takes `--prior-layer <its basis>`; a peer FLOOR takes the honest NoBaseline form):\n  {}",
        ungated
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join("\n  ")
    );
}

/// PROVES (**FIND-N-6**): the ratified per-rate warmup is the SAME number in all three places that state
/// it — `floor.rs`'s `const WARMUP` (the authority the measured binary actually uses), the launcher's
/// `FLOOR_WARMUP` (its `$0` projections), and [`RATIFIED_FLOOR_WARMUP`] (this file's expectation).
///
/// ANTI-FAKE: it reads the two SOURCES rather than any computed value, because the capacity binder's
/// equality is mathematically blind to this constant — it appears on both sides. The declarations are
/// matched verbatim, so a moved value cannot satisfy them. Mutation-proven both ways: changing
/// `floor.rs`'s `WARMUP` to 1024 reds this, and changing the launcher's `FLOOR_WARMUP` to 1024 reds this
/// (and the capacity binder as well, since that one is not blind to the launcher's copy).
#[test]
fn the_ratified_floor_warmup_is_the_same_number_in_all_three_places() {
    let floor_src = std::fs::read_to_string(repo_root().join("bench/src/bin/floor.rs"))
        .expect("floor.rs must be readable — it is the authority for the warmup default");
    let expected_decl = format!("const WARMUP: u64 = {RATIFIED_FLOOR_WARMUP};");
    assert!(
        floor_src.contains(&expected_decl),
        "`floor.rs` must declare `{expected_decl}`. It is the value the MEASURED binary uses (`--warmup` \
         defaults to it), so if it moves, the launcher's $0 capacity pre-flight and box A's own refusal \
         compute different requirements — the disagreement the pre-flight exists to prevent. Update \
         RATIFIED_FLOOR_WARMUP and the launcher's FLOOR_WARMUP together, deliberately"
    );

    let launcher_src = std::fs::read_to_string(repo_root().join(LAUNCHER_REL)).expect("the launcher must be readable");
    // A trimmed LINE EQUALITY, never a bare `contains` of the assignment: a substring check is
    // UNTERMINATED, so a launcher setting the warmup to 5120 would satisfy a check written for 512 — and
    // the sentence below claims a moved value cannot satisfy it. (Worded without reproducing the broken
    // call verbatim, so a mechanical sweep for that call reports the DEFECT and not this record of it.)
    let expected_assignment = format!("FLOOR_WARMUP={RATIFIED_FLOOR_WARMUP}");
    assert!(
        launcher_src.lines().any(|line| line.trim() == expected_assignment),
        "the pair launcher must set `{expected_assignment}` — it mirrors floor's per-rate warmup into BOTH \
         its wall-clock projection and its capacity pre-flight, and a mirror nothing binds to its source \
         is a rule-7 gap"
    );
}

/// PROVES (**FIND-N-4**): the launcher's `$0` capacity pre-flight — a MIRROR of
/// `repl_log_capacity_for_sweep` re-stated in shell, never a call to it — computes the SAME requirement, so
/// the cheap check in front of the paid one cannot disagree with it.
///
/// # Why this needs an oracle and not just a comment
///
/// There are now TWO implementations of one arithmetic: the authoritative Rust one that box A enforces
/// against box B's ANNOUNCED region, and a shell copy that refuses before any instance exists. A shell
/// copy that under-computes lets exactly the configuration it exists to catch through to a paid box; one
/// that over-computes refuses legitimate campaigns. Rule 7's shape: "the launcher says X" and "the harness
/// says X" are two different facts until something checks them against each other.
///
/// ANTI-FAKE: the expectation comes from the REAL `repl_log_capacity_for_sweep`, and the launcher's number
/// is read out of its own `[0/8] capacity projection` line — the value it actually compares against — not
/// re-derived here.
///
/// # ★ Which mirrored constant could this be blind to? (rule 1 — write the ratio) ★
///
/// The mirror re-states FIVE constants (FIND-5-8): `30` and `50 000` (the `samples_for_rate` branches),
/// `512` (floor's per-rate `WARMUP`), `24` (`COMMAND_FRAME_BYTES`) and `65 536`
/// (`LOG_CAPACITY_SLACK_BYTES`). The assertion is an EQUALITY of totals, so a constant is invisible to it
/// only if it cancels — and none can, because the quantity is
/// `Σ_rates (512 + samples_for_rate(r, n)) × 24 + 65 536` on BOTH sides:
///
///  * `24` and `65 536` are a factor and an additive term of the whole sum — no grid makes either drop out;
///  * `512` is added once per rate, so any change moves the total by `24 × |grid|`;
///  * `30` and `50 000` sit on opposite sides of a `max`, so each is only visible on grids that select its
///    branch. The three grids below therefore select **all three** branches deliberately: `500`/`1000`
///    take the `50 000` floor, `3000`/`6000` take `rate × 30`, and `10 000`/`20 000`/`30 000` hit the
///    `--n` ceiling. A one-branch grid would leave the other constant free to drift silently, which is
///    precisely the "the check is mathematically invariant to the error it is said to catch" failure.
///
/// MEASURED, not reasoned: dropping the warmup term from the shell reds this; dropping the slack term
/// reds this.
#[test]
fn the_launcher_capacity_preflight_agrees_with_the_harness_arithmetic() {
    for grid in [
        vec![1000u64, 3000, 6000, 10000],
        vec![500u64, 1000, 3000, 6000, 10000],
        vec![1000u64, 3000, 6000, 10000, 20000, 30000],
    ] {
        let csv = grid.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        // The launcher's defaults, mirrored: `--n 200000` and floor's per-rate warmup.
        let expected = conclave_bench::probes::repl::repl_log_capacity_for_sweep(&grid, 200_000, RATIFIED_FLOOR_WARMUP);

        let (ok, text) = measure_pair(&["--cell", "repl-ack", "--out", "/dev/null", "--rates", &csv]);
        assert!(
            ok,
            "the launcher must accept this grid so its projection is printed.\n{text}"
        );
        let reported: usize = text
            .lines()
            .find_map(|line| line.split("sweep appends ").nth(1))
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_else(|| panic!("the launcher must print its capacity projection.\n{text}"))
            .parse()
            .expect("the projected byte count must parse");
        assert_eq!(
            reported, expected,
            "the launcher's $0 capacity pre-flight ({reported} bytes) must equal what \
             `repl_log_capacity_for_sweep` computes ({expected} bytes) for grid {grid:?}. A shell copy \
             that under-computes lets the very configuration it exists to catch reach a PAID box; one \
             that over-computes refuses legitimate campaigns.\n{text}"
        );
    }
}

/// PROVES (**W-4**): the launcher's ONE `$0` capacity pre-flight is correct for **cell 2 as well**, whose
/// real requirement is computed by a SECOND, INDEPENDENT implementation.
///
/// # The gap this closes
///
/// The launcher computes one number and applies it to every cell. Cell 1's requirement comes from
/// `repl_log_capacity_for_sweep` (bound above); **cell 2's comes from `session_log_capacity_for_sweep`**,
/// reached through `floor --probe session --follower-peer` → the spawned child's `--log-capacity` →
/// `dial_follower_peer`'s refusal against box B's announcement. The two Rust functions are numerically
/// identical today — both `Σ_rates (warmup + samples_for_rate(rate, n)) × 24 + 65 536`, each with its own
/// private `COMMAND_FRAME_BYTES = 24` — and NOTHING bound them to each other. If either drifted, the free
/// pre-flight would silently disagree with cell 2's requirement and the failure would land on box A after
/// two paid instances exist: exactly the outcome the pre-flight was added to prevent.
///
/// # Why BOTH halves are needed
///
/// **(a) through the real launcher, for the session-repl cell** — this is the path an operator actually
/// runs. But cell 2's grid is constrained: the B3 guard requires ≥2 rates shared with its D4 basis
/// `session-tcp-rt`, whose committed grid is `10000,50000`, and BOTH of those hit the `--n` ceiling
/// branch of `samples_for_rate`. So the launcher-executed arm can only ever exercise ONE of the three
/// branches — it cannot, by construction, detect a drift confined to the `50 000` floor or the `rate × 30`
/// branch.
/// **(b) the two Rust functions against each other, over branch-covering grids** — which is what closes
/// that hole, and it is the half that attributes a failure to a function rather than to the shell.
#[test]
fn the_capacity_preflight_is_also_correct_for_the_cell_two_requirement() {
    use conclave_bench::probes::repl::repl_log_capacity_for_sweep;
    use conclave_bench::probes::session_tcp::session_log_capacity_for_sweep;

    // (a) The real launcher, the real session-repl cell. Both legal grids over the basis's rates.
    for grid in [vec![10_000u64, 50_000], vec![50_000u64, 10_000]] {
        let csv = grid.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
        let expected = session_log_capacity_for_sweep(&grid, 200_000, RATIFIED_FLOOR_WARMUP);

        let (ok, text) = measure_pair(&["--cell", "session-repl", "--out", "/dev/null", "--rates", &csv]);
        assert!(ok, "the launcher must accept this cell-2 grid.\n{text}");
        let reported: usize = text
            .lines()
            .find_map(|line| line.split("sweep appends ").nth(1))
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_else(|| panic!("the launcher must print its capacity projection.\n{text}"))
            .parse()
            .expect("the projected byte count must parse");
        assert_eq!(
            reported, expected,
            "the launcher's $0 pre-flight ({reported} bytes) must equal what CELL 2's own requirement \
             `session_log_capacity_for_sweep` computes ({expected} bytes) for grid {grid:?} — the \
             launcher applies ONE number to both cells, and cell 2's is a different implementation.\n{text}"
        );
    }

    // (b) The two implementations against each other, over grids selecting ALL THREE `samples_for_rate`
    //     branches — coverage the launcher's cell-2 arm structurally cannot reach.
    for grid in [
        vec![500u64, 1000],                             // the 50_000 sample FLOOR
        vec![3000u64, 6000],                            // the rate × 30 branch
        vec![10_000u64, 50_000],                        // the --n CEILING
        vec![500u64, 1000, 3000, 6000, 10_000, 50_000], // all three at once
    ] {
        for (n, warmup) in [(200_000u64, RATIFIED_FLOOR_WARMUP), (3_000u64, 0), (1_000_000u64, 64)] {
            assert_eq!(
                session_log_capacity_for_sweep(&grid, n, warmup),
                repl_log_capacity_for_sweep(&grid, n, warmup),
                "the cell-1 and cell-2 capacity arithmetics must agree for grid {grid:?} (n={n}, \
                 warmup={warmup}). They are two independent implementations of one requirement, and the \
                 launcher computes ONE number for both cells — so a drift between them makes the $0 \
                 pre-flight wrong for exactly one cell, discovered only after two paid instances exist"
            );
        }
    }
}
