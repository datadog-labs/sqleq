# <picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/datadog-labs/sqleq/main/docs/logo/mark-dark.svg"><img src="https://raw.githubusercontent.com/datadog-labs/sqleq/main/docs/logo/mark-light.svg" alt="" height="44"></picture> sqleq

Decides whether two SQL queries are equivalent, meaning they always return the same results. Aims to
return a **proof** when they are equivalent or a **concrete counterexample** when they are not.
Turns query rewrites, optimizer changes, and migrations into something you verify rather than trust.

```
                              ┌─▶ sqleq-frontend ──▶ IR ───┬─▶ sqleq-solver ──▶ proof?
                              │   parse·resolve·type·lower ├─▶ sqleq-cvc5 ────▶ proof? model?
                              │                            └─▶ qed-prover ────▶ proof? (on request)
SQL pair + DDL ─▶ sqleq-check ┼─▶ sqleq-fuzz ──▶ generated tables in Postgres ▶ counterexample?
                              └─▶ sqleq-lean ──▶ Lean kernel ─────────────────▶ proof? (INSERTs)
```

**`sqleq-check`** is the command you run. It runs each backend you ask for as a process of its own
over the pairs you give it, and reports what each answered. With `--portfolio` it runs them on each
pair at once, under one deadline, and gives one combined verdict.

A proof and a counterexample are different claims, reached by different machinery, so the paths are
independent — which is what lets them check each other. Any pair a prover calls equivalent *and*
`sqleq-fuzz` refutes is a bug in one of them: `sqleq-check` reports it as an `alarm` and fails the
run, with or without `--portfolio`. See [`docs/VALIDATION.md`](docs/VALIDATION.md).

The prover is **`sqleq-solver`**, a Rust rewrite of
[SQLSolver](https://github.com/SJTU-IPADS/SQLSolver)'s proof engine that reads the frontend's IR and
builds with Cargo alone, Z3 included (compiled from source); the default `--expect equivalent`
policy reads its proofs. The [QED](https://github.com/qed-solver/prover) prover, an external binary
that reads the same IR, is optional and asked only on request: `--qed` asks it as a second opinion, reported beside
sqleq-solver's and never changing the exit code, and in a portfolio its proof counts like any other.
See [`docs/SQLSOLVER.md`](docs/SQLSOLVER.md).

**`sqleq-cvc5`** encodes the same IR over [cvc5](https://cvc5.github.io/)'s theory of bags of tuples
(or sets, as an approximation), after the LPAR'24 work on relations and tables in cvc5, and asks
cvc5 for a model. Asked with `--cvc5`, its `proved` is a proof under that encoding and its `model`
a database on which the two encodings differ -- a refutation of the plan, which is an alarm against
a proof over the same plan, though not of the pair: the plan lacks the constraints the frontend does
not carry, and `sqleq-fuzz`'s executed counterexample remains the refutation. In a portfolio its
proof decides the verdict as sqleq-solver's does, and a portfolio asks it whenever the binary is
found; outside one it is a second opinion. It links a cvc5 library you build from a pinned commit
of a branch no cvc5 release has yet, and its proofs are not checked: [`docs/CVC5.md`](docs/CVC5.md#what-a-proof-counts-for)
says what a cvc5 proof rests on. With `--cvc5-bounded`,
the same binary looks for a small database instead: every table the queries read a bag of 0 to
`--cvc5-bound` symbolic rows (default 3), the smaller first. Its `model` is the same refutation of the plan, and
its `no-model` (none that small) is no proof; the search is experimental and decides nothing. See [`docs/CVC5.md`](docs/CVC5.md).

The **Lean axis** (`sqleq-lean`) covers one class of `INSERT` pair the other axes cannot even state:
`INSERT … VALUES` against `INSERT … SELECT * FROM unnest(…)`, where a parameter is a scalar on one
side and an array on the other. It proves such a pair under an explicit rule for how the two sides'
parameters correspond, and has the Lean kernel check the proof. It needs a Lean toolchain;
`sqleq-check --lean` asks it, and outside `--expect pinned` its answer changes no exit code. See
[`docs/LEAN.md`](docs/LEAN.md).

## Install

```sh
cargo install --locked sqleq
```

That installs `sqleq-check`, the command you run, with the frontend (`sqleq-frontend`), the prover
(`sqleq-solver`) and the refuter (`sqleq-fuzz`), into `~/.cargo/bin`. It builds them from source, so
it needs:

* **cmake 3.26 or newer, and a C++20 compiler whose standard library has `<format>`.** Z3, which
  `sqleq-solver` links statically, is compiled from source; that takes minutes. With GCC that
  means GCC 13 or newer. GCC 12 and older, the defaults on Ubuntu 22.04 and Debian 12, fail with
  `fatal error: format: No such file or directory`, and Ubuntu 22.04's cmake, 3.22, is older than
  Z3 accepts. `CC` and `CXX` choose the compiler the build uses, and `CMAKE` the cmake.
* **libclang.** The frontend parses with PostgreSQL's own parser, whose Rust bindings are generated
  at build time.
* **PostgreSQL 17, at run time,** for `sqleq-fuzz`: on `PATH`, or in the directory `SQLEQ_PG_BIN`
  names (the one holding `postgres` and `initdb`). A build from a checkout fetches one; an installed
  one does not. On Debian and Ubuntu, the `postgresql-17` package from the
  [PostgreSQL apt repository](https://wiki.postgresql.org/wiki/Apt) puts it in
  `/usr/lib/postgresql/17/bin`.

`--features duckdb` adds `sqleq-fuzz`'s DuckDB engine, linked against the libduckdb that
`DUCKDB_LIB_DIR` names, which must also be on the system's library path at run time. Without
`DUCKDB_LIB_DIR` the build downloads a libduckdb into its own build directory, which
`cargo install` deletes, and the installed `sqleq-fuzz` does not start. `--features mysql` adds
its MySQL engine, which runs pairs as MySQL 8.4 reads them, on a server `SQLEQ_MYSQL_URL` names
([docs/fuzz.md](docs/fuzz.md#the-mysql-engine)). `--features sqlite` adds its SQLite engine, which
runs pairs as SQLite 3.55.0 reads them, on the SQLite it compiles in
([docs/fuzz.md](docs/fuzz.md#the-sqlite-engine)); that feature needs Rust 1.89. The Lean and
cvc5 axes build from a checkout only (see [Building](#building)), and the QED prover is a separate
project.

**As a library dependency**, `default-features = false` builds neither Z3 nor `sqleq-fuzz`'s
dependencies. With the `solver` feature, a crate that depends on `sqleq` compiles Z3 unoptimised in
its own dev profile, which is slow to run, unless it sets what this crate's `Cargo.toml` sets:

```toml
[profile.dev.package.z3-sys]
opt-level = 3
```

## Quick start

From a checkout, build `sqleq-check` and the two backends Cargo builds by itself:

```sh
cargo build --release   # sqleq-frontend and sqleq-check, the refuter sqleq-fuzz and the prover sqleq-solver
```

The first build of `sqleq-fuzz` downloads the PostgreSQL 17 it runs pairs on (~12 MB, for Linux and
macOS on x86_64 and arm64); the first build of `sqleq-solver`
compiles Z3 from source, which takes minutes and needs cmake 3.26 or newer and a C++20 compiler
whose standard library has `<format>` (GCC 13 or newer; see [Install](#install)). See
[Building](#building).

Two pairs ship in [`examples/`](examples/), in the [input format](#input-format) every pair uses: a
rewrite that unnests an `IN` subquery into a join, which is equivalent only because the schema
declares a key, and a rewrite that drops a predicate, which is not equivalent.

```sh
CHECK=./target/release/sqleq-check   # or CHECK=sqleq-check, installed
$CHECK --portfolio --axes fuzz,sqleq-solver --expect report-only -v examples/
```

```
  ✗ not-equivalent                   dropped_filter.sql    0.39s  by fuzz 0.39s  — users=[('0','2','2'); (NULL,'1','0'); ('1','2','0')]
  ✓ equivalent                       in_to_join.sql        1.92s  by sqleq-solver 0.01s
  …
  Portfolio  — fuzz, sqleq-solver on each case at once, 60s deadline
  ────────────────────────────────────────
  ✗ not-equivalent                     1
  ✓ equivalent                         1
```

The first case is actionable on its own: three rows of `users`, on which the two queries disagree.
The second is proved, on every instance the schema admits. (Output is cut here: a run starts by
naming the binary it found for each backend and the axes it asks, and `…` stands for the summary and
per-axis tables.)

**The default portfolio.** Drop `--axes`, and a portfolio asks the frontend, `sqleq-solver` and
`sqleq-fuzz`, and `sqleq-cvc5` beside them when that binary is found (it builds from a checkout
only, see [Building](#building); a run that finds none says so and goes on without it). `--lean`
adds the Lean axis.

```sh
$CHECK --portfolio --expect report-only -v examples/
```

**Adding the QED prover (optional).** It is not vendored here; see [Building](#building) for
getting it with Nix. Once it is on `PATH`, `--qed` adds it to a portfolio, or to a plain run as a
second opinion.

```sh
$CHECK --portfolio --qed --expect report-only -v examples/
```

```
  ✗ not-equivalent                   dropped_filter.sql    0.38s  by fuzz 0.38s  — users=[('0','2','2'); (NULL,'1','0'); ('1','2','0')]
  ✓ equivalent                       in_to_join.sql        1.96s  by sqleq-solver 0.02s, qed 0.11s
  …
  proved by     qed alone 0 · sqleq-solver alone 0 · both 1
```

**In CI.** Without `--portfolio`, `sqleq-check` asks the frontend and `sqleq-solver`, and by
default exits nonzero unless sqleq-solver proves every pair — so a directory of rewrites you expect
to be safe is a test, and it needs nothing beyond the two Cargo builds above:

```sh
$CHECK examples/
```

```
  asking sqleq-solver about 2 case(s), sequentially, 60000ms/row…
  ✗ no-proof             dropped_filter.sql
  …
  Prover  — sqleq-solver, over the lowered IR
  ────────────────────────────────────────
  proved                     1
  no-proof                   1
  ────────────────────────────────────────
  proved        1/2  (50.0%)
  …
```

The exit code is 1 here because `dropped_filter.sql` has no proof — correctly, since it is not
equivalent. `--qed` adds the QED prover's answers as a second opinion, set against sqleq-solver's,
that never changes the exit code; `--axes frontend,qed` makes the QED prover the run's prover
instead, as it was before sqleq-solver was the default. `--json out.json` writes every case's
answers as one machine-readable document.

## What a verdict means

These are the words `sqleq-check` reports: an answer per axis for each pair, and under
`--portfolio` one verdict per pair.

| you get | from | it means | it does not mean |
|---|---|---|---|
| `proved`, `provable` | any prover (`provable` is the QED prover's word) | equivalent on **every** instance the schema admits: the same rows, in the same order where a query ends in an `ORDER BY` | — (but see [Parameters](#parameters-n) and [what a proof assumes](docs/SOUNDNESS.md)) |
| `proved-literal`, `emit-reflexive`, `reflexive` | a prover, the frontend | the two sides are one query once normalized, so equivalent without a proof search | — |
| any of those five with `-unordered` (`proved-unordered`, `provable-unordered`, `reflexive-unordered`, …) | a prover, the frontend | the same **rows** on every instance, for a pair in which a query ends in an `ORDER BY` and sqleq does not show the two results come in the same order: the orderings differ, only one side has one, or they were not compared ([the rule](docs/SOUNDNESS.md#and-the-order-they-come-in)) | **not** equivalent as ordered results, and **not** a finding that the orders differ |
| `proved-gather` | Lean | equivalent under the gather rule for parameters, a different binding from the others' ([`docs/LEAN.md`](docs/LEAN.md)) | equivalent under index binding |
| `proved-gather`, `proved-literal-gather`, `emit-reflexive-gather` | `sqleq-solver`, cvc5, the frontend | a cross-check of that family: equivalent, on the databases on which both statements run, as the frontend lowers the pair under the gather rule ([`docs/check.md`](docs/check.md#a-pair-lowered-under-the-gather-rule)) | a verdict: it decides none, and is an alarm beside a `counterexample-gather` |
| `counterexample` | `sqleq-fuzz` | not equivalent, and here is the instance that shows it | — |
| `counterexample-gather` | `sqleq-fuzz` | not equivalent under the gather rule, the binding Lean proves under, and here is the instance | not equivalent under index binding |
| `counterexample-order` | `sqleq-fuzz` | not equivalent as ordered results: here is an instance on which the two queries return the same rows, and one of them in an order the other's `ORDER BY` rules out ([how it is found](docs/fuzz.md#the-order-of-the-rows)) | a difference in the rows |
| `no-counterexample`, `no-counterexample-gather` | `sqleq-fuzz` | no divergence on the instances it tried | **not** a proof |
| `no-counterexample-unordered` | `sqleq-fuzz` | no divergence on the instances it tried, in the rows or in the order of the columns the queries sort by, for a pair whose results are not shown to come in the same order | **not** a proof |
| `no-proof`, `unprovable` | any prover (`unprovable` is the QED prover's word) | this prover did not get there | **not** "not equivalent" |
| `timeout` | any axis | it ran out of time | **not** a claim about the pair |
| `refused`, `no-plan`, `unsupported` | the frontend, a prover | it declined to lower the pair rather than guess | **not** a claim about the pair |

Under `--portfolio` each pair gets one verdict: `alarm` (a proof *and* a counterexample under the
same parameter binding — one backend is wrong), `not-equivalent` (a counterexample, in the rows
or in their order), `equivalent`,
`equivalent-unordered` (proved the same rows, their order not shown the same),
`not-equivalent-gather`, `equivalent-gather`, `equivalent-gather-generated` or
`equivalent-gather-computed` (the claims under the gather rule), `timeout` (nothing decisive, and a backend was cut off) or `undecided`.

Two consequences worth internalizing before you read any output:

* **Undecided is a common and correct outcome.** Query equivalence is undecidable in general, so no
  tool decides every pair. On realistic workloads many pairs come back undecided.
* **"No proof" is not "not equivalent."** `dropped_filter.sql` happens to be both, and that is known
  only because `sqleq-fuzz` independently refuted it. A prover's silence is a statement about its
  reach, not about your queries.

Exit codes: `0` the `--expect` policy is satisfied, `1` it is not (and any `alarm`, whatever the
policy), `2` a usage or setup error such as a missing backend, `130`/`143` interrupted. An
`-unordered` answer does not satisfy the default `--expect equivalent`; `--order ignore` compares
the rows alone, as every release before this rule did.

## What it supports

Everything below is exercised by the test suite (`cargo test`; mostly `tests/lower.rs`, with the
statement reductions in `src/dml.rs`).

| area | supported |
|---|---|
| **`FROM`** | base tables, inner / left / right / full outer / cross joins, parenthesized joins, `JOIN ... USING`, derived tables, `VALUES`, `FROM`-less `SELECT` |
| **projection** | arbitrary expressions, `*` and `t.*`, `DISTINCT`, `DISTINCT ON` |
| **grouping** | `GROUP BY` (including `(a, b)` row constructors), aggregates, aggregate `FILTER (WHERE …)`, `HAVING`, and Postgres **functional dependence** — a non-grouped column, or a whole expression, accepted because a declared key it reads is grouped on |
| **ordering** | `ORDER BY` with `LIMIT`, `OFFSET` and `FETCH FIRST`, as a slice of the sorted input ([`docs/SOUNDNESS.md`](docs/SOUNDNESS.md) states the assumption this rests on); past a `GROUP BY`, a `DISTINCT` or a set operation, only when every `ORDER BY` key is an output column |
| **subqueries** | non-correlated, correlated, and scalar |
| **set operations** | `UNION`, `UNION ALL`, `INTERSECT`, `EXCEPT`; `INTERSECT ALL` and `EXCEPT ALL`, which keep multiplicities, lower to nodes of their own that the set provers refuse ([`docs/SOUNDNESS.md`](docs/SOUNDNESS.md)) |
| **expressions** | `CASE`, `IN`-lists, row-`IN`, row-constructor comparison, `LIKE`/`ILIKE`/`SIMILAR TO` (as uninterpreted predicates), `BETWEEN`, `CAST`, `IS [NOT] DISTINCT FROM`, the `IS TRUE/FALSE/UNKNOWN` family, comparison type coercion |
| **schema** | keys and per-column nullability read from the DDL: `PRIMARY KEY`, `UNIQUE` (unless `DEFERRABLE`), `NOT NULL` |
| **statements** | a pair of `SELECT`s; also a pair of `DELETE`s, of `UPDATE`s, or of `INSERT`s into one table, each reduced to the query computing its effect; two `INSERT`s with one `ON CONFLICT` clause, or that leave a sequence's column out, by their rows in order, from a `VALUES` list |

What it does **not** support, it refuses by name — window functions, `LATERAL` (but for a subquery that only filters one table), set-returning functions in scalar position, `FETCH … WITH TIES`, `DISTINCT ON` over an
aggregate query, and others — rather than lowering something it cannot lower faithfully. That trade
is the whole soundness argument, and [`docs/SOUNDNESS.md`](docs/SOUNDNESS.md) makes it.

All of that is PostgreSQL. A pair can also be **written in MySQL** (a `-- dialect: mysql` line
at the top of its file, or `--dialect mysql` for a file that has none), and is then read as
MySQL 8.4 reads it. That
reader is new and deliberately narrow: it lowers what the two dialects mean alike, states the few
differences a plan can state (a `NULL` sorts first, a string in double quotes, a column named in
any case), and refuses the rest by name, `/` and `||` and a string compared with a number among
them, where MySQL computes something else than PostgreSQL does under the same spelling.
[`docs/SOUNDNESS.md`](docs/SOUNDNESS.md#a-pair-written-in-mysql) has the list, and `sqleq-fuzz`
judges such a pair on a MySQL server, never on Postgres.

Or **in SQLite** (`-- dialect: sqlite`, `--dialect sqlite`), read as SQLite 3.55.0 reads it with
foreign keys enforced. SQLite stores a value of any class in any column, so a proof there is about
**typed rows**: databases whose values are of the kind their column declares, or NULL. That reader
is newer and narrower still. It lowers joins, subqueries, set operations, grouping (with a column
outside the `GROUP BY` where the keys make it one value in each group), a `LIMIT`
whose `ORDER BY` leaves no tie, comparisons between two values of one kind and, where a column's
affinity settles what SQLite makes of them, of two (`name = 1`, `pay = '7'`, `joined >=
'2020-01-01'`), and arithmetic, `AVG`, casts between numbers and the functions of strings and of
dates under names of SQLite's own (its `/` is NULL of a zero divisor, its `+` a float past 64
bits, its `LIKE` ignores the case of ASCII letters, its `STRFTIME` returns a string), states what
a plan can state (a `NULL` sorts first, names in any case and any quotes, a primary key that holds
NULL, a condition as the integer 1 or 0), and refuses the rest by name: a number where a string is
read, a `CAST` to a string, a sum of floats, the clock (`'now'`, `CURRENT_DATE`), a `LIMIT` a tie
can change and a comparison of two kinds that the rows decide (`pay = name`).
[`docs/SOUNDNESS.md`](docs/SOUNDNESS.md#a-pair-written-in-sqlite) has the list, and `sqleq-fuzz`
judges such a pair on the SQLite it compiles in.

## Parameters (`$N`)

A pair with `$1, $2, …` in it lowers each `$N` to one shared symbol: the same value everywhere it
appears, and the same on both sides. So a proof about a parameterized pair is a proof under **index
binding** — `$1` on the left is `$1` on the right *because they share a number*.

That is what you meant only if both queries were numbered from the same call site. A rewrite that
drops or reorders a placeholder renumbers the rest, and the frontend cannot see your call site to
know. It detects and reports what it can (`parameter-misaligned`) and assumes the rest;
[`docs/SOUNDNESS.md`](docs/SOUNDNESS.md) is precise about what that does and does not license.

## Usage

```sh
CHECK=./target/release/sqleq-check

# One pair, or a directory of them (recursed): the frontend and sqleq-solver, and a CI exit code.
$CHECK pair.sql
$CHECK rewrites/

# Also the QED prover, as a second opinion beside sqleq-solver; the exit code stays sqleq-solver's.
$CHECK --qed rewrites/

# Name the axes to ask: frontend, fuzz, qed, sqleq-solver, cvc5, cvc5-bounded, lean.
$CHECK --axes frontend,sqleq-solver,qed --expect report-only rewrites/

# The frontend, sqleq-solver and sqleq-fuzz at once on each pair, and sqleq-cvc5 when it is
# found: one combined verdict per pair, under a shared 60-second deadline (--qed and --lean add
# their axes).
$CHECK --portfolio -t 60 rewrites/

# A corpus CSV (rows of query A, query B, DDL) instead of files, each row against its own DDL,
# writing each case to a JSONL file as soon as it is answered (--resume continues a stopped run).
$CHECK --portfolio --expect report-only --corpus corpus.csv --catalog inferred-seeded \
    --jsonl results.jsonl
```

`--catalog inferred-seeded` reads tables and columns from the DDL but *infers* parameter types,
which is what lets a bare `$N` lower against a declared schema; the default, `declared`, refuses
one.
`sqleq-check` has its own manual: [`docs/check.md`](docs/check.md).

Each backend is also a binary of its own, documented with its module. `sqleq-check` takes each from
its flag, `--bin-dir`, its environment variable, `PATH` or this repository's `target/`, in that
order (the manual has the details). The frontend alone lowers a pair to the provers' Input JSON
(`sqleq-frontend pair.sql out.json`), and is a library too:

```rust
let input_json = sqleq::lower_sql(sql_text)?; // serde_json::Value, the provers' Input
```

## Input format

A single file containing, in order:

1. zero or more `CREATE TABLE` statements (the schema; `UNIQUE`/`PRIMARY KEY` become prover keys,
   unless `DEFERRABLE`),
2. zero or more `declare {scalar,aggregate} function NAME(args) returns TYPE;` lines (a small DSL
   for typing opaque/parameterized functions; stripped before SQL parsing),
3. exactly **two** statements — the pair to compare. Normally two `SELECT`s; a pair of `DELETE`s,
   of `UPDATE`s or of `INSERT`s is also accepted.

`-- key: value` comment lines at the top of a file are optional; the pinned pairs in
[`tests/pairs/`](tests/pairs/README.md) and in `examples/` use them to record what each axis
answers, and `-- dialect: mysql` or `-- dialect: sqlite` there says the pair is written in MySQL
or in SQLite. Every tool that is handed the file reads that line: `sqleq-check`, and
`sqleq-frontend`, `sqleq-fuzz file` and `sqleq-lean` run by hand. An option that names another
dialect than the line (`--dialect`, `--engine`) is an error, not a second opinion.

`-- catalog: inferred` or `-- catalog: inferred-seeded` there says what the pair is lowered
against, which a pair with a `$N` needs: the declared catalog, the default, refuses a bare
placeholder. `sqleq-check` and `sqleq-frontend` both read that line, so a file that carries it
needs no `--catalog`, `--infer` or `--infer-seeded`; `sqleq-frontend` refuses a flag for another
catalog than the line names.

## Building

Recent stable Rust (edition 2021; MSRV 1.88, set by the locked dependency tree). sqleq is one
crate, with a binary for each axis and a cargo feature for each axis whose build is heavy. A bare
`cargo build --release` builds the frontend and `sqleq-check` with the default features, `fuzz`
and `solver`; `--no-default-features` builds the frontend and `sqleq-check` alone. `sqleq-check`
needs no feature: it runs each backend as a subprocess.

* **`sqleq-fuzz`** — the `fuzz` feature, on by default. Its first build downloads a prebuilt
  PostgreSQL 17 (~12 MB, digest-pinned) for Linux and macOS on x86_64 and arm64, which it runs pairs
  on. Its other engine, DuckDB (`--engine duckdb`), is the `duckdb` feature, off by default: that
  build downloads DuckDB's release library (~30 MB), or links the libduckdb `DUCKDB_LIB_DIR` names,
  which the build script checks before it considers downloading anything. A third, MySQL
  (`--engine mysql`), is the `mysql` feature, off by default too: it compiles a MySQL client,
  downloads nothing, and runs on a MySQL 8.4 server that is already up. A fourth, SQLite
  (`--engine sqlite`), is the `sqlite` feature, off by default as well: it compiles SQLite 3.55.0
  into the binary, downloads nothing, needs no server, and needs Rust 1.89, which is above the
  MSRV. To run
  pairs on a PostgreSQL 17 of your own, set `SQLEQ_PG_BIN` to its `bin` directory, and
  `SQLEQ_PG_DOWNLOAD=0` to skip the download. On Linux the fetched PostgreSQL uses the system's
  OpenSSL 3, libxml2, Kerberos, zstd and lz4 libraries; where one is missing it cannot start, and
  `sqleq-fuzz` uses the `postgres` on `PATH` instead. Its libxml2 is `libxml2.so.2`, which Ubuntu
  26.04 does not ship; there, point `SQLEQ_PG_BIN` at a PostgreSQL 17 of the system's own.
* **`sqleq-solver`**, the default prover — the `solver` feature, on by default. Its first build
  compiles Z3 from source, which takes minutes and needs cmake 3.26 or newer and a C++20 compiler
  whose standard library has `<format>`, such as GCC 13 or newer ([Install](#install)). Z3 is
  linked in statically, so the binary needs nothing at run time.
* **`sqleq-lean`** — `cargo build --release --features lean`. At run time it needs `lake` (from a Lean
  toolchain, e.g. via [elan](https://github.com/leanprover/elan)) on `PATH` or in `$LAKE`, and
  builds the [`lean/`](lean/) package on first use; that package pins its own Lean version and
  needs no Mathlib.
* **`sqleq-cvc5`** — `sh tools/build_cvc5.sh`, once. It needs the bag reasoning of a cvc5 branch
  that no release has yet ([`bags-algebra`](https://github.com/mudathirmahgoub/cvc5/pull/27)), so
  the script fetches that branch, merged with cvc5's main, at a pinned commit, builds and installs it under `target/cvc5/`
  (5 to 15 minutes the first time, by the cores; git, cmake, a C++17 compiler and Python 3), and then runs
  `cargo build --release --features cvc5`. After that, `cargo build --features cvc5` and
  `cargo test --features cvc5` work like the other features: `.cargo/config.toml` points
  `CVC5_LIB_DIR` at the install. The bindings need `libclang`. It reads the IR through `sqleq::ir`,
  not through the solver, so `--no-default-features --features cvc5` compiles no Z3. See
  [`docs/CVC5.md`](docs/CVC5.md).

The QED prover, which `--qed` asks, is external (the upstream
[`qed-solver`](https://github.com/qed-solver/prover) project) and is not vendored here. It needs the native `z3` and `cvc5` solvers, and its Nix flake
bundles them, so Nix is the most reliable way to get a working prover without installing solvers
yourself:

```sh
nix --extra-experimental-features nix-command --extra-experimental-features flakes \
    shell github:qed-solver/prover
```

The `--extra-experimental-features` flags enable `nix-command`/`flakes` where they aren't on by
default. `sqleq-check` takes the prover from `--prover`, `$QED_PROVER` or `PATH`, in that order,
and failing those the newest Nix-built `qed-prover` it can find.

## Documentation

| doc | what |
|---|---|
| [`docs/`](docs/README.md) | the index — start here if you don't know which of the below you want |
| [`docs/check.md`](docs/check.md) | the `sqleq-check` manual: every flag, the portfolio, corpus runs, the output |
| [`docs/SOUNDNESS.md`](docs/SOUNDNESS.md) | what a verdict rests on: what is refused, and what is assumed |
| [`docs/VALIDATION.md`](docs/VALIDATION.md) | how the tool is validated, and the defects that validation has caught |
| [`docs/DESIGN.md`](docs/DESIGN.md) | why the frontend is built this way |
| [`docs/SQLSOLVER.md`](docs/SQLSOLVER.md) | `sqleq-solver`, the default prover, on the IR the QED prover reads too, and where it differs from the Java SQLSolver it rewrites |
| [`docs/CVC5.md`](docs/CVC5.md) | `sqleq-cvc5`: the same IR as an SMT problem over cvc5's bags or sets of tuples, its proofs, what they rest on, and its models |
| [`docs/LEAN.md`](docs/LEAN.md) | the Lean axis: which `INSERT` pairs it proves, and under what rule |
| [`docs/INTERNALS.md`](docs/INTERNALS.md) | module map, for reading or changing the code |
| [`tests/pairs/README.md`](tests/pairs/README.md) | the pinned pairs: known truths, every axis's answer, and how to add one |
| [`tests/pairs-mysql/README.md`](tests/pairs-mysql/README.md) | the pinned pairs written in MySQL, with truths about MySQL 8.4 |
| [`tests/pairs-sqlite/README.md`](tests/pairs-sqlite/README.md) | the pinned pairs written in SQLite, with truths about SQLite 3.55.0 over typed rows |
| [`docs/fuzz.md`](docs/fuzz.md) | the disproving axis, and its own soundness rules |
| [`tools/README.md`](tools/README.md) | the scripts that are not part of the crate |
| [`CHANGELOG.md`](CHANGELOG.md) | what each release changed |

## Contributing

[`CONTRIBUTING.md`](CONTRIBUTING.md) — how to build and test, the lint policy, and the two rules a
change must not break: *refuse rather than emit best-effort IR*, and *anything that grows the
provable set is cross-checked against the refuting axis, where the run is its own control*.
[`SECURITY.md`](SECURITY.md) is how to report a vulnerability.

## License

Apache-2.0 — see [`LICENSE`](LICENSE) and [`NOTICE`](NOTICE). The `qed-prover` binary and SQLSolver
are separate upstream projects, not vendored here, each under its own licence. Third-party
components and their licences are listed in [`LICENSE-3rdparty.csv`](LICENSE-3rdparty.csv).
