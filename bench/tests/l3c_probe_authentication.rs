//! L3.C-3 — **RC8: THE UNAUTHENTICATED INSTRUMENT.** The forcing functions, made executable.
//!
//! > **A null result from a probe that has never produced a positive is not a fact — it is the probe's
//! > silence.**
//!
//! Every other rule in this repo binds an ARTIFACT UNDER TEST (code, a gate, a manifest, a plan).
//! **Nothing binds the shell in which the facts that become PREMISES are established.** `l3c-verify`
//! authenticates NUMBERS; **nothing authenticates FACTS.** And the failure is DIRECTIONAL: an
//! unauthenticated probe fails toward *"nothing is there"* / *"it's the default"* — **and a null is exactly
//! the shape of a design conclusion.**
//!
//! Measured, in this slice, three times over:
//!  * `find` is not in `amazonlinux:2023`. It exited **127**, `2>/dev/null` swallowed it, and the empty
//!    string read as *"no cgroup found"*. **Three "NO CGROUP" verdicts were a missing binary.**
//!  * The same swallowed 127 produced the claim *"crictl does not exist on the AL2023 node"* — **retracted**,
//!    and the redesign had already been drafted around it.
//!  * Reading host `/proc/<pid>/*` without `hostPID: true` returns empty — which then **defaulted to
//!    `runc`.** Fail-open, again.
//!
//! **RC8 does not produce a wrong number. It produces a wrong DECISION — and the decision then rewrites the
//! code the other seven rules guard.** That is why it outranks them.
//!
//! # What this file enforces
//!
//!  * **FF1 — THE POSITIVE CONTROL IS PART OF THE PROBE.** `deploy/l3c/lib/probe.sh` — `require_tool`,
//!    sourced by every shell that establishes a premise. With the tool off `PATH` it must **exit non-zero
//!    NAMING THE TOOL**, never return empty and let the silence be read as evidence.
//!  * **The greppable lint.** `2>/dev/null` and `|| true` are FORBIDDEN in the evidence shells. **STDOUT may
//!    be quiet; STDERR is evidence.** Every current use has a clean replacement (`--ignore-not-found`, an
//!    `if ! cmd; then …; fi`), and the one that matters most is `kubectl cp … || true` on the FACTS FILE:
//!    when it fails, the gate is handed an empty file and the operator is told nothing.
//!
//! FF2 (the differential control) is not here — it needs the real producer, and it lives where it belongs:
//! `l3c_producer_consumer_seam.rs::the_sandbox_identity_probe_returns_different_answers_for_runc_and_runsc_in_one_run`.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The shared preamble every evidence-producing shell must source (FF1).
const PROBE_LIB: &str = "lib/probe.sh";

fn deploy_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c")
}

/// Run a snippet in `bash`, having sourced the probe preamble, with a given `PATH`.
fn probe_sh(snippet: &str, path: &str) -> (bool, String) {
    let lib = deploy_dir().join(PROBE_LIB);
    let script = format!(". {} || exit 97\n{snippet}\n", lib.display());
    // ABSOLUTE path, and it is load-bearing: `Command::new("bash")` resolves the PROGRAM through the CHILD's
    // `PATH` — which this test deliberately empties in order to hide `find`. So a bare `"bash"` is itself
    // NotFound, the `.expect()` below panics, and the test dies BEFORE asserting anything. The interpreter must
    // be reachable while the TOOL UNDER TEST is not; only an absolute path separates those two.
    // (Verified: `Command::new("bash").env("PATH", <empty dir>)` => Err(NotFound);
    //            `Command::new("/bin/bash").env("PATH", <empty dir>)` => Ok. Present on darwin and on the
    //            amazonlinux:2023 measured image alike.)
    // Team-lead adjudication (L3.C-3): reported by the Step-3 implementer, who declined to "pass" it by
    // committing a fake `bash` into the emptied PATH dir. This changes the INVOCATION, never an assertion.
    let output = Command::new("/bin/bash")
        .arg("-c")
        .arg(&script)
        .env("PATH", path)
        .output()
        .expect("/bin/bash must be invocable");
    (
        output.status.success(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ),
    )
}

/// PROVES (**FF1 — a probe's SILENCE is not evidence**): `require_tool` EXITS NON-ZERO AND NAMES THE TOOL
/// when the tool is not on `PATH` — and exits ZERO when it is.
///
/// P0 MADE UN-REPEATABLE (RC8, sub-mechanism 1 — TOOL ABSENCE): `CG=$(find /sys/fs/cgroup … 2>/dev/null)`
/// in an image with **no `find`**. The 127 was swallowed, the empty string read as *"no cgroup exists"*, and
/// **three "NO CGROUP FOUND" verdicts — premises of a REDESIGN — were a missing binary.** The same swallowed
/// 127 produced the (retracted) claim that `crictl` is absent from the node.
///
/// ANTI-FAKE — and this is the trap this test exists to avoid falling into itself: **a fail-closed test
/// passes for the wrong reason unless you pin WHY it failed.** At HEAD `deploy/l3c/lib/probe.sh` does not
/// exist, so `source` fails and bash exits non-zero — the negative arm alone would be GREEN AGAINST NOTHING.
/// The POSITIVE CONTROL (`require_tool sh` on a normal `PATH` ⇒ exit 0, and it says so) is what makes this
/// test RED at HEAD and keeps every refusal below about the VALUE rather than about the missing file. Exit
/// code 97 is reserved for "the preamble could not even be sourced", so the two are never confused.
#[test]
fn a_required_tool_that_is_absent_from_path_makes_the_probe_exit_nonzero_naming_the_tool() {
    let normal_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());

    // POSITIVE CONTROL. Without it, a missing probe.sh makes every arm below trivially "pass".
    let (ok, printed) = probe_sh("require_tool sh && echo CONTROL-OK", &normal_path);
    assert!(
        ok && printed.contains("CONTROL-OK"),
        "POSITIVE CONTROL: `deploy/l3c/lib/probe.sh` must exist, be sourceable, and `require_tool sh` must \
         SUCCEED on a normal PATH. Without this arm the refusal below is satisfied by the file simply not \
         being there — the exact `a fail-closed test passes for the wrong reason` trap. (Exit 97 = the \
         preamble could not be sourced at all.); printed: {printed}"
    );

    // THE PROBE'S SILENCE MUST BE LOUD. An empty PATH: `find` is not there, and `command -v` says so.
    let empty = deploy_dir().join("no-such-bin-dir");
    let (ok, printed) = probe_sh("require_tool find; echo REACHED-THE-EVIDENCE", &empty.to_string_lossy());
    assert!(
        !ok,
        "`require_tool find` with `find` off PATH must EXIT NON-ZERO. `find` is NOT in amazonlinux:2023 — it \
         exited 127, `2>/dev/null` swallowed it, and the empty string read as `no cgroup found`. THREE \
         verdicts that became the premises of a redesign were a MISSING BINARY. A tool must prove itself on a \
         positive control before its silence is believed; printed: {printed}"
    );
    assert!(
        printed.to_lowercase().contains("find"),
        "…and it must NAME the missing tool. A probe that dies without saying what it could not find sends \
         the operator hunting for a defect in the subject, when the defect is in the instrument; \
         printed: {printed}"
    );
    assert!(
        !printed.contains("REACHED-THE-EVIDENCE"),
        "…and it must die BEFORE the evidence-gathering command runs. `require_tool` that WARNS and continues \
         is `2>/dev/null` with extra steps: the empty result still reaches the artifact, and the silence is \
         still read as a fact; printed: {printed}"
    );
}

/// PROVES (**the preamble is WIRED, not decorative**): every shell in `deploy/l3c` that establishes a
/// premise SOURCES the probe preamble.
///
/// P0 MADE UN-REPEATABLE: FF1 is worthless as a file nobody sources. *"The category `ad-hoc operator shell`
/// must cease to exist as a producer of facts"* — which means the preamble is not an optional helper, it is
/// the entry point.
///
/// This is the WEAKEST test in the L3.C-3 suite and it is deliberately so: proving a bash script sources a
/// library, without running it against a live cluster, cannot be done behaviourally. Its teeth come from the
/// test above (the preamble must WORK) and the lint below (the anti-patterns it replaces must be GONE).
#[test]
fn every_evidence_shell_sources_the_probe_preamble() {
    for script in ["run-matrix.sh", "smoke.sh"] {
        let path = deploy_dir().join(script);
        let text =
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{} must be readable: {e}", path.display()));
        // A REAL source line — not a mention in a comment. `text.contains("lib/probe.sh")` is satisfied by
        // `# TODO: source lib/probe.sh`, which is a wish with a hash in front of it.
        let sourced = text.lines().map(str::trim).any(|line| {
            !line.starts_with('#')
                && line.contains(PROBE_LIB)
                && (line.starts_with(". ") || line.starts_with("source "))
        });
        assert!(
            sourced,
            "{script} must SOURCE `{PROBE_LIB}` on a real, uncommented `.`/`source` line — the positive \
             control is part of the probe, and a preamble nobody sources is a wish. Every premise this script \
             establishes (a tool exists, a cgroup is mounted, the host PID namespace is visible) must be \
             authenticated BEFORE its silence is read as a fact."
        );
    }
}

/// PROVES (**the greppable lint — STDOUT may be quiet; STDERR is EVIDENCE**): no evidence shell silences
/// stderr, and none of them swallows a failure with `|| true`.
///
/// P0 MADE UN-REPEATABLE (RC8's amplifier): `2>/dev/null` and `|| true` are how a 127, an EACCES, or a
/// missing pod become **the empty string** — and the empty string then reads as a finding. The worst live
/// instance is in `run-matrix.sh`:
///
/// ```text
/// kubectl cp "kube-system/${hf}:/facts/${cell}.json" "$OUT/${cell}.hostfacts.json" >/dev/null 2>&1 || true
/// ```
///
/// That is **the fact file the entire authenticity gate runs on**, fetched with its failure swallowed twice
/// over. When it fails the gate is handed an empty file, prints a refusal, and the operator is told nothing
/// about why — or, worse, a STALE file from the previous cell survives and the gate authenticates this run's
/// numbers against it.
///
/// WHICH LEGITIMATE COMMAND DOES THIS FORBID? None. Every current use has a clean replacement:
///  * `kubectl delete … --ignore-not-found` already exits 0 — the `|| true` is redundant, and the
///    `2>/dev/null` hides a real failure to delete (which would then contaminate the next cell);
///  * a diagnostic (`kubectl logs … || true`) becomes `if ! kubectl logs …; then echo "…"; fi`;
///  * an evidence fetch must **fail closed**, loudly, which is the whole point.
///
/// ANTI-FAKE: comment lines are exempt (a comment EXPLAINING the anti-pattern is not the anti-pattern —
/// `run-matrix.sh:124` is exactly such a comment, and a lint that flagged it would be pressure to delete the
/// documentation). Nothing else is exempt: there is no opt-out marker, because an opt-out marker is how a
/// lint dies.
#[test]
fn no_evidence_shell_silences_stderr_or_swallows_a_failure() {
    let mut violations: Vec<String> = Vec::new();
    for script in shell_scripts(&deploy_dir()) {
        let text =
            std::fs::read_to_string(&script).unwrap_or_else(|e| panic!("{} must be readable: {e}", script.display()));
        for (number, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                continue; // a comment about the anti-pattern is not the anti-pattern
            }
            let silences_stderr = trimmed.contains("2>/dev/null")
                || trimmed.contains("&>/dev/null")
                || (trimmed.contains(">/dev/null") && trimmed.contains("2>&1"));
            let swallows = trimmed.contains("|| true");
            if silences_stderr || swallows {
                violations.push(format!(
                    "{}:{}: {trimmed}",
                    script.file_name().unwrap_or_default().to_string_lossy(),
                    number + 1
                ));
            }
        }
    }
    assert!(
        violations.is_empty(),
        "`2>/dev/null` and `|| true` are FORBIDDEN in the L3.C evidence shells. STDOUT may be quiet; STDERR \
         is EVIDENCE, and a swallowed failure is how a 127 becomes an empty string and an empty string \
         becomes a finding.\n\n{}\n\n\
         The live instance that matters most fetches the HOST FACTS FILE the entire authenticity gate runs \
         on, with its failure swallowed twice over. When it fails, the gate is handed an empty file — or, \
         worse, the PREVIOUS cell's file survives and this run's numbers are authenticated against the last \
         run's environment.",
        violations.join("\n")
    );
}

/// Every `*.sh` under `dir`, recursively. (`deploy/l3c` is small and flat by design; the walk is here so a
/// new `lib/` cannot slip a shell past the lint by being one directory deeper.)
fn shell_scripts(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{} must be readable: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            found.extend(shell_scripts(&path));
        } else if path.extension().is_some_and(|ext| ext == "sh") {
            found.push(path);
        }
    }
    found.sort();
    found
}
