# A ruler-change whose new behavior the fast probe grid can't reach: cap in the pure test, byte-identity in the e2e

When a slice changes the benchmark ENGINE (the ruler) rather than a measured/apply
path — e.g. DEBT-4's `samples_for_rate(rate, n_ceiling) = min(n_ceiling, max(SAMPLE_FLOOR,
rate*MAX_MEASURE_SECONDS))`, a per-rate sample budget so a low-rate anchor doesn't cost
`n/rate` seconds — there is NO tail-percentile budget to assert (fabricating one violates
D3; say so in the module doc, like `fmt_units.rs`). The co-equal oracle is the pure
input→output contract + an e2e byte-identity proof.

KEY ANTI-FAKE TRAP: the NEW behavior (the cap) may be UNOBSERVABLE through the only
fast, network-free probe. The cap fires only for `rate < n_ceiling / MAX_MEASURE_SECONDS`
(here `< ceiling/30`). The ring grid's lowest rate is 500_000, and `500_000*30 = 15e6`,
so for ANY ceiling <= 15e6 NO ring rate is ever capped — new-behavior and old flat-n are
BYTE-IDENTICAL on the ring grid. udp/fdatasync WOULD take a real cap (their grids have
sub-33k rates) but need loopback / block storage and are far too slow for a unit test.

So:
1. Prove the CAP ONLY in a PURE unit test, with LITERAL expected values (`60_000`, not
   `rate*30`) across all three regimes (cap / clamp-to-ceiling / clamp-to-floor) + exact
   boundaries. This is the mandatory-negative teeth: flat-n / deleted fn returns the
   ceiling (`1_000_000 != 60_000`) and fails. Assert literals, never the impl's consts.
2. The e2e is then a STABLE byte-identity / no-spurious-cap REGRESSION guard through the
   real binary: `--n <below floor>` -> every point `n == ceiling` (byte-identical to
   flat-n, what the small-`--n` callers depend on); `--n <above floor, still < lowest*30>`
   -> every SUSTAINED point `n == ceiling` (no mid-band rate spuriously shrunk). It is
   GREEN against BOTH old flat-n and the new wired impl — its value is catching a wiring
   REGRESSION, not proving the feature.
3. DOCUMENT in the e2e WHY a cap assertion there would be VACUOUS (the 500k*30 = 15e6
   math), so a later reviewer does not "strengthen" it into a fake cap assertion on the
   ring grid. This is the same honesty move as `fmt_units.rs`'s "no fabricated drift
   budget for a display change".

Boundary craft: `rate*30 == SAMPLE_FLOOR` often has NO integer solution (50_000/30 =
1666.67) — pin the crossover with the tightest integer STRADDLE (1666 -> 50_000 floor;
1667 -> 50_010 passthrough) and say why in a comment. The exact `min` crossover DOES have
an integer point: at rate 500_000, ceilings 15e6 / 15e6+1 / 15e6-1 pin which operand
`min` selects. Related: [[peer-floor-drift-oracle-is-nobaseline-not-a-d4-test]].
