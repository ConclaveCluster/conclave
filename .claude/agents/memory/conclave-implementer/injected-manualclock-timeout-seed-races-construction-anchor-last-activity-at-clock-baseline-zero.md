# An injected-clock session-timeout: seed the deadline anchor at the clock BASELINE (0), never at clock.now() at construction

L3.1b (session liveness) injects a `Clock` trait (`now_nanos() -> u64`), impl'd in the
test harness as a shared `ManualClock { Arc<AtomicU64> }` the test advances in LOGICAL
nanos. The connection-level timeout test (`a_preauth_connection_that_never_authenticates_
times_out`) does: spawn node → `clock.set(1.1×timeout)` → `assert_closed`. There is NO
happens-before between the node's construction (where it seeds the liveness) and the
test's `clock.set`. Worse, it is DETERMINISTICALLY lost: `SessionNode::new` allocates +
pre-touches a 1 MiB `Log` BEFORE seeding, so by the time the node reads the clock the test
has already advanced it. A design-faithful seed `last_activity = cached = clock.now()`
then reads 1.1×timeout → `diff = 0` → NEVER times out (RED).

FIX (production-correct AND passes): seed `last_activity_nanos = 0` (the clock's
BASELINE = connection-open), `cached_nanos = clock.now()` (the first real read). The
timeout is then measured from the clock's zero, robust to WHEN construction reads the
clock. For the production per-connection `SystemClock` (base = `Instant::now()` at
construction ≈ connection-open) `now()` ≈ 0, so baseline-anchoring == `now()`-anchoring —
they diverge only for a pre-advanced ManualClock, where 0 is exactly what the
connection-level-timeout property demands. This is NOT weakening the test — it is the
"timeout measured from connection-open" semantics the test correctly specifies.

The barrier-having tests (`open_session` = a CONNECT round-trip at clock=0) don't expose
the race; the pre-auth / silent test has no barrier, so only a baseline anchor is robust.
