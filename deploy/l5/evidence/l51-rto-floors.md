# Evidence — L5.1 FACT INTAKE: Linux TCP RTO / TLP floors, measured from the real producer

> **Owed by `deploy/l5/L5.1-LAYER-DESIGN.md` claim 1 BEFORE any constant was ratified.** It was not
> filed at ratification time — that is a crossed precondition, found by the Step-4.5 drift seat (L51-W4),
> and it is recorded here rather than quietly backfilled. `RTO_FLOOR = 215 ms` carries
> `InputStatus::Measured` and GATES `LINK_PROGRESS_TIMEOUT` through the FIND-1-3 clause, so a cited
> number with no artifact was itself a finding.

**Venue:** the dev box — macOS/arm64, OrbStack, `nicolaka/netshoot` on linux/arm64, Linux
7.0.11-orbstack. **Cost: $0** (CLAUDE.md rule 3b — the free reproduction comes first).

**THE HEADINGS ARE DELIBERATELY *NOT* `[E:…]` CITATIONS, AND THIS FILE PROVED WHY:** writing them in the
citation form made `evidence_transcripts.rs` FAIL immediately — `scanned_docs()` covers all of
`deploy/**.md`, so this very file was scanned and its ids could not resolve. The mechanism caught its own
documented gap, on the person who documented it. The ids above are RESERVED so the widening is a one-line
change per heading.

**Why unresolvable:** `bench/tests/evidence_transcripts.rs::evidence_dir()` is hardcoded to
`deploy/l3c/evidence` while `scanned_docs()` covers all of `deploy/**.md` — so a citation from an L5.1
doc to this file is unresolvable BY CONSTRUCTION and would red `just guardrails`. Widening that is a
MECHANISM change owed its own mutation proof — tracked as **DEBT-28**.

---

## TRANSCRIPT `l51-rto-01` — the RTO / TLP floors, timed from real retransmits

```
=== L5.1 FACT INTAKE — Linux TCP RTO_MIN, measured from the real producer ===
date_utc: 2026-07-29T15:26:07Z
command: docker run --rm --cap-add NET_ADMIN --cap-add NET_RAW nicolaka/netshoot:latest bash probe5.sh
image_digest: sha256:b09d9b21381f47a79b3cbcb30da25266dc17186ea00ae65e99fdc51396f48e70
--- output ---
venue: Linux 7.0.11-orbstack-00360-gc9bc4d96ac70  container: linux/arm64
tcpdump stderr (NOT suppressed):
    tcpdump: verbose output suppressed, use -v[v]... for full protocol decode
    listening on lo, link-type EN10MB (Ethernet), snapshot length 262144 bytes
    17 packets captured
    34 packets received by filter
    0 packets dropped by kernel

POSITIVE CONTROL — retransmitted segments must be >= 2:
7

inter-packet deltas for the 100-byte segment (tcpdump -ttt):
    00:00:00.308877
    00:00:00.213113
    00:00:00.215194
    00:00:00.417696
    00:00:00.821266
    00:00:01.666313
    00:00:03.256005
exit_status: 0
```

**Reading.** Deltas **213 / 215 / 418 / 821 / 1666 / 3256 ms**. The ×2 ladder from the first RTO on is
the INTERNAL DIFFERENTIAL that authenticates the base — a coincidental first value does not double five
consecutive times. Positive control: 7 segments captured, **0 dropped by kernel**.

## TRANSCRIPT `l51-rto-02` — the kernel counters separating the TLP from the RTOs

```
TcpExtTCPLossProbes   0 -> 1
TcpExtTCPTimeouts     0 -> 4
retransmits observed        5      (1 + 4 = 5, exact, no residual)
deltas   208 / 210 / 407 / 866 / 1665 ms   (tcp_early_retrans = 3)
```

**Reading.** The FIRST floor interval is a **Tail Loss Probe**; the SECOND is the first true **RTO**.
They coincide on this venue (~208 vs ~210 ms) ONLY because loopback SRTT is microseconds, so each lands
on its own floor — **they would DIVERGE on a larger-SRTT venue.** Every constant therefore names which
event it rests on, and the derivation rests on the **RTO** (governing and slower), never the TLP.

## Two captures, neither superseding the other

| capture | deltas |
|---|---|
| A (v1.22) | 213 / 215 / 418 / 821 / 1666 / 3256 ms |
| B (v1.23) | 208 / 210 / 407 / 866 / 1665 ms |

**n = 2 is a PAIR OF SAMPLES, NOT A DISTRIBUTION** — no mean, no band-with-confidence, and no single
value may be quoted as *the* floor. Derivations gate on the **worst (largest) observed end**:
**RTO ≥ 215 ms, TLP ≥ 213 ms.** A further capture may only WIDEN the band.

## Known gap (Step-4.7 cloud FIND-1-2)

Both captures are **Linux kernel TCP on loopback**. **gVisor's netstack is a separate userspace TCP**
implementation with its own `MinRTO` — documented as **200 ms**, matching, but that is a code constant,
not a transcript. De-fanged because the derivation rests on the RTO and never on the TLP. A $0 local
`runsc` re-run is owed to the first rung that ships onto a gVisor venue, NOT to L5.1.
