# Converting a fail-closed measurement gate from load-all (`read_to_string`+`Vec`) to a single-pass STREAMING fold is integrity-safe IFF: (a) the fold replicates the OLD selection's tie-break EXACTLY, (b) it reads to EOF (so late violations still fire), (c) every line still fails CLOSED with the byte-identical message, and (d) any BOUNDED collection only bounds MEMORY, never the detection threshold. Verify each against the OLD code, not the docstring.

L3C-4 BUCKET 4 (2026-07-14, uncommitted). `l3c-verify` streamed the host-facts series (a 63 MB backoff
sweep OOM-killed the 128 MiB collector = exit 137). `load_series`→`Vec<HostFacts>` became `stream_series`
folding: bind checks (schema/cell/pod-uid first-violation + a distinct-uid set) + the two bracket EXTREMA,
retaining ≤2 samples. Also extracted the per-sample decisions into `pre_bracket_status(&HostFacts) ->
{PodCgroupBracket, SandboxBracket, RestartBracket, ContainerBracket}` shared by the gate and the waiter's
`is_bracket_eligible`. CLEAN — no P0/P1/P2. The reusable checks that made it clean:

(a) EXTREMA TIE-BREAK. `Iterator::max_by_key` returns the LAST of equal keys; `min_by_key` the FIRST. A fold
    replicating "before = max sampled_at ≤ begin" must replace on `>=` (equal ts REPLACES = keeps later);
    "after = min ≥ end" must replace on strict `<` (equal ts does NOT replace = keeps first). Same iteration
    order (file order) in both. An out-of-order series is the killer test (a first-crossing fold diverges).
    Wrong direction here = a different bracket pair = a fabricated delta published. VERIFY the < vs <= .

(b) READ TO EOF. The win is not-RETAINING, not not-READING. A gate that stops at the first eligible bracket
    would miss a pod-uid mix / cell-binding / bad-schema violation deeper in the file. Confirm the stream
    loop has NO early `break` (only a fail-closed `?` on a bad line), and a late-violation test exists.

(c) FAIL-CLOSED PER LINE, SAME MESSAGE. `BufReader::lines()` yields io::Result<String>; a read/invalid-UTF-8
    error and a serde parse error must BOTH `?`-propagate to a REFUSE, never skip. The 1-based line number
    (`index + 1` over `.enumerate()`, empty lines counted-then-continued) must be preserved so the tests that
    grep the refusal still pass. `str::lines()` and `BufRead::lines()` strip \n and \r\n identically, so line
    content matches. No "skip the bad line" mode — an unparseable fact fails closed like an absent one.

(d) A BOUNDED SET ONLY BOUNDS MEMORY. `DISTINCT_UID_CAP=8` on the mixer set: the refusal is `len() > 1`, and
    the fold inserts while `len < CAP`, so the FIRST TWO distinct values are ALWAYS retained ⇒ ≥2 distinct ⇒
    len ≥ 2 > 1 ⇒ refuse, for ANY true count. The cap can NEVER suppress the threshold check. The rule: a cap
    is safe iff the detection predicate trips at a count STRICTLY BELOW the cap (here 2 < 8) and the first
    (predicate-count) distinct entries are guaranteed inserted. If the predicate needed the FULL count, the
    cap would weaken it — that would be a P1 (a fabricated cross-pod measurement published).

EXTRACTION into a shared per-sample status enum: map OLD arms 1:1 to the new variants and confirm the
PRECEDENCE order matches (here: empty/unreadable evidence → unrecognized → claim-contradicts → ok, then the
LABEL check stays in the gate, NOT the label-independent status). Only the accept variant appends to the
"agreed" list, mirroring the old `continue`. A decision LEFT in the gate (here `check_container_cgroup`, still
label-aware via `check_identity`'s identity) must be BYTE-UNCHANGED (not in the diff) so a mislabeled cell is
STILL refused; the status's own `container` field is consumed ONLY by the off-path waiter, never the verdict.
Added `.expect()`s must sit on STRUCTURAL invariants (subject-always-has-bind; Ok-holds-Runc/Runsc-which-has-a-label),
never attacker-reachable input. Authority: confirm the GATE binary never calls the WAITER predicate
(`is_bracket_eligible`) — it calls the shared `pre_bracket_status` directly; grep proves the mentions are comments.
Determinism: BufReader/serde/BTreeSet, no clock/RNG; BTreeSet iterates sorted so a message byte-matches the old
sort+dedup. Validate the WHOLE thing through the REAL binary (rule 3): 100k-line equivalence, out-of-order,
malformed-deep-line, late-uid/late-cell, and an RLIMIT_AS-capped memory-boundedness test (publish-vs-refuse
offline; the production exit-137 is the venue's job — disclosed, rule 6).
