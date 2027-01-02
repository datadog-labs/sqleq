# The cvc5 axis: `sqleq-cvc5`

`sqleq-cvc5` encodes a lowered pair as an SMT problem over [cvc5](https://cvc5.github.io/)'s theory
of bags of tuples -- or, as an approximation, of sets of tuples -- and asks cvc5 for a model. It is
the `cvc5` axis ([below](#running-it)): `sqleq-check --cvc5` asks it about
every case that lowered, over the very `Input` JSON `sqleq-solver` reads, and
`--portfolio` asks it beside sqleq-solver whenever the binary is found. It follows the
Java translator of the LPAR'24 work on relations and tables in cvc5 (`Cvc5AbstractTranslator`,
`Cvc5BagsTranslator` and `Cvc5SetsTranslator` in the `spes` repository), operator for operator,
but reads this repository's IR instead of Calcite plans.

Two of its answers are claims, which is what sets it apart from the SQLSolver axes. `unsat` is a
proof of equivalence under the encoding: `proved`. `sat` comes with a model, a database on which
cvc5's encodings of the two queries differ: `model`. The second refutes **the plan**, not the pair:
it is a database under the encoding's readings of the types ([below](#what-the-encoding-approximates))
and under the plan's constraints alone, and the frontend drops the constraints it cannot carry (an
expression or opclass unique index, the NULLs a `UNIQUE NULLS NOT DISTINCT` keeps apart, a
`DEFERRABLE` or `NOT VALID` `CHECK` or foreign key, see
[SOUNDNESS.md](SOUNDNESS.md#check-and-foreign-key-constraints)). The driver checks it against the
assertions, by the value cvc5 gives each of them in the model ([Known limits](#known-limits)), but
it is not an executed counterexample as `sqleq-fuzz`'s is, and the harness keeps the two words
apart: a `model` contradicts a proof over the same plan -- that is an alarm, and the cross-check
this axis adds -- and decides no portfolio verdict on its own. It is claimed only of an **exact**
model. One found under an uninterpreted function also fixes that function's values, which the real
one may not take ([below](#uninterpreted-symbols)). One that holds rows of a table whose
constraints did not all reach the plan may be a database the DDL forbids, and one of a plan that
says it lacks something of the two statements may be a database on which they do the same
([below](#constraints-the-plan-lacks)). Each is reported as a candidate under `no-proof`, with
the reason.

## Building it

The crate links a cvc5 library through the [cvc5-rs](https://github.com/cvc5/cvc5-rs) bindings
(`cvc5 = "0.6.1"`, which needs cvc5 1.4.0 or later) and reads the IR through `sqleq-solver`, so
its first build also compiles Z3. The library is the one `CVC5_LIB_DIR` names, with its headers at
`CVC5_INCLUDE_DIR` or `$CVC5_LIB_DIR/../include`, and `build.rs` puts that directory in the
binary's rpath when it exists; when it does not, the build warns, and the binary finds the library
only through the loader's own path (`LD_LIBRARY_PATH`, say). The rpath is an absolute path into
this checkout's `target/`, so a binary copied elsewhere still loads the library from here. The
bindings need `libclang` to generate their FFI.

The axis is written against the `bags-algebra` branch of cvc5
([mudathirmahgoub/cvc5#27](https://github.com/mudathirmahgoub/cvc5/pull/27)), whose bag reasoning it
exercises: normal forms for the relational terms the encoding builds, the keys and `NOT NULL`
columns of the tables read off their constraints (lemmas of cvc5's static learning, on by
default), and lemmas for folds, maps and disequalities. No cvc5 release has it yet, so one script
fetches that branch at a pinned commit, builds it, installs it under `target/cvc5/install`, and
builds the axis against it:

```sh
sh tools/build_cvc5.sh            # once; then, like the other features:
cargo build --release --features cvc5
cargo test --features cvc5
```

The first run compiles cvc5 for 5 to 15 minutes, by the cores, and needs git, cmake 3.16 or later,
a C++17 compiler and Python 3; cvc5 downloads and builds CaDiCaL, SymFPU, LibPoly, MPFR and, where
the system has none, GMP, and installs the shared ones beside itself.
A second run with the same commit only rebuilds the axis. `.cargo/config.toml` points
`CVC5_LIB_DIR` at the install, so cargo needs no environment; to build against a cvc5 of your own,
set `CVC5_LIB_DIR=<prefix>/lib` (the headers are read from `$CVC5_LIB_DIR/../include` or
`$CVC5_INCLUDE_DIR`), or `SQLEQ_CVC5_REPO` and `SQLEQ_CVC5_COMMIT` to have the script build another
commit. The cvc5 must have cvc5/cvc5#13151 (in `main` since 2026-11-14): before it, the aggregate of
an empty table had one row of initial values where SQL's `GROUP BY` has none, and this encoding
relies on its having none. So the pinned commit is on `bags-algebra-partition`, which is
`bags-algebra` merged with `main`. It proves far fewer pairs without the branch.

The build checks the install against the pin. The script records the commit it installed in
`target/cvc5/install/.sqleq-cvc5-commit`, and `cargo build --features cvc5` fails when that is not
the commit the script pins, as after a pull that moved the pin:

```
the cvc5 in target/cvc5/install is commit 249a95c0..., and the cvc5 axis is built for 28dd0643...,
the commit tools/build_cvc5.sh pins. ... Run `sh tools/build_cvc5.sh` to install the pinned one, or
set SQLEQ_CVC5_COMMIT=249a95c0... to build against this one anyway.
```

A cvc5 of your own, in a `CVC5_LIB_DIR` the script did not fill, has no record: the build warns that
it cannot tell which commit it is, and builds.

The `cvc5` feature is off by default, unlike `fuzz` and `solver`. It reads
plans through the crate's `ir` module rather than through the solver, so `--no-default-features
--features cvc5` builds the axis without compiling Z3.

**In CI.** The `sqleq-cvc5` job builds cvc5 with the same script, at the pinned commit, and keeps
the installed library in a cache keyed by the script: a pull request that moves the pin, or
changes how cvc5 is built, pays for one build of cvc5, a quarter of an hour on a runner, and
every other run restores it. On that
library the job runs the feature's tests, clippy and the docs, the harness test that drives the
real `sqleq-cvc5`, and the [pinned pairs](../tests/pairs/README.md) on the cvc5 axis. A pin that
moved, or a proof of a non-equivalent pair, fails it; a pair cvc5 does not answer in time does
not, [as that page explains](../tests/pairs/README.md#last-review-on-every-axis).

**Licences.** cvc5 is BSD-licensed, but it links libraries under the LGPL v3: LibPoly and MPFR,
which its build downloads and installs beside it in `target/cvc5/install/lib`, and GMP (LGPL v3 or
GPL v2), the system's or built likewise where the system has none. The binary links all of them
dynamically. Nothing of theirs is in this repository and the crate is `publish = false`;
`cargo deny` sees only Rust crates, so its licence check never sees them, and
`LICENSE-3rdparty.csv` lists them by hand (from `tools/license-3rdparty-extra.csv`). Building and
running the binary here asks nothing more of you; whoever redistributes a
`sqleq-cvc5` binary with those libraries has to ship their licence notices with it and leave them
replaceable, as dynamic linking does.

## Running it

```sh
# The cvc5 axis beside the frontend, under bag semantics, 10s per case:
sqleq-check --axes frontend,cvc5 --expect report-only -t 10 -j 6 pairs/
# Beside sqleq-solver, the default prover, with each process's address space capped at 8 GiB:
sqleq-check --cvc5 --cvc5-mem-gib 8 --expect report-only pairs/
# Set semantics, and a cvc5 option:
sqleq-check --cvc5 --cvc5-semantics sets --expect report-only pairs/
sqleq-check --cvc5 --cvc5-opt bags-deq-decompose=false --expect report-only pairs/
# In a portfolio, where a cvc5 proof decides a verdict as sqleq-solver's does, and a cvc5 proof
# against a fuzz counterexample, or a cvc5 model against a sqleq-solver proof, is an alarm. A
# portfolio asks cvc5 without being told to when it finds sqleq-cvc5:
sqleq-check --portfolio --expect report-only -v pairs/
sqleq-check --portfolio --axes sqleq-solver,cvc5,fuzz --expect report-only -v pairs/
```

| flag | what |
|---|---|
| `--cvc5` | Ask the axis; the same as adding `cvc5` to `--axes`. A prover, so it brings the frontend in. |
| `--cvc5-bin PATH` | The binary (else `--bin-dir`, `$SQLEQ_CVC5_BIN`, `PATH`, this repo's build). |
| `--cvc5-semantics bags\|sets` | Bag semantics, SQL's own, is the default; set semantics collapses duplicates and is far easier for the solver. Under sets the answers are `proved-sets` and `model-sets`: about the approximation, so they neither claim nor refute anything about the pair. |
| `--cvc5-opt NAME=VALUE` | A further cvc5 `set-option`, repeatable. |
| `--cvc5-timeout MS` | The time limit of each case's check (default `-t`). cvc5 is given it as its own limit, and the driver ends a case with no answer a moment after it, whether or not cvc5 stops; the process is killed at the case's deadline as the backstop. |
| `--cvc5-mem-gib G` | Cap each process's address space, as `ulimit -v` does. cvc5's workers reserve a 512 MiB stack each, which the cap counts, so give it a few GiB at least; a case the cap kills is an `error`. |

Outside `--portfolio`, the axis runs in a pass of its own after the frontend's, one `sqleq-cvc5`
process per case, `-j` wide: the driver is cheap to start, and cvc5 often does not notice its time
limit ([below](#known-limits)), so a process that ends itself at the limit, and that the harness
can kill, is the only reliable cap. Under `--portfolio` it runs
beside the other backends within the case's deadline. Outside `--portfolio` its answers never move
the exit code of `--expect equivalent` or `report-only`, except through an alarm: there it is a
second opinion beside sqleq-solver. Under `--expect pinned` its pins
are checked like any axis's, and are bags answers: a pinned run refuses `--cvc5-semantics sets`
(exit 2).

### What a proof counts for

**A cvc5 `proved` under bags is a prover's proof.** Under `--portfolio` it decides the verdict: a
pair only cvc5 proves is `equivalent` (`equivalent-unordered` for `proved-unordered`), the
verdict's `by` names `cvc5`, and `--expect equivalent` passes on it. A case on which cvc5 alone
was cut off is a `timeout`, re-run like any other. A `proved` pin is evidence for a pinned pair's
truth (`src/check/suite.rs`, `evidence_equivalent`). Against a sqleq-fuzz counterexample it is an
alarm, like any prover's.

A portfolio whose backends are left to the default asks cvc5 **when `sqleq-cvc5` is found** (the
lookup of `--cvc5-bin` above). The cvc5 axes build from a checkout only, so where the binary is
missing such a portfolio runs without it and says so, on stderr and in the summary (`without cvc5`;
`cvc5_not_found` in the JSON report's `meta.portfolio`): a pair only cvc5 proves is `undecided`
there. `--cvc5`, or `cvc5` in `--axes`, makes the missing binary a setup error instead, and an
`--axes` list that leaves cvc5 out asks none.

What the proof rests on, so that it can be weighed:

* **sqleq's encoding of the plan** (`src/cvc5/`, [below](#the-encoding)), under the readings
  listed in [What the encoding approximates](#what-the-encoding-approximates). They cost
  proofs, or widen what a proof is about. Two of them once did more, and cvc5 proved pairs
  PostgreSQL tells apart; each is now closed off before a proof is reported:
  - *A sum over a `numeric` was a sum of reals*, and `NaN` and the infinities are not reals.
    The question a proof answers now leaves such a sum uninterpreted
    ([below](#a-sum-over-a-numeric-is-not-the-reals-in-a-proof)).
  - *cvc5's alphabet ends at U+2FFFF*, and PostgreSQL's does not. A string literal near that
    end is refused, so a pair cannot spell its way to it
    ([below](#what-the-encoding-approximates)). What is left of this reading: a proof holds of
    every database with at most 1,504 distinct characters above the pair's own.

  It shares the frontend with every other prover, so a lowering bug is not caught by it.
* **cvc5's bag reasoning at a pinned commit of a branch no cvc5 release has yet**
  ([above](#building-it)). `build.rs` refuses a library that `tools/build_cvc5.sh` built at
  another commit.
* **No proof is checked.** cvc5's `unsat` is taken as it is, as sqleq-solver takes Z3's.
* **The cross-check is sqleq-fuzz.** A proof beside an executed counterexample is an alarm in
  every mode, and CI runs the pinned pairs on this axis, none of whose non-equivalent pairs it
  may prove.

Not a proof: `proved-sets` (the set approximation claims nothing about the pair), and anything
the bounded search says ([below](#the-cvc5-bounded-axis-small-databases)). A `model` decides nothing alone either: it
refutes the plan, which lacks what the frontend does not carry, not the pair.

The binary speaks `sqleq-solver`'s contract -- `sqleq-cvc5 <jobs.jsonl> <results.jsonl>
[--timeout-ms=N]` -- with `--semantics`, `--opt`, `--smt2=DIR` (each problem as SMT-LIB, for the
`cvc5` binary) and `--plan FILE` (one `Input` JSON, or `-` for the standard input, the row on
stdout) besides; `sqleq-cvc5 --help` is `src/main.rs`'s module doc. `--sources` is the binary's
own flag, with which it starts itself to ask about the sources of two row slices
([below](#a-row-slice-with-no-term)).

A plan may state its pair as a list of goals beside its two queries (`goals`, `src/ir.rs`): an
`UPDATE … RETURNING` pair has two, the table left and the rows returned, which the two queries
state in one `UNION ALL` under a tag. The binary answers the list and not the union, each goal
as a problem of its own: cvc5 often runs out of time on one table split in two by a union, and
less often on a half of it. The row is `EQ` where every goal is `unsat`. A model of one goal is a model of the plan,
so the first one found is the row's, and the row's `goal` names the goal it is of; a goal that
got no answer does not stop the ones after it from being asked. The goals share the row's time,
each given an even part of what is left when it starts. A goal whose `role` is `assumption`
states what the other goals' plans take for granted (an `UPDATE … FROM` read over its join
matches no row twice), and is asked before them. A model of such a goal is a database the plans
do not state the pair on, and a model of a claim found while an assumption is unproved may be
one too: neither is `model_exact`, and `model_inexact` names the assumption. Under `--bound`
nothing is proved, so every model of a plan with an assumption is a candidate. On the bounded axis `BOUNDED` and its
`bound` say what holds of every goal. A list the binary does not read in full is `NOTRANS`
(`goals:…`), and `--smt2` writes one file a goal, `<name>.<goal>.smt2`.

### The buckets

| bucket | the driver said | meaning |
|---|---|---|
| `proved` | `EQ` | `unsat`: no database the encoding admits distinguishes the two queries. |
| `proved-literal` | `EQ`, `literal` | The two IR trees were identical (tier 0); never a proof. |
| `proved-unordered`, `proved-literal-unordered` | the same two | The same two, of a pair in which a query ends in an `ORDER BY` the frontend does not show the same on both sides (the plan's `order`): the encoding has no final ordering, so the claim is of the rows ([check.md](check.md#the-order-of-the-rows)). |
| `model` | `NEQ` with an exact model | `sat`: a database on which the two encodings differ, with no uninterpreted symbol in the problem, no constraint the plan lacks that its rows may break, and nothing of the statements that the plan says it lacks. Refutes the plan (the suite's `ir` binding): an alarm against a proof over the same plan; no verdict on its own. Where the plan carries the pair's sort keys as columns (the frontend's finding `keys`, [SOUNDNESS.md](SOUNDNESS.md#and-the-order-they-come-in)), the two queries may differ on it in a key alone, and the note says so. |
| `no-proof` | `UNKNOWN`; `NEQ` with a model that is not exact; `NEQ` with no model | cvc5 gave up; or found a model that also interprets an unknown function, or one whose rows may break a constraint the plan lacks (`tests/pairs/constraints/expression_unique_index.sql`, equivalent through a unique index the plan does not carry, is one), or one of a plan that says it lacks something of the statements (`tests/pairs/dml/insert_on_conflict_do_nothing_literal_row_that_always_collides.sql`), kept in the note as a candidate with the reason; or the two queries return rows of different sorts, which the IR's guard types can make of two queries that agree everywhere (`SUM` over integers is REAL to the frontend, a `CASE` over booleans and `NULL` INTEGER); or a column of a date, a time or a timestamp on one side against one of another type on the other, which share the sort `Int` but which Postgres never compares (below). |
| `unsupported` | `NOTRANS`, `NOIR` | The plan was not encoded: the reason, in `sqleq-solver`'s spelling where it is the IR reader's (`correlated`, `unsupported-sort`, `aggregate:ARRAY_AGG`), else `unsupported:<what>`. |
| `timeout` | `HANG`, or anything but a claim cut off at the cap | |
| `error` | `ERROR`, or the driver died | A cvc5 call failed, or cvc5 aborted: a model that failed its own check ends the process, which is recorded here rather than as a `model`. |

## The cvc5-bounded axis: small databases

`--cvc5-bounded` asks the same binary, under `--bound=N`, for a **small database** instead of a
proof. Each table the queries read is a bag of exactly so many symbolic rows, each row once:

```smt2
; emp with 2 rows; equal rows are a repeated row
(declare-const emp__r1 (Tuple (Nullable Int) (Nullable String)))
(declare-const emp__r2 (Tuple (Nullable Int) (Nullable String)))
(bag.union_disjoint (bag emp__r1 1) (bag emp__r2 1))   ; stands for the table emp
(assert (nullable.is_some ((_ tuple.select 0) emp__r1)))   ; column 0 is NOT NULL
(assert (and (nullable.is_some ((_ tuple.select 0) emp__r2))
             (not (= ((_ tuple.project 0) emp__r2) ((_ tuple.project 0) emp__r1)))))   ; and a key
```

Its `CHECK`s and foreign keys are asserted of that bag as of an unbounded table (below). So a
bounded model breaks none of the constraints a cvc5 proof over the same plan may use. A table no
query reads that a foreign key reaches ([below](#the-encoding)) is the unbounded table, with every
constraint as below, within a bag of a row for each reference into it from a row of another
table: two rows of `c` give `p` two, and so does one row of `c` with two references to `p`. It
may hold fewer, or none.

```smt2
; p, reached from c's 2 rows: at most 2 rows
(declare-const p (Bag (Tuple (Nullable Int))))
(assert (bag.subbag p (bag.union_disjoint (bag p__r1 1) (bag p__r2 1))))
; and as unbounded: column 0 is NOT NULL, a key, and c's reference
(assert (= (bag.filter (lambda ((n (Tuple (Nullable Int)))) (= ((_ tuple.select 0) n) (as nullable.null (Nullable Int)))) p)
           (as bag.empty (Bag (Tuple (Nullable Int))))))
(assert (let ((k ((_ table.project 0) p))) (= (bag.setof k) k)))
(assert (bag.subbag (bag.setof ((_ table.project 1) (bag.union_disjoint (bag c__r1 1) (bag c__r2 1))))
                    (bag.setof ((_ table.project 0) p))))
```

So `N` bounds the tables the queries read, and a table a reference reaches may hold more:
`--bound=1` on `SELECT c1.a FROM c1, c2 WHERE c1.a <> c2.b`, both referencing `p`, gives
`c1=[(2,-1)] c2=[(-2,0)] p=[(-1); (0)]`. A self-reference adds no row, and along a cycle of
references the rows stop at the rows of the tables read times the tables reached.

Each size from 0 to `N` rows for each table the queries read is tried, the smaller databases first
(all empty, then one table at 1 row, ...), until one is `sat`. The multiplicities of those tables
are constants, so cvc5's rewriter evaluates the queries over the rows: `GROUP BY .. HAVING COUNT(*)
>= 3` over one row of symbolic multiplicity times out, and over `(bag r 1)` is `unsat` in 0.03 s. The pinned cvc5 also writes out
the `table.group` and `table.aggr` of such a table (cvc5/cvc5#13196), filtered or not, so GROUP BY
and aggregates are evaluated over the rows too. Unlike VeriEQL's lists of tuples, a table is still a
bag, and the whole encoding above is unchanged.

```sh
sqleq-check --portfolio --axes sqleq-solver,cvc5,cvc5-bounded,fuzz --cvc5-bound 3 -t 10 pairs/
```

| bucket | the driver said | meaning |
|---|---|---|
| `model` | `NEQ` with an exact model | As the cvc5 axis's `model`, with at most `N` rows in each table the queries read: the same refutation of the plan, an alarm against a proof over it. |
| `no-model` | `BOUNDED` | No database of at most `N` rows in each table the queries read, and the rows above in the tables a reference reaches, tells the two encodings apart. **Not a proof**: a pair may differ only on more rows. |
| `unknown` | `UNKNOWN`; `NEQ` with a model that is not exact, or with no model | cvc5 gave up on some size (the note says up to which size every database was `unsat`), or a candidate model (under uninterpreted symbols, or of a plan that lacks a constraint its rows may break or says it lacks something of the statements), or rows the encoding cannot compare. |
| `proved-literal` | `EQ`, `literal` | The two plans are one. |
| `proved-literal-unordered` | `EQ`, `literal` | The two plans are one, and the two queries are not shown to return their rows in one order (as the cvc5 axis's). |

`unsupported`, `timeout` and `error` are the cvc5 axis's; a search that runs out of time before
the bound is a `timeout`, wherever its clock stopped, with the note saying up to which size every
database was `unsat`. A `no-model` is true of one bound only, so a pair's pin carries its bound
on a line of its own, `-- cvc5-bound: N`, which `--bless` writes and `--expect pinned` asks the pair
at. The axis shares `--cvc5-bin`,
`--cvc5-opt`, `--cvc5-timeout` and `--cvc5-mem-gib` with it, always encodes under bags, and reads
the same job: under `--portfolio` both run beside the other backends on each case. It is
experimental and decides no verdict: a pair only it refutes is `undecided`, its `no-model` and its
`proved-literal` are no evidence, and a case on which it alone ran out of time is `undecided`,
not `timeout`. A portfolio asks it only when it is named (`--cvc5-bounded`, or `--axes`).

## The encoding

A table is a constant of sort `(Bag (Tuple (Nullable T1) ... (Nullable Tn)))` -- `(Set ...)` under
set semantics -- every column nullable whatever the schema says, because the encoding puts nulls
into intermediate results everywhere (an outer join pads with them, an aggregate over no rows is
one) and a column sort that tracked declared nullability would not match the terms flowing through
it. A `NOT NULL` column is instead a constraint, `(= (bag.count (tuple null) ((_ table.project i)
T)) 0)`, and a key one too: `(= (bag.setof ((_ table.project K) T)) ((_ table.project K) T))` says
the key's values form a set, so no two rows agree on it. A key is a `PRIMARY KEY`, or a `UNIQUE` or
unique index over `NOT NULL` columns, the plan's `key` that every prover reads (`docs/SQLSOLVER.md`).
A `UNIQUE` over a column that may be NULL is `Schema::unique`, which only this axis reads: the same
constraint over the rows with no NULL in it, since any number of rows may hold one.

```smt2
; t: unique (1): no two rows with no NULL in it agree on it
(assert (let ((u ((_ table.project 1)
                   (bag.filter (lambda ((u__0 (Tuple (Nullable Int) (Nullable Int) (Nullable Int))))
                                 (nullable.is_some ((_ tuple.select 1) u__0)))
                               t))))
          (= (bag.setof u) u)))
```

Under set semantics a row cannot repeat, and a key says that two rows that agree on it and differ
elsewhere are none: the `set.filter` of `(rel.product T T)` to such pairs is empty.

A `CHECK` is a constraint as well. The plan carries `CHECK (a > 0)` as the condition no row meets,
`NOT (a > 0)` as the frontend lowers it, `a <= 0` (`Schema::violations`), and the rows passing it are
none (the printed problem's `let`s inlined):

```smt2
; t: CHECK 0: no row breaks it
(assert (= (bag.filter
             (lambda ((t__0 (Tuple (Nullable Int) (Nullable Int))))
               (let ((a ((_ tuple.select 1) t__0)))
                 (let ((le (ite (nullable.is_null a)
                                (as nullable.null (Nullable Bool))
                                (nullable.some (<= (nullable.val a) 0)))))
                   (and (nullable.is_some le) (nullable.val le)))))
             t)
           (as bag.empty (Bag (Tuple (Nullable Int) (Nullable Int))))))
```

So is a `FOREIGN KEY` (`Schema::references`): the values of the referencing columns, on the rows
where none is NULL, are among the referenced ones. The filter tests only the columns that may be
NULL, and is left out where none may: the `NOT NULL` constraints say it already, and cvc5 is far
slower with it.

```smt2
; orders: columns (1) reference customers (0): every non-null value is the parent's
(assert (bag.subbag
  (bag.setof ((_ table.project 1)
    (bag.filter (lambda ((f__0 (Tuple (Nullable Int) (Nullable Int))))
                  (nullable.is_some ((_ tuple.select 1) f__0)))
                orders)))
  (bag.setof ((_ table.project 0) customers))))
```

Under set semantics the two are `set.filter` and `set.subset`. A constraint the encoding cannot read
is left out of the problem, which only widens the databases it ranges over.

The problem holds every table the queries read and every table a foreign key reaches from them, and
from those in turn, each with its `NOT NULL` columns, keys, `CHECK`s and foreign keys (#414). So a row
of a table read that refers to a parent has one, whose own constraints it meets, and a model breaks
none of the constraints the plan carries (below for the ones it does not). Every other table may be
empty, and an empty table meets every constraint, so no other table is declared. The queries read
`c` alone here, and `p` is in the problem:

```sql
CREATE TABLE p (id INT PRIMARY KEY);
CREATE TABLE c (id INT PRIMARY KEY, p_id INT NOT NULL REFERENCES p (id), v INT);
SELECT v FROM c;
SELECT DISTINCT v FROM c;
```

```smt2
(declare-const c (Bag (Tuple (Nullable Int) (Nullable Int) (Nullable Int))))
(declare-const p (Bag (Tuple (Nullable Int))))
; c: columns 0 and 1 are NOT NULL, and its key (0), as above
; p: column 0 is NOT NULL, and its key (0)
; c: columns (1) reference p (0): every non-null value is the parent's (p_id is NOT NULL: no filter)
(assert (bag.subbag (bag.setof ((_ table.project 1) c)) (bag.setof ((_ table.project 0) p))))
; the two queries differ
(assert (not (= ((_ table.project 2) c) (bag.setof ((_ table.project 0) ((_ table.project 2) c))))))
```

The model lists the tables the queries read, then the others that hold a row:
`c=[(0,1,-1); (2,-2,-1)] p=[(1); (-2)]`. A parent's `CHECK` reaches its children too: with
`CHECK (id < 0)` on `p` and `CHECK (p_id >= 0)` on `c`, no database has a row of `c`, and a pair
that differs only on one is proved. The cost is a larger problem: over a chain of references, or
several references into one table, cvc5 can run out of time where the tables read alone answer at
once.

### Constraints the plan lacks

A constraint the plan does not carry is still not in the problem:

- a reference between columns of two types, or over a type other than `INTEGER`, `BOOLEAN`,
  `DATE`, `TIME`, `TIMESTAMP` and `VARCHAR` (`NUMERIC`, say), or over text with a stated
  collation, `COLLATE "C"` included;
- a `CHECK` that does not lower, or that the MySQL reader does not admit as a condition;
- a `DEFERRABLE` key, `CHECK`s and references added `NOT VALID`, and every `CHECK` and reference
  of a DDL with a statement the reader does not follow;
- an expression or partial unique index, and one under an operator class or a collation;
- an `EXCLUDE` constraint;
- a domain's constraint, a generated column's expression, a partitioned table's bounds and an
  attached partition's, a trigger;
- what a statement the parser rejects holds a table to, in a DDL read from a file of its own
  (`ALTER TABLE ... ADD CONSTRAINT u UNIQUE (a) WITH (fillfactor = 90)`, `... SET NOT NULL`,
  `CREATE DOMAIN ... NOT NULL`);
- under an inferred catalog, all of a table the DDL says anything of, or whose columns the reader
  lost.

A `UNIQUE NULLS NOT DISTINCT` is read as a plain `UNIQUE`. A database cvc5 finds may break any of
these: `c=[(0,0,1); (-1,1,1)]` with no `p`, for the pair above over `NUMERIC` columns, or a row
with `team` 0 where the table says `CHECK (team > 0)` in a way the plan could not carry (#462).
The engine refuses such a database, so it is no database of the pair.

The plan therefore says what it lacks. Each table's schema lists, as `left_out`, what the DDL
holds its rows to that `key`, `unique`, `violations` and `references` do not carry, each with the
fewest rows of the table that can break it: one for a `CHECK`, a reference, a domain or a
generated column, two for a uniqueness. The frontend works the list out by subtraction -- what
the DDL states, counted as it is read (`catalog::Stated`), less what the plan carries -- so that
a constraint dropped anywhere between the DDL and the plan is on it. The driver adds what it
passes over itself: an entry of the plan it cannot read, a `CHECK` the encoding refuses. A model
that holds that many rows of such a table is not exact: the driver answers `model_exact: false`
and says which constraint in `model_inexact`, and the harness files it as a candidate
(`candidate model, the plan lacks t: CHECK (...): ...`), under `no-proof` or `unknown`. A `CHECK`
that one of two tables lacks makes no candidate of a model in which that table is empty, nor does
a uniqueness a table lacks where it holds one row.

One entry has no such number. A table the plan declares for the rows of `unnest` over parameters
([SOUNDNESS.md](SOUNDNESS.md#the-rows-of-an-array-unnest-in-a-from)) is not held to the arrays
those parameters are given, so its entry says 0 rows: a model of a plan that reads the table is a
candidate whatever the table holds, an empty one included, since nothing says the parameter's
array is empty where the table is.

A plan can say that it lacks something of the two statements too, in a `left_out` of its own beside
its `queries`. The frontend writes one for an `ON CONFLICT` clause. Two `INSERT`s under one such
clause are compared by their rows in order
([SOUNDNESS.md](SOUNDNESS.md#shapes-that-look-like-something-simpler)), and the plan does not say
what the clause does with a row: the second of two rows with one key may be
dropped, whatever else it holds. Two lists of rows that differ may then leave one table, so every
model of such a plan is a candidate.

No proof reads `left_out`: a constraint left out only widens the databases a proof is about, and
a plan with a `left_out` of its own asks more than the pair does, so a proof of it is a proof of the
pair.
A `model` is a database of the pair as far as the frontend read its DDL, and whether it refutes
the pair is still for an engine to say.

### What a column's declared type holds

The plan's types say `REAL` of a `numeric(2,0)`, `VARCHAR` of a `varchar(8)` and `INTEGER` of a
`smallint`, and a cvc5 real, string or integer is any of them. The engine holds less: it rounds a
number to its column's scale as it stores it and refuses one with more digits than the precision,
refuses a string longer than its `varchar(n)`, and an integer outside its type's range. So cvc5
answered `credits > 4` against `credits >= 5` over a `NUMERIC(2,0)` column with `19/4`, which
PostgreSQL stores as 5, and the two queries return the same rows of every table the pair can
hold (#470). `x >= 100 AND x < 200` over a `NUMERIC(3,1)`, `s LIKE '____'` over a `VARCHAR(3)`
and `x > 32767` over a `SMALLINT`, each against a query with no row, were refuted the same way.

The plan therefore says what each column's declared type holds, as `limits` in the table's
schema, beside `left_out`:

| Declared | Entry | Holds |
|---|---|---|
| `NUMERIC(p, s)`, `DECIMAL`, `DEC` | `{"column": k, "numeric": [p, s]}` | the whole multiples of `10^-s` below `10^(p-s)` in absolute value |
| `VARCHAR(n)`, `CHARACTER VARYING(n)` | `{"column": k, "length": n}` | the strings of at most `n` characters |
| `SMALLINT`, `INTEGER`, `BIGINT`, the `SERIAL`s | `{"column": k, "bits": b}` | the two's complement integers of `b` bits |

A domain's column holds what the domain's type does. MySQL's `TINYINT` to `BIGINT` are 8, 16, 24,
32 and 64 bits, and its bare `DECIMAL` is `DECIMAL(10,0)`. A SQLite column of integers is 64 bits
whatever its type is named, and its `VARCHAR(n)` has no entry: SQLite holds a string of any
length there. A bare `numeric`, a `text` and a type the plan gives another type than these three
have no entry.

No proof needs the limits, so the first question is asked without them, as it always was. A model
with a value outside one is not reported. The problem is asked again, within what is left of the
time, with every row of every table held to its columns' limits: `unsat` there is a proof, since
every database of the pair meets them, and `sat` is a database the engine holds as it is
written. Bounded model finding carries the limits on to the larger sizes once one model has
broken them. Under an inferred catalog the plan's columns are typed by their use, so no limit is
carried, and a table whose DDL declares one is on `left_out` whole.

One part of a limit is not a fact of every database. A PostgreSQL `numeric(p, s)` column holds
`NaN` beside its numbers, and PostgreSQL orders `NaN` above every one of them: `x >= 100` returns
the row of a `NUMERIC(3,1)` column whose `x` is `NaN`, just where the precision says there is
nothing. A proof resting on the precision's upper bound would be a false one. The rest of a limit
does hold of a database with a `NaN` in it, read as a number above all the others: such a number
is on every scale, and it is below no bound. So in PostgreSQL mode the question asked again
leaves that upper bound out, and its `unsat` is a proof. If its model still holds a number past a
column's precision, the question is asked a third time with the bound in, over every database of
numbers. A model there is a database, and is reported. `unsat` there is reported as no answer
(`the queries agree on every database of numbers their columns hold, and cvc5 tells them apart
with 100 in column 1 of reading, a NUMERIC(3,1): past its precision, where the column holds NaN
alone`): a `NaN` in that place tells `x >= 100` from a query with no row, and does not tell
`x >= 100 AND x < 200` from one. MySQL's `DECIMAL` has no `NaN`, and its precision is asserted
with the rest.

Direction matters. A limit narrower than the engine's would be a false fact for a proof to rest
on, so one is read only off a type known exactly (`types::limit_of`), and MySQL's integer widths
off its own reader, which writes every one of them as `INT`. Two readings of the catalog that
are harmless for a type are not for a limit, and were tightened with it. A column's type is
followed to a domain by the last part of its name; a limit is read through the domain only where
the name can be no other type's: the domain is created once, under one unqualified name the
column spells the same way, and nothing else of the DDL makes a type of that name
(`Domains::known`). Any other such column has no limit, and its table says so on `left_out`. And
a table attached as a partition is no longer read once a statement alters the partitioned table
(`ALTER TABLE p ALTER COLUMN a TYPE varchar(9)` changes the partition's column with it): a pair
over it is refused. What is still not said of a value:
that a PostgreSQL `numeric` column's may be `NaN` (no model holds one, so a pair that differs
only there gets no answer), the ranges of `DATE` and `TIMESTAMP`, and the bytes a MySQL `TEXT`
holds.

Each relational operator is one term over its inputs:

| IR | bags | sets |
|---|---|---|
| `filter` | `bag.filter (lambda t. cond)` | `set.filter` |
| `project` of column references | `(_ table.project i..)` | `(_ rel.project i..)` |
| `project` of expressions | `bag.map (lambda t. (tuple e..))` | `set.map` |
| `join` | `table.product` under a `bag.filter`; an outer join adds the unmatched rows of a side, a `bag.filter` keeping the rows no row of the other side joins with (an anti-join), mapped to a padded row | `rel.product`, `set.filter` |
| `distinct`, `intersect`, `except` | `bag.setof`, over `bag.inter_min` and `bag.difference_remove` | nothing, `set.inter`, `set.minus` |
| `intersectAll`, `exceptAll` | `bag.inter_min`, `bag.difference_subtract` | refused: multiplicities, which a set has not got |
| `union` (always `UNION ALL`) | `bag.union_disjoint` | `set.union` |
| `group` with no call | `bag.setof` of a projection | a projection |
| `group` with calls | with keys, `(_ table.aggr k..) f init T`, a fold whose accumulator holds the keys and one slot per call (two for `AVG`): one row per group, and none for an empty table; without keys, one row, `(bag (bag.fold f init T) 1)`, also for an empty table | `rel.aggr`; without keys, `(set.singleton (set.fold f init T))` |
| `values` | `bag.union_disjoint` of `(bag row 1)` | `set.union` of `set.singleton` |
| `sort` | the source, when it has no `offset` or `limit`; `LIMIT 0` the empty bag; a row slice under an `ORDER BY` whose keys contain a key of the rows, so that no two rows tie, a `bag.filter` keeping the rows whose place -- a `bag.fold` counting the rows sorted before them -- lies in `[offset, offset + limit)`, the counts constants or, in PostgreSQL, integers no row changes (`LIMIT $1`, a NULL one no limit and a NULL `OFFSET` 0); no term under possible ties, for any other count, and when a constant `offset + limit` overflows an i64 ([below](#a-row-slice-with-no-term)) | the source, or the empty set for `LIMIT 0`; a slice is refused |
| `EXISTS q` | `(distinct q bag.empty)` | |
| `l IN q`, one column | `(bag.member (tuple l) q)`, else null when `l` is null and `q` has a row or `q` holds a null, else false | |
| scalar subquery | a `bag.fold` keeping the value of the row it reads, seeded with null (the shape Calcite's `SINGLE_VALUE` folds to); encoded only when `q` has at most one row by shape -- an aggregate without `GROUP BY`, a `VALUES` of one row, `LIMIT 0` or `1`, and projections, filters, duplicate removal and bare sorts of those -- and refused otherwise, since Postgres evaluates an uncorrelated scalar subquery lazily, so a database on which `q` has two rows may still run the query, and a constraint `(<= (bag.card q) 1)` would prove pairs that differ on it | `(ite (= q set.empty) null ((_ tuple.select 0) (set.choose q)))`, under the same guard |

Expressions are lifted over the nullable columns with SQL's three-valued logic: a strict operator
is `(ite (or (is_null a) (is_null b)) null (some (op a b)))`, `AND`/`OR` test for their dominant
value across every operand before lifting (so `FALSE AND NULL` is `FALSE`), a `WHERE` or `CASE`
condition passes only on `some(true)`. `COUNT`, `SUM`, `MIN`, `MAX` skip nulls and, but for `COUNT`,
are null over no non-null value; `AVG` is `avg(sum, count)`, an uninterpreted function of the two,
as in `sqleq-solver`, since Postgres's `avg` over integers is a `numeric` with its own rounding;
`COUNT(DISTINCT x)` deduplicates its input first and can be the group's only call. Integer `/` and
`%` -- the operators, or the frontend's `q_arith_div_integer_integer` and `q_arith_mod_integer_integer`
-- truncate toward zero as Postgres does; `+`, `-`, `*` and their `q_arith_{add,sub,mul}_*` over
INTEGER and REAL are exact; `LIKE` against a literal pattern is a regular expression. Two sides are
compared as one bag term, `(not (= q1 q2))`; an integer column against a real one is widened to
reals first, as Postgres compares a `bigint` with a `numeric`.

Where this encoding departs from the Java translator, deliberately:

* **Casts and unknown functions are uninterpreted, never erased.** Java drops every `CAST`, which
  equates `CAST(a AS REAL) / b` with `a / b`. Here a cast is an uninterpreted function named by its
  source and target type, and so is every function the encoding does not interpret -- strict
  (null exactly when an argument is) where the frontend's naming guarantees it (`q_conv_*`,
  `q_arith_*` over other types, `q_cast_*`, `QCASTn`, and the handful `sqleq-solver` lists, each
  over the operand types it is such a function for: `UPPER` and `LOWER` of a string, `TO_CHAR` of a
  number, `SUBSTRING` with integer positions), and
  otherwise a function over the nullable sorts, which assumes nothing about null. `||`,
  `SUBSTRING`, `ABS` and `LIKE` against a literal pattern are interpreted only where the frontend
  typed them as cvc5 would; a call it types opaque is a function it does not know, and stays one
  here, named alike on both sides. `UPPER` and `LOWER` are never interpreted: cvc5's `str.to_upper`
  and `str.to_lower` map ASCII only, where Postgres maps by the collation's locale
  ([below](#what-the-encoding-approximates)).
* **`NOT NULL` is a constraint, not a sort**, as above. Java declares a table with the schema's
  sorts and maps it back to nullable columns, a `bag.map` at every scan.
* **Subqueries** are encoded, correlated ones included; Calcite rewrites them away before Java
  sees them. A column of an enclosing row read inside a subquery is the enclosing lambda's
  variable, which the subquery's own lambdas name apart from theirs. A scalar subquery is encoded
  only where its shape bounds it to one row (the table above).
* **Lambdas share their variables.** Every lambda over one sort binds the same variable, and
  nullable lifting is spelled out as an `ite` rather than cvc5's `nullable.lift`, which wraps the
  operator in a lambda with fresh variables each time. The bags solver relates two maps or filters
  by the identity of their functions and does not rewrite under the binder before comparing them,
  so two sides that compute `a + 5` the same way must be one term. No body is rewritten before it
  is bound: cvc5 rewrites the assertions, lambda bodies included, and draws the lemmas of the keys
  from the rewritten terms, and a body rewritten earlier would keep a form its rules may not match;
  `a + 10 / 2` and `a + 5` meet there.

### A row slice with no term

A slice whose `ORDER BY` leaves rows tied keeps whichever of them the engine reads first, and one
by a count that reads a row or a query is another slice for each row: neither has a term. Such a
slice is not refused at once. `sqleq-solver` reads a slice as a function of its source, its keys
and its counts, so that the same slice of equal sources is the same rows on both sides
(["A row slice is taken as deterministic"](SOUNDNESS.md#a-row-slice-is-taken-as-deterministic)),
and this axis reads it so where it has nothing better (`src/opaque.rs`, which the two share):

- each slice with no term under constant counts is paired with one on the other side that has
  the same keys, `LIMIT` and `OFFSET`, one to one;
- the two sources are asked about as a pair of their own, within half of what is left of the pair's
  time and five seconds at most, and are the same rows where cvc5 proves it (two sources that are
  one plan need no question). The driver asks in a process of its own, itself started again on the
  plan with `--sources`, and ends that process shortly after the limit. cvc5 acts on a limit only
  while it searches ([Known limits](#known-limits), #514), so sources it is still preprocessing at
  theirs would take the pair's time with them if they were asked about in the pair's own thread
  (#562), as the library's `check` asks; `check_asking` hands the question to its caller, which is
  what the driver calls;
- both slices are then one table, `#opaque0`, with the keys and the `NOT NULL` columns the
  source's rows are known to have, and the pair is asked about over it.

`unsat` over that table is a proof: the table may hold anything those facts allow, the rows the
two slices return among it. A model over it is a candidate at most, and says so
(`#opaque0: the rows of the row slice or the aggregate this table stands for`): the table is not
held to the rows a slice returns. Where some slice has no partner (a slice on one side only, other
keys, another count, sources cvc5 does not prove equal, a slice that reads an enclosing row) the
pair is encoded as it stands and refused, `unsupported-sort`, unless every slice of it has a term.
A slice by a parameter's count under keys that leave no ties has both readings; the table is tried
first, since cvc5 proves little of two folds over two sources and everything of one table. Only
bags are read this way: two sources that return the same set of rows need not slice alike. The
bounded axis asks about the plan as it stands.

## What the encoding approximates

A proof holds, and a model is a database, under these readings of the IR's types:

* `INTEGER`, `DATE`, `TIME` and `TIMESTAMP` are cvc5 integers: unbounded, so no overflow and no
  `infinity`. A model's rows hold only integers of their columns' widths
  ([above](#what-a-columns-declared-type-holds)); a date or a timestamp of a model may be one
  Postgres has not got, and so may a number a query computes.
* `REAL` is a cvc5 real: an exact rational, so `2.0` and `2.00` are one value where Postgres prints
  them apart. Its `=` and its order are cvc5's. Its arithmetic is not. Postgres's `numeric` has
  `NaN`, `Infinity` and `-Infinity`, which a real has not, and `x * 0 = 0`, `x - x = 0` and
  `x + 1 > x` hold of every real and fail at them; and its division rounds to a scale a rational
  does not have. So `+`, `-`, `*`, `/` and unary `-` over a REAL are uninterpreted functions, of
  which the encoding keeps only that a sum and a product commute. Integer arithmetic is cvc5's own.
  `SUM` over a REAL is a sum of reals in the question a model answers, and in a proof it is not
  ([below](#a-sum-over-a-numeric-is-not-the-reals-in-a-proof)). A real has no scale either,
  and a `numeric(p, s)` column stores only numbers of its own: a model's rows hold those
  ([above](#what-a-columns-declared-type-holds)).
* `VARCHAR` is a cvc5 string, so `=` is identity: a deterministic collation. Its order is code
  point order only where the frontend emitted a native comparison, which it does under the `C` and
  `POSIX` collations alone (`src/collation.rs`); `MIN`, `MAX` and a row slice ordered by a string
  read the database's default collation, which no input states, and fold with an uninterpreted
  strict order `str_lt:default` instead, as a comparison under any other collation is the
  frontend's uninterpreted `q_str_lt`. `UPPER` and `LOWER` are uninterpreted for the same reason:
  cvc5's `str.to_upper` maps ASCII, Postgres maps by the collation's locale. A character above
  U+2FFFF, the end of SMT-LIB's alphabet, is refused: cvc5 would keep its `\u{..}` escape as text,
  and the character and the text of its escape would be one string. The database's strings are
  drawn from the same alphabet, which Postgres's is not (it runs to U+10FFFF), and a literal at
  its end let a proof rest on that: `s COLLATE "C" >= '\u{2FFFF}'` and `s LIKE '\u{2FFFF}%'`
  agree on every cvc5 string and not on `'\u{30000}'`, and cvc5 proved them one. So a literal
  stops at U+2FA1F, where the characters Unicode assigns in that plane end, and one with any of
  the 1,504 characters above it is refused as well. Above every character a pair spells the
  alphabet then has 1,504 more at least, which the encoding tells apart by their order and
  identity alone, as PostgreSQL does the ones it has there. A proof holds of every database with
  no more distinct characters than that above the pair's own; to rest on there being no more, a
  proof would have to count them. At its other end the
  alphabet is wider than an engine's: it has U+0000, which PostgreSQL's text does not hold, and
  the surrogates U+D800 to U+DFFF, which are no characters. A proof over the wider alphabet is a
  proof; a model with such a string is not a database, and is asked for again without them (see
  "A model's strings are the engine's" below). Nor has a cvc5 string a longest length, which a
  `varchar(n)` column has ([above](#what-a-columns-declared-type-holds)).
* The opaque `VARBINARY` and `INTERVAL` are uninterpreted sorts whose `=` is identity, which
  Postgres's is not (`'1 day' = '24 hours'`; `0 = -0` for `double precision`). A `VARBINARY`
  annotation on a value the encoding computed from typed operands -- a `COALESCE` over a REAL and
  an INTEGER, which the frontend cannot type -- keeps the computed sort.
* A `NULL` literal the frontend typed by default takes the sort it is wanted at.

### A sum over a `numeric` is not the reals' in a proof

Over the reals, `x + y < y` whenever `x < 0`. A `numeric` holds `NaN`, `Infinity` and
`-Infinity` besides, and there the sum of `-1` and `NaN`, or of the two infinities, is `NaN`,
which PostgreSQL orders above every number. cvc5, adding reals, proved this pair, and PostgreSQL
tells its two queries apart on the row `(1, -1, 'NaN')`:

```sql
SELECT id FROM t WHERE x < 0 AND y > 0
                   AND (SELECT SUM(v) FROM (SELECT x AS v UNION ALL SELECT y) u) < y;
SELECT id FROM t WHERE x < 0 AND y > 0;
```

So the question a proof answers folds each `SUM` and `AVG` over a REAL by `numeric:+`, the
uninterpreted function the binary `+` over a REAL already is, and the driver asks it first. All
the encoding then knows of a `numeric` is its `=`, its order and the numbers the pair spells,
and each of those holds of `NaN` and the infinities as it does of a number above, or below,
every other number in the database. `unsat` there is the proof.

Where that question is not proved, the driver asks the reals' own, within what is left of the
time: a database of numbers is a database, its sums are sums of reals, and a model of it is
exact or a candidate as any other. `unsat` of the reals' question is `no-proof`, with the note `the
queries agree where every number summed is finite, and the proof rests on the arithmetic of the sum,
...` and what cvc5 said to the first question.

A problem with no such sum is asked once, as before, and a sum of integers is no such sum: it
has no `NaN`. The bounded search asks the reals' question alone, since what it says of a size
is no proof either way. What this costs is the proofs that need the arithmetic of the sum
(`SUM` over `VALUES (1.5), (2.5)` against `4`), and, for a pair with such a sum that is not
proved, the time of the first question, which cvc5 does not always answer within its limit: such
a pair can be a `timeout` where it was `no-proof`.

These are the readings under which `proved` is a proof. They, and what the plan lacks,
are why a `sat` is at most a `model`, never a `counterexample`: it is a database under them, and
`sqleq-fuzz`, which runs the pair on Postgres under its real DDL, remains the thing that confirms
one. Over the pinned pairs, the databases cvc5 finds for pairs equivalent in Postgres through a
unique index the frontend does not carry (`tests/pairs/constraints/`) violate that index, and are
candidates, not `model`s ([above](#constraints-the-plan-lacks)).

## Uninterpreted symbols

An uninterpreted symbol cannot license a false proof: the real function is one of its
interpretations, so what holds under every interpretation holds under the real one. It can cost a
proof -- `CAST(x AS INTEGER) = x` is not provable when the cast is uninterpreted -- and it can admit
a model Postgres would not: cvc5 picks the function's values, and the model may rest on them. The
driver therefore reports whether the model is exact (`model_exact`, and `model_inexact` for the
reason when it is not), and the harness claims a `model` only then. A model under uninterpreted
symbols is a candidate, kept in the `no-proof` note as
`candidate model, under uninterpreted symbols: ...`, for a person or for `sqleq-fuzz`. Where the
plan also lacks a constraint the model's rows may break, or says it lacks something of the
statements, the note names that instead. A model found while an assumption is not proved is a
candidate too, and its note names the assumption and none of these.

A date literal is not one: the frontend spells `'2019-07-27'` read as a `DATE` as the conversion
`q_conv_varchar_date` of its text, and when that text is a literal in the ISO form `Y-M-D`, which
every `DateStyle` reads alike, the encoding writes the day it names, counted from 1970-01-01:

```smt2
; '2019-07-01' in WHERE d >= '2019-07-01', which was
;   (|q_conv_varchar_date(VARCHAR)->DATE| "2019-07-01")
(nullable.some 18078)
```

So `d >= '2019-07-01'` and `d > '2019-06-30'` are proved equivalent, and a date literal does not by
itself make a model a candidate. A literal of that form that names no day is one
Postgres refuses, so the query does not run, and the pair is `unsupported`: `'0000-01-01'` (there is
no year 0), `'2019-02-29'`, `'2019-13-01'`.

A day is an integer to cvc5, as is a time or a timestamp, each in its own unit, so the sorts alone
would compare a date with a number. Postgres never returns a `date` and an `integer` as one
column, or a `date` and a `timestamp`. A pair whose two queries return a temporal type and another
type in one column is therefore `no-proof`, the two rows incomparable:

```sql
SELECT DATE '1970-01-02' FROM t;   -- (nullable.some 1)
SELECT 1 FROM t;                   -- (nullable.some 1) too, but an integer: no-proof
```

The type is the value's, not the plan's. The frontend gives a `COALESCE`, a `NULLIF`, a
`GREATEST` or a `LEAST` over dates and timestamps the type Postgres gives it, and converts each
argument to it, so `COALESCE(d, ts)` is a timestamp and `COALESCE(d, d)` against `d` is proved.
One with a temporal argument beside a value of another kind (a call nobody declared, say) it types
`VARBINARY` with the arguments as written, and the encoding gives a `COALESCE` or a `NULLIF` its
operands' sort. Where a temporal value hidden that way meets another type inside a query, the pair
is `unsupported`: the plan has no conversion between the two, and the encoding would read a day as
a microsecond.

```sql
SELECT a FROM t WHERE COALESCE(ts, now()) > DATE '1970-01-02';  -- unsupported
```

The test is of values and the sorts that carry them, not of the types Postgres would name:

* A `NULL` is the NULL of any type, whatever type the plan states for it, so in a call the plan
  types `VARBINARY` it has no say in the call's type. The frontend types
  `COALESCE(d, NULL::timestamp)` itself, a timestamp; in a plan from elsewhere that types it
  `VARBINARY` it is the date beside the NULL. A column that is NULL in every row is left out of
  the comparison of the two queries' columns for the same reason.
* A temporal value hidden in a `VARBINARY` call is refused against any other value, one of its own
  type included: the frontend converts that value to `VARBINARY`, and the conversion is a function
  over the opaque sort. `COALESCE(tm, tm2) = TIME '10:00'` is `unsupported`.
* What the encoding computes as arithmetic is `+`, `-`, `*`, `/`, `%` and the frontend's
  `q_arith_<op>_<left>_<right>` over INTEGER and REAL. Any other `q_arith_*` (over a date, an
  interval, an opaque value) is a function it does not interpret, of the type the plan states, and
  no day is read as a number in it: `now() - ts` against itself is proved.

Three shapes the frontend never writes are refused in a plan that has them, since the encoding
would read each as a count in another unit: a column reference that states another type than its
column has, where either is temporal; a `CAST` between a temporal type and another; and `+`, `-`,
`*`, `/`, `%` or integer arithmetic by name over a temporal operand. The frontend writes the last
two as functions it names (`q_conv_date_timestamp`, `q_arith_add_date_integer`).

Any other text, and the conversion of a value that is not a literal, stays uninterpreted.

## Known limits

* **cvc5 does not hold itself to its time limit, so the driver does** (#514). cvc5 is given the
  limit as `tlimit-per`. It notices the limit wherever it counts its work, and what it then does
  is tell its search to stop. A check that is searching stops there. One that is still
  preprocessing, or deep in one step of a theory, runs on until it is next in the search: a
  moment later on most problems, many seconds later on some, and on a join of two small tables,
  where the rewriting of a filter over the join does not end, it was still running five minutes
  after a four-second limit, as was the plain `cvc5` binary on the same problem. A terminator
  (`Solver::setTerminator`) reaches the search by the same path and stops no more. A model found
  after the limit is given up by cvc5 itself, and every check seen to come back late came back
  `unknown`, so waiting for one buys nothing. So the driver ends the row itself: `--grace-ms`
  after the limit (250 ms unless given) it writes the row as `HANG` and exits 3, as
  `sqleq-solver` does, for a caller to resume on a fresh process, since a thread inside cvc5 cannot
  be stopped and a process can. For the same reason the driver asks about the sources of two row
  slices in a process of its own, which it ends shortly after their limit ([A row slice with no
  term](#a-row-slice-with-no-term), #562). `sqleq-check` gives a case's driver its time less two
  such graces, at most half a second, and kills the process at the case's deadline as the backstop.
  A `HANG` is a `timeout` like cvc5's own. On the bounded axis it keeps what the search had ruled
  out, `after none with at most k rows a table`.
* **A model's strings are the engine's, and are written whole** (#463). Where an order asks for
  the least string above `'a'`, cvc5 answers `'a'` followed by U+0000: `s > 'a'` and `s >= 'b'`
  under `COLLATE "C"` differed on a row PostgreSQL cannot hold, and so did `s > 'a'` and
  `s >= 'a' || U+0001`, which no string of PostgreSQL's tells apart. The row was also written
  `'a'`, on which the two queries agree: the API hands a string back as an array that ends at its
  first zero. The driver now reads a string off the term as cvc5 prints it, every character, and
  checks the count against cvc5's `str.len`. A model with a string the engine's text does not
  hold (U+0000 in PostgreSQL; a surrogate in any engine; MySQL's `utf8mb4` holds U+0000; a row
  of a pair written in SQLite holds none, see
  [SOUNDNESS.md](SOUNDNESS.md#a-pair-written-in-sqlite)) is not reported. The problem is asked
  a second time, within what is left of the time, with every string of every table held to the
  engine's alphabet: `unsat` there is a proof, since every database is among those it quantifies
  over, and `sat` is a model the engine can load. Only that second question carries the
  constraint, so no other pair pays for it. cvc5 does not always finish it: `s > 'a'` against
  `s >= 'a' || U+0001` is `timeout` unbounded.
* **A model's values are ones their columns hold** (#470). A model with a number off its
  `numeric(p, s)` column's scale or past its precision, a string longer than its `varchar(n)`, or
  an integer outside its type's range is not reported: the engine stores another value, or
  refuses the row. The problem is asked again with every row held to those limits
  ([What a column's declared type holds](#what-a-columns-declared-type-holds)), and a model that
  also holds a string outside the engine's alphabet once more, with both. Only the questions
  asked again carry the constraints. cvc5 need not finish them within the time, and the answer is
  then `timeout` where it had been a `model` of a row the engine does not hold. A pair that cvc5
  tells apart only past the precision of a PostgreSQL `numeric` column has no answer at all
  (`no-proof`, or `unknown` on the bounded axis): no number is there, and the column's `NaN` is,
  which the encoding has not got.
* **A model is checked by the driver, not by cvc5's `check-models`** (#419). cvc5 can answer `sat`
  with a model that does not satisfy what was asserted. Its own check reports that by an internal
  error raised through the C API, which ends the process and the driver with it: the case was an
  `error` with no answer. The driver never sets the option. After `sat` it asks cvc5 for the value
  of each assertion in the model, as written and with the substitutions cvc5 learned in
  preprocessing applied, and a model in which one of them is `false` is not reported: the answer
  is `unknown`, `cvc5's model does not satisfy the problem: <the assertion>`, and bounded model
  finding goes on to the next size. As in cvc5's own check, an assertion cvc5 gives no constant
  for rejects nothing. `--no-check-models` hands the model on unchecked. Under bags at the pinned
  commit this happens on `MIN(DISTINCT s)` against `MIN(s)` over strings, at two rows a table,
  and on `abs` of a `CASE` whose branches the encoding leaves uninterpreted; under set semantics
  it has been seen on `set.filter` lambdas. A driver that cvc5 does end, on any other internal
  error, is noted as `sqleq-cvc5 died (signal N)` with the first line cvc5 wrote. Two causes
  under bags are gone from the pinned commit:
  - lambda lifting defined a skolem as `true`, which left it free in the model, in cvc5's main
    too (fixed by cvc5/cvc5#13186): `types/string_order_under_database_default`, which compares
    two strings under a collation, now gets a model;
  - the rewrite `EQ_EMPTY_ARG` of the `bags-algebra` branch, on a `bag.map` of a constant row, as
    `SELECT DISTINCT 0 ... GROUP BY a` maps every group to. The rule is now a lemma of static
    learning, for the terms of the input only, so the solver's own lemmas are not rewritten by it.
* **Refused**: a scalar subquery that may return more than one row (anything but an aggregate
  without `GROUP BY`, a `VALUES` of one row, a `LIMIT 0` or `1`, and projections, filters,
  duplicate removal or bare sorts of those), an aggregate other than
  `COUNT`/`SUM`/`AVG`/`MIN`/`MAX` and Calcite's `SINGLE_VALUE`, or one of several arguments but
  `COUNT`, `MIN`/`MAX` over a sort with no order cvc5 knows, a row slice under possible ties (no key
  of the rows among the `ORDER BY` keys) or by a count that is no constant and, in PostgreSQL, no
  integer that reads no row, where the other side has no such slice of the same rows
  ([above](#a-row-slice-with-no-term)), one whose constant `OFFSET + LIMIT` overflows an i64 or
  that stands under set semantics, `INTERSECT ALL` and `EXCEPT ALL` under set semantics, a string
  literal with a character above U+2FA1F, a set operation over branches of different row sorts,
  arithmetic or an order comparison over an opaque sort, and `SUM` or `AVG` over a sort cvc5 has
  no addition for (an interval, an amount of money, the result of a function the encoding leaves
  uninterpreted such as `abs(n)` or `round(n)`; #418).
* **Bag semantics is hard.** Under bags cvc5 proves far less than under sets within a budget, and
  what it proves depends on the shape of the plan more than on the size of the pair: a projection
  that drops a column is a non-injective `bag.map`, which the bags solver reasons about weakly.
  Set semantics is the reading to try first when a pair is not about duplicates.
