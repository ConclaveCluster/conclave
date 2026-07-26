# When only a CHILD can authenticate the venue, ship the driver the FACT — never the derived LABEL

L4.1b cell 2 has box A running `floor --probe session --follower-peer <B>`: the DRIVER writes the
artifact (so it needs the metric id), but only the SPAWNED `conclave-node` child ever talks to box B (so
only the child holds box B's IMDS-authenticated identity). Three tempting shortcuts are all wrong:

* derive the label from the peer ADDRESS being routable — that is the pre-L4.0 `tcp-pod2pod-rt`
  collapsed-bucket hazard verbatim;
* let the driver keep `session-tcp-rt` and have the launcher grep the child's report instead — a curve
  measured UNDER replication filed under the plain baseline's id is the perfect phantom (the differ keys
  on `metric`, so it would be diffed against a no-replication baseline, or mistaken for a re-record);
* have the child announce the METRIC NAME and the driver trust it — a second, unaudited derivation.

**What works: the child announces the authenticated FACT on stdout (`REPL-PEER instance=<tok> az=<tok>`,
one rendered/parsed pair in ONE module — rule 3), and the DRIVER runs the audited derivation itself**
(`session_repl_metric(read_venue_identity(), announced_peer)`). Facts travel; labels are derived, in one
place. Mechanically: pipe the child's stdout ONLY in that geometry (every other invocation keeps stdout
inherited, so the committed baseline's recording path is byte-identical), announce BEFORE the
connect-back so the line is already in the pipe when the bounded accept returns, and read it after the
accept (never before — a blocking `read_line` on a pipe has no timeout).

**And propagate the child's EXIT STATUS**: the child exits non-zero when its link died or the follower
never acked, and without a `finish_leader_child()` that reaps it, relays its report and fails the run, the
driver publishes a cell whose replication label is false. Reap it with a BOUNDED wait + SIGKILL — an
unbounded `wait()` on a wedged child hangs a paid box until the cloud-init self-destruct backstop.

Related: [[an-rc8-authenticated-label-for-a-connect-out-driver-must-arrive-in-band-not-via-a-flag]].
