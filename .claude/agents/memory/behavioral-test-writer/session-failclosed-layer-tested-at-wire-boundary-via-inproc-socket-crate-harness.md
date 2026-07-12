When a slice's composition root is constructed FROM a real connected `TcpStream` (L3.1a
`SessionNode::new(stream, log, authenticator)`), the strongest hard-to-fake CORRECTNESS proofs
live in the CRATE tests (`conclave-core/tests/`), driving the real node over an IN-PROCESS
loopback socket pair (`TcpListener::bind("127.0.0.1:0")` → connect → accept; node runs its duty
loop on a spawned thread; the test's main thread is a RAW WIRE CLIENT). This complements — does
not replace — the cross-PROCESS bench probe/child/floor: the bench pipeline is the MEASURED/drift
oracle (needs a distinct pid + external SIGKILL), the crate socket harness is the CORRECTNESS
pipeline (lets the test shape adversary bytes the codec can never emit and assert on the
wire-observable close/reject WITHOUT a second process). Put a shared `#[path="session_wire/mod.rs"]
mod wire` (with `#![allow(dead_code)]`) holding the frame codec + a `SessionHarness` whose `Drop`
sets the stop `AtomicBool` and joins the node thread; a node that closes-on-violation ends its own
thread (SessionNode dropped → stream dropped → client reads EOF), so join is immediate.

THE FAIL-CLOSED OBSERVABLE is EOF: `assert_closed(ctx)` reads 1 byte with a bounded read timeout —
`Ok(0)`/reset/brokenpipe = closed (pass); `Ok(>0)` = the node admitted work it must refuse (fail);
WouldBlock/TimedOut = STILL OPEN after the violation (the fail-open BLOCKER — fail). Never a fixed
sleep; the deadline is the read timeout. THE MANDATORY NEGATIVE for a D15/auth layer is:
wrong/empty credential CONNECT ⇒ observe `SESSION_EVENT{REASON_REJECTED, session_id==0}` THEN
closed, AND a subsequent command draws no RESPONSE — a fail-OPEN node answers REASON_OPEN and this
goes red. Pair with the correct-token OPEN counterweight so "reject" is not a vacuous
reject-everything. One #[test] per violation axis (bad version / unknown typ / non-zero header pad
/ oversized len / wrong session_id / non-monotonic seq / re-CONNECT), each a fresh harness (a
closed connection can't continue), each tripping ONE axis so the close can come only from that guard.

THREE reusable sub-techniques this slice proved:
 * OVERSIZED-LEN doubles as a NO-BOUND-⇒-HANG detector: send ONLY the 8-byte header declaring a
   ~1 MB payload, no payload bytes. A node missing the max-frame bound BLOCKS reading the
   never-arriving megabyte ⇒ `assert_closed` times out (still-open) ⇒ RED; a correct node rejects
   on the header before reading the payload ⇒ closed ⇒ green. One test catches both the missing
   bound and the correct reject.
 * SESSION_ID DETERMINISM-not-RNG is wire-observable with NO internal access: two FRESH nodes each
   fed the identical command sequence must assign the SAME first `session_id` (an RNG/clock id would
   differ) and emit the BYTE-IDENTICAL response-VALUE sequence (the values are the running-register
   projection of applied state). Assert `id_a == id_b` (pins "a monotonic counter, not RNG") and
   `id != 0` (off the REJECTED sentinel).
 * STATE-ENTANGLEMENT beats seq-echo: make the command operand VARY per round-trip (e.g. `(seq%97)+1`)
   so the response `value` is the order-sensitive running sum — a constant operand's sum tracks `seq`
   and is echo-fakeable; a varying operand's sum a skipped/duplicated/reordered apply cannot reproduce.
 * BACK-PRESSURE = ABORT/redeliver (not close, not loss) without over-pinning internals: a writer
   THREAD blasts a burst ≫ every buffer while a reader thread drains; the observable is all N
   responses, each seq exactly once in order with the correct running-sum value, AND the writer
   delivered all N (no early broken pipe = the node never closed under load). A close-on-backpressure
   node cuts the responses short; a drop leaves a seq gap; a double-apply repeats a seq / runs the sum
   ahead — all caught, none requiring a peek at the FIFO/ring.
