# A `--listen` wildcard refusal must CANONICALISE the IPv4-mapped form, or it fails OPEN

Every `--listen`/`--listen-addr` path in this repo refuses the WILDCARD, citing SPEC §7 ("bind the ONE
address the driver will reach this peer on, never every address on the host"). All four sites tested
`addr.is_unspecified()`, and **that is bypassable**. Measured on this tree:

```
[::ffff:0.0.0.0].is_unspecified() = false      // Ipv6Addr::is_unspecified is true only for `::`
TcpListener::bind("[::ffff:0.0.0.0]:0")        // -> reports [::]  ← the TRUE wildcard
connect via 127.0.0.1:<port>                   // -> Ok            ← reachable over IPv4
```

So `--listen [::ffff:0.0.0.0]:9000` exposes an unauthenticated, state-applying listener on every
interface while the refusal that exists to prevent exactly that says nothing. A stated boundary control
failing OPEN is worse than none: the doc comment asserts the property, so nobody re-checks it.

**The fix, applied at every site — canonicalise BEFORE the predicate:**
```rust
pub fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip { IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(IpAddr::V6(v6), IpAddr::V4), v4 => v4 }
}
pub fn is_wildcard(ip: IpAddr) -> bool { canonical_ip(ip).is_unspecified() }
```

**Raise it once, fix it N times.** A predicate on an address is never at one site: L4.1b had four
(`follower_listen`, `echo_listen`, `SessionTcpListener::bind`, `floor --listen-addr`). Grep
`is_unspecified()` / `is_loopback()` across the whole crate before declaring it fixed.

**`is_loopback()` has the same hole, failing the other way.** `[::ffff:127.0.0.1].is_loopback()` is
`false` (it is not `::1`), so a mapped loopback peer is classified as ROUTABLE and sent down the
cross-node IMDS path, where it refuses. That fails CLOSED — safe, but still the wrong classification, and
two predicates must agree on what an address denotes. Canonicalise both.

**Pin it with a differential.** The oracle asserts `{0.0.0.0, ::, ::ffff:0.0.0.0, ::ffff:0:0}` are ALL
refused *and* that `{127.0.0.1, 10.0.1.23, ::1, ::ffff:127.0.0.1}` are ALL admitted — otherwise "refuses
IPv6 entirely" passes. Mutation-proven: reverting `is_wildcard` to the naive form reds it.

**★ AND: a helper whose docstring claims TOTALITY must have an EXECUTABLE totality guard, in the same
commit. ★** I wrote *"every `is_unspecified()` / `is_loopback()` test in this crate must go through this
first"* while applying it at the four WILDCARD sites and missing three `is_loopback()` ones — one of which
(`session_metric_for`) silently filed a loopback curve under the pod-to-pod metric. A behavioural test
cannot catch the NEXT missed site, because that site does not exist yet; only a rule over the source can.
So the guard is a scan of `bench/src/**` for the naive predicates, excluding (a) lines that already call
the helper, (b) comment lines, and (c) occurrences inside string literals — with string state tracked
ACROSS lines, since `\`-continued assertion messages leave a continuation line with no quote of its own
and a per-line parity check reads it as code. Mutation-proven by planting a naive predicate at a real call
site. Without it, "the sweep was total" is a sentence, and the next reader trusts it.

Related: [[when-you-retract-a-claim-grep-for-the-CLAIM-not-the-citation-and-vary-the-phrasing]],
[[an-rc8-authenticated-label-for-a-connect-out-driver-must-arrive-in-band-not-via-a-flag]].
