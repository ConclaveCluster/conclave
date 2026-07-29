# A COUNT in a durable artifact must be RE-MEASURED by whoever restates it — never copied forward

L5.0 produced FOUR corrections-of-a-correction, and every one was the same shape: **a number inherited
across an edit rather than re-measured at the point of use.** Not a wrong measurement — a measurement that
was right on its measurement date and was then quoted somewhere it had stopped being right.

The worked case. A mutation matrix declared itself "the AUTHORITATIVE copy for the whole suite" and recorded
row G as reddening *"both `l5_commit_gate` tests and both `l5_bend_not_break` tests"*. A fix round then added
three arms to `l5_bend_not_break`. The count was restated in two more places and in a guard-registry hazard,
each author faithfully copying the authoritative source. Re-measured by actually applying the row-G mutation:
it reds **six** tests, not four — and one of the new arms correctly stays GREEN, for a reason worth more than
the number (its frame is pinned by a full LOG, which no commit rule can free).

THE RULE: **if you restate a count, you own re-measuring it.** An artifact is authoritative for its
measurement DATE, not for all time, and "I copied it from the authoritative source" is exactly how a stale
number acquires four independent-looking confirmations. A corrected rationale that inherits a stale number is
still a false rationale (CLAUDE.md rule 1).

THREE PRACTICES THAT MAKE IT CHEAP:

1. **Record WHICH ITEMS, never HOW MANY.** A list survives an added arm; a count rots the moment one lands.
   The matrix header that says so is right, and the drift happened in the rows that ignored it.
2. **When the re-measurement disagrees, write out WHY the exceptions are exceptions.** "Six, not four" is a
   correction; "six, and the seventh stays green because its frame is pinned by a full log rather than by
   the commit rule" is what stops the next reader filing the green one as a hole. The explanation is the
   durable part; the number is not.
3. **Re-measuring is usually one command.** Applying the mutation and reading the test list cost under a
   minute here. The four corrections cost far more than four re-measurements would have.

The same rule covers anything with an arity: a registry row count, "N of M tests", "three call sites", a
mutation table, a claim register's evidence tally. If it is a number about the CURRENT tree, it is only true
of the tree it was measured on.
