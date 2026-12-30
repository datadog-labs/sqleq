# Pinned pairs

Each `.sql` file here is a pair whose truth is known — equivalent or not in Postgres — together with
what every axis said about it when it was last reviewed. `sqleq-check --expect pinned` asks the
axes again and fails on any movement. Most of these pairs record a defect that was found once, kept
as the smallest pair that shows it, so that from then on it is checked on every axis and not only on
the one that found it: a false proof found in one prover is a pin on all of them.

They are a **regression pin, not a control.** A pinned pair can only fail in a way someone has
already seen, so passing them says nothing about whether a change that grows the provable set is
sound. That evidence is still the cross-check in [CONTRIBUTING.md](../../CONTRIBUTING.md) rule 2.

The pairs in `examples/` carry the same header and run with these.
The Lean axis's pairs are under `insert_unnest/`, and are stated under the gather rule
([below](#the-gather-rule)).

Not every pair records a defect. Those under `refusals/` are one non-equivalent pair for each
construct [SOUNDNESS.md](../../docs/SOUNDNESS.md) says the frontend refuses rather than lowers, so a
change that starts lowering one, unfaithfully, fails on whichever axis then proves the pair, and not
only in a unit test. Those under `ordering/` do the same for the two constructs it lowers instead, a
row slice and `DISTINCT ON`: a non-equivalent pair that no prover may prove.
Those under `unnest/` are the pairs of the rule that reads `unnest` of closed arrays in a `FROM` as
its rows ([SOUNDNESS.md](../../docs/SOUNDNESS.md#the-rows-of-an-array-unnest-in-a-from)): pairs the
provers decide, near-misses none may prove, equivalent pairs the plan cannot decide because it
ties a call's table to `= ANY` over the call's array and to nothing else, and the calls that stay
refused.

## Running them

```sh
# The axes CI runs as here, one job per axis there, with the exit code as the answer.
# `cargo build --release` builds the four binaries they need: sqleq-check, the frontend,
# sqleq-fuzz and sqleq-solver.
sqleq-check --expect pinned --axes frontend,fuzz,sqleq-solver tests/pairs examples/*.sql
# The axis CI does not install: qed needs the prover, found as docs/check.md says.
sqleq-check --expect pinned --axes qed tests/pairs examples/*.sql
# The Lean axis, which needs `lake` on PATH; CI checks its pins with `cargo test --features lean`:
sqleq-check --expect pinned --axes lean tests/pairs examples/*.sql
# The cvc5 axis, which needs sqleq-cvc5 built by `sh tools/build_cvc5.sh` (docs/CVC5.md). Its
# `model` refutes the plan, not the pair, so an equivalent pair may carry one; a `proved` on a
# non-equivalent pair is an invariant failure like any prover's. CI runs this too, and reads
# the run's findings rather than its exit code (the last section says why):
sqleq-check --expect pinned --axes cvc5 tests/pairs examples/*.sql
```

The output is one row per pair, with its `truth` and one column per axis that ran. Exit code 0
means every pin held, 1 that something moved or broke a rule below, 2 that a tool is missing or a
flag is wrong. Add `--bless` to rewrite the `expect` lines from what the axes said, then read the
diff.

## A pinned pair

```sql
-- <licence header>

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a boolean in the SELECT list was read two-valued, as if NULL were false
-- witness: t = {(1, NULL)}, $1 = 1: A yields false, B yields NULL

create table "t" ("id" INTEGER, "x" INTEGER, unique ("id"));
SELECT "x" IS NOT NULL AND "x" <= 5 FROM "t" WHERE "id" = $1;
SELECT "x" <= 5 FROM "t" WHERE "id" = $1;
```

Directives are read from the leading comment block only, up to the first SQL line, and only in the
form `-- key: value` with a lowercase key. Any other comment is prose, an indented line under a
directive included: a long `origin:` or `argument:` may run on that way, but only the directive's
own line is its value. A directive below the SQL is an error, not a comment, because a pin nobody
reads looks exactly like one that holds.

| directive | written by | |
|---|---|---|
| `truth:` | a person; `--bless` never writes it | `equivalent`, `equivalent-unordered` or `not-equivalent` ([below](#the-three-truths)) |
| `expect <axis>:` | `--bless` | what that axis said, as one word from the table below |
| `binding:` | a person | `index` (the default), `gather`, `gather-generated` or `gather-computed`: how the truth binds `$N` across the two sides ([below](#the-gather-rule)) |
| `cvc5-bound:` | `--bless` | beside an `expect cvc5-bounded:` pin, the bound it was answered at: `--expect pinned` asks the pair at that bound. A pin without it fails lint |
| `catalog:` | a person | `declared` (the default), `inferred` or `inferred-seeded`. A pair that uses `$N` needs an inferred catalog: under the declared one the frontend refuses a bare placeholder. `sqleq-check` and `sqleq-frontend` both read it, so the file needs no `--catalog`, `--infer` or `--infer-seeded`. |
| `dialect:` | a person | `postgres` (the default), `mysql` or `sqlite`: the SQL the pair is written in, and so the database its truth is a claim about. Every tool handed the file reads it, `sqleq-frontend`, `sqleq-fuzz file` and `sqleq-lean` included. The pairs written in MySQL are in [`tests/pairs-mysql`](../pairs-mysql/README.md), those in SQLite in [`tests/pairs-sqlite`](../pairs-sqlite/README.md). |
| `id:`, `note:` | a benchmark suite | a pair taken from a benchmark suite keeps the suite's name for it and its remark; neither is read |
| `origin:` | a person; required | why the pair is here — the defect, and the commit or PR that fixed it |
| `witness:` | a person | for a non-equivalent pair, an instance on which the two sides differ. Required unless the pair pins `expect fuzz: counterexample` under `binding: index`, or `expect fuzz: counterexample-gather` under `binding: gather`. For an `equivalent-unordered` pair, an instance on which the two sides return their rows in two orders: required unless the pair pins `expect fuzz: counterexample-order`, the fuzzer's own such instance. |
| `argument:` | a person | for an equivalent pair, why it is one. Required unless a prover's pin is `proved` or `proved-literal` (cvc5-bounded's `proved-literal` excepted: the search proves nothing), the frontend's is `emit-reflexive` or `reflexive`, or Lean's is `proved-gather` under `binding: gather`, `proved-gather-generated` (or `proved-gather`) under `binding: gather-generated`, or any of Lean's three proofs under `binding: gather-computed`. For an `equivalent-unordered` pair, why the rows are the same: required unless a prover's pin is `proved-unordered` or `proved-literal-unordered` (cvc5-bounded's excepted), or the frontend's is `emit-reflexive-unordered` or `reflexive-unordered`. |

## The three truths

A query that ends in an `ORDER BY` returns a list, so a pair in which one does has a truth about
the list ([SOUNDNESS.md](../../docs/SOUNDNESS.md#and-the-order-they-come-in)):

| `truth:` | the pair |
|---|---|
| `equivalent` | returns the same rows on every database and, where a query ends in an `ORDER BY`, in the same order, up to rows that tie on every key |
| `equivalent-unordered` | returns the same rows on every database, and not one list: the two queries order their rows differently, or only one of them orders them |
| `not-equivalent` | returns different rows on some database |

An axis says which of the first two it claims by its word. `proved` claims the rows and their
order; `proved-unordered` the rows alone, for a pair the frontend does not show ordered alike. So:

- an `equivalent-unordered` pair is contradicted by a plain proof (`proved`, `proved-literal`,
  `emit-reflexive`, `reflexive`), which claims an order the pair has not, and by a
  `counterexample`, which denies the rows it has. The fuzzer's `counterexample-order`, the same
  rows in two orders, is what its truth says there is;
- a `not-equivalent` pair is contradicted by every proof, an `-unordered` one included;
- an `equivalent` pair is contradicted by a counterexample alone, in the rows (`counterexample`)
  or in their order (`counterexample-order`). An `-unordered` proof of one
  claims less than is true, where the frontend did not compare two orderings that are the same:
  it contradicts nothing, and is no evidence for the truth either, so the pair needs an
  `argument:`.

Where the two sides sort by values they do not return (`SELECT a FROM t ORDER BY b`), the plan
carries those values as columns (the frontend's finding `keys`), and the words are the plain
ones: `proved` is a proof of the rows and of the keys they are sorted by, and `no-proof` says
nothing, of the rows either. So such a pair pins `proved` under `truth: equivalent`, and
`no-proof` where the two keys are not one value, whichever truth it has; cvc5's `model` there is
of the plan, keys and all, and may differ in a key alone
(`ordering/final_order_hidden_key_other_column.sql`).

`equivalent-unordered` is stated under `binding: index` only: the gather bindings are about two
`INSERT`s, which return no list.

## What each axis may say

Only the stable kind of an answer is pinned, never its message, so rewording a refusal moves
nothing and changing what is refused moves a pin.

| axis | words |
|---|---|
| `frontend` | `emit`, `emit-reflexive` (the two sides lowered to the same IR), `reflexive` (refused, but the two sides normalize to the same tree: settled without a plan), `emit-reflexive-unordered`, `reflexive-unordered` (the same two, of a pair whose results are not shown to come in one order), `emit-gather`, `emit-reflexive-gather` (`emit` and `emit-reflexive`, of the plan it lowered under [the gather rule](#the-gather-rule)), `refuse:parse`, `refuse:unsupported`, `refuse:schema`, `refuse:parameter-misaligned` |
| `fuzz` | `counterexample`, `counterexample-order` (an instance on which the two sides return the same rows, and one of them in an order the other's `ORDER BY` rules out), `no-counterexample`, `no-counterexample-unordered` (no rows that differ and no two lists told apart, for a pair the frontend does not show ordered alike), `counterexample-gather`, `no-counterexample-gather` (the first two, for a pair it ran under the gather rule), `param-misaligned`, `not-comparable`, `nondet-skip`, `no-schema`, `no-tables`, `error` |
| `qed` | `proved`, `proved-literal` (proved, from the same IR on both sides), `proved-unordered`, `proved-literal-unordered` (the same two, of the rows alone), `no-proof`, `no-plan` (the frontend produced no plan: it refused, timed out or failed; or the plan has a node QED's IR cannot read, `INTERSECT ALL` or `EXCEPT ALL`, or is lowered under [the gather rule](#the-gather-rule), and was not handed to it), `panic`, `error` |
| `sqleq-solver` | `proved`, `proved-literal`, `proved-unordered`, `proved-literal-unordered`, `proved-gather`, `proved-literal-gather` (the first two, of a plan the frontend lowered under [the gather rule](#the-gather-rule): a cross-check, and no evidence), `no-proof`, `unsupported` (it could not translate the plan), `no-plan`, `error` |
| `cvc5` | `proved`, `proved-literal`, `proved-unordered`, `proved-literal-unordered`, `proved-gather`, `proved-literal-gather` (as `sqleq-solver`'s), `model` (a database on which cvc5's encodings of the two plans differ: a refutation of the plan under its own reading, which lacks the constraints the frontend does not carry, so an equivalent pair may carry one), `no-proof`, `unsupported`, `no-plan`, `error` — see [CVC5.md](../../docs/CVC5.md). The pins are answers under bag semantics; `--expect pinned` refuses `--cvc5-semantics sets`, whose `proved-sets` and `model-sets` claim and refute nothing. Its `proved` is a prover's proof: evidence for a pair's truth, what a portfolio verdict can rest on, and an alarm against a refutation. |
| `cvc5-bounded` | `proved-literal`, `proved-literal-unordered`, `proved-literal-gather`, `model` (as `cvc5`'s, with at most the bound's rows in each table the queries read), `no-model` (no database that small tells the two plans apart: **no proof**), `unknown`, `unsupported`, `no-plan`, `error` — see [CVC5.md](../../docs/CVC5.md#the-cvc5-bounded-axis-small-databases). A `no-model` holds of one bound only, so the pin's bound is on a `cvc5-bound:` line beside it. |
| `lean` | `proved-gather`, `no-witness` (proved, but possibly vacuously), `proved-gather-generated`, `no-witness-generated` (the same, under the weaker claim for generated cells), `proved-gather-computed`, `no-witness-computed` (the same, for cells that compute their value), `unsupported`, `invalid-sql`, `error` — see [LEAN.md](../../docs/LEAN.md) |

`sqleq-solver` is the Rust rewrite of SQLSolver in this repository. `sqlsolver-rust`, its axis
before it was renamed, is still read in an `expect` line and in `--axes`, and a pin `--bless`
rewrites gets the new name. `sqlsolver-jvm`, the axis that asked the original SQLSolver through a
JVM bridge, is gone ([SQLSOLVER.md](../../docs/SQLSOLVER.md#the-original-sqlsolver-and-the-bridge-that-was-here)):
an `expect sqlsolver-jvm` line is a header error that says to delete it.

`timeout` and `missing` are never pinnable: they say the run got no answer, not what the answer was.

Read two of these with care. A prover's `no-proof` is not a refutation. A `no-counterexample` is
not a proof. `sqleq-fuzz` draws values from a small domain (see its
[README](../../docs/fuzz.md)), so a non-equivalent pair whose witness needs a varchar
length, a value the domain has not got or a second session is pinned `no-counterexample` and
carries a `witness:` instead.

## What fails

| what the run sees | result |
|---|---|
| an answer that contradicts `truth`: a prover (Lean included) proves a non-equivalent pair, the frontend finds its two sides one query (`emit-reflexive` or `reflexive`), either with or without `-unordered`, or either says so of a pair not equivalent under a gather binding in its `-gather` word; `sqleq-fuzz` refutes an equivalent one (`counterexample` or `counterexample-order` under `binding: index`, `counterexample-gather` under `binding: gather`); or, of an `equivalent-unordered` pair, a proof or that finding without `-unordered`, or a `counterexample` | **fails; `--bless` will not pin it** |
| the same, on a line marked `!known-unsound` | passes while the bug reproduces |
| a proof (or the frontend's `emit-reflexive` or `reflexive`) and a `sqleq-fuzz` counterexample under the same binding on one pair (a `counterexample-order` beside a proof without `-unordered` only; a `counterexample-gather` beside a `-gather` word or a Lean proof), an [alarm](../../docs/check.md#alarms) — whether or not either contradicts `truth`, as an index-binding proof and counterexample on a gather pair do not | fails, unless one of the two is a `!known-unsound` line that still reproduces |
| a `!known-unsound` line whose answer no longer contradicts `truth` | fails; `--bless` drops the marker |
| a pinned answer that moved, either way | fails; `--bless` takes the new answer |
| an axis that ran with no `expect` line | fails; `--bless` adds one |
| `timeout` or `missing` (no answer, as when the frontend crashed instead of refusing) | fails; shrink the pair, raise `--timeout`, or fix the crash |
| a header error: no `truth` or `origin`, an unknown key, axis or word, a `truth`, `binding`, `catalog` or `dialect` that is not one of its values, an `expect` line of more than one word, a duplicate, a directive below the SQL, a pin that contradicts `truth` without a marker, a marker on one that contradicts nothing, or no evidence for the truth | fails; `--bless` skips the file |
| a line for an axis this run did not ask | not checked |

An improvement fails too. That is deliberate: the review of the diff is the point, and a proof
that appeared for no reason the author can give is the shape of a soundness bug.

A pin that contradicts `truth` is a header error even when its axis does not run, so a hand-edited
pin is caught in every CI run, not only where that axis is installed.

## The gather rule

`$N` is bound by number: `$1` on one side is `$1` on the other. One family of pairs has no meaning
under that: `INSERT … VALUES` against an `INSERT` over `unnest` of parameters, where `$1` is a
value on one side and an array on the other. The gather rule binds it instead: the `unnest` side's
array `$j` is column `j` of the `VALUES` rows ([LEAN.md](../../docs/LEAN.md)). A pair headed
`-- binding: gather` states its truth under that rule, and its `witness:` or `argument:` binds the
parameters the same way. Three axes answer under it:

- **Lean** proves `INSERT … VALUES` against `INSERT … SELECT * FROM unnest(…)`. Its proof is the
  evidence for such a pair.
- **`sqleq-fuzz`** tests a pair of that shape, building the `unnest` side's arrays from the values
  it draws for the `VALUES` side, and says `counterexample-gather` or `no-counterexample-gather`.
- **The frontend, `sqleq-solver` and the cvc5 axes** read the pair where the rule binds it: asked
  by `sqleq-check`, the frontend lowers it with the `VALUES` rows in the place of the call of
  `unnest` (`emit-gather`; `emit-reflexive-gather` where the two plans are then one), and a proof
  of that plan is `proved-gather` or `proved-literal-gather`
  ([SOUNDNESS.md](../../docs/SOUNDNESS.md#the-gather-rule-a-second-binding-for-a-caller-that-asks)).
  The `unnest` side may be any query over the one call. These words are a cross-check: none is
  evidence for an equivalent pair, which needs Lean's proof or an `argument:`, and each
  contradicts a pair that is not equivalent under the rule. The QED prover is not asked.

The pairs here are headed `-- catalog: inferred-seeded`, as every pair with a `$N` is: under the
declared catalog the frontend refuses the placeholder before it reads the pair's shape.

A pair whose `VALUES` side has generated cells (`DEFAULT`, `nextval('s')`, `now()`) is headed
`-- binding: gather-generated` instead. Its `unnest` side's arrays also carry what those cells
evaluated to, so its truth is stated in the weaker relation Lean's `proved-gather-generated`
claims: the `unnest` side reproduces the `VALUES` side when given the generated values. A
`witness:` for such a pair gives the `unnest` side the values the `VALUES` side generated.

A pair whose `VALUES` side has cells that compute a value (`now() + make_interval(days := $2)`, a
scalar subquery, a literal) is headed `-- binding: gather-computed`. Its `unnest` side's arrays
carry what those cells evaluated to, in the statement's own snapshot and at its own clock, so its
truth is stated in the relation Lean's `proved-gather-computed` claims. The parameters such a cell
reads reach the `unnest` side only through those values.

Only an axis answering under a pair's binding can contradict its truth or stand as evidence for it.
Under `gather` Lean's proof is the evidence, and Lean, `sqleq-fuzz`'s `-gather` answers and the
`-gather` words of the frontend and the provers can contradict; under `gather-generated` and
`gather-computed` `sqleq-fuzz` answers nothing, since it refuses a generated or computed cell, and
neither is lowered, so a `-gather` word there is of a pair with no such cell, which the three
bindings relate alike. A pair the rule does not bind the frontend refuses, as it refuses to compare
a scalar with an array at the same `$N`, and the provers' pins record that (`no-plan`). Under
`gather` a generated answer claims less than the truth, so it is neither evidence nor a
contradiction there; under `gather-generated` a plain gather proof claims more, so it is both, and
a computed proof claims less, so it is neither. Under `gather-computed` every Lean proof is both.
Under the default binding, Lean's answers and `sqleq-fuzz`'s `-gather` ones are ordinary pins.

## `!known-unsound`

A soundness bug that is not fixed yet is pinned by a person, never by `--bless`: write the line
with the contradicting answer and the marker (`-- expect qed: proved !known-unsound` on a pair
whose truth is `not-equivalent`), and say in the pair's comment which component is wrong. The run then passes while the bug reproduces, and fails the run that fixes it, until
`--bless` drops the marker. A marker can therefore never outlive its bug unnoticed. One marker
covers one axis's line, and a marker on an answer that contradicts nothing is a header error.

## Adding a pair

1. **Minimize it**, on an invented schema. A pair found on a corpus that is not public is rewritten
   until nothing in it comes from there: table and column names, literals, shape.
2. **Write `truth`, `origin`, and a `witness` or an `argument`.** The truth is a claim about
   Postgres, not about any axis, and the witness or argument is what lets a reviewer check it.
3. **Rebuild every binary, then bless with every axis you have.** `--bless` refuses a binary in this
   repository's `target/` that is older than its sources, because the pins would record an older
   tree's answers. Bless the axes in as many runs as you need; each touches only its own lines.
4. **Read the diff against `truth`.** A `‼` in the run is a live soundness bug: fix it, or mark the
   line `!known-unsound` and open an issue.
5. **Show that it fails without the fix**: run the pair against a build from before the fix, and
   see the `‼` or `✗` it is there to catch.
6. **In the pull request, say why every pin that moved, moved.**

## Last review on every axis

The `qed` pins are checked only where the QED prover is installed, so they can
drift between reviews. The last time every axis was blessed together:

* **qed** — [qed-solver/prover](https://github.com/qed-solver/prover) with its empty-grouping-set
  fix applied, on Z3 5.1.0 and cvc5 1.4.1. A build without that fix proves
  `aggregates/scalar_agg_empty_group.sql`, and the run fails there, as it should.
* **sqleq-solver**, **frontend**, **fuzz**, **lean** — this tree; the solver on Z3 5.1.0 and Lean on
  the toolchain `lean/lean-toolchain` names, as in CI.
* **cvc5** — `sqleq-cvc5` of this tree on the `bags-algebra-partition` branch of cvc5 at the commit
  `tools/build_cvc5.sh` pins (`c445480c`), under bag semantics, 60 s per case with 8 cases at a
  time. A pair cvc5 answers only past that budget carries no cvc5 pin: a timeout is never pinned,
  and a pin blessed with a longer budget would fail wherever the budget is the default one. Such a
  pair shows `⏱` in every run of `--expect pinned --axes cvc5`, which therefore exits 1 even when
  every pin holds; on a slower machine, or under load, a few more may join it. Neither is an
  answer that moved, so read the cvc5 column for `✗` and `‼`, not the exit code. CI's
  `sqleq-cvc5` job reads the same from the run's `--json` report: anything the run found that
  is not a cvc5 timeout fails it, and so do more timeouts than the ceiling the job sets, which
  would mean cvc5 answered too little for the run to say anything.

The truths of the `binding: gather` pairs were checked on Postgres 16: each side run as a prepared
statement, the `unnest` side under the gather binding of the `VALUES` side's parameters, once on an
empty table and once run twice, so that the second run meets the rows the first one wrote. The
pairs `sqleq-fuzz` does not read (an `unnest` side that is more than `SELECT *`, a side without a
column list) were run on Postgres 17 and 18 on an empty table, the arrays gathered from the
values given to the `VALUES` side.
