#![cfg(unix)]
//! L5.0 **AC7** — ★ THE CO-EQUAL DRIFT ORACLE FOR THIS OFFLINE SLICE. ★
//!
//! L5.0 changes the client path's apply bound and records **no new baseline and no new `just ci` line**
//! (`deploy/l5/L5-LAYER-DESIGN.md` §4). A slice on a measured path still owes SPEC §6's co-equal drift
//! oracle, and with no new curve to diff the honest form is **PRESERVATION** — in the shape L4.1b's AC10
//! established:
//!
//!  1. every committed baseline file is BYTE-UNTOUCHED (a whole-file content digest, not a "the numbers
//!     look plausible" check);
//!  2. every `drift-gate` invocation the `justfile`'s `ci:` recipe NAMES still PASSES against the
//!     committed files — extracted from the REAL recipe, executed for real (rule 7: *"the plan says X"*
//!     and *"the code does X"* are two different facts);
//!  3. and that gate demonstrably HAS TEETH: the same comparing invocations must FAIL against a doctored
//!     candidate. Without (3), (1) and (2) pass identically against a gate that exits 0 for everything —
//!     and a false rationale is worse than no check (CLAUDE.md rule 1).
//!
//! # ★ Why preservation is the RIGHT oracle here, and not a dodge (claim-register row 3) ★
//!
//! Every committed baseline was recorded on a SINGLE-NODE geometry. Design §2.2's degeneracy argument
//! says a configured single-node cluster has `k = quorum_threshold(1) = (1 >> 1) + 1 = 1` and
//! `positions = { append_position }`, so the 1st largest IS `append_position` — **quorum-of-one is
//! leader-local commit, through the same code path, by arithmetic and not by a special case.** The
//! executable consequence of that claim is exactly this file: if the arithmetic holds, every committed
//! drift verdict must still pass byte-identically; if the implementer reaches for a special case
//! (`if members == 1 { … }`) or perturbs a recorded number, this is what catches it.
//!
//! **A pinned digest is a TRIPWIRE, not a lock.** The correct response to a red here is to ask *"why did
//! this offline slice touch a committed measurement?"* — updating a constant is a reviewable, deliberate,
//! one-line diff a process reviewer sees, which is precisely the property rule 1b asks for. A file NOT in
//! the pinned table is not an error (a later slice legitimately adds one); a pinned file that is MISSING
//! or CHANGED is.
//!
//! ★ THIS FILE COMPILES AND PASSES AT HEAD. ★ It is the one member of the L5.0 Step-2 suite that must be
//! GREEN before the implementer starts and must still be green after — a baseline the process reviewer
//! can run at any point in the loop.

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

/// ★ THE PINNED COMMITTED MEASUREMENTS ★ — `(file, byte length, FNV-1a-64 digest)` as of the L4.1b tip
/// (`dbc233d`), the complete set this slice must leave untouched. Every one is a D10 two-stage recording
/// (or a preserved historical artifact kept for D3 traceability); none of them may move because a
/// consensus slice changed an apply bound.
///
/// This table STRICTLY EXTENDS L4.1b's (`l41b_committed_baselines_untouched.rs`) with the two baselines
/// that slice's PAID Commit B added — `repl-ack-rt.json` and `session-tcp-repl-rt.json` — which its own
/// pin, written before they existed, could not cover. The overlap is deliberate: two independent tables
/// pinning the same bytes is defence in depth, and the failure message names which file moved either way.
///
/// ★ ESTABLISHING A PIN IS NOT THE SAME MOVE AS UPDATING ONE — read this before touching a digest. ★ The
/// two rows above were pinned by READING the untouched HEAD bytes (`git status bench/baselines/` clean at
/// `dbc233d`) and recording what was already there; the sixteen inherited rows were verified against those
/// same bytes in the same run. That is a first observation of a file nothing had ever pinned. What the
/// failure message below refuses is the OTHER move: a pin that existed, a file that then MOVED, and a
/// digest edited to match the new bytes — at which point the constant has stopped being a tripwire and is
/// merely a record of the last thing that happened. If you are here because a row went red, you are in the
/// second case, and the question to answer is WHY a slice touched a recorded D10 measurement.
/// (The transient placeholder state this table passed through while being authored — a `0x0` digest
/// standing in for "not yet read" — is itself the rule-5 collapse the repo forbids: `absent` is not `0`.
/// A pin is only a pin once it carries an OBSERVED value, so a placeholder must never survive a commit;
/// this one did not, and the oracle has been green at HEAD since.)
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
    ("repl-ack-rt.json", 1517, 0x8ff5_1c94_125e_e6fe),
    ("session-tcp-repl-rt.json", 1068, 0x2ad8_8008_d3ff_2079),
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

/// PROVES (**AC7**, byte-untouched): every committed baseline file is byte-for-byte what it was before
/// this slice — same length, same content digest.
///
/// ANTI-FAKE: the digest covers the WHOLE file, so a re-serialization that preserved the gated
/// percentiles but changed provenance, key order, or formatting is caught — those changes are silent to
/// a numbers-only check yet change what every future diff and every D10 re-record means. The length is
/// pinned beside the digest so a failure tells a reader immediately whether the file grew, shrank, or
/// merely changed.
#[test]
fn every_committed_baseline_is_byte_untouched_by_the_l5_commit_slice() {
    let dir = repo_root().join("bench/baselines");
    let mut drifted: Vec<String> = Vec::new();
    for (name, expected_len, expected_digest) in PINNED_BASELINES {
        let path = dir.join(name);
        let bytes = std::fs::read(&path).unwrap_or_else(|error| {
            panic!(
                "the committed baseline {} must exist and be readable: {error}. A committed measurement \
                 is never deleted or moved by a consensus slice",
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
        "★ A COMMITTED MEASUREMENT CHANGED. ★ L5.0 records NO new baseline and must not perturb one \
         committed number (AC7 / claim-register row 3: quorum-of-one IS leader-local commit by \
         arithmetic, so every single-node curve must stand untouched). Do not update the pin to make this \
         pass without answering WHY a consensus commit touched a recorded D10 baseline — a re-record is a \
         paid, two-stage N=7xM=3 event with its own provenance, never a side effect.\n  {}",
        drifted.join("\n  ")
    );
}

/// PROVES (**AC7**, the bases the NEXT sub-slice will be diffed against are named and unchanged): the
/// exact gated figures of `session-tcp-repl-rt` and `repl-ack-rt` — the two terms of the recomposed
/// prior claim-register row 8 binds L5.2's D4 basis to — are what they were recorded as.
///
/// ANTI-FAKE: these are the numbers a reviewer will compare the L5.2 `session-tcp-commit-rt` curve
/// against, written as LITERALS so they are visible in this file rather than read back out of the
/// artifact they pin. They are deliberately redundant with the digest above: the digest says "nothing
/// moved", this says "and HERE is what must not move", so a reader of a future diff can see the stakes
/// without opening the JSON. Row 8 is the reason it matters: gating the client response on a majority
/// puts a full replication leg inside the round-trip, so L5.2's D4 basis MUST be these two composed —
/// against the raw `session-tcp-rt` baseline it would fail on physics the prior layer already priced.
#[test]
fn the_two_bases_the_next_sub_slice_recomposes_carry_their_recorded_figures() {
    let dir = repo_root().join("bench/baselines");

    let session_repl: RunArtifact = drift::load(&dir.join("session-tcp-repl-rt.json"))
        .expect("the committed replicating client-edge baseline must load");
    assert_eq!(session_repl.metric, "session-tcp-repl-rt");
    assert!(session_repl.valid, "a committed baseline is a valid run");
    assert_eq!(
        session_repl.max_throughput_ops_per_sec, 50_000,
        "the software term's D4 throughput basis"
    );
    assert_eq!(
        session_repl
            .curve
            .iter()
            .map(|point| (point.offered_ops_per_sec, point.p99, point.p99_9))
            .collect::<Vec<_>>(),
        vec![(10_000u64, 9_911u64, 10_407u64), (50_000, 10_039, 13_935)],
        "the committed `session-tcp-repl-rt` (offered, p99, p99.9) triples — the client-edge term of \
         L5.2's recomposed prior (claim-register row 8)"
    );

    let repl_ack: RunArtifact =
        drift::load(&dir.join("repl-ack-rt.json")).expect("the committed replication-ack baseline must load");
    assert_eq!(repl_ack.metric, "repl-ack-rt");
    assert!(repl_ack.valid, "a committed baseline is a valid run");
    assert_eq!(
        repl_ack.max_throughput_ops_per_sec, 10_000,
        "the replication leg's D4 throughput basis (the ~1/min-RTT ping-pong ceiling)"
    );
    assert_eq!(
        repl_ack
            .curve
            .iter()
            .map(|point| (point.offered_ops_per_sec, point.p99, point.p99_9))
            .collect::<Vec<_>>(),
        vec![
            (1_000u64, 40_927u64, 60_063u64),
            (3_000, 38_655, 58_111),
            (6_000, 39_263, 60_063),
            (10_000, 44_127, 64_895),
        ],
        "the committed `repl-ack-rt` (offered, p99, p99.9) triples — the replication-leg term of L5.2's \
         recomposed prior. This is the cost the commit gate puts INSIDE the client round-trip"
    );
}

// ─── AC7 — every `just ci` drift-gate invocation still passes, and still has teeth ───────────────────────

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
/// READ FROM THE REAL RECIPE, never a hand-written mirror, so a gate line this slice ADDS or DELETES
/// shows up here automatically.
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

/// PROVES (**AC7**, *"`just ci` stays green"* — the executable half of claim-register row 3): every
/// `drift-gate` invocation the `ci:` recipe names PASSES against the committed baselines, today, from
/// this repo's real files.
///
/// ANTI-FAKE: the invocations are EXTRACTED FROM THE COMMITTED RECIPE, not mirrored in the test — so a
/// gate line this slice adds is executed here automatically, and a line silently DELETED (the cheapest
/// way to make a drift verdict stop failing) shows up as a drop in the extracted count. The count and
/// the named baselines are asserted so an empty or truncated extraction cannot pass vacuously. Both
/// replication baselines are required BY NAME because they are the two the L5 layer sits directly on
/// top of, and the single-node `session-tcp-rt` line is required because it is the one row-3's
/// quorum-of-one arithmetic is about. (The gate runs through `CARGO_BIN_EXE_drift-gate` rather than
/// `cargo run`, so no nested cargo contends with the test runner — the ARGUMENTS are the recipe's own.)
#[test]
fn every_drift_gate_invocation_the_ci_recipe_names_still_passes_against_the_committed_baselines() {
    let invocations = ci_recipe_gate_invocations();
    assert!(
        invocations.len() >= 12,
        "the `ci:` recipe names at least the twelve committed drift-gate invocations (five single-box \
         peer floors, two cross-node floors, L1, L2, the L3.1a recomposed prior, and the two L4.1b \
         replication layers); only {} were extracted, so the extraction — or a deleted recipe line — is \
         what is broken",
        invocations.len()
    );
    let all = invocations.concat().join(" ");
    for required in [
        "session-tcp-rt.json",
        "repl-ack-rt.json",
        "session-tcp-repl-rt.json",
        "tcp-crossnode-rt.json",
    ] {
        assert!(
            all.contains(required),
            "the extracted `ci:` invocations must include {required} — deleting a gate line is the \
             cheapest way to make a drift verdict stop failing. Extracted:\n{all}"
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
        "a `just ci` drift-gate invocation FAILED against the committed baselines. L5.0 records no new \
         measurement and must leave every committed verdict green — that is the executable form of \
         claim-register row 3 (quorum-of-one IS leader-local commit, so nothing single-node may \
         move):\n{}",
        failures.join("\n")
    );
}

/// PROVES (**AC7**, the gate has TEETH on the committed baselines): every COMPARING `ci:` invocation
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
fn the_ci_drift_gate_invocations_still_fail_on_a_doctored_candidate() {
    let comparing: Vec<Vec<String>> = ci_recipe_gate_invocations()
        .into_iter()
        .filter(|args| {
            args.iter()
                .any(|arg| arg == "--baseline" || arg == "--prior-layer" || arg == "--recomposed-transport")
        })
        .collect();
    assert!(
        comparing.len() >= 5,
        "the `ci:` recipe must contain at least the five COMPARING drift-gate invocations (L1 \
         cross-layer, L2 + composed floor, the L3.1a recomposed prior, and the two L4.1b replication \
         layers); {} were found, so a D4 verdict has been removed from `just ci`",
        comparing.len()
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
            "conclave-l5-doctored-{}-{}.json",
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
