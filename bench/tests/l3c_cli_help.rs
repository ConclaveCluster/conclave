//! L3.C-3 R2 fix — **FIND-2-1: `--help` MUST exit 0.** The campaign's pre-flight probes the gate with
//! `l3c-verify --help`; if that exits non-zero the smoke and the matrix runner both die at pre-flight, on a
//! perfectly healthy binary, before a single geometry runs.
//!
//! > `run-matrix.sh:635` and `smoke.sh:174` run `l3c-verify --help >/dev/null`. The gate's arg parser reads
//! > `(flag, value)` pairs, so `--help` has no value ⇒ `Err("--help requires a value")` ⇒ exit 1 ⇒ `set -e`
//! > kills the smoke ⇒ no `preflight-ok.json` ⇒ the matrix refuses to start. **The campaign cannot run at
//! > all.** A rule-2 violation, in the round that headlined rule 2.
//!
//! This is a FIX ORACLE: it is RED at HEAD because `--help` is not a recognised fast-path in either binary,
//! and it goes green only when the implementer adds a real `--help`/`-h` ⇒ usage + exit 0 BEFORE the
//! pair-parsing loop.
//!
//! ANTI-FAKE — a `--help` that exits 0 must not be an empty `fn main() {}` that exits 0 for ANYTHING. Each
//! arm carries a POSITIVE CONTROL: a KNOWN-BAD flag on the SAME binary must exit NON-zero. So the only way
//! to make this green is a parser that REJECTS garbage AND recognises `--help` — which is exactly the
//! behaviour FIND-2-1 requires, and nothing weaker.

use std::process::{Command, Output};

/// Run a project binary with `args`, returning its captured output.
fn run(bin: &str, args: &[&str]) -> Output {
    Command::new(bin)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{bin} must be invocable: {e}"))
}

/// The combined stdout+stderr of an invocation, for the "prints usage" assertion (a usage banner may go to
/// either stream, and the test must not care which).
fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// A flag no binary in this workspace defines — the positive control that proves a `--help` exit 0 is a
/// RECOGNISED fast-path and not "this binary exits 0 for every argument".
const KNOWN_BAD_FLAG: &str = "--zzz-not-a-real-flag";

/// Assert `bin --help` (and, for the help arm, `bin -h`) exits 0 and prints a usage banner, while the SAME
/// binary rejects a known-bad flag with a non-zero exit.
fn assert_help_exits_zero_with_usage(bin: &str, help_flags: &[&str]) {
    // POSITIVE CONTROL FIRST: the parser must actually reject garbage. Without this arm a stub that exits 0
    // for everything would satisfy the `--help` arm below — the classic "fail-closed test that passes for
    // the wrong reason" trap, mirrored.
    let bad = run(bin, &[KNOWN_BAD_FLAG]);
    assert!(
        !bad.status.success(),
        "{bin} {KNOWN_BAD_FLAG} must exit NON-ZERO: `--help` exiting 0 only means something if the parser \
         rejects flags it does not recognise. A binary that exits 0 for any argument is not a gate with a \
         help fast-path, it is a stub; got: {}",
        text(&bad)
    );

    for flag in help_flags {
        let output = run(bin, &[flag]);
        assert!(
            output.status.success(),
            "`{bin} {flag}` must EXIT 0. The campaign's pre-flight runs `{bin} --help` as an EXISTENCE probe \
             (run-matrix.sh:635, smoke.sh:174); a non-zero exit there kills the smoke under `set -e`, no \
             PREFLIGHT-OK receipt is written, and the matrix refuses to start — the whole campaign aborts on \
             a healthy binary (FIND-2-1). `--help` must be a recognised fast-path handled BEFORE the \
             (flag, value) pair loop, never a flag whose missing value is an error; got exit {:?}:\n{}",
            output.status.code(),
            text(&output)
        );
        assert!(
            text(&output).to_lowercase().contains("usage"),
            "`{bin} {flag}` must PRINT a usage banner (it is a help flag, and an operator who ran it asked to \
             see how to invoke the tool); got:\n{}",
            text(&output)
        );
    }
}

/// PROVES (**FIND-2-1**): `l3c-verify --help` and `-h` exit 0 and print usage — so the pre-flight existence
/// probe the whole campaign gates on does not abort on a healthy gate.
///
/// RED at HEAD: the gate's parser grabs `args[index + 1]` as the value BEFORE matching the flag, so `--help`
/// (no following value) returns `Err("--help requires a value")` and the binary exits 1.
#[test]
fn l3c_verify_help_and_short_help_exit_zero_and_print_usage() {
    assert_help_exits_zero_with_usage(env!("CARGO_BIN_EXE_l3c-verify"), &["--help", "-h"]);
}

/// PROVES (**FIND-2-1, the producer half**): `l3c-hostfacts --help` exits 0 and prints usage.
///
/// The collector's parser treats an unrecognised token as `unexpected argument`, so `--help` exits 1 today.
/// A collector that cannot answer `--help` cannot be probed for existence the way the gate is, and the same
/// pre-flight-abort class applies to any script that checks it.
#[test]
fn l3c_hostfacts_help_exits_zero_and_prints_usage() {
    assert_help_exits_zero_with_usage(env!("CARGO_BIN_EXE_l3c-hostfacts"), &["--help"]);
}
