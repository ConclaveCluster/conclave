# A test that MEASURES a quantity must bound it against the CONSTANT that quantity feeds

**Earned at L5.1, FIND-C-1 — and found independently, on a different axis, by the security seat the same
round. Two seats, two methods, one root.**

L5.1's only executable oracle that *measures* the detector's cadence window bounded it at **10 s**. The
timeout that window feeds, `LINK_PROGRESS_TIMEOUT`, is **4 s**.

> **The guard passed a window 2.5x LARGER than the constant it exists to protect** — and a window at or above
> `T` means a healthy idle follower is excluded **before its own first beat is due**, on every link, at every
> `n`, forever. At n >= 3 that is a self-inflicted majority loss arriving through the detector's own
> resolution rather than through any peer.

**The root, stated once:** `grep -rln LINK_PROGRESS_TIMEOUT` over the test tree returned the derivation file
and not the measurement file. **The measured window and the constant NEVER APPEARED IN THE SAME ASSERTION.**

## The trap that let it survive

Both files disclosed the weakness precisely and without hedging — *"read the AC5 clause as a floor under the
floor"*, *"a liveness guard, not a precision claim."* **That honesty is why it passed review.** It reads as
rigour, and it converts a defect into a known limitation. But a disclosure binds a READER; only an assertion
binds an EDITOR — and this repo's own history is that a disclosed principle is not a control.

## How to apply

1. **When a constant is derived from a measured term, grep the CONSTANT'S NAME across the test tree.** If the
   measured term and the constant never co-occur in an assertion, the derivation is prose no matter how good
   it is.
2. **Bound the measurement by the PHYSICS relation, not by a round number.** `measured < THE_CONSTANT` is
   rule-6 clean (it is physics, not the hypothesis), cannot flake at 3x margin, and is one clause.
3. **Disclose the tighter design inequality in the same message without gating it** — here
   `2 x measured + 3 x RTO <= T`, which had only ~21% margin on the dev box. Gating it would be gating the
   hypothesis; printing it means a reader notices the day it inverts.
4. **Prove the new bound bites:** mutate the input that sets the measured quantity (here the park cap, 1 ms
   -> 4 ms) and require the test to go RED. A bound added without that proof is another disclosure.
