A real-syscall floor probe (UDP loopback, fsync, IPC) runs a FIXED offered-rate grid
tuned for the D10 cloud box, but its e2e "valid:true" test executes LOCALLY. Unlike
the in-process ring (sub-µs, sustains any grid rate trivially), a syscall round-trip
is µs-scale, so the e2e `assert!(success)` COUPLES to the dev box sustaining the grid's
LOWEST offered rate (valid:true ⇔ ≥1 rate sustained ⇔ the lowest sustains, since
sustainability is monotone-decreasing in rate). Write the assertion (the deliverable
demands valid:true locally, per the design) but give it a diagnostic that names BOTH
causes of a red — "pipeline stubbed/incomplete OR the committed grid's lowest rate has
no dev-box headroom" — and FLAG the coupling to the orchestrator. The fix for a
loaded-box flake is a grid whose lowest rate has generous local headroom (add a lower
rate), NOT weakening the test. Positive-control / anti-phantom tests do NOT have this
coupling: they call measure_rate directly at a self-chosen LOW rate and assert only
`!LostSample` + `n == all` (both robust to an Unsustainable timing verdict, since the
engine records every completed sample and only a GENUINE drop lowers n or flips to
LostSample — impossible with strict one-in-flight on loopback).
