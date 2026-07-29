//! L5.0 **AC2**, the zero-allocation half — `deploy/l5/L5-LAYER-DESIGN.md` §5, §4.2.
//!
//! ★ THIS FILE WAS WRITTEN RED-BY-CONSTRUCTION, before the L5 surface it names existed — it did not
//! compile against the tree it was written against. ★ That surface SHIPPED at L5.0, so the note is kept
//! in the PAST TENSE rather than deleted (the provenance is worth keeping; the present-tense claim goes
//! false the moment the slice commits). The authoritative statement of the surface lives in the header of
//! `l5_three_node_quorum.rs`.
//!
//! # Why this is its own test binary, with exactly ONE test in it
//!
//! The oracle is a counting `#[global_allocator]`: the test records the process-wide allocation count,
//! runs the quorum computation, and records it again. That measurement is only sound if nothing ELSE is
//! allocating in the window — and `libtest` runs each `#[test]` on its own thread, so a second test in
//! the same binary would be a concurrent allocator. One test per binary makes the window belong to one
//! thread; the harness's main thread is parked in a channel receive for the whole of it.
//!
//! # Why an allocation counter and not a code review
//!
//! §4.2's forbidden-pattern trace says the client path's only per-cycle delta is the quorum computation
//! over a few plain `u64`s plus one `max` — **no clock, no allocation, no lock/CAS, no syscall, no copy**
//! — with the ranked scratch allocated ONCE at construction (Aeron's shape,
//! `ConsensusModuleAgent.java:241`). "No allocation on a measured hot path" is SPEC §5 forbidden-pattern
//! 1, an automatic finding. A reviewer can read the function and be right; a `Vec::with_capacity` added
//! six months later in a refactor is what this file exists to catch, because by then nobody is reading it.
//!
//! The counter is process-wide and covers `alloc`, `alloc_zeroed` and `realloc`, so a `Vec`, a `Box`, a
//! `String` in an error path, a `format!` in a debug assertion, or a growing scratch all register.
//!
//! # ★ TWO WINDOWS, because the pure function is NOT the production path (round-2 drift finding F2) ★
//!
//! The first version of this file measured `quorum_position` over STACK arrays and nothing else — and
//! `quorum_position` is not where the allocation risk lives. The production per-cycle path is
//! `LeaderNode::recompute_commit`, which builds its bag in a `Vec` (`positions.clear()` then one `push`
//! per open link). In release asm that inlines into `run` and each `push` emits a capacity load, a
//! never-taken branch, and a `RawVec::grow_one` CALL SITE. **Dynamically it allocates zero times today**
//! — `Vec::with_capacity(configured_members)` at construction, `clear()` preserves capacity, `links` is
//! fixed — so the field doc's claim is true. But it was true by INVARIANT, with nothing asserting the
//! invariant, which is the same shape as every other defect this project's rule 1 exists to catch: the
//! guard that would catch a runtime-appended link at L7 was the one never pointed at the function.
//!
//! So the one test now carries THREE measured windows: the pure computation, then real
//! `LeaderNode::service_cycle` calls over real sockets in two regimes — **COLD** (from construction) and
//! **STEADY STATE** (after a warm-up, majority acking, responses flowing). Both production windows assert
//! exactly 0, not a threshold.
//!
//! ★ WHY BOTH, measured rather than assumed. ★ The first draft had only the steady-state window, and the
//! `Vec::new()` mutant ESCAPED it: a `Vec` that grows on its first `push` and never again allocates
//! entirely inside the warm-up, so the window saw a serene zero and the test passed on the defect it was
//! written to catch. Both windows are therefore load-bearing, and each kills a mutant the other cannot:
//!
//! | mutation | COLD | STEADY |
//! |---|---|---|
//! | `positions: Vec::new()` at construction (deferred one-time growth) | **RED** (1 allocation) | green |
//! | `self.positions = Vec::new()` where `clear()` was (per-cycle) | **RED** | **RED** |
//!
//! That table is a measurement, not a prediction — each row was run.

mod l5_support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

use conclave_core::log::{Log, Position};
use conclave_core::quorum::{quorum_position, quorum_threshold};
use conclave_core::repl_node::LeaderNode;
use conclave_core::replication::FollowerLink;
use conclave_core::session::ConstantToken;

use l5_support::{
    ClientWire, FixedClock, LOG_CAPACITY, MAX_IN_FLIGHT, NODE_TOKEN, ScriptedFollower, loopback_pair, workload,
};

/// Every heap allocation this process has made (`alloc` + `alloc_zeroed` + `realloc`).
static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

/// A pass-through allocator that COUNTS. `dealloc` is deliberately not counted: a free without a
/// matching allocation in the window cannot indicate an allocation IN the window, and counting it would
/// make the oracle noisier without making it stricter.
struct CountingAllocator;

// SAFETY: every method forwards verbatim to `System`, which is a valid `GlobalAlloc`; the only added
// work is a relaxed counter increment, which cannot affect the returned pointers or their validity.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Followers configured for the production window: a 3-member cluster (`k = 2`), so the bag holds THREE
/// positions and the ranked scratch is genuinely ranked rather than degenerating to a single `max`.
const FOLLOWERS: usize = 2;

/// Commands pre-loaded for the production window — more than [`MAX_IN_FLIGHT`] so the measured cycles
/// cover BOTH regimes of the client path: the pipelined one (append, apply, respond) during warm-up, and
/// the in-flight-ceiling ABORT/redeliver one once the un-pumped peers stop acking. An allocation in
/// either is a defect, and driving only one of them would leave the other unguarded.
const PRELOAD_COMMANDS: usize = MAX_IN_FLIGHT as usize + 64;

/// Duty cycles measured FROM CONSTRUCTION, before anything has been warmed up — the window that catches a
/// DEFERRED one-time allocation. Enough to consume both JOIN handshakes, stream the log, append past the
/// in-flight ceiling and settle into ABORT/redeliver.
const COLD_CYCLES: usize = 1_000;

/// Duty cycles measured in the SERVING steady state — the window that catches a genuinely PER-CYCLE
/// allocation. Large enough that an amortized one (a scratch that grows every k-th cycle) still
/// registers; small enough to stay instant.
const STEADY_CYCLES: usize = 20_000;

/// Cycles driven with the peers pumped, BETWEEN the two windows, to reach the serving steady state.
const WARMUP_CYCLES: usize = 2_000;

/// PROVES (**AC2**, zero-allocation): computing the quorum estimate allocates NOTHING — the ranked
/// scratch is caller-owned, so the per-duty-cycle commit computation adds no heap traffic to the client
/// path (SPEC §5 forbidden-pattern 1).
///
/// ANTI-FAKE, in three parts:
///
///  * **The counter is verified to WORK first.** A positive control (`Vec::with_capacity`, black-boxed
///    so it cannot be optimized away) must move the counter inside this same test. Without it a
///    `fetch_add` that never runs — a counting allocator the binary never installed, say, because a
///    dependency registered its own — would report a serene zero forever. That is CLAUDE.md rule 8's
///    unauthenticated instrument: a null from a probe that has never produced a positive is the probe's
///    silence, not a fact.
///  * **The measured window is the computation ONLY.** The scratch and the position array are stack
///    arrays built BEFORE the first counter read; nothing between the two reads formats a string, pushes
///    to a `Vec`, or takes a `&dyn`.
///  * **It runs 1 000 iterations across every configured size**, so an implementation that allocates
///    lazily (on first call, or only when it must grow a scratch, or only when a case needs a sort
///    buffer) still registers. A single call could miss an amortized allocation; a thousand cannot.
#[test]
fn computing_the_quorum_estimate_allocates_nothing() {
    // ── Positive control: prove the instrument can register an allocation at all. ──
    let before_control = ALLOCATIONS.load(Ordering::Relaxed);
    let control: Vec<u64> = Vec::with_capacity(64);
    std::hint::black_box(&control);
    let after_control = ALLOCATIONS.load(Ordering::Relaxed);
    assert!(
        after_control > before_control,
        "★ THE INSTRUMENT IS NOT AUTHENTICATED. ★ A `Vec::with_capacity(64)` did not move the allocation \
         counter, so the counting global allocator is not installed (or is not being reached) and a zero \
         reading below would be the probe's SILENCE, not a fact (CLAUDE.md rule 8)"
    );
    drop(control);

    // ── The measured window: stack-only inputs, then the computation, nothing else. ──
    let positions: [Position; 5] = [4_800, 240, 9_600, 4_824, 168];
    let mut ranked = [0u64; 5];
    let mut sink: u64 = 0;

    let before = ALLOCATIONS.load(Ordering::Relaxed);
    for iteration in 0..1_000u64 {
        for members in [1usize, 2, 3, 5] {
            let threshold = quorum_threshold(members);
            let offered = &positions[..members];
            sink = sink.wrapping_add(quorum_position(
                std::hint::black_box(offered),
                std::hint::black_box(threshold),
                &mut ranked[..threshold],
            ));
        }
        sink = sink.wrapping_add(iteration);
    }
    let after = ALLOCATIONS.load(Ordering::Relaxed);
    std::hint::black_box(sink);

    assert_eq!(
        after - before,
        0,
        "★ AC2 / SPEC §5 forbidden-pattern 1. ★ The quorum computation allocated {} time(s) across 4 000 \
         calls. It runs once per duty cycle on the client path, so a heap allocation there is a defect, \
         not a tradeoff — the ranked scratch is CALLER-owned and is allocated once at construction \
         (Aeron's `rankedPositions`, allocated once at the configured size and zeroed per call)",
        after - before
    );

    // ── WINDOW 2: the PRODUCTION per-cycle path (`LeaderNode::service_cycle`, which is what `run` loops
    //    and what every duty cycle actually executes — including `recompute_commit`'s `Vec` bag). ──

    // Setup — deliberately ALL of it before the window: sockets, the pre-loaded command stream, the
    // leader, and the peers' JOIN handshakes. Every allocation here is construction-time by definition.
    let commands = workload(PRELOAD_COMMANDS);
    let (client_end, node_client) = loopback_pair();
    let mut client = ClientWire::attach(client_end);
    client.preload_session(NODE_TOKEN, &commands);
    client.start();

    let mut links = Vec::with_capacity(FOLLOWERS);
    let mut peers = Vec::with_capacity(FOLLOWERS);
    for _ in 0..FOLLOWERS {
        let (leader_end, peer_end) = loopback_pair();
        links.push(FollowerLink::new(leader_end));
        peers.push(ScriptedFollower::join(peer_end));
    }
    let mut leader = LeaderNode::with_links(
        node_client,
        links,
        Log::with_capacity(LOG_CAPACITY),
        ConstantToken::new(NODE_TOKEN.to_vec()),
        FixedClock,
    );

    // ── WINDOW 2a — COLD, from construction. This one catches a DEFERRED one-time allocation, and it
    //    exists because the first draft of this test did NOT: a `positions: Vec::new()` grows on its first
    //    `push` and never again, so a window opened after a warm-up sees a serene zero. MEASURED against
    //    the mutant, not assumed. Nothing is warmed up first; the count must still be exactly 0, which is
    //    a real assertion and not a threshold because the shipped path genuinely allocates nothing here.
    //
    //    The window contains NOTHING but the production duty cycle: the peers and the client are not
    //    touched inside it, so no allocation by the test's own scaffolding can land in the count. The
    //    peers already wrote their JOIN frames during setup, so the leader consumes real handshakes, joins
    //    both links, streams the log, appends past the in-flight ceiling and settles into ABORT/redeliver
    //    — all inside the window.
    let before_cold = ALLOCATIONS.load(Ordering::Relaxed);
    for _ in 0..COLD_CYCLES {
        std::hint::black_box(leader.service_cycle());
    }
    let cold = ALLOCATIONS.load(Ordering::Relaxed) - before_cold;
    assert_eq!(
        cold, 0,
        "★ AC2 / SPEC §5 forbidden-pattern 1, THE PRODUCTION PATH — COLD. ★ The first {COLD_CYCLES} \
         `LeaderNode::service_cycle` calls after construction allocated {cold} time(s). A path that \
         allocates ONCE, lazily, is still a heap allocation on the duty cycle — and it is the shape a \
         refactor produces: `positions: Vec::new()` instead of `Vec::with_capacity(configured_members)` \
         grows on its first `push` and never again. That mutant is INVISIBLE to a steady-state window, \
         which is exactly why this one is measured from construction"
    );

    // Warm-up between the windows: drive the whole rig so the leader reaches the SERVING steady state
    // (majority acking, responses flowing) rather than only the stalled one window 2a ended in.
    for _ in 0..WARMUP_CYCLES {
        leader.service_cycle();
        for peer in peers.iter_mut() {
            peer.pump();
            peer.ack_received_boundary();
        }
        client.drain();
    }
    assert!(
        client.opened && leader.commit_position() > 0 && !client.responses.is_empty(),
        "the warm-up must have reached a SERVING steady state — the session open, the majority watermark \
         advanced, and responses actually flowing — or window 2b would be measuring a leader that never \
         got started"
    );
    assert_eq!(
        leader.closed_follower_links(),
        0,
        "both links must still be OPEN, so `recompute_commit` pushes all {} positions every cycle. A \
         closed link is SKIPPED, which would quietly shrink the very loop under test",
        FOLLOWERS + 1
    );

    // A SECOND positive control, immediately before the last window: the first one authenticated the
    // instrument thousands of allocations ago, and an oracle is only as good as its most recent proof
    // that it can still fire (rule 8).
    let before_control2 = ALLOCATIONS.load(Ordering::Relaxed);
    let control2: Vec<u64> = Vec::with_capacity(64);
    std::hint::black_box(&control2);
    assert!(
        ALLOCATIONS.load(Ordering::Relaxed) > before_control2,
        "★ THE INSTRUMENT IS NOT AUTHENTICATED AT THE SECOND WINDOW. ★ A `Vec::with_capacity(64)` did not \
         move the counter here, so the zero below would be the probe's silence (CLAUDE.md rule 8)"
    );
    drop(control2);

    // ── WINDOW 2b — STEADY STATE. This one catches a genuinely PER-CYCLE allocation, in the SERVING
    //    regime window 2a never reaches. Peers and client are again untouched inside it.
    let before_steady = ALLOCATIONS.load(Ordering::Relaxed);
    for _ in 0..STEADY_CYCLES {
        std::hint::black_box(leader.service_cycle());
    }
    let steady = ALLOCATIONS.load(Ordering::Relaxed) - before_steady;

    assert_eq!(
        steady, 0,
        "★ AC2 / SPEC §5 forbidden-pattern 1, THE PRODUCTION PATH — STEADY STATE. ★ \
         `LeaderNode::service_cycle` — the body `run` loops, once per duty cycle, in front of every client \
         response — allocated {steady} time(s) across {STEADY_CYCLES} cycles. The commit recompute's bag \
         is a `Vec`, so zero holds only by INVARIANT: capacity reserved at construction, `clear()` \
         preserving it, and a `links` vector fixed at construction. Any one of those giving way — a \
         `positions = Vec::new()` where `clear()` was, or a link APPENDED at runtime when membership \
         change lands at L7 — puts `RawVec::grow_one` on the per-cycle path. That is a defect, not a \
         tradeoff, and these windows are the only thing that can see it: the behaviour is identical \
         either way"
    );
}
