# sqleq-check

The command-line entry point: `.sql` pairs (or a corpus CSV) in, verdicts and a CI exit code out.

```
pair.sql ─┬─▶ sqleq-frontend ──▶ Input JSON ─┬─▶ sqleq-solver ─┐
          │                                  └─▶ qed-prover ───┤
          ├─▶ sqleq-fuzz ──────────────────────────────────────┼─▶ report + exit code
          └─▶ sqleq-lean ──────────────────────────────────────┘
```

Point it at `.sql` files or directories; it lowers each, asks
[sqleq-solver](#the-prover-sqleq-solver) whether the two statements inside are equivalent,
classifies the outcome, and prints a summary with timings — plus machine-readable JSON/CSV and
CI-friendly exit codes. It also consumes **pre-parsed `.json`** plans directly (e.g. the QED
prover's bundled `tests/calcite/` corpus), skipping the lowering stage. More axes can be asked about
the same pairs: the [QED prover](#second-opinion-the-qed-prover),
[sqleq-fuzz](fuzz.md) and the [Lean axis](LEAN.md) — one after another, or
[all at once on each pair](#portfolio-every-backend-at-once), for one combined verdict.

Every backend runs as a subprocess, in a process group of its own, so `sqleq-check` needs none of
their features: it builds with `--no-default-features`, and a timeout or a Ctrl-C kills a
backend together with whatever it started (the QED prover's z3 and cvc5, Lean under `lake`). It uses
only the frontend's library, to read a corpus CSV exactly as the frontend reads it.

## Requirements

- `sqleq-check` and `sqleq-frontend` — `cargo build --release` in this repo builds both, as
  `target/release/sqleq-check` and `target/release/sqleq-frontend`.
- `sqleq-solver` — the prover, asked by default. `cargo build --release` builds it too, as the
  default `solver` feature; its first build compiles Z3 from source.
- For the axes that ask them, and only then: `qed-prover`, the external QED prover binary, for
  `--qed`; `sqleq-fuzz`, which `cargo build --release` builds (the
  default `fuzz` feature); `sqleq-lean` and `sqleq-cvc5`, built with `--features lean` and
  `--features cvc5` (`sqleq-cvc5` needs a cvc5 library first, which `sh tools/build_cvc5.sh`
  builds: see [`docs/CVC5.md`](CVC5.md)). A portfolio
  asks cvc5 when `sqleq-cvc5` is found, and runs without it when it is not.

Each binary is looked up in this order, and the first that is found wins:

| binary | flag | then | variable | then |
|---|---|---|---|---|
| `sqleq-frontend` | `--frontend` | `--bin-dir` | `$SQLEQ_FRONTEND` | `PATH`, then this repo's `target/release` or `target/debug` build, whichever is newer |
| `sqleq-solver` | `--sqleq-solver-bin` | `--bin-dir` | `$SQLEQ_SOLVER_BIN` | `PATH`, then the newer of this repo's two builds |
| `qed-prover` | `--prover` | — | `$QED_PROVER` | `PATH`, then the newest wrapped prover under `/nix/store` (that wrapper carries z3 + cvc5 on its own `PATH`, so it works outside the Nix dev shell) |
| `sqleq-fuzz` | `--fuzz-bin` | `--bin-dir` | `$SQLEQ_FUZZ` | `PATH`, then the newer of this repo's two builds |
| `sqleq-lean` | `--lean-bin` | `--bin-dir` | `$SQLEQ_LEAN` | this repo's `target/release`, then `target/debug` |
| `sqleq-cvc5` | `--cvc5-bin` | `--bin-dir` | `$SQLEQ_CVC5_BIN` | `PATH`, then the newer of this repo's two builds |

A flag, a variable or a `--bin-dir` that names a missing or non-executable file is an error, never a
fallback to another binary — except for `sqleq-lean`, where a `--lean-bin` or `$SQLEQ_LEAN` that
names no executable falls through to the next candidate (`$SQLEQ_LEAN`, then the two builds; a
`--lean-bin` skips `--bin-dir` either way). `--bin-dir` covers every binary but the QED prover, and is
passed over for the one binary a flag names.

## Input format

Each `.sql` file holds, in order: optional `CREATE TABLE` statements, optional
`declare {scalar,aggregate} function` lines, and **exactly two** statements — the pair. Normally
those are two `SELECT`s; a pair of `DELETE`s, of `UPDATE`s or of `INSERT`s is reduced by the
frontend to the queries computing their effect, and the Lean axis reads `INSERT … VALUES` against
`INSERT … SELECT * FROM unnest(…)` pairs itself. See [`examples/`](../examples/) for runnable
pairs. A corpus needs no `.sql` files at all: see [Corpus runs](#corpus-runs).

An already-lowered `.json` plan is also a first-class case: the harness skips the lowering stage and
hands it straight to sqleq-solver, and to the QED prover when that is asked. That is how an archived
`Input` is re-checked. The axes that read SQL themselves, fuzz and Lean, pass a plan over.

### A pair written in MySQL

A case is PostgreSQL unless it says otherwise. A `.sql` case whose leading comment has
`-- dialect: mysql`, or any `.sql` case of a run given `--dialect mysql` that has no such line, is
read as **MySQL 8.4** reads it, under its default `sql_mode` and the collation `utf8mb4_0900_bin`
([SOUNDNESS.md](SOUNDNESS.md#a-pair-written-in-mysql) says what of MySQL the frontend reads, and
that it refuses the rest). The case's dialect then decides, for every axis, who is asked:

| axis | a MySQL case |
|---|---|
| frontend | run with `--dialect mysql`; the plan it writes says `"dialect": "mysql"`, and a plan that names another dialect than its case is an `error`, not handed on |
| `sqleq-solver`, `cvc5` | read the plan and repeat its dialect in their answer; a proof whose answer names another dialect than the case is an `error` |
| `qed` | reads the plan as it is written, where a PostgreSQL plan's `numeric` arithmetic is [rewritten for it](#second-opinion-the-qed-prover): a `DECIMAL` has no `NaN`. It does not know the field, and does not need to: nothing in a MySQL plan carries a name whose PostgreSQL meaning differs |
| `fuzz` | run with `--engine mysql`, on the server `SQLEQ_MYSQL_URL` names ([fuzz.md](fuzz.md#the-mysql-engine)). The engine is named from the case's dialect and nothing else, and the answer counts only when its `engine:` line names that engine, so a MySQL pair is never judged by Postgres or DuckDB, nor the reverse; a `sqleq-fuzz` built without the `mysql` feature answers `error`, and so does one that names another engine, or none, for a MySQL pair |
| `lean` | not asked: it reads the pair's text as PostgreSQL, and answers `unsupported` |

The header is `-- dialect: <name>`, spelled so, once, in the comment block the file opens with. A
line that names a dialect in a comment and is not that header (`-- Dialect: mysql`,
`--dialect: mysql`, `-- dialect:mysql`, `/* dialect: mysql */`, a second header, one below the
first statement) is a setup error, exit 2, in every mode: read as a comment it would leave the pair
to be lowered and judged as PostgreSQL.

The tools `sqleq-check` runs read the same header, with the same reader, when they are run by
hand on a pair file, so a file is one dialect to all of them:

| tool | a file with a `-- dialect:` header |
|---|---|
| `sqleq-frontend` | lowered in the header's dialect, with no `--dialect`. `--dialect` is for a file that has no header; one that names another dialect than the header is a usage error, exit 2, that names both |
| `sqleq-fuzz file` | run on the engine of the header's dialect, whatever `$SQLEQ_FUZZ_ENGINE` is. `--engine` against the header is a usage error, exit 2; `--engine duckdb` goes with a PostgreSQL header ([fuzz.md](fuzz.md#engines)) |
| `sqleq-lean` | a file headed `mysql` or `sqlite` is `unsupported`, in the words of the Lean axis, and is not parsed |

A header that names one of the dialects below, which no tool has a reading of, is an error to
`sqleq-frontend` and to `sqleq-fuzz file` unless `--dialect` or `--engine` says what to read the
pair as, and is `unsupported` to `sqleq-lean` unless it is given `--other-dialects-as postgres`.
Under `--other-dialects-as`, `sqleq-check` passes each of the three what it needs.

A benchmark suite can hold pairs in dialects `sqleq-check` has no reading of. A case whose header
says `-- dialect:` `spark`, `calcite`, `cockroach`, `tsql` or `standard` is **passed over**: it is
not run, it has no record in the output, and one `note:` line on stderr counts such cases by
dialect. `--other-dialects-as postgres` (or `mysql`, or `sqlite`) reads them as that dialect
instead; the answers are then about the text as that dialect reads it, which is a choice of the
run and not a fact about the pair. Any other name is a setup error, as is such a case under
`--expect pinned`.

A `.json` plan is read in the dialect it names. A corpus row has no MySQL or SQLite form, so
`--corpus` refuses `--dialect mysql` and `--dialect sqlite`. A case's record in `--json` and
`--jsonl` says `"dialect": "mysql"` or `"dialect": "sqlite"`, and says nothing for PostgreSQL.

### A pair written in SQLite

A `.sql` case whose leading comment has `-- dialect: sqlite`, or any `.sql` case of a run given
`--dialect sqlite` that has no such line, is read as **SQLite 3.55.0** reads it, with foreign keys
enforced, over rows of the kinds their columns declare
([SOUNDNESS.md](SOUNDNESS.md#a-pair-written-in-sqlite) says what those rows are, what of SQLite
the frontend reads, and that it refuses the rest). The axes are asked as for a MySQL case:

| axis | a SQLite case |
|---|---|
| frontend | run with `--dialect sqlite`; the plan it writes says `"dialect": "sqlite"` |
| `sqleq-solver`, `cvc5` | read the plan and repeat its dialect in their answer; a proof whose answer names another dialect than the case is an `error` |
| `qed` | reads the plan as it is written, and does not know the field: nothing in a SQLite plan carries a name whose PostgreSQL meaning differs over typed rows |
| `fuzz` | run with `--engine sqlite`, on the SQLite compiled into a `sqleq-fuzz` built with the `sqlite` feature ([fuzz.md](fuzz.md#the-sqlite-engine)); no server is needed. A `sqleq-fuzz` built without the feature answers `error`, and so does an answer that names another engine |
| `lean` | not asked: it answers `unsupported` |

## Usage

```sh
# Validate a directory of known-equivalent rewrite pairs (CI):
sqleq-check rewrites/         # exit 1 unless sqleq-solver proves every pair

# The same, with the QED prover as a second opinion (the exit code is still sqleq-solver's):
sqleq-check --qed rewrites/

# Report over a corpus, 8 workers, machine-readable output:
sqleq-check --expect report-only -j 8 --json out.json corpus/

# Verbose per-case output, 30s/case, and the QED prover too, each of its SMT requests cut to 5s:
sqleq-check -v -t 30 --qed --smt-timeout 5000 rewrites/

# Keep intermediates (.json/.result) for debugging, in one directory per case:
sqleq-check --keep ./work rewrites/
```

`sqleq-check` here is `target/release/sqleq-check`, or `cargo run --release --bin sqleq-check --`.
`--help` lists every flag; a long flag may be shortened to any unambiguous prefix (`--no-ret`).

| Flag | Meaning |
|------|---------|
| `-j, --jobs N` | Parallel cases (default `min(8, ncpu)`). With the QED prover asked, each case runs z3+cvc5, so don't oversubscribe heavily. |
| `-t, --timeout S` | Per-case wall-clock budget in seconds (default 60): a positive number, or `inf` for no deadline. On timeout the whole process group is killed. Under `--portfolio`, the one deadline every backend on the case shares. NaN, zero or a negative number is a usage error. |
| `--portfolio` | Run every asked backend on each case at once, within `-t`, and report one combined verdict per case — see [Portfolio](#portfolio-every-backend-at-once). |
| `--smt-timeout MS` | The QED prover's cap per SMT request, set as `QED_SMT_TIMEOUT` (its default is 10000 ms). |
| `--expect equivalent` | (default) Exit non-zero unless the run's prover proved **every** case: sqleq-solver (`proved` or `proved-literal`), or the QED prover (`provable`) when the axes leave sqleq-solver out. A run must ask one of the two; a second opinion never decides it. Under `--portfolio`, unless every case's verdict is `equivalent`. A proof of the rows alone (`proved-unordered`, `equivalent-unordered`, …) does not pass: see [The order of the rows](#the-order-of-the-rows). Neither does a proof of a plan lowered under the gather rule (`proved-gather`): see [A pair lowered under the gather rule](#a-pair-lowered-under-the-gather-rule). |
| `--order compare` | (default) A pair in which a query ends in an `ORDER BY` is answered about the two results as lists: where their order is not shown the same, every word that claims equivalence ends in `-unordered`. See [The order of the rows](#the-order-of-the-rows). |
| `--order ignore` | Compare the rows alone, as before the rule: no word ends in `-unordered`, and the finding is not read. Not with `--expect pinned` (exit 2). |
| `--expect report-only` | Exit 0 whatever the cases say; just report. An [alarm](#alarms) still exits 1. |
| `--expect pinned` | Each case's header pins every axis's answer; exit non-zero on any movement. See [Pinned pairs](#pinned-pairs). |
| `--axes LIST` | Which axes to run, comma-separated: `frontend`, `fuzz`, `qed`, `sqleq-solver`, `cvc5`, `cvc5-bounded`, `lean` (default `frontend,sqleq-solver`). A prover axis brings in `frontend`. `sqlsolver-rust`, sqleq-solver's axis before it was renamed, is still read as `sqleq-solver`. |
| `--bless` | With `--expect pinned`: rewrite each case's `expect` lines for the axes that ran. Never pins an answer that contradicts the case's truth, nor a timeout. |
| `--frontend PATH` | The `sqleq-frontend` binary ([lookup order](#requirements)). |
| `--prover PATH` | The `qed-prover` binary ([lookup order](#requirements)). |
| `--fuzz-bin PATH` | The `sqleq-fuzz` binary ([lookup order](#requirements)). |
| `--fuzz-seed N` | The seed `sqleq-fuzz` draws its instances from (default 0). Another seed tries other instances, so it can refute a pair seed 0 finds no counterexample for. Refused with `--expect pinned`: the pins are answers at seed 0. |
| `--bin-dir DIR` | Take sqleq-frontend, sqleq-fuzz, sqleq-solver, sqleq-cvc5 and sqleq-lean out of DIR, unless a flag names one. |
| `--json FILE` / `--csv FILE` | Write structured results (full prover `Stats` per case in JSON). |
| `--keep DIR` | Keep intermediates instead of using temp dirs: each case's in `DIR/<name>`, with every `/` in the name as `__`. That directory is emptied when the case starts, so a re-run never reads the answers a previous run left there. |
| `--no-retry` | Don't re-run transient failures at the end. |
| `--retry-timeout S` / `--retry-smt-timeout MS` / `--retry-jobs N` | The retry pass's own budget and parallelism, a second, longer tier (defaults: `--timeout`, `--smt-timeout`, and 1 — serially). `--retry-timeout` takes what `-t` takes. |
| `--sqleq-solver` | Ask `sqleq-solver`, a Rust rewrite of SQLSolver's proof engine — see [The prover](#the-prover-sqleq-solver). It is asked by default, so the flag only adds it to an `--axes` list. |
| `--qed` | Also ask the QED prover, as a second opinion set against sqleq-solver's proofs — see [Second opinion](#second-opinion-the-qed-prover). The same as adding `qed` to `--axes`. It is asked only on request, a portfolio included. While sqleq-solver is asked, it never changes the exit code outside `--portfolio` and `--expect pinned`, unless its proof is half of an [alarm](#alarms). |
| `--sqleq-solver-bin PATH` | The `sqleq-solver` binary ([lookup order](#requirements)). |
| `--sqleq-solver-timeout MS` | Per-row cap for sqleq-solver (default: `-t` in ms). Its own, because the provers are not comparably fast. Under `--portfolio` it is also capped by what is left of the case's deadline. |
| `--sqleq-solver-jobs N` | sqleq-solver drivers side by side (default 1, the reproducible choice). Not used under `--portfolio`, which runs it per case. |
| `--sqleq-solver-mem-gib G` / `--qed-mem-gib G` | Cap each sqleq-solver driver's or the QED prover's (z3 and cvc5 included) address space, as `ulimit -v` does. |
| `--cvc5` | Also ask `sqleq-cvc5`, the lowered plan encoded over cvc5's bags or sets of tuples — see [The cvc5 axis](#the-cvc5-axis). Its `proved` is a proof under that encoding: under `--portfolio` it decides the verdict as sqleq-solver's does, and against a sqleq-fuzz counterexample it is half of an [alarm](#alarms). Its `model` is a refutation of the plan, half of an alarm against a proof over the same plan, and decides nothing alone. Outside `--portfolio` it is a second opinion, so it never changes the exit code but by an alarm or a pin. The same as adding `cvc5` to `--axes`; a portfolio asks it without the flag when the binary is found. |
| `--cvc5-bounded` | Also ask `sqleq-cvc5 --bound`: every table the queries read a bag of 0 to `--cvc5-bound` symbolic rows, the smaller databases first, for a small database on which the two plans differ — see [The cvc5 axis](#the-cvc5-axis). The same as adding `cvc5-bounded` to `--axes`. |
| `--cvc5-bound N` | The most rows a table the queries read holds under `--cvc5-bounded` (default 3). Under `--expect pinned` a pair with a `-- cvc5-bound: N` line is asked at that bound instead, the one its pin was blessed at; `--bless` writes the line. |
| `--cvc5-bin PATH` | The `sqleq-cvc5` binary ([lookup order](#requirements)). |
| `--cvc5-semantics bags\|sets` | The semantics it encodes under (default `bags`, SQL's own; `sets` collapses duplicates and is far easier for the solver). |
| `--cvc5-opt NAME=VALUE` | A further cvc5 option, repeatable: `bags-deq-decompose=false`, say. |
| `--cvc5-timeout MS` | The time limit of each case's check (default: `-t` in ms). The driver ends a case with no answer a moment after it, whether or not cvc5 stops; the process is killed at the case's deadline regardless. |
| `--cvc5-mem-gib G` | Cap each `sqleq-cvc5` process's address space, as `ulimit -v` does. Its workers reserve a 512 MiB stack each, which the cap counts, so give it a few GiB at least; a case it kills is an `error`. |
| `--lean` | Also run the Lean axis, `sqleq-lean`, over the `.sql` cases and corpus rows: `INSERT … VALUES` vs `INSERT … SELECT * FROM unnest(…)` pairs, proved under the gather rule (or, with generated cells such as `DEFAULT` or cells that compute a value, its weaker generated form). It reads the pair itself, so it answers pairs the frontend refuses. The same as adding `lean` to `--axes`; outside `--expect pinned` it never changes the exit code. See [`docs/LEAN.md`](LEAN.md). |
| `--lean-bin PATH` | The `sqleq-lean` binary ([lookup order](#requirements)). It needs `lake` on `PATH`. |
| `--lean-replay-plan FILE` | Have sqleq-lean also write what `tools/lean_replay.py` needs. Not under `--portfolio`, which runs Lean per case. |
| `-v, --verbose` / `-q, --quiet` | Verbose (every case) / quiet (summary only). Default shows the cases the run's prover did not prove, and the summary. |
| `--no-color` | No ANSI colour (none is used when stdout is not a terminal either). |
| `--corpus FILE` | Run the rows of a corpus CSV instead of PATHs — see [Corpus runs](#corpus-runs). |
| `--only FILE` | Run only the cases named in FILE, one per line. |
| `--catalog C` | `declared` (default), `inferred` or `inferred-seeded`: the catalog every case is lowered against unless its own `-- catalog:` header names one. `sqleq-frontend` run by hand reads that header too ([Pinned pairs](#pinned-pairs)). |
| `--dialect D` | `postgres` (default), `mysql` or `sqlite`: the SQL every `.sql` case is written in unless its own `-- dialect:` header names one — see [A pair written in MySQL](#a-pair-written-in-mysql) and [in SQLite](#a-pair-written-in-sqlite). Refused with `--expect pinned`, where a pin names its dialect in the file, and (`mysql`, `sqlite`) with `--corpus`. |
| `--other-dialects-as D` | Read a case whose `-- dialect:` header names `spark`, `calcite`, `cockroach`, `tsql` or `standard` as `postgres`, `mysql` or `sqlite`. Without it such a case is passed over with a note. Refused with `--expect pinned` and `--corpus`. |
| `--jsonl FILE` / `--resume` | Write each case to FILE as one JSON line once its last axis has answered, starting FILE afresh; with `--resume`, keep FILE, skip the cases it already holds, and append the rest. |

## Status taxonomy

Each case's `status` is the frontend's outcome, and the QED prover's verdict when that was asked.
sqleq-solver's answer is a column of its own, `s_bucket` ([its buckets](#the-prover-sqleq-solver)).

| Status | Meaning |
|--------|---------|
| `provable` | The QED prover proved the two queries equivalent. |
| `provable-unordered` | The QED prover proved the two queries return the same rows, and the frontend does not show them ordered alike ([The order of the rows](#the-order-of-the-rows)). |
| `unprovable` | The QED prover ran but could not prove equivalence. |
| `refused` | The frontend would not lower the SQL: it exited 1 with its reason on stderr, as it does for every refusal. Sub-classified as `refuse_kind`: `parse` (Postgres's own grammar rejects the text), `unsupported` (Postgres accepts the SQL and we decline to lower it), `parameter-misaligned` (the two queries' `$N` do not line up), `schema` (Postgres rejects the SQL, as with an unknown table or column, or the input is not a pair: bad DDL, wrong number of queries). |
| `panic` | The QED prover panicked/crashed on the case. |
| `timeout` | Exceeded the per-case wall-clock budget. |
| `error` | Anything else: an unreadable result, or a frontend that failed instead of refusing — a panic (exit 101), a signal (a stack overflow aborts), any other exit code, or no plan and no reason. The message names the exit code or the signal. Like a prover crash, it is retried, and `--bless` never pins it. |
| `lowered` | The frontend lowered the pair, and the qed axis was not asked — so every case a default run lowers, sqleq-solver's answer being in `s_bucket`. When no asked axis needs the frontend (`--axes fuzz`, `--axes lean`), every case carries this status as a placeholder, with `lowered: false`. |

A refused case whose two sides normalize to the same query carries `reflexive: true` in the JSON: it
is settled by reflexivity without being lowered. It stays `refused` here, so `--expect equivalent`
fails on it; under `--portfolio` and `--expect pinned` it counts as the frontend's claim of
equivalence.

## The order of the rows

A query that ends in an `ORDER BY` returns a list. For a pair in which one does, the frontend
compares the two final orderings and says what it found
([SOUNDNESS.md](SOUNDNESS.md#and-the-order-they-come-in)): `same`, `keys`, or `unordered` with a
reason, `one-side` (one query ends in an `ORDER BY`, the other in none), `differs` (the keys do)
or `not-compared`. The finding is the case's `order` in the JSON (`{"finding": "unordered",
"reason": "differs"}`; absent where neither query ends in an `ORDER BY`), and the per-case line of
an `unordered` case is marked `≈`.

`keys` is two orderings by values the queries do not return (`SELECT a FROM t ORDER BY b`). The
frontend puts those values into the plan as columns, so a proof of the plan covers them, and the
case's words are the plain ones:

- A proof is `proved`: the same rows with the same sort keys, so the same list.
- No proof is `no-proof`, and the pair is undecided. The rows alone were not compared, so it is
  not `proved-unordered` either.
- A cvc5 `model` of such a plan is a model of the plan, as always: the two queries may differ
  on it in a sort key alone, and its note says so. It is an [alarm](#alarms) beside a proof of
  the same plan, and no finding about the pair's rows.

No prover sees the ordering, so on an `unordered` case a proof is of the rows, and every word
that claims equivalence says so:

| axis | on any other case | on an `unordered` case |
|---|---|---|
| `sqleq-solver`, `cvc5` | `proved`, `proved-literal` | `proved-unordered`, `proved-literal-unordered` |
| `cvc5-bounded` | `proved-literal` | `proved-literal-unordered` |
| `qed` | `provable` (pinned as `proved`) | `provable-unordered` (pinned as `proved-unordered`) |
| `frontend` | `emit-reflexive`, `reflexive` | `emit-reflexive-unordered`, `reflexive-unordered` |
| `fuzz` | `no-counterexample` | `no-counterexample-unordered` |
| `--portfolio` | `equivalent` | `equivalent-unordered` |

Every other word is unchanged: `no-proof`, `model`, `counterexample`, `timeout` and a refusal say
what they said. `sqleq-fuzz` states its word itself, from the same finding, so `--axes fuzz` alone
gives it.

The fuzzer also looks for the order. Where the two results are the same rows it compares them
as lists, by the columns each query sorts by, and an instance on which one query's rows come in
an order the other's `ORDER BY` rules out is a word of its own, `counterexample-order`
([fuzz.md](fuzz.md#the-order-of-the-rows)):

- It refutes the pair as ordered results: under `--portfolio` the case is `not-equivalent`.
- It says the rows are the same on that instance, so it contradicts no `-unordered` word:
  `proved-unordered` beside `counterexample-order` is a pair shown to return the same rows in
  two orders, and no alarm.
- It is found whatever the frontend's finding. On a case whose finding is `same` a proof claims
  the order too, and a `counterexample-order` beside it is an [alarm](#alarms): the frontend's
  comparison of the two orderings or the fuzzer's reading of the two lists is wrong.

- **An `-unordered` word is no pass.** Under `--expect equivalent` (the default) a case passes on
  `proved`, `proved-literal` or `provable`, and under `--portfolio` on `equivalent`. So a pair
  whose two sides order their rows differently, or on one side only, exits 1 where it exited 0
  before the rule.
- **It still claims the same rows.** One beside a `counterexample` or a cvc5 `model` is an
  [alarm](#alarms), as a plain proof is.
- **It is no finding that the orders differ.** `not-compared` least of all: the frontend did not
  read a key, and the two lists may be one. The finding that they differ is the fuzzer's
  `counterexample-order`.
- **`--order ignore`** is the comparison of before: the finding is not read, no word ends in
  `-unordered`, no sort key is put into a plan, and the exit code is as it was. It is passed
  down to `sqleq-frontend` and to `sqleq-fuzz`.

> **`no-proof` and `unprovable` are not `non-equivalent`.** Neither prover is complete, so either
> means "not proven equivalent" and nothing more. For a definite counterexample ask the `fuzz` axis
> ([`src/fuzz/`](../src/fuzz/)), which evaluates both sides on random instances.

> **`refused` is a feature.** The provers are sound *given faithful IR*, so the frontend refuses
> anything it cannot lower faithfully rather than emitting best-effort IR. A refusal costs
> completeness; guessing would cost soundness.

## A pair lowered under the gather rule

An `INSERT … VALUES` against an `INSERT` over `unnest` of parameters has `$1` as one value on one
side and as an array on the other, and with `$N` bound alike the frontend refuses it
(`parameter-misaligned`). `sqleq-check` asks the frontend to lower such a PostgreSQL pair under
the **gather rule** instead (`sqleq-frontend --gather`): the `unnest` side's array `$j` is column
`j` of the `VALUES` rows, so its call of `unnest` is those rows
([SOUNDNESS.md](SOUNDNESS.md#the-gather-rule-a-second-binding-for-a-caller-that-asks)). It is the
binding Lean proves under and sqleq-fuzz tests under ([LEAN.md](LEAN.md)). The plan says
`"binding": "gather"`, the case's record in `--json` and `--jsonl` says the same, and every claim
on the case says which pair it is of:

| axis | with `$N` bound alike | of a plan lowered under the rule |
|---|---|---|
| `sqleq-solver`, `cvc5` | `proved`, `proved-literal` | `proved-gather`, `proved-literal-gather` |
| `cvc5-bounded` | `proved-literal` | `proved-literal-gather` |
| `frontend` | `emit`, `emit-reflexive` | `emit-gather`, `emit-reflexive-gather` |

- **A cross-check, and a decision of nothing.** A `-gather` word is a proof of the pair the rule
  binds, which is not the pair with `$N` bound alike, and the provers' claim is not Lean's: theirs
  is of the databases on which both statements run without an error, Lean's of every run. So none
  passes `--expect equivalent`, none is what a `--portfolio` verdict rests on
  (`equivalent-gather` is Lean's proof alone), and none is evidence for a pinned pair's truth.
- **A claim all the same.** Beside a sqleq-fuzz `counterexample-gather`, or a cvc5 `model` of the
  same plan, it is an [alarm](#alarms); on a pair pinned not equivalent under a gather binding it
  is a false proof, and fails the run.
- **Only from a driver that read the binding.** `sqleq-solver` and `sqleq-cvc5` echo the plan's
  binding on each row. A proof or a model whose row does not echo the binding of the plan the case
  handed over is an `error`, as an answer about another dialect is.
- **The QED prover is not asked.** It reads no binding, so a plan lowered under the rule is not
  handed to it: the case stays `lowered`, and its `qed` answer is `no-plan`.
- **A pair the rule does not bind stays refused**, with the rule's reason after the shape's: a
  generated or computed cell, an element type that does not hold the column's every value, a
  parameter in a tail. sqleq-fuzz and sqleq-lean read the pair file themselves, as before.
- A `.json` plan handed in names its own binding, and one this build has no name for is handed to
  no prover.

## Trivial vs non-trivial, and the `capability` line

A pair is **trivial** when its two queries reach the prover identical. That is common here and it
is not the prover's doing: the frontend normalizes both sides, its normalizations are
equivalence-preserving rewrites, and on many pairs the rewrite one of them undoes *is* the
optimization the pair was written to exercise. Proving those is still sound — normalize soundly,
then prove — but the prover is confirming `x = x`, so counting them as capability overstates it by
as much as such pairs are common.

So the run's prover's figures come as two numbers, always together — in sqleq-solver's `Prover`
section, or in the summary when the QED prover is the run's prover:

```
  proved        <proved>/<cases>         (<pct>%)
  capability    <proved>/<non-trivial>   (<pct>%)   pairs whose two queries differ
                <proved>/<trivial> of the reflexive (x vs x) pairs also proved
```

`capability` is the one to quote. Each case carries `trivial` and `trivial_basis` in the JSON and
CSV, and `meta.triviality` in the JSON holds the totals for the run's prover. `meta.decided_by`
names the prover `--expect equivalent` read: `sqleq-solver`, `qed`, or `portfolio` under
`--portfolio`, where the combined verdict decides.

Triviality is decided on the **lowered IR** — `queries[0] == queries[1]` in the plan handed to the
prover (`trivial_basis: "ir"`). That is the exact thing the prover sees, so it also catches pairs
differing only in aliasing, quoting or whitespace. A refused case has no IR, so it falls back to
comparing the two statements in the source text, cut where Postgres would cut them and with
comments and whitespace aside (`trivial_basis: "text"`), which is weaker; `trivial` is `null` when
neither test applies, or the text does not lex.

## The prover: sqleq-solver

Unless `--axes` leaves it out, a run asks `sqleq-solver`, this repo's Rust rewrite of SQLSolver's
proof engine, over the lowered plan, and the default `--expect equivalent` policy reads its proofs:
a case passes when its bucket is `proved` or `proved-literal`. The original SQLSolver is not
asked: the JVM bridge that ran it as a cross-check of the rewrite was removed
([`docs/SQLSOLVER.md`](SQLSOLVER.md#the-original-sqlsolver-and-the-bridge-that-was-here)).

```sh
sqleq-check -j 8 -t 30 rewrites/
```

```
  Prover  — sqleq-solver, over the lowered IR
  ────────────────────────────────────────
  proved                   <n>
  no-proof                 <n>
  unsupported              <n>
  ────────────────────────────────────────
  proved        <proved>/<cases>         (<pct>%)
  capability    <proved>/<non-trivial>   (<pct>%)   pairs whose two queries differ
                <proved>/<trivial> of the reflexive (x vs x) pairs also proved
```

Each case it did not prove gets a line with its bucket (every case does under `-v`). The buckets
are the `s_bucket` column of the JSON and CSV:

| bucket | meaning |
|---|---|
| `proved` | It proved the pair equivalent. The only bucket the [second opinion's](#second-opinion-the-qed-prover) table counts. |
| `proved-literal` | Its tier 0: the two plans were *already identical*, so nothing had to be proved. A claim of equivalence like `proved` (`--expect equivalent` passes on it), but held apart from `proved` in the second opinion's table for the same reason this harness holds `trivial` apart from `capability`. |
| `proved-unordered`, `proved-literal-unordered` | The same two, of a case whose results are not shown to come in the same order: a proof of the rows ([The order of the rows](#the-order-of-the-rows)). `--expect equivalent` does not pass on either. |
| `proved-gather`, `proved-literal-gather` | The same two, of a plan the frontend lowered under the gather rule: a proof of the pair that rule binds ([A pair lowered under the gather rule](#a-pair-lowered-under-the-gather-rule)). A cross-check: `--expect equivalent` does not pass on either, and neither decides a verdict. |
| `no-proof` | It considered the pair and found no proof. |
| `unsupported` | **Ours, not theirs.** Either the frontend refused the row, or `sqleq-solver` could not translate the plan. The `s_note` column says which. |
| `timeout` | The cap ran out. Kept out of `no-proof` deliberately: that prover answers `UNKNOWN` when interrupted, so `killed` is the only thing separating "we stopped asking" from "they declined". |
| `error` | It threw, or its job could not be packaged: the frontend could not read the plan back (exit 2) or write the job, or it crashed. |
| `missing` | It never answered — the driver died before reaching the row. |

**`no-proof` is not a refutation**, and the section says so under its table. sqleq-solver's `NEQ`
means "no proof found", exactly like its `UNKNOWN`; only `EQ` is a claim. `sqleq-fuzz` is the only
disprover in this project.

Mechanics worth knowing before reading a slow run:

- Without `--portfolio`, the rows go to the driver **at the end, as one pass**, not per case: one
  driver process reading them sequentially, unless `--sqleq-solver-jobs N` splits them across N.
  The per-row cap is load-sensitive — a verdict that changes under `-j` is not one. That makes
  this the mode to pin in; `--portfolio` trades it for an answer within a deadline.
- A row can outlive its cap, so the driver writes what it has and then halts itself; the harness
  notices the missing answers and resumes. The wall line reports `N driver self-halt(s) in M
  pass(es)` when that happened.
- Setup is checked **before any case runs**: a missing binary exits 2 with the
  fix rather than reporting `missing` for every row.
- A plan may state its pair as a list of goals beside its two queries: an `UPDATE … RETURNING`
  pair has two, the table left and the rows returned
  ([SOUNDNESS.md](SOUNDNESS.md#shapes-that-look-like-something-simpler)). `sqleq-solver`
  answers each goal as a problem of its own, in order, and the case is `proved` where every goal
  is; otherwise the bucket is the first goal's that was not, and the driver's row names it
  (`goal`). QED answers the plan's two queries, which state the same goals in
  one `UNION ALL`.
- `sqleq-solver` needs only its binary, which `cargo build --release` builds (the default `solver`
  feature): it compiles Z3 from source and links it in, so nothing is needed at run time (the first build needs
  cmake 3.26 or newer and a C++20 compiler whose standard library has `<format>`, such as GCC 13 or
  newer).

See [`docs/SQLSOLVER.md`](SQLSOLVER.md) for what `sqleq-solver` rewrites, where it
differs from the original, and the original's known false proofs.

## Second opinion: the QED prover

`--qed` (or `qed` in `--axes`) asks the QED prover about the same cases, over **the same lowered
plan**, and sets its proofs against sqleq-solver's in a second table. Under `--expect equivalent`
and `report-only` it never changes the exit code — that policy is sqleq-solver's, and adding an axis
must not be able to turn a red run green — unless its proof meets a sqleq-fuzz counterexample on
the same pair, an [alarm](#alarms). `--expect pinned` judges its pins like any other axis's, and
under `--portfolio` its proof counts toward the combined verdict. Its answers are the case's
`status` (`provable`, `unprovable`, `panic`, …), and its crashes and timeouts are retried at the
end of the pass, with the `--retry-*` budget.

**The same plan, but for arithmetic over a `numeric`.** The plan types a `numeric` REAL and keeps
its `+`, `-`, `*` and `%` as operators. QED reads such an operator over the real numbers, where
`x * 0 = 0` and `x + 1 > x`; a `numeric` has `NaN` and the infinities, where they fail
([SOUNDNESS.md](SOUNDNESS.md#types-the-provers-would-read-with-the-wrong-arithmetic-or-the-wrong-equality)),
and sqleq-solver and sqleq-cvc5 read the node as a function for that reason. So when a PostgreSQL
plan has an arithmetic operator typed REAL, QED is asked about a copy of it, `<stem>.qed.json`
beside `<stem>.json`, in which each one is the function the frontend names an operator it does not
keep (`q_arith_mul_real_integer`, `q_arith_neg_real`), with the operands of `+` and `*` in one
order, by their text, so that `amt + n` and `n + amt` stay one term. Its answer is the case's, in
`<stem>.result` as ever; `--keep` keeps the copy too. A plan with no such operator, and a MySQL
plan, are handed over as they are. A plan nested too deep to be read here, with a REAL in it, is
not handed over at all: its `qed` answer is `no-plan`, with the reason in the note, as for a plan
with a node QED's IR cannot read.

```sh
sqleq-check --expect report-only --qed -j 8 -t 30 corpus/
```

```
  Second opinion  — the QED prover, over the same lowered IR
  ────────────────────────────────────────
  of pairs that differ     <n>
  both provers             <n>
  only sqleq-solver        <n>
  only the QED prover      <n>   what the second opinion adds
  neither                  <n>
```

The cells use **the same denominator as `capability`** — pairs whose two queries actually differ —
and real proofs only (`proved`, not `proved-literal`), so the two tables can be read against each
other. Under `only the QED prover` it names up to ten of those pairs: what sqleq-solver has yet to
prove.

**The two opinions share a frontend**, and the note under the tables says so. Both provers read
the very `Input` JSON the frontend lowered — no SQL is emitted and nothing re-parses the case —
which is what makes the comparison exact, and also what makes it *correlated*: a lowering bug
yields the same wrong plan on both axes, so agreement corroborates the provers, not the lowering.

**Without sqleq-solver** (`--axes frontend,qed`) the QED prover is the
run's prover, as it was before sqleq-solver was the default: `--expect equivalent` reads its
`provable`, and the summary carries its `proved` and `capability` lines.

## The cvc5 axis

`--cvc5` encodes **the same lowered plan** as an SMT problem over cvc5's theory of bags of tuples
(`--cvc5-semantics sets` for sets) and asks cvc5 for a model, after the frontend's pass, one
`sqleq-cvc5` process per case, `-j` wide. A plan that lists its pair's goals is asked goal by
goal within the case's time, as `sqleq-solver` is ([CVC5.md](CVC5.md#running-it)):

```
  cvc5 axis  — sqleq-cvc5 (bags), over the lowered IR
  ────────────────────────────────────────
  proved                   <n>
  model                    <n>
  no-proof                 <n>
  unsupported              <n>
  timeout                  <n>
  ────────────────────────────────────────
  cvc5 proved   <n>/<N>  (<p>%)   pairs whose two queries differ
  model                         <case>  — emp=[(0,'',NULL,...)]
```

`proved` is a proof under the encoding, and `model` a database on which cvc5's encodings of the
two queries differ, checked by cvc5 against its own assertions: a refutation of the plan, under the
encoding's readings of the types (integers unbounded, numerics exact, opaque values compared by
identity) and under the plan's constraints alone, claimed only when the problem had no
uninterpreted symbol in it. It is an [alarm](#alarms) against a proof over the same plan, from
sqleq-solver, the QED prover or the frontend's reflexivity, but decides no verdict on its own -- the
frontend drops the constraints it cannot carry, so the database may be one the DDL forbids -- and it
is not an executed counterexample as sqleq-fuzz's is; the report never calls it one. `no-proof` is
cvc5's `unknown`, a model found under uninterpreted symbols (kept in the note as a candidate), or
two queries whose rows the encoding cannot compare.

**A `proved` under bags is a prover's proof.** Under `--portfolio` it decides the verdict like
sqleq-solver's, and a case on which cvc5 alone was cut off is a `timeout`, re-run like any other;
a `proved` pin is evidence for a pinned pair's truth; and against a sqleq-fuzz counterexample it
is an alarm. Without `--portfolio` it is a second opinion: `--expect equivalent` reads
sqleq-solver, and a cvc5 proof does not move the exit code. Its bag reasoning is that of a cvc5
built at a pinned commit of a branch no cvc5 release has yet, and no proof is checked;
[`docs/CVC5.md`](CVC5.md#what-a-proof-counts-for) says what the proof rests on. Under `--cvc5-semantics sets` the answers are `proved-sets` and
`model-sets`: about an approximation under which duplicates collapse (`UNION ALL` and `UNION` are
one set), so they neither claim nor refute anything about the pair, and `--expect pinned` refuses
the flag (exit 2), since the pins are bags answers.

`--cvc5-bounded` adds the **cvc5-bounded** axis: the same plan, with every table the queries read a
bag of exactly 0, 1, ... up to `--cvc5-bound` symbolic rows, the smaller databases first. Its `model` is the cvc5
axis's, found on a database that small; `no-model` says there is none that small, and is **no
proof**; `unknown` is cvc5 giving up on some size. The search is experimental and decides no
verdict, and a portfolio asks it only when it is named. Its section of the report has the same layout,
headed `cvc5-bounded axis`. [`docs/CVC5.md`](CVC5.md#the-cvc5-bounded-axis-small-databases) has
the encoding.

```sh
sqleq-check --portfolio --axes sqleq-solver,cvc5,cvc5-bounded,fuzz --cvc5-bound 3 -t 10 pairs/
```

Each case is one process, killed at the case's deadline; `--cvc5-timeout` is the check's time limit
within it, which the driver holds the case to, and `--cvc5-mem-gib` caps the process's address
space. A case the cap kills is an `error`.
`--csv` gains the axis's `c_bucket`, `c_verdict`, `c_ms` and `c_note` columns when it is asked.
[`docs/CVC5.md`](CVC5.md) has the encoding, its approximations and how to build the
binary.

## Portfolio: every backend at once

```sh
# One verdict per pair, every backend at once, 60s per pair; exit 1 unless every pair is equivalent:
sqleq-check --portfolio -t 60 rewrites/
# The same over a corpus, with the Lean axis too, as a report:
sqleq-check --portfolio --lean --expect report-only -t 30 --json out.json --corpus corpus.csv
```

`--portfolio` runs the backends side by side on each case instead of axis by axis. sqleq-fuzz and
Lean start as soon as the case does, beside the frontend; sqleq-solver, cvc5 and the QED prover
start the moment the frontend has lowered the pair and packaged its job. All of them share the case's one
`--timeout`: each is given what is left of it, and whatever is still running when it passes is
killed with its process group. **No backend is stopped because another answered.** A proof and a
counterexample on the same pair mean one of the two backends is wrong, and a run that stopped at the
first answer could not see it.

It asks `frontend`, `sqleq-solver` and `fuzz`, and `cvc5` beside them **when `sqleq-cvc5` is
found** ([lookup order](#requirements)), unless `--axes` names others. The cvc5 axes build from a
checkout only, so where the binary is missing the portfolio runs without cvc5 and says so, on
stderr and in the summary (`without cvc5`; `cvc5_not_found` in `meta.portfolio`): a pair only cvc5
proves is `undecided` there. `--cvc5` asks for it by name, which makes a missing binary a setup
error (exit 2); an `--axes` list is exact. `--qed` adds the QED prover, which is asked only on
request, `--lean` the Lean axis, and `--cvc5-bounded` the bounded search, which can raise an alarm
but decides nothing ([The cvc5 axis](#the-cvc5-axis)). Each case gets one verdict, read off the same per-axis answers `--expect pinned` judges,
through the suite's own tables of which answer claims, evidences or refutes equivalence under which
parameter binding:

| verdict | when |
|---|---|
| `alarm` | Under one parameter binding, a backend claims equivalence and another refutes it — in practice, a prover proved the pair (or the frontend found its two sides one query) and sqleq-fuzz found a counterexample, or, over the same plan, cvc5 found a `model`. One of them is wrong. |
| `not-equivalent` | sqleq-fuzz found an instance on which the two sides differ: in their rows (`counterexample`), or, with the same rows, in the order they come in (`counterexample-order`, [The order of the rows](#the-order-of-the-rows)). |
| `equivalent` | sqleq-solver, cvc5 or the QED prover proved the pair (`proved` or `proved-literal`), or the frontend found its two sides one query — lowered to the same IR (`emit-reflexive`), or refused but normalized to the same tree (`reflexive`) — under index binding: the claim `provable` makes. |
| `equivalent-unordered` | The same, of a case whose results are not shown to come in the same order: the answers end in `-unordered`, and the pair is proved to return the same rows ([The order of the rows](#the-order-of-the-rows)). Decisive, so the case is not re-run; not `equivalent`, so `--expect equivalent` fails on it. |
| `not-equivalent-gather` | sqleq-fuzz found an instance on which the two sides differ under the gather rule (`counterexample-gather`), and nothing was decided under index binding. |
| `equivalent-gather` | Only Lean proved it, under the gather rule. A different claim from `equivalent` — see [`docs/LEAN.md`](LEAN.md). |
| `equivalent-gather-generated` | Only Lean proved it, under the gather rule's weaker generated form. |
| `equivalent-gather-computed` | Only Lean proved it, under that form for `VALUES` cells that compute a value (`proved-gather-computed`): the `unnest` side is given what the cells evaluated to. |
| `timeout` | Nothing decisive, and some backend (the frontend included) was still running at the deadline. More time might decide it. A case only the bounded search (`cvc5-bounded`) left running is `undecided`: its answer could not have decided it. |
| `undecided` | Nothing decisive, and every backend finished. |

Lean's `no-witness` is a kernel proof that may be vacuous, so it is never evidence of equivalence:
alone, it leaves a case `undecided`. A Lean answer meets a fuzz counterexample in an alarm only
when both are about the gather rule: sqleq-fuzz runs a pair of the gather rule's shape under that
rule and answers `counterexample-gather`, and a Lean proof of such a pair, vacuous or not, with that
answer beside it is an `alarm`. Its plain `counterexample` is about index binding, a different
relation between the two sides' parameters, so beside a Lean proof it makes the case
`not-equivalent`. A case decided under index binding gets that verdict whatever the gather rule
says. What sqleq-solver, cvc5 and the frontend say of a plan lowered under the gather rule
(`proved-gather`, `emit-reflexive-gather`, …) decides no verdict: alone it leaves the case
`undecided`, beside Lean's proof the verdict is Lean's, and beside a `counterexample-gather` or a
cvc5 `model` of the plan it is an `alarm`
([A pair lowered under the gather rule](#a-pair-lowered-under-the-gather-rule)). Neither `timeout`
nor `undecided` says the pair is not equivalent.

**The verdict decides the exit code.** `--expect equivalent` (the default) passes only when every
case is `equivalent`, so a proof from sqleq-solver, cvc5 or the QED prover, or the frontend's reflexivity,
counts, and a Lean proof does not. `--expect report-only` passes unless some case is an `alarm`, which fails every
run, as it does [without `--portfolio`](#alarms). `--expect pinned` does not combine with it (exit 2): a pin must not depend
on a time budget.

An `equivalent-unordered` case counts in neither `capability` nor `proved by`, which are of the
pairs shown equivalent; a note under the table says how many there are and what the word means.

Output: the per-axis tables as without it, then a `Portfolio` table — the verdict counts,
`capability` (`equivalent` among the pairs whose two queries differ, the refused pairs found
reflexive left out), which prover the proofs came from (`proved by` names only the provers that
ran, of sqleq-solver, cvc5 and the QED prover: each one `alone` and `both` when two did, `more than
one` in place of `both` when all three did, one count when one did) and how
many rest on reflexivity alone, the time to the first decisive answer against the case's wall time,
which backends were cut off, and every alarm by name. Each case's line says which backends its
verdict rests on and when each answered. `--json` adds a `portfolio` object to each case
(`verdict`, `by`, `pending`, `done`, `first_s`, `retried`) and `meta.portfolio` (`deadline_s`,
`backends`, `counts`, `alarms`, `retried`, and `cvc5_not_found` when a default portfolio found no
`sqleq-cvc5`); `--csv` appends `p_verdict`, `p_by`, `p_pending`,
`p_first_s` and `p_retried`.

Three things to know before reading one:

- **Its answers are bought with a time budget, under load.** A backend near its cap can decide
  differently with other cases running beside it than it does alone, sqleq-solver included, which
  here runs per case beside the others rather than in the [separate
  pass](#the-prover-sqleq-solver) a run without `--portfolio` gives it. Read `timeout` as "not within this budget"; compare
  or pin axes without `--portfolio`.
- **`-j` still counts cases.** Each one runs every asked backend at once, and the QED prover, when
  it is asked, runs z3 and cvc5 besides, so lower `-j` when `timeout` shows up where a lighter run decides.
- **A case left without a verdict is re-run once** — one that ended `timeout`, or `undecided` after
  a prover crash, an error, or a sqleq-solver error or missing answer — unless `--no-retry`. The
  re-run uses the retry pass's budget and parallelism (`--retry-timeout`, `--retry-jobs`; serially by
  default), is kept only if it decides the case, and marks the case `retried`.

## Alarms

A proof and a counterexample on the same pair mean one of the two backends is wrong: a prover's
proof (`proved` or `proved-literal`), or the frontend's finding that the two sides are one query
(`emit-reflexive` or `reflexive`), either one's `-unordered` form included since it claims the
same rows, against a sqleq-fuzz `counterexample`; a proof or that finding
against a cvc5 `model`, which refutes the plan they were reached on; or a Lean proof
(`proved-gather` or `no-witness`, or either one's `-generated` or `-computed` form) against a
sqleq-fuzz `counterexample-gather`; a prover's proof of a plan lowered under the gather rule
(`proved-gather`, `proved-literal-gather`), or the frontend's `emit-reflexive-gather`, against
that counterexample or against a cvc5 `model` of the plan; or a proof or that finding in its plain form, which claims
the order of the rows as well, against a sqleq-fuzz `counterexample-order` (an `-unordered` form
claims the rows alone, and meets it in no alarm). cvc5's own `proved` counts here as any prover's
does. Every run that asks
both sides compares them, with or without `--portfolio`, by the same rule its `alarm` verdict uses,
and under the same parameter binding only. Each alarm is printed by name with the answers that met,
`--json` lists the cases in `meta.alarms`, and **an alarm fails the run whatever `--expect` says**,
`report-only` included.

The one exception is `--expect pinned`, for a pair whose wrong answer is pinned `!known-unsound`
and still reproduces: that is the known bug the marker records, and it passes as the pin does. Any
other alarm fails a pinned run even when every pin holds, which can happen on a pair stated under a
gather binding: an index-binding proof and counterexample contradict each other there, but neither
contradicts its truth.

## Corpus runs

```sh
# Every row of a corpus, lowered against the DDL with parameter types inferred, one JSON line per row:
sqleq-check --corpus corpus.csv --catalog inferred-seeded --expect report-only -j 14 --jsonl run.jsonl
# Interrupted? The same command with --resume picks up where it stopped.
sqleq-check --corpus corpus.csv --catalog inferred-seeded --expect report-only -j 14 --jsonl run.jsonl --resume
```

A corpus is a CSV with no header line, one pair per row: query A, query B, and the Postgres DDL
both were run against. The DDL is optional. Rows count from 0, and row *N* is case `pairNNNN`; a row
with fewer than two fields is no pair but still uses up its number, so a name means the same row in
every tool's report. `--only` keeps the rows it names without renumbering the rest.

Each row reaches every backend that reads SQL through that backend's own corpus code:

- the frontend lowers it with `--csv`, handed the row as a one-row corpus, exactly as it lowers that
  row of the whole file — its DDL read leniently, statement by statement, where a `.sql` file's goes
  through a stricter reader. Its report says whether the row was emitted, refused, or refused but
  settled by reflexivity (`reflexive`), with the refusal's kind and reason. The QED prover and
  sqleq-solver then get the plan it lowered, as for a pair file;
- sqleq-fuzz tests it with `row`, the code its `csv` mode runs on every row;
- sqleq-lean is asked about all the rows at once, with `--csv` and `--names` — or, under
  `--portfolio`, about each row on its own as a one-row corpus.

So a corpus run's answers are the corpus modes' answers, row for row. Each row also runs in its own
process with its own timeout, so one row that hangs or crashes costs that row and nothing else.

What a long run needs:

- **`--jsonl` and `--resume`.** `--json` is written at the end; `--jsonl` gets each case the moment
  its last asked axis has answered, as the same object. `--resume` skips every case the file already
  holds, so a run that was stopped is finished by running it again. Without `--resume`, `--jsonl`
  starts its file afresh.
- **Memory caps.** `--qed-mem-gib` and `--sqleq-solver-mem-gib` cap a backend's address space. A
  sqleq-solver driver that dies on a row — out of memory under its cap, or a crash — has that row
  recorded as `error` (with `died` in `s_raw`) and goes on with the rest.
- **A second tier.** `--retry-timeout`, `--retry-smt-timeout` and `--retry-jobs` give the retry pass
  its own budget and parallelism, for the cases the first pass ran out of time or crashed on.
- **Parallel solver drivers.** `--sqleq-solver-jobs N` splits the rows across N drivers. One stays
  the default, because the per-row cap is load-sensitive.
- **One directory of binaries.** `--bin-dir` takes every sibling binary from one build, so a run
  cannot mix binaries from two trees.
- **The raw records**, in the JSON and JSONL only (the CSV has the bucketed columns). Each case
  keeps every backend's own record beside the bucket: `f_raw` (the fuzz label, `ok_trials` /
  `trial_error` when only some trials compared both sides, `caveat` when sqleq-fuzz printed
  one, as it does when every trial compared the pair over an empty table, and `engine_refused` when
  the `error` is the engine's refusal of one of the two statements), `s_raw` (the solver's
  row), `l_raw`
  (the Lean record), and for a crashed prover `q_tail` (the end of its output) and `q_rc` (its exit
  code, or minus the signal that ended it).

`--expect pinned` does not combine with `--corpus`: a pin lives in a pair file's header.

## Pinned pairs

`--expect pinned` is the policy for [`tests/pairs/README.md`](../tests/pairs/README.md): every case says
in its header whether it is equivalent, and what each axis answered when it was last reviewed. The
run asks the axes in `--axes` again and fails on any movement — an improvement as much as a
regression — and on any answer that contradicts the case's truth, which `--bless` will never pin.
It prints one table of pins in place of the per-case lines.

```sh
# What CI checks, one axis per job (each needs that axis's binary built):
sqleq-check --expect pinned --axes frontend     tests/pairs examples/*.sql
sqleq-check --expect pinned --axes fuzz         tests/pairs examples/*.sql
sqleq-check --expect pinned --axes sqleq-solver tests/pairs examples/*.sql
# After a change that moves answers: rewrite the pins, then review the diff (add qed, lean and
# cvc5 where they are installed).
sqleq-check --expect pinned --bless --axes frontend,fuzz,sqleq-solver tests/pairs examples/*.sql
```

Two things a pin depends on, though neither is particular to this policy:

* **The fuzz axis.** `fuzz` runs `sqleq-fuzz file` on each pair with its trial budget passed
  explicitly (`--trials 120 --rows 5 --seed 0`), so a change to the tool's defaults cannot move a
  pin. `--fuzz-seed` changes the seed and nothing else, and a pinned run takes no seed but 0:
  what another seed finds is a fact about the pair, and not what its pin records. It reads the
  pair itself, so `--axes fuzz` alone needs no frontend. It answers a pair of the
  gather rule's shape under that rule, as `counterexample-gather` or `no-counterexample-gather`,
  and those are the answers a `binding: gather` pin judges against its truth.
* **The cvc5 axis.** Its pins are answers under bags, the default; `--expect pinned` refuses
  `--cvc5-semantics sets` (exit 2), whose answers are about an approximation. Its `proved` is a
  prover's proof: under the index binding it is evidence for a case's `truth:`, and on a
  non-equivalent pair it contradicts it as any prover's would. Its `model`, a refutation of the
  plan, contradicts no truth, and is an alarm against a proof over the same plan instead.
* **The cvc5-bounded axis.** A pin is an answer at one bound, since a pair with no model of 1 row
  may have one of 3, so the bound goes beside it on a line of its own. `--bless` writes it, the
  default included, and `--expect pinned` asks the pair at that bound, whatever `--cvc5-bound`
  says; `--cvc5-bound` is for a pair with no such line. A pin without the line fails lint.

  ```sql
  -- expect cvc5-bounded: no-model
  -- cvc5-bound: 1
  ```

  Its `no-model` is no proof, and is evidence for no truth.
* **The catalog header.** A case may say `-- catalog: inferred` or `-- catalog: inferred-seeded`,
  and the frontend is run with the matching flag; any `.sql` input may, not only a pinned one.
  `sqleq-frontend` run by hand on the file reads the same line, with the same reader, and lowers
  the pair against that catalog with no flag, so the plan is the one this run judges. `--infer`
  and `--infer-seeded` are for a file that has no such line: for another catalog than the line
  names they are a usage error, exit 2, that names both, and so is a line that names none of the
  three catalogs. `--catalog` here stays the default for the cases that say nothing.
* **The dialect header.** A case that says `-- dialect: mysql` is a claim about MySQL, and its pins
  are answers about MySQL ([above](#a-pair-written-in-mysql)): those pairs are under
  [`tests/pairs-mysql`](../tests/pairs-mysql/README.md), and their `fuzz` pins need the MySQL
  engine. One that says `-- dialect: sqlite` is a claim about SQLite over typed rows
  ([above](#a-pair-written-in-sqlite)): those are under
  [`tests/pairs-sqlite`](../tests/pairs-sqlite/README.md), and their `fuzz` pins need a
  `sqleq-fuzz` built with the `sqlite` feature. `--expect pinned` refuses `--dialect` (exit 2),
  since a flag would restate the truth of every pair that has no header.

A binary in this repository's `target/` that is older than its sources gets a warning, and stops
`--bless` outright: pins blessed against a stale build record an older tree's answers. `--bless`
rewrites only `expect` lines, keeps each file's line endings (CRLF included) and final newline, and
replaces a file atomically, only when its bytes change.

## Exit codes

- `0` — policy satisfied (see `--expect`).
- `1` — policy not satisfied (some case failed the expectation), or an [alarm](#alarms), in any
  mode.
- `2` — usage / setup error (no inputs, binary not found, a flag that does not combine, …).
- `130` / `143` — interrupted by Ctrl-C / `SIGTERM` (128 + the signal); every backend still running
  is killed first.

Under `--portfolio` the combined verdict decides `0` or `1`, and an `alarm` is always `1`. A case
proved to return the same rows whose order is not shown the same (an `-unordered` answer) fails
`--expect equivalent`, with or without `--portfolio`; `--order ignore` passes it.

## Implementation notes

- Each case runs in an isolated working directory, so identically-named files in different folders
  don't collide and a panic in one case can't affect others.
- The `.result` JSON the QED prover writes is the source of truth for its verdict and timing
  breakdown — its stdout `Debug` line has a known quirk where `provable`/`total_duration` are not
  populated.
- A zero exit from the frontend with no JSON on disk is still counted as `refused`. The exit code is
  reliable, but a case we cannot prove must never be silently dropped.
- The frontend's and the QED prover's transient failures (`panic`/`timeout`/`error`) are retried
  once after the main pass, `--retry-jobs` at a time (serially by default), so a heavy case starved
  under `-j` isn't misreported. Refusals are deterministic and never retried.
- `--json` writes `{meta, cases}`, one object per case with the fields of `Case` in
  [`src/check/case.rs`](../src/check/case.rs); `--csv` writes most of its scalar fields, one row per case (not
  `path`, `lowered`, `reflexive`, `q_tail` or `q_rc`).

## Tests

`cargo test --no-default-features` runs the unit tests, the binary end to end over stand-in backends (shell
scripts, so no backend needs building), and the hygiene gate over every committed pair. When
`sqleq-frontend` is built, it also checks that a corpus run lowers every row of
`tests/check/data/corpus.csv` exactly as the frontend's own `--csv` run of the whole file does. The test
that drives the real `sqleq-solver` skips unless a build of it exists; with `$SQLEQ_SOLVER_BIN` set
(relative to the repository root, as CI sets it) a missing binary fails it instead.
