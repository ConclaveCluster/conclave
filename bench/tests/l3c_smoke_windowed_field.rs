//! Wires the WINDOW-BRACKET HAZARD PROOF (`deploy/l3c/tests/window-bracket-hazard.sh`) into `cargo test`, so a
//! regression of the SHIPPED `windowed_field` (`deploy/l3c/lib/smoke-verdicts.sh`) FAILS OFFLINE instead of
//! only on a paid cluster.
//!
//! Four review seats converged on the finding this closes (security FIND-2-2, drift N01, cloud FIND-4.7-R2-2,
//! process FIND-2-4): the hazard proof previously (a) DUPLICATED `windowed_field` verbatim — validating a
//! MIRROR, the rule-3 shape L3.C exists to kill — and (b) was wired into no recipe, so a regression stayed
//! green. Both are fixed: `smoke.sh` and the hazard test now SOURCE one definition of `windowed_field`, and
//! this test EXECUTES the proof.
//!
//! `windowed_field` reads the WINDOW-BRACKETED throttle delta from `l3c-verify`'s `HOST-WINDOW …
//! windowed_delta={…}` note, and MUST NOT read the pod-`lifetime_absolute` block (which folds in the gVisor
//! sentry-boot throttle burst). If it is edited to read the lifetime block, the shared function drifts, the
//! hazard script's own `did-not-leak-the-lifetime-throttled` assertion fails, the script exits non-zero, and
//! this test goes RED — catching, offline, a change that would let a campaign whose spin cells ALL silently ran
//! backoff sail through both idle-axis gates.

use std::path::Path;
use std::process::Command;

/// PROVES (**the hazard proof holds, wired offline**): the shipped `windowed_field` reads the windowed delta,
/// not the lifetime one. Executes the self-checking script and requires exit 0.
#[test]
fn the_window_bracket_hazard_proof_holds() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../deploy/l3c/tests/window-bracket-hazard.sh");
    let output = Command::new("bash")
        .arg(&script)
        .output()
        .expect("bash must be invocable to run the hazard proof");
    let printed = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success(),
        "the window-bracket hazard proof ({}) must exit 0. It demonstrates that the SHIPPED `windowed_field` \
         (deploy/l3c/lib/smoke-verdicts.sh, sourced by BOTH smoke.sh and the proof) reads the WINDOW-BRACKETED \
         throttle delta and NEVER the pod-`lifetime_absolute` one. A non-zero exit means a regression re-opened \
         the both-backoff false-pass: the mis-wired `spin` arm's LIFETIME counters carry the gVisor sentry-boot \
         throttle burst (before the window), so a lifetime read false-passes `spin_throttles`, and a campaign \
         whose spin cells all silently ran backoff sails through both idle-axis gates.\n{printed}",
        script.display()
    );
}
