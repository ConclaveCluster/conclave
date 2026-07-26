#![cfg(unix)]
//! L4.1b **AC10** — ★ THE CO-EQUAL DRIFT ORACLE FOR THIS OFFLINE SLICE. ★
//!
//! Commit A adds MEASUREMENT CAPABILITY and must not perturb a single committed number
//! (`deploy/l4/L4.1b-RIG-DESIGN.md` §6 AC10). There is no paid recording in this commit, so the slice's
//! drift budget is not a new curve — it is the **preservation** of every curve already committed:
//!
//!  * every committed baseline file is BYTE-UNTOUCHED (a content digest, not a "looks plausible" check);
//!  * the two baselines this slice's cells will be diffed against — `session-tcp-rt.json` (cell 2's D4
//!    basis) and `tcp-crossnode-rt.json` (cell 1's) — additionally carry their load-bearing gated numbers
//!    as LITERALS, so a reader sees exactly which figures are protected;
//!  * every `drift-gate` invocation the `justfile`'s `ci:` recipe names still PASSES against the
//!    committed files — the executable half of *"`just ci` stays green"*, run from the real recipe rather
//!    than a hand-written mirror (rule 7: *"the plan says X" and "the code does X" are two different
//!    facts*);
//!  * and that gate demonstrably HAS TEETH: the same invocations must FAIL against a doctored candidate.
//!
//! # Why a digest and not just the numbers
//!
//! The design's claim is "byte-untouched", and a numeric spot-check is not that: a re-serialization that
//! preserved the gated fields while dropping provenance, renaming a metric, or re-ordering the curve
//! would pass a numbers-only check and silently change what every future diff means. The digest is the
//! whole file. **A pinned digest is a TRIPWIRE, not a lock:** the correct response to a red here is to
//! ask *"why did this offline slice touch a committed measurement?"* — updating the constant is a
//! reviewable, deliberate, one-line diff a process reviewer sees, which is exactly the property rule 1b
//! asks for.
//!
//! A file NOT in the pinned table is not an error (Commit B legitimately adds `repl-ack-rt.json`); a
//! pinned file that is MISSING or CHANGED is.
//!
//! This file compiles and runs at HEAD — it is the one member of the L4.1b suite that must be GREEN
//! before the implementer starts, and must still be green after.

use std::path::{Path, PathBuf};
use std::process::Command;

use conclave_bench::drift::{self, RunArtifact};

/// The repository root (`bench/..`).
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// FNV-1a 64 over the file's bytes — a dependency-free content digest (D9: no crate for a five-line
/// checksum whose only job is to notice that a byte moved).
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// ★ THE PINNED COMMITTED MEASUREMENTS ★ — `(file, byte length, FNV-1a-64 digest)` as of the L4.1a tip
/// (`c5122c1`), the baseline this offline slice must leave untouched. Every one of these is a D10
/// two-stage recording (or a preserved historical artifact kept for D3 traceability); none of them may
/// move because a harness gained a new probe.
const PINNED_BASELINES: &[(&str, usize, u64)] = &[
    ("fdatasync-page-write.json", 948, 0x7674_0606_d819_5461),
    (
        "fdatasync-page-write.s0.3-session1-predrop.json",
        1034,
        0x025e_0860_3f07_94b4,
    ),
    (
        "framed-ring-rt.L1-session1-prefind19-breach.json",
        1572,
        0x8eb3_9be2_3564_7928,
    ),
    ("framed-ring-rt.json", 1558, 0xc938_f372_c036_6f7b),
    ("inproc-ring-rt.json", 1104, 0x00a1_5092_10ab_f609),
    ("log-apply-rt.L2-backoff-disclosed.json", 1578, 0xbdea_0c4c_3039_faca),
    ("log-apply-rt.json", 1564, 0xeafb_7efc_e0da_f4e3),
    ("session-tcp-rt.L3.1a-session1.json", 896, 0xf03e_81bf_412a_a342),
    ("session-tcp-rt.json", 891, 0xbf5e_e8a8_730c_3f90),
    ("shm-ipc-rt.json", 1308, 0x4984_fb88_89d7_d9f8),
    ("shm-ipc-rt.s0.4-session1.json", 1307, 0xfead_f6b4_4236_72e4),
    ("tcp-crossaz-rt.json", 1039, 0x0ad8_9223_61bc_197c),
    ("tcp-crossnode-rt.json", 1512, 0xe495_46f9_3eec_a862),
    ("tcp-loopback-rt.L3.0-session1.json", 891, 0x181a_642e_9071_a54d),
    ("tcp-loopback-rt.json", 891, 0x93f4_f990_243c_b7da),
    ("udp-loopback-rt.json", 895, 0xf8c9_b20f_48f3_7f13),
];

/// PROVES (**AC10**, byte-untouched): every committed baseline file is byte-for-byte what it was before
/// this slice — same length, same content digest.
///
/// ANTI-FAKE: the digest covers the WHOLE file, so a re-serialization that preserved the gated
/// percentiles but changed provenance, key order, or formatting is caught — those changes are silent to
/// a numbers-only check yet change what every future diff and every D10 re-record means. The length is
/// pinned beside the digest so a failure message tells a reader immediately whether the file grew,
/// shrank, or merely changed.
#[test]
fn every_committed_baseline_is_byte_untouched_by_this_offline_slice() {
    let dir = repo_root().join("bench/baselines");
    let mut drifted: Vec<String> = Vec::new();
    for (name, expected_len, expected_digest) in PINNED_BASELINES {
        let path = dir.join(name);
        let bytes = std::fs::read(&path).unwrap_or_else(|error| {
            panic!(
                "the committed baseline {} must exist and be readable: {error}. A committed measurement \
                 is never deleted or moved by a harness slice",
                path.display()
            )
        });
        let digest = fnv1a64(&bytes);
        if bytes.len() != *expected_len || digest != *expected_digest {
            drifted.push(format!(
                "{name}: expected {expected_len} bytes / digest 0x{expected_digest:016x}, found {} bytes \
                 / digest 0x{digest:016x}",
                bytes.len()
            ));
        }
    }
    assert!(
        drifted.is_empty(),
        "★ A COMMITTED MEASUREMENT CHANGED. ★ This offline slice adds measurement CAPABILITY and must not \
         perturb one committed number (AC10). Do not update the pin to make this pass without answering \
         WHY a harness commit touched a recorded D10 baseline — a re-record is a paid, two-stage \
         N=7xM=3 event with its own provenance, never a side effect.\n  {}",
        drifted.join("\n  ")
    );
}

/// PROVES (**AC10**, the two load-bearing bases named): the exact gated figures this slice's two cells
/// will be diffed against are unchanged — `session-tcp-rt` (cell 2's D4 basis) and `tcp-crossnode-rt`
/// (cell 1's).
///
/// ANTI-FAKE: these are the numbers a reviewer will compare a paid Commit-B curve against, written as
/// LITERALS so they are visible in this file rather than read back out of the artifact they pin. They are
/// deliberately redundant with the digest above: the digest says "nothing moved", this says "and HERE is
/// what must not move", so a reader of a future diff can see the stakes without opening the JSON.
#[test]
fn the_two_baselines_this_slice_will_be_diffed_against_carry_their_recorded_figures() {
    let dir = repo_root().join("bench/baselines");

    let session: RunArtifact =
        drift::load(&dir.join("session-tcp-rt.json")).expect("the committed session baseline must load");
    assert_eq!(session.metric, "session-tcp-rt");
    assert!(session.valid, "a committed baseline is a valid run");
    assert_eq!(
        session.max_throughput_ops_per_sec, 50_000,
        "cell 2's D4 throughput basis"
    );
    assert_eq!(
        session
            .curve
            .iter()
            .map(|point| (point.offered_ops_per_sec, point.p99, point.p99_9))
            .collect::<Vec<_>>(),
        vec![(10_000u64, 10_071u64, 10_463u64), (50_000, 9_559, 12_335)],
        "the committed `session-tcp-rt` (offered, p99, p99.9) triples are cell 2's D4 basis — the honest \
         price of the added replication duty is measured AGAINST these"
    );

    let crossnode: RunArtifact =
        drift::load(&dir.join("tcp-crossnode-rt.json")).expect("the committed cross-node floor must load");
    assert_eq!(crossnode.metric, "tcp-crossnode-rt");
    assert!(crossnode.valid, "a committed baseline is a valid run");
    assert_eq!(
        crossnode.max_throughput_ops_per_sec, 10_000,
        "cell 1's D4 throughput basis (the ~1/min-RTT ping-pong ceiling)"
    );
    assert_eq!(
        crossnode
            .curve
            .iter()
            .map(|point| (point.offered_ops_per_sec, point.p99, point.p99_9))
            .collect::<Vec<_>>(),
        vec![
            (1_000u64, 48_927u64, 70_335u64),
            (3_000, 50_047, 72_639),
            (6_000, 47_871, 68_415),
            (10_000, 53_375, 85_823),
        ],
        "the committed `tcp-crossnode-rt` (offered, p99, p99.9) triples are cell 1's D4 basis — everything \
         above this wire floor is priced as replication-layer overhead"
    );
}

// ─── AC10 — every `just ci` drift-gate invocation still passes, and still has teeth ──────────────────────

/// Join backslash-continued lines into ONE logical line (the `shell_invocations.rs` tokenizer's shape).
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

/// Extract the argument vectors of every `drift-gate` invocation inside the `justfile`'s `ci:` recipe —
/// READ FROM THE REAL RECIPE, never a hand-written mirror, so a gate line the implementer ADDS for the
/// replication layer is executed here too.
fn ci_recipe_gate_invocations() -> Vec<Vec<String>> {
    let justfile = repo_root().join("justfile");
    let text = std::fs::read_to_string(&justfile)
        .unwrap_or_else(|error| panic!("{} must be readable: {error}", justfile.display()));

    let mut invocations = Vec::new();
    let mut in_ci = false;
    for line in logical_lines(&text) {
        let trimmed = line.trim_end();
        if trimmed.trim_start().is_empty() {
            continue;
        }
        let indented = trimmed.starts_with(' ') || trimmed.starts_with('\t');
        if !indented {
            // A new top-level construct: the `ci:` recipe body ends here.
            in_ci = trimmed.trim_start().starts_with("ci:");
            continue;
        }
        if !in_ci || !trimmed.contains("drift-gate") {
            continue;
        }
        let Some((_prefix, args)) = trimmed.split_once(" -- ") else {
            continue;
        };
        invocations.push(args.split_whitespace().map(str::to_string).collect());
    }
    invocations
}

/// Invoke the REAL `drift-gate` binary with `args`, from the repo root (the recipe's paths are
/// repo-relative), returning `(exit-success, stdout+stderr)`.
fn drift_gate(args: &[String]) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_drift-gate"))
        .current_dir(repo_root())
        .args(args)
        .output()
        .expect("drift-gate must be invocable");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), text)
}

/// PROVES (**AC10**, *"`just ci` stays green"* — the executable half): every `drift-gate` invocation the
/// `ci:` recipe names PASSES against the committed baselines, today, from this repo's real files.
///
/// ANTI-FAKE: the invocations are EXTRACTED FROM THE COMMITTED RECIPE, not mirrored in the test — so a
/// gate line the implementer adds (the replication layer's, at Commit B) is executed here automatically,
/// and a line silently deleted from `ci:` shows up as a drop in the extracted count. The count and the
/// two named baselines are asserted so an empty or truncated extraction cannot pass vacuously. (This
/// executes the gate directly through `CARGO_BIN_EXE_drift-gate` rather than through `cargo run`, so no
/// nested cargo invocation contends with the test runner — the ARGUMENTS are the recipe's own.)
#[test]
fn every_drift_gate_invocation_the_ci_recipe_names_passes_against_the_committed_baselines() {
    let invocations = ci_recipe_gate_invocations();
    assert!(
        invocations.len() >= 10,
        "the `ci:` recipe names at least the ten committed drift-gate invocations (five peer floors, two \
         cross-node floors, L1, L2 and the L3.1a recomposed prior); only {} were extracted, so the \
         extraction — not the gate — is what is broken",
        invocations.len()
    );
    let all = invocations.concat().join(" ");
    for required in ["session-tcp-rt.json", "tcp-crossnode-rt.json"] {
        assert!(
            all.contains(required),
            "the extracted `ci:` invocations must include {required} — the two baselines this slice's \
             cells are diffed against. Extracted:\n{all}"
        );
    }

    let mut failures: Vec<String> = Vec::new();
    for args in &invocations {
        let (ok, text) = drift_gate(args);
        if !ok {
            failures.push(format!("drift-gate {}\n{text}", args.join(" ")));
        }
    }
    assert!(
        failures.is_empty(),
        "a `just ci` drift-gate invocation FAILED against the committed baselines. This offline slice adds \
         measurement capability and must leave every committed verdict green:\n{}",
        failures.join("\n")
    );
}

/// PROVES (**AC10**, the gate has TEETH on the committed baselines): every COMPARING `ci:` invocation
/// FAILS when its candidate is doctored past the D4 budget.
///
/// ANTI-FAKE: without this, the test above would pass identically against a gate that exits 0 for
/// everything — *"a false rationale is WORSE than no check"* (rule 1). Each comparing invocation is
/// re-run with its `--candidate` replaced by a copy whose p99.9 is 5x and whose max throughput is a
/// quarter, and must fail. The NoBaseline invocations are excluded BY CONSTRUCTION (they ignore the
/// numbers — a NoBaseline pass is an honest "nothing to diff yet", and pretending it has D4 teeth would
/// be exactly the false rationale rule 1 forbids); their own tooth is that they refuse an INVALID
/// candidate, which the floor-probe family already asserts.
#[test]
fn the_ci_drift_gate_invocations_fail_on_a_doctored_candidate() {
    let comparing: Vec<Vec<String>> = ci_recipe_gate_invocations()
        .into_iter()
        .filter(|args| {
            args.iter()
                .any(|arg| arg == "--baseline" || arg == "--prior-layer" || arg == "--recomposed-transport")
        })
        .collect();
    assert!(
        !comparing.is_empty(),
        "the `ci:` recipe must contain at least one COMPARING drift-gate invocation (L1 cross-layer, L2 \
         + composed floor, L3.1a recomposed prior) — otherwise nothing in `just ci` renders a D4 verdict \
         at all"
    );

    for args in &comparing {
        let index = args
            .iter()
            .position(|arg| arg == "--candidate")
            .unwrap_or_else(|| panic!("every drift-gate invocation carries --candidate: {args:?}"));
        let candidate = repo_root().join(&args[index + 1]);
        let mut doctored: RunArtifact =
            drift::load(&candidate).unwrap_or_else(|error| panic!("{} must load: {error:?}", candidate.display()));
        for point in &mut doctored.curve {
            point.p99_9 = point.p99_9.saturating_mul(5);
        }
        doctored.max_throughput_ops_per_sec /= 4;
        let doctored_path = std::env::temp_dir().join(format!(
            "conclave-l41b-doctored-{}-{}.json",
            std::process::id(),
            doctored.metric
        ));
        std::fs::write(
            &doctored_path,
            serde_json::to_string(&doctored).expect("artifact must serialize"),
        )
        .expect("the doctored candidate must write");

        let mut doctored_args = args.clone();
        doctored_args[index + 1] = doctored_path.to_string_lossy().into_owned();
        let (ok, text) = drift_gate(&doctored_args);
        let _ = std::fs::remove_file(&doctored_path);
        assert!(
            !ok,
            "the `ci:` invocation `drift-gate {}` PASSED with a candidate whose p99.9 is 5x and whose \
             throughput is a quarter of the committed one. A gate that cannot fail is not a co-equal \
             oracle — the green in the test above would mean nothing.\n{text}",
            args.join(" ")
        );
    }
}
