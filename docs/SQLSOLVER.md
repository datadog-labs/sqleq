# SQLSolver: `sqleq-solver`, the default prover

[SQLSolver](https://github.com/SJTU-IPADS/SQLSolver) (SIGMOD 2024, Apache 2.0) is a SQL equivalence
prover built independently of QED. **`sqleq-solver`** is a Rust rewrite of its proof engine
([below](#sqleq-solver)) and the axis of the same name: it reads the `Input` JSON the frontend
lowers to, the same the QED prover gets, needs no JVM, and is the prover `sqleq-check` asks by
default. `sqleq-check` does not ask the original: the JVM bridge that once ran it as a cross-check
of the port is gone ([below](#the-original-sqlsolver-and-the-bridge-that-was-here)).

Outside `--portfolio`, `sqleq-solver` is the **run's prover**: the default `--expect equivalent`
policy passes only when it proves every case. The QED prover, asked with `--qed`, is then a
**second opinion**, reported beside it in a table of its own, and the exit code of `--expect
equivalent` or `report-only` does not depend on it. A second opinion's proof against a `sqleq-fuzz`
counterexample on the same pair is still an alarm, which fails every run. Two modes count every
prover alike. Under `--portfolio`, a proof from `sqleq-solver` or the QED prover is evidence like
any other: it can make a case `equivalent`, and the combined verdict decides the exit code. Under
`--expect pinned`, every axis's pin is checked, so a moved answer fails the run. The point of having
more than one prover is that provers of different construction, reading the same IR, check each
other — see [VALIDATION.md](VALIDATION.md).

The original proves some pairs that Postgres does not treat as equivalent. Its false proofs known
so far, none of which `sqleq-solver` shares:

* **Any two `UPDATE`s of one table are `EQ`**, on its SQL-text entry point
  ([below](#the-update-unsoundness-on-the-sql-text-path)). `sqleq-solver` reads no SQL text: the
  frontend reduces a DML pair to the queries computing its effect before it lowers anything.
* **`UNIQUE` is read as "no duplicate rows at all"**, while Postgres allows any number of NULLs
  ([below](#unique-means-something-different-here)). The plan's schemas, and the job's DDL, declare
  a key only over `NOT NULL` columns.
* **Every `CAST` is erased**, which equates `CAST(a AS REAL) / b` with `a / b`.
* **A boolean value in a `SELECT` list is read as two-valued.** The original proves `SELECT x IS NOT
  NULL AND x <= 5 FROM t` equivalent to `SELECT x <= 5 FROM t`, but on a row where `x` is NULL the
  first is FALSE and the second is NULL. In a `WHERE` the two filter alike, so only a projected
  value is affected. The pair is pinned
  ([`tests/pairs/booleans/projected_null_guard.sql`](../tests/pairs/booleans/projected_null_guard.sql)),
  and `sqleq-solver` does not prove it.

`sqleq-solver` gets each of these right by construction (see [*Where it deliberately
differs*](#where-it-deliberately-differs-from-the-original)). An `EQ` from it is still a claim to
check against `sqleq-fuzz`.

## Reproducing this

`sqleq-solver` is reproducible from this repository alone, Z3 included: `cargo build --release`
builds it (the `solver` feature is on by default), and `sqleq-check` finds it.

## Verdicts are not symmetric

The driver answers each row with one raw verdict, and `sqleq-check` buckets it
(`src/check/axes/solver.rs`). Only `EQ` is a claim:

| raw | means | bucket |
|---|---|---|
| `EQ` | proved equivalent | `proved` / `proved-literal` |
| `NEQ` | **no proof found** | `no-proof` |
| `UNKNOWN` | no proof found | `no-proof` |
| `NOIR`, `NOTRANS` | the frontend built no plan, or the plan could not be translated — ours, not theirs | `unsupported` |
| `TIMEOUT`, `HANG` | the per-row cap ran out; `HANG` is a row that would not stop | `timeout` |
| `ERROR` | the driver failed on the row, or died on it | `error` |
| — | no answer came back for the row | `missing` |

`EQ`, `NEQ`, `UNKNOWN` and `TIMEOUT` are SQLSolver's own `VerificationResult` values, and
`sqleq-solver` never writes `TIMEOUT`. A row the cap cut off is marked `killed`, whatever it then
answered, and that turns anything but an `EQ` into `timeout`: "we stopped asking" is not "they found
no proof". After a `HANG` the driver halts its own process, and `sqleq-check` resumes it on the rows
still unanswered. A driver killed on a row — out of memory under a cap, or a crash — has that row
recorded as `ERROR` with `died: true`, and the pass goes on past it.

**`NEQ` is not a counterexample.** SQLSolver is meant to be sound and is incomplete, and `NEQ` is
what it returns when a proof attempt fails, not when it has refuted anything. The harness collapses
`NEQ` and `UNKNOWN` into one bucket deliberately, so that no downstream reader can read `NEQ` as a
refutation. `sqleq-fuzz` remains the only disprover in the system.

### Two kinds of `EQ`

An `EQ` can come from a proof or from the two sides being one plan already, and the two are not
worth the same. On its SQL-text entry point the original answers the second kind first: before it
solves anything, `getVerifyResult` asks `PlanSupport.isLiteralEq`, which compares the plan trees
assembled from the two texts. An `EQ` from there says the two queries are the same query — not that
the prover related two different ones. Counting those as capability repeats the mistake the qed
axis's own reflexivity check exists to avoid.

`sqleq-solver` asks that question itself, as a tier 0 before any solving: it compares the two raw
IR trees and labels an `EQ` from there `"literal": true`. `proved` means the solver proved it;
`proved-literal` means the two sides were identical and no solving happened. An `EQ` with no label
reads as a proof rather than being quietly downgraded, so the inflation this guards against cannot
come back as an undercount.

### An `EQ` is about the rows

The driver does not see the `ORDER BY` a query ends in: a plan carries one only where a slice reads
it. So an `EQ` says the two plans return the same rows, and what it says of a pair in which a
query ends in an `ORDER BY` depends on what the frontend found about the two orderings, which the
plan states beside its queries (`order`; [SOUNDNESS.md](SOUNDNESS.md#and-the-order-they-come-in)).
Where it shows them the same, or neither query ends in one, the bucket is `proved` or
`proved-literal`. Where it does not, `sqleq-check` writes `proved-unordered` or
`proved-literal-unordered`: a proof of the rows, which does not pass `--expect equivalent`.
`sqleq-solver` itself answers `EQ` either way, run by `sqleq-check` or by hand on a plan.

## The SQLSolver pass in `sqleq-check`

Without `--portfolio`, `sqleq-check` asks `sqleq-solver` about every pair in a run in a pass of its
own, after the frontend's and, when asked, the QED prover's. Two things shape it:

1. **The driver halts itself** on a row that will not stop, after writing that row, so something
   has to notice the missing answers and resume on a fresh process. A per-case call has nowhere to
   put that loop.
2. **The per-row cap is load-sensitive.** Under `-j 8` a row near the cap decides differently than
   it does alone, and a verdict that changes with `-j` is not one. So by default the rows go
   through one driver process, sequentially. `--sqleq-solver-jobs N` runs N drivers side by side,
   each over its share of the rows, at that price.

So `run_case` does one SQLSolver-axis thing — it packages the plan, while the case's working
directory still exists — and a single pass at the end asks the driver about every job.
The packaging cost is discounted from the case wall time, so a run's frontend and QED timings stay
comparable to one without the SQLSolver axis.

`sqleq-check --portfolio` is the one exception, and gives up the second point on purpose: it
asks `sqleq-solver` about each case beside the other backends, inside that case's deadline, because
one combined verdict within a time budget is what it is for. Its answers near the cap can therefore
vary with load; the sequential pass stays the one to pin.

## `sqleq-solver`

`sqleq-solver` (`src/solver/`) is a Rust rewrite of the part of SQLSolver that a plan reaches
(`Verification.verify(RelNode, RelNode, Schema)`): from the `Input` JSON to a verdict, without
Calcite, without SQL text, and without a JVM. Its binary reads a file of jobs and writes a file of
result rows, one a job (`src/bin/sqleq-solver.rs`).

What it rewrites, in the order the ladder runs it:

* **Tier 0** on the raw IR: two identical trees answer `EQ` with `literal: true`, before anything
  is parsed.
* **Translation** to U-expressions (`UExprConcreteTranslator`), then **normalization**
  (`UNormalization`, `QueryUExprNormalizer`), **integrity-constraint rewriting**
  (`QueryUExprICRewriter`, with the constraints read from the IR's own schemas) and
  **alpha-equivalence** — the rung that answers most of SQLSolver's proofs.
  Normalization also merges a row's matched and unmatched summands (`Σ X·N + Σ X·¬N` is `Σ X`
  when `N` is 0/1, and has its zero-ness under a squash), which the original reaches only through its
  LIA\* rung.

  When those normal forms are not proved equal, the ladder tries them once more with **a squash
  lift**. The 0/1 factors that every summand of a squash holds, each mentioning none of its
  summand's own vars, move out of it (`‖Σ_V c·b‖ = c·‖Σ_V b‖`).
  * **What it proves.** A group's presence is such a squash, so a `GROUP BY` key that a filter holds
    to a constant or a parameter becomes an equality on the group's output column, which then pins
    it. So `GROUP BY a, b WHERE a = 1` has the groups of `GROUP BY b WHERE a = 1`.
  * **Why it is an extra attempt.** The lift moves factors in ways the other side's normal form may
    not follow, so it is tried beside the plain form, never instead of it, and nothing proved
    without it is lost.
  * **What the attempt costs.** It runs only where it moved a factor that mentions a var. Its
    normalization gets a second of its own (`prove::LIFT_BUDGET`), past which it starts no further
    round, and only the rungs that compare normal forms, not the bag rung's search.
  * **Which term it compares.** The second is read between rounds, so how many rounds run depends
    on how fast the machine is. The answer must not depend on it more than that. A round that
    outgrows the size budget is taken not to have started: the rungs compare the term the round
    before it left, which is the term they are given when the second runs out before that round.
    Only a first round that outgrows the budget leaves the attempt nothing to compare.

  A correlated subquery reads the row of the query it sits in: its term is an ordinary
  term with a free var, bound by the sum that encloses it, the way an uncorrelated `IN` already
  puts its outer operand inside the inner sum. A table's key is used across that boundary too: a
  subquery's row of a keyed table that agrees on the key with a row the outer query holds is that
  row (`k IN (SELECT k FROM t WHERE p)` over `t` itself is `p`), and a factor the outer product
  holds is dropped from inside its squashes. Normalization stops after 25 seconds, both attempts
  together, wherever it is. A round is a sequence of steps, each of which maps a term to an
  equivalent one, and one round can run for minutes on a term well inside the size budget. So the
  time is read inside a round too: the step it runs out in is abandoned, and the rungs get the
  term the last finished step gave, which is equivalent to the input.
* **The set solver** (`SetSolver`), asking Z3 about terms whose every summation is under a squash
  or negation. Its values are one uninterpreted sort, not the original's integers, reals and strings.
  Each order comparison carries the order its operands are compared in (`uterm::Order`, set by
  `translate::order_of`), and the encoding reads that order's laws:
  * **INTEGER** against INTEGER: each operand's rank is an exact integer, and an integer constant's
    rank is itself. So `a > 10` is `a >= 11`, `5 <= a AND a <= 5` is `a = 5`, and `a < 1 AND a > 1`
    holds of nothing. The IR's INTEGER also carries dates and timestamps, but those reach a
    comparison only as opaque terms (`q_conv_*`, `q_arith_add_date_integer`), whose ranks are free,
    so nothing discrete is concluded about them: `d >= $1 AND d < $1 + 1` stays apart from
    `d = $1`.
  * **VARCHAR, DATE, TIME, TIMESTAMP**: a total order whose `=` is identity, with ranks free and
    constants unordered. That is antisymmetry, transitivity and totality, and nothing about which
    of two constants is smaller, so it holds under any deterministic collation. A VARCHAR `<`
    reaches the IR only under `C` or `POSIX`; under another collation the frontend writes an
    uninterpreted `q_str_lt` call.
  * **Anything else**: REAL, whose `=` ties `2.0` and `2.00`; INTERVAL; VARBINARY; BOOLEAN; and two
    operands of different types. Here the only order fact is that `a <= b` is `NOT (b < a)`. That
    holds wherever it is used: every order comparison sits under its operands' not-null guard, and
    the non-`NULL` values of one type are totally ordered.

  Ranked comparisons are false when an operand is `NULL`, as the evaluator reads them. Free ranks
  assume no more than a total order, because a quantifier-free formula over `<` and `=` is
  satisfiable in a total order iff it is satisfiable over the integers, and nothing does arithmetic
  on a rank.

  `MAX` and `MIN` compare in their column's order too, so an extremum meets the anti-join that
  spells it out. Over strings they do not: they read the database's default collation, a VARCHAR
  `<` reads `C`, and under `en_US.utf8` the `MAX` of `'a'` and `'B'` is `'B'` while under `C` it is
  `'a'`. Before this distinction, sqleq-solver proved such a pair
  (`tests/pairs/comparisons/max_default_vs_c_collation.sql`).

  Normalization reads two order facts directly. `a <= a` is `a IS NOT NULL`. `c <= x AND x <= c`
  for a non-`NULL` constant `c` is `x = c`: the span an index lookup writes for an equality, which
  then substitutes and eliminates as a written one does.
* **Bag congruence** (`bagsolver`), a rung the original does not have, after the set solver. A query
  without `DISTINCT` keeps a sum at the top, so no rung above hands it to Z3, and two such queries
  that say the same thing in two ways (`x IS NULL OR x IS NULL`, an `IN` list a disjunction already
  implies, an `UPDATE` guarded by `col IS DISTINCT FROM $1`) went unproved. This rung matches the two
  normalized terms' structure: sums by a bijection of their bound vars that keeps each guarded by
  the same tables, sums of terms one to one, and products by their factors that are not 0/1, which
  must match exactly. Only the 0/1 factors go to Z3, as `ctx ⇒ (A ⇔ B)` with `ctx` saying each matched
  table holds its row. Matched products are then equal wherever their shared factors are non-zero,
  so the claim is pointwise; a different number of tables, or a predicate that changes how often a
  row counts, is not matched and not proved. A term that is 0 on every database matches 0. Such a
  term is a sum or product whose 0/1 factors Z3 shows cannot hold together, given its tables, as
  in a contradictory range. Two sums of terms of different lengths are first rid of such summands.

  Two sums of terms that do not match one to one are compared row by row, where every summand is
  a sum over the same rows: a `CASE` against the `UNION ALL` of its branches, one split of a table
  against another, a table against its split. Each summand is renamed to the first one's vars (a
  summand that reads a table twice has no one such renaming, and is not compared), their factors
  that are not 0/1 must then be the same in every summand, and Z3 is asked whether the two sides
  count the same at every row, `ctx ⇒ Σ_i [A_i] = Σ_j [B_j]` over the integers. A branch that
  drops a row, counts one twice or returns another value leaves the two sums apart at that row.
  The normalizer writes some summands without their sum, and those are read back as one first. A
  condition on a column the query returns is a condition on the output row, and stands outside the
  sum: `c · Σ_x b` is `Σ_x c · b`. A branch that returns whole rows of a table has the output row
  for its row and no sum at all: `t(out) · b` is `Σ_x t(x) · [x = out] · b`. The second is the
  form of the rows an `UPDATE` leaves, so an `UPDATE` stated as one `CASE` over the table is
  proved against the rows it writes under `UNION ALL` with the rows it leaves.

  Its encoding (`smt`, shared with the set solver) also
  reads `CASE`, `COALESCE` and NULL sentinels as selections, with the exclusivity of their guards a
  proof obligation; gives every row its table's NOT NULL columns and the BOOLEAN domain; and pairs
  aggregates and scalar subqueries across the sides by the same matching. A guard of a selection
  may be a sum of 0/1 terms, as the nullness of a `CASE` over a nullable column is (one summand
  per branch that yields NULL): it is read as "one of them holds", under the obligation that no
  two do. Read as the uninterpreted sum it was before, two sides were equal only where they listed
  its summands in one order, and the normalizer orders terms by the names in them, so an `UPDATE`
  against the same one guarded by `col IS DISTINCT FROM $n` was proved for one `n` and not for
  another. A question that fails with such a guard read is asked once more without that reading.
  The rung gives up five seconds into a pair's ladder, both attempts together.
* **Row slices**, where the IR settles them, not through the original's `OrderbySupport`. A literal
  `LIMIT` of one or more over a query that cannot return two rows keeps every row (`card`): a table
  whose NOT NULL unique key a conjunct of the `WHERE` or of an inner join's `ON` holds to one value
  (a literal, a parameter, a column equated with one) contributes one row at most, and so does a
  group whose keys are all held. `LIMIT 0` keeps none and `OFFSET 0` all. Before translation, the
  same slice — same sort keys and counts — of two sources proved to return the same bag is replaced
  on both sides by one fresh table (`opaque`), and so is the same opaque aggregate (the frontend's
  `DISTINCT ON` carrier) over equal sources. That reads a slice as a function of its source's bag,
  the reading QED's opaque `limit` and the frontend's `strip_identical_pagination` already take; a
  slice over an `ORDER BY` translation erases is not replaced unless its own keys cover every
  column, since that order decides the ties. The table that stands for a slice keeps what the
  slice's rows keep of their source: a column the source never returns NULL in is `NOT NULL`, and
  a key of the source is a key (#416). So `NOT IN` against `NOT EXISTS`, and `IN` against a join,
  are proved over a slice both sides hold as they are without it. The table of an opaque
  aggregate has every column nullable and no key.

Not rewritten: the **LIA\* rung**. What it adds over the rungs above is mostly reasoning across
summands (a disjoint `OR` against a `UNION ALL`, a count compared with a constant), and several of
its encodings do not hold for Postgres as written. Its integer reading of dates and timestamps is
one: `ts >= k AND ts < k + 1` is not `ts = k` for a timestamp, and `'infinity'::date + 1` is
`infinity`, so even `d + 1 > d` fails. The IR names every temporal operation and conversion
(`q_arith_add_date_integer`, `q_conv_date_timestamp` and the like), which is what such a rung would
have to interpret, infinities included. **`LIMIT`/`OFFSET`** (`OrderbySupport`) is not rewritten
either: any slice the rule above does not settle is refused (`unsupported-sort`). A bare `ORDER BY`
is erased, which is sound under the bag semantics `sqleq` decides.

### Where it deliberately differs from the original

Each difference is there for soundness:

* **Three-valued logic is explicit.** A predicate translates to separate TRUE and FALSE terms, so
  `NOT` of an UNKNOWN comparison stays UNKNOWN and `NOT IN` gets its `NULL` rule. A single 0/1 term
  per predicate would make `NOT (s LIKE 'a%')` hold on a `NULL` `s`, and a projected boolean FALSE
  where Postgres returns NULL.
* **No cast is erased.** Every cast in the IR is an uninterpreted function of its operand. The
  original erases casts, which equates `CAST(a AS REAL) / b` with `a / b`; and a cast between equal IR
  types is not treated as an identity either, since the frontend drops the ones that are.
* **A value keeps its type.** Postgres picks a function by its name and argument types, so every
  uninterpreted symbol (a cast, `/`, any function) is named after its operand and result types:
  `/` on two integers truncates and on a decimal does not, and `CAST(1 AS TEXT)` is `'1'` where
  `CAST(1.0 AS TEXT)` is `'1.0'`. A constant is a value of its own type, compared exactly and never
  through a float, so `1`, `1.0` and `1.00` are three values that `=` calls equal. SQL's `=` is read
  as identity, which lets normalization put one side in place of the other, only between two
  values of one type on which it is identity; between two decimals, an integer and a decimal, two
  intervals, or two values of the opaque VARBINARY (which stands for `double precision`, where
  `0 = -0`, and for arrays, whose `=` is their elements') it compares the values through a key.
  The exception is an opaque column the schema lists in `opaque_identity`: the frontend lists
  those whose Postgres type has an identity `=` (`bytea`, `uuid`, `money`, the discrete ranges,
  arrays of integers or strings; `src/types.rs`, `opaque_identity`), and on a bare reference to one
  `=` is identity again. So it is on a parameter the input lists in `identity_params`: the frontend
  lists one that the pair compares only with columns of one such type (`param_types`,
  `identity_params`), which Postgres then types as that column's type, so `fact.version = $1` and
  `version.id = $1` give `fact.version = version.id`. Deduplication (`DISTINCT`, `GROUP BY`, `UNION`, `INTERSECT`, `EXCEPT`)
  binds its output to its input by identity, so over a column whose `=` is not identity, where
  Postgres keeps one row of each class of `=`-equal values and a cast to text can tell which, it is
  refused (`dedup-not-identity`). So is a `MAX` or `MIN` over such a column
  (`extremum-not-identity`): it binds the extremum to an input by identity, so two inputs that `=`
  calls equal, neither above the other, were two extrema where Postgres returns one of them, which
  one depending on the order it reads them. Two string constants are not ordered by
  bytes, which only the `C` collation does. The two sides' output columns must have the same types,
  since `TRUE` and `1` are one term. A literal that does not denote a value of its IR type (an
  INTEGER `1e-5`) is refused.
* **Functions are not assumed strict.** Only functions known to be `NULL` exactly when an argument
  is derive their nullness; any other function — parameter carriers included, since a parameter
  may be bound to `NULL` — gets an uninterpreted nullness of its own. A name is such a function
  only over the operand types it is one for: `upper` and `lower` of a string (of a range they are
  its bounds, `NULL` where it has none), `to_char` of a number (of a timestamp it is `NULL` for an
  infinite one), `substring` with integer positions (with a pattern it is `NULL` where nothing
  matches).
* **Rules that are unsound as written in the original are left out**, and sums compare as true
  multisets (`UAdd.equals` is a one-way set comparison under which `a + a` equals `a + b`).

So the two disagree in both directions: some pairs the original proves `sqleq-solver` does not
(the LIA\* rung, pairs that rely on a parameter never being `NULL`, and the false proofs listed at
the top), and some `sqleq-solver` proves the original, asked through its bridge, did not (rewrites
the original does not normalize, pairs where it ran out of time, and plans the bridge refused: a
`FROM`-less query, lowered over the bare `"singleton"`, and a `VALUES` cell that computes its
value). Either way an `EQ` is a claim to be checked against `sqleq-fuzz`.

### How it is checked

What gates a change in CI is the module's tests and the pinned pairs. `cargo test --features solver`
runs the unit tests, which pin the three-valued truth tables against a reference evaluator and the
ladder's answers on hand-written plans. The `sqleq-solver` job then drives the built binary through
`sqleq-check`: its tests of the SQLSolver pass (`tests/check/real_solver.rs`), and every pair
under [`tests/pairs`](../tests/pairs/README.md) on the `sqleq-solver` axis, which fails on any pin
that moves, a proof of a pair pinned `not-equivalent` included.

The examples under `examples/solver/` are manual tools, not gates. CI compiles them and runs
none, because each needs inputs that are not in this repository: a job file (the `{name, ir,
schema}` lines `sqleq-frontend --sqlsolver --ir` writes, one per pair), and for `phase2_gate` also
a file of result rows to set the ladder's against and results from the fuzz axis. `phase2_gate.rs`
runs the ladder over a job file and joins it row by row against those rows (`{name, verdict,
literal?}` per line, the driver's row format; it was written to compare against the original's)
and a file of fuzz verdicts (one `{name, fuzz: {verdict}}` per line), failing on any `EQ` over a
pair the fuzz axis refutes.
`normalize_check.rs` evaluates each side before and after normalization, and both sides of every
proved pair, on small random databases that respect the schemas' column types and constraints,
using the module's concrete evaluator.

### Building

The `solver` feature, on by default, compiles Z3 from source and links it statically, so the
binary needs nothing at run time; the first build takes minutes and needs cmake 3.26 or newer
and a C++20 compiler whose standard library has `<format>` (GCC 13 or newer).

## The original SQLSolver, and the bridge that was here

Until the JVM cross-check was removed, `sqleq-check --sqlsolver-jvm` asked the original SQLSolver
in `sqleq-solver`'s place, as the axis `sqlsolver-jvm`: a second implementation of the same prover,
over the same jobs, to check the port against. It ran through a bridge in `tools/sqlsolver/`
(`IrToRel.java`, which built a Calcite plan pair from the `Input`, and `IrDriver.java`, which ran
the pairs) over a fork of SQLSolver with Calcite removed.

It was removed because it never decided a verdict, no CI job ran it, the fork it needed is not
published, and it has the false proofs listed at the top. (The cross-tool benchmark under `bench/`
runs the original SQLSolver as a tool of its own, on SQL text; that is unchanged.) The axis, the flags `--sqlsolver-jvm` and
`--sqlsolver-tree`, the variables `$SQLEQ_SQLSOLVER` and `$SQLEQ_SQLSOLVER_DEPS`, the bridge's two
files and the axis's pins are gone; the files are in the repository's history. An `expect
sqlsolver-jvm` line in a pair file is a header error that says to delete the line.

Two things of the bridge's stay as they were, because `sqleq-solver` was built to be driven in the
original's place:

* **The job.** `sqleq-frontend --sqlsolver --ir <input.json>` still writes `{name, ir, schema}`,
  with the schema as the MySQL-dialect DDL described below, and still refuses a plan whose tables
  share a name. `sqleq-solver` reads the plan's own `schemas` and not the DDL.
* **The driver's command line and rows.** `sqleq-solver <jobs> <results> --timeout-ms=N`, the
  verdict vocabulary above, and exit status 3 for the self-halt are `IrDriver`'s.

The rest of this section is what is known about the original, kept because `sqleq-solver` is
measured against it and because the job still has its shape. Where it says SQLSolver, it means the
Java implementation. Nothing upstream was modified by any of this, and nothing is filed against it.

### The `UPDATE` unsoundness on the SQL-text path

**Any two `UPDATE` statements against the same table are reported `EQ`, whatever they do.**

`VerificationImpl.getVerifyResult` consults `PlanSupport.isLiteralEq` *before* it does any solving,
on both of its branches. `isLiteralEq` re-parses both sides with the legacy WeTune MySQL parser and
compares the assembled plans structurally — and that grammar reduces an `UPDATE` to its bare table
reference:

```
UPDATE t SET a = 1  WHERE b = 2 AND c = 3   ->  ast = `t`   plan = Input{t AS t}
UPDATE t SET a = 99 WHERE b = 2             ->  ast = `t`   plan = Input{t AS t}
isLiteralEq = true          -> EQ, with neither the SET list nor the WHERE clause compared
```

Confirmed against the jar with plain literals and a hand-written schema, no parameters and none of
our encoding involved: differing `SET` lists, differing `WHERE` clauses, a `WHERE` against no
`WHERE`, and a correlated subquery against no predicate all return `EQ`. Two *different* tables are
compared, so that pair answers `UNKNOWN`; `RETURNING` is rejected by the legacy grammar outright.
`INSERT` and `DELETE` truncate to the same bare table, but `assemblePlan` then returns null and the
pair falls through to `UNKNOWN` — safety by accident, not by design.

`SELECT` is unaffected. The legacy parser either parses a query in full or returns nothing; it
never silently truncates one. The single clause it drops is `FOR UPDATE`, which changes locking and
not the returned rows. `LIMIT`, `OFFSET`, `DISTINCT`, `ORDER BY`, `UNION`/`UNION ALL` and `HAVING`
were each checked and all survive.

**Why it does not reach `sqleq-solver`.** The collapse lives in `isLiteralEq`, which reads SQL
text. `sqleq-solver` reads a plan: the frontend reduces a DML pair to the queries computing its
effect before lowering it (`src/dml.rs`), so the prover only ever sees two queries. Anyone driving
the original's own SQL entry point has to quarantine every pair with a side that is not a query, by
the structural rule — this prover does not model DML — rather than by a list of the keywords that
happen to be dangerous today: `INSERT` and `DELETE` currently answer safely only by accident.

### Parameters

A parameter arrives in the plan as the frontend's nullary carrier `qpN`, an uninterpreted function
of no arguments, minted under one name on both sides. A 0-ary uninterpreted function is a free
constant, and a free constant shared by both sides is exactly parameter semantics: the obligation
becomes `∀ params. Q₁(params) ≡ Q₂(params)`. It must never degrade to substituting a literal, which
would prove equivalence at one value and claim it for all.

Binding is **by index** — `$1` on the left is `$1` on the right — the same choice the qed and fuzz
axes make. See [SOUNDNESS.md](SOUNDNESS.md).

### The schema is MySQL-dialect DDL

The original's `CalciteSupport` hardcodes `DB_TYPE = MySQL`, so its `-schema` is parsed by a MySQL
ANTLR grammar, and the job's `schema` is written for that. It is rendered from the IR's own
`schemas`, so the table a scan index names is the table the DDL declares, and nothing new parses
Postgres; `sqlsolver::emit_mysql` writes backticked identifiers, one `CREATE TABLE` per table.

The type vocabulary is closed. An IR schema's types are the prover's: five plus the temporal ones,
mapped as:

| ours | emitted |
|---|---|
| `INTEGER` | `int` |
| `DATE`, `TIME`, `TIMESTAMP`, `TIMESTAMPTZ` | `int` |
| `REAL` | `double` |
| `VARCHAR` | `varchar(255)` |
| `BOOLEAN` | `boolean` |
| anything else | `varbinary(255)` |

Validated against the jar: `json`, `uuid`, `inet`, `money` and `xml` are all rejected by its
grammar, and **one unmappable type name kills the whole `CREATE TABLE` and therefore the whole
schema**. That is why the fallback is a type that parses rather than the Postgres spelling.

The temporal types are `int` because each is exact as an integer in its own unit, and the IR never
lets two of them meet except through a `q_conv_*` call, an uninterpreted function like any other
unknown operator (see [SOUNDNESS.md](SOUNDNESS.md)). The original erases every `CAST`, so a
conversion written as one would vanish there. INTERVAL, which may count months, is not linear in
one unit and falls through to `varbinary(255)`.

#### `UNIQUE` means something different here

SQLSolver models `UNIQUE` as "no duplicate rows at all". Postgres allows any number of NULLs in a
unique column. With a nullable unique `a`, SQLSolver reports `SELECT DISTINCT a FROM t` ≡ `SELECT a
FROM t` — **false in Postgres**. So the emitter declares `UNIQUE` only when every column of the key
is `NOT NULL`. The QED prover reads a key the same way, and the IR's schemas carry the same filter
(`catalog::Table::not_null_keys`, which both emitters use).

#### Schema qualifiers

The original's Calcite root schema is flat — `calciteSchema.add(table.name(), calciteTable)`, no
sub-schemas — so `public.t` cannot resolve there. The job resolves nothing from SQL text: each
table goes under the name the IR's `schemas` carry, which is the name the DDL declares.

That name is only safe when it is unique: if two tables reached the plan under one name, two
distinct relations would become one and a non-equivalent pair could read as equivalent. Both DDL
readers key a table on its name as declared, qualifier included, so `a.t` and `b.t` stay two names;
but a scan names its table by index, so there is no other spelling to fall back on, and a plan whose
tables share a name is refused outright.

### The IR bridge

Upstream SQLSolver re-derives a plan by parsing SQL text with Calcite/Babel in MySQL dialect, and
on our SQL that parser, not the prover, is where it mostly lost. The bridge removed the round trip:
`sqleq-frontend --sqlsolver --ir <input.json>` emits `{name, ir, schema}`, where `ir` is the same
`Input` JSON the qed axis consumes; `IrToRel` turned it into a Calcite `RelNode` pair directly, and
`IrDriver` handed that pair to the `Verification.verify(RelNode, RelNode, Schema)` overload. No SQL
text was on the path, and the QED prover and the original read the same bytes. `sqleq-solver` reads
them too, which is the point that stays: re-lowering the SQL for another prover would put a second
lowering between the two axes, and let them drift.
