# The L2 log is single-thread-owned ⇒ a plain `Vec<u8>` + LE-`i32` length word, NO atomics, NO unsafe — the cross-thread Release/Acquire arrives with the reader that needs it (L4/L6), building it now is speculative

At L2 the append cursor AND the apply cursor are owned by ONE thread (the node duty loop does both
`ingress_poll` append + `apply_poll` poll). So the log needs no atomics, no lock/CAS, and no `unsafe`
beyond nothing — a safe `Vec<u8>` with the frame's length word stored as a plain little-endian `i32`
suffices, and "commit visibility" is single-thread program order. This satisfies THREE constraints at
once: (a) "prefer safe code / no unsafe beyond the alloc"; (b) "one frame format viewed many ways"
(§9) — the bytes are IDENTICAL to the ring's `AtomicI32` latch word on the LE targets D11 ships to
(x86_64/aarch64), so it IS the unified format; (c) "add ZERO new cross-core cache lines vs L1" —
trivially, the log line never leaves the node core.

The design doc said "release-store the latch ... so a future cross-thread recorder (L6)/replica (L4)
reading the range sees a race-free frame." Read that as a FORMAT freeze (write the header+payload,
publish the length word LAST), NOT a mandate to build the atomic now. A cross-thread reader does not
exist at L2; materializing the `AtomicI32`/`from_ptr` + `unsafe` for it is exactly the speculative
generality §11 bans. Store the positive length word LAST (after header+payload) so the ordering
discipline is in place; when L4/L6 adds the cross-thread reader, THAT slice adds the Release/Acquire
(the atomic is the reader's, not the format's). Record the owner rung in the code comment
(no conversation-only obligations).

Frontier check: use `applied_position >= append_position → Idle` (single-thread program order makes
this exactly equivalent to "length word `<= 0` → empty", and it keeps the header read in bounds —
avoids an OOB slice when the log is exactly full). Still read+validate the length word for the
committed frame (fail-closed length bound BEFORE trusting the payload extent — the L1 ring's
security lesson applied to the log, ready for the untrusted L4/L6 producer). `poll_apply` (live,
`&mut self`) and `replay` (`&self`, does not touch the cursor) share ONE private
`decode_apply_one(&region, offset, …)` free fn ⇒ "the same apply code" ⇒ byte-identical replay by
construction. Pre-touch the region with a `black_box(0)` store per page (a plain `vec![0u8; n]`
store of 0 is dead-store-eliminated, leaving pages un-faulted). Seen at L2 (2026-07-11).
