A framing/codec primitive's fail-closed-decode NEGATIVE (reject an unknown wire
version / an unknown frame typ) needs a CORRUPT frame the clean producer API can never
emit — the writer's `try_claim`/`commit` always stamps the valid version/typ, so a
corrupt frame cannot otherwise reach the reader. The anti-fake is a TEST-ONLY writer
header-injection seam (`FrameWriter::try_claim_with_header(payload_len, version, typ)`)
that stamps a CHOSEN version/typ, committed and then polled through the REAL
`FrameReader::poll` path — the direct analogue of the ring/shm/udp `with_*` echo-transform
seam, but for the HEADER rather than the payload. Flag the seam NAME as a coordination
point (like ring's `with_echo_transform`); the SEMANTICS are design-mandated.

THE OBSERVABLE is the poll HANDLER's recorded deliveries, captured by a DUMB ALWAYS-`Ok`
recorder closure `|version, typ, payload| { out.push((version, typ, payload.to_vec())); Ok(()) }`
that validates NOTHING — so whatever lands in `out` is exactly what `poll` chose to
DELIVER AS VALID DATA. Assert `out.is_empty()` after committing a corrupt frame: a `poll`
that skipped its version/typ check delivers the corrupt payload straight into `out` and
goes red (the fail-closed teeth). Do NOT route validation through the handler (returning a
DecodeError) — an always-Ok recorder + `is_empty()` pins that POLL ITSELF fails closed,
per the design's "poll validates version". Do NOT pin a `PollOutcome` enum variant
(assert-invariant-not-mechanism); the handler capture is enough and enum-agnostic.

MANDATORY COUNTERWEIGHT in the SAME test (fresh ring): a WELL-FORMED frame via the clean
`try_claim` IS delivered (`out == [(1, 1, payload)]`), so the empty result above is a real
REJECTION, not a vacuously-green never-deliver poll. Without it, a `poll` that delivers
nothing ever passes the fail-closed assertion trivially.

COMMIT-LATCH three-state teeth (AC1): write the payload into the ring BEFORE `commit`, then
poll — the bytes are physically present while the latch is still negative, so a reader that
delivers on "buffer non-zero" instead of "latch acquire-reads > 0" hands over the pre-commit
payload and fails an `is_empty()`. This one mid-test poll is the un-fakeable heart of the
commit latch; pair it with a post-commit byte-equality delivery and an exactly-once count
(poll again ⇒ nothing more, proving the cursor advanced).

NEVER-WRAP teeth (AC2): FORCE the wrap deterministically with capacity/payload arithmetic
pinned by the design's 8-byte header + 8-byte alignment (e.g. cap=128, three 40-byte ⇒
48-byte frames: after two, only 32 bytes remain < 48, so the third MUST pad-and-wrap).
Use DISTINCT payloads and assert the delivered sequence is EXACTLY the three, in order,
byte-identical — a straddled (torn) wrapped payload OR a PADDING frame delivered as DATA
produces a wrong/extra delivery. Assert no delivery carries `typ == PADDING(2)`.

BACK-PRESSURE teeth (AC3): fill WITHOUT reading; assert `try_claim` returns `Err(_)`
(back-pressure) within a bounded loop — the test COMPLETING (no hang) is itself the
"never blocks" proof. Encode each 8-byte payload as its own frame index so the read-back
proves the admitted frames were NOT overwritten/reordered (decoded indices == `0..committed`).
Assert `is_err()` (not the `Backpressured` variant name) since a valid small payload's only
possible claim error IS back-pressure — robust and enum-agnostic.

Drain via a bounded `for _ in 0..K { let _ = reader.poll(recorder); }` loop, NOT by reading
the PollOutcome to detect idle — over-polling is harmless and covers one-frame-per-poll vs
skip-then-deliver semantics without pinning the outcome enum.
