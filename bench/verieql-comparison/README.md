# VeriEQL comparison

Ten solvers on VeriEQL's three benchmark sets and, when named, three of SQLution's. Result: a
page with an answer table per set (proved, refuted, no counterexample up to k rows, gave up, timeout,
unsupported, error, wrong proofs) and cactus plots, unsat and sat apart.

> **Each set is judged on one engine, and the results are preliminary.** MySQL 8.4 judges
> LeetCode, whose queries are written for it, and PostgreSQL 17 the other sets
> ([The engines](#the-engines)). Spider's queries are written for SQLite and PostgreSQL still
> judges them: there a pair PostgreSQL rejects, a counterexample it cannot confirm or finds wrong,
> and a proof it cannot check say what PostgreSQL makes of another engine's SQL, not what a tool
> got wrong, since a pair can differ on one engine and not on the other. The solvers also do not
> yet run under the same limits, or from the same constraints (see
> [What the tables cannot yet say](#what-the-tables-cannot-yet-say)). So the tables are not a
> ranking, and no figure from them should be quoted as one.
>
> **[`bench/suite/`](../suite/README.md) is where the tools are run now**: over the benchmark
> suite, each set on its own engine, every tool from the suite's exporter for it, under one limit,
> one kill margin and the kernel's measurements. This directory stays as it is: it reproduces the
> passes of December 2026, installs the tools (`setup.sh`, `config.sh`), and lends `bench/suite/`
> its per-tool code.

```sh
sh bench/verieql-comparison/setup.sh              # once: every tool at its pin, under target/verieql-comparison/tools
SAMPLE=2000 sh bench/verieql-comparison/run.sh    # LeetCode on 2,000 random pairs: ~1 h on 18 cores
SETS="spider sparksql sparksql_eq" sh bench/verieql-comparison/run.sh   # SQLution's sets, same WORK: ~1 h
open target/verieql-comparison/report/index.html
```

| set | pairs | what |
|---|---|---|
| `literature`, `calcite`, `leetcode` | 64, 397, 23,994 | VeriEQL's, the default `SETS` |
| `spider` | 908 | Spider dev: the gold query, then DAIL-SQL's prediction (1,034, less 126 pairs of one text) |
| `sparksql` | 127 | SQLSolver's Spark SQL queries, each with SQLution's mutant: labelled NEQ (SQLution's paper's set) |
| `sparksql_eq` | 127 | SQLSolver's Spark SQL pairs, from Spark's optimizer rule tests: labelled EQ |

A label is the source's claim. The page checks it against the answers in each set's tab; it is not
the truth. SQLution's checkout also has Cubes and BIRD, which are not run: Cubes is built from
CUBES's AGPL-3.0 benchmarks, relicensed by others (a grey area), and asks to tell 100 queries apart,
not a pair; BIRD's predictions come from a source SQLution does not name.

Without `SAMPLE`, all 23,994 LeetCode pairs: ~14 h (ParSEval 2.7 h, VeriEQL 2.5 h, sqleq-fuzz ~3 h,
SQLSolver 1.5 h, SQLution 1 h, each cvc5 axis 1 h, the rest minutes). ParSEval's time is v1.0.1's;
v1.1.0, which `setup.sh` now builds, has not run them.

`setup.sh` repeats the steps that built the original run's tools on macOS arm64. It has also run
as it stands on a clean Linux x86_64 machine, Ubuntu 26.04, in an hour on 16 CPUs
([On Linux](#on-linux) has what that machine needed first). Tools you already have go in
`config.local.sh` (below): setup builds nothing that is there, and leaves their checkouts as they are.
Each download is checked against its SHA-256, each clone is at a full commit, and each Python tool's
packages come from its `*-requirements.txt`, with hashes: the versions the original run's venvs held,
and for ParSEval, whose pin moved since, the ones its own lock file names.

## The solvers

| name | what |
|---|---|
| `sqlsolver_original` | SQLSolver (Java), its own Calcite front end, behind the input layer of `patches/sqlsolver-sqleq-input.patch`: not SQLSolver as shipped ([below](#what-the-patches-change)) |
| `sqleq_sqlsolver` | `sqleq-solver`, sqleq's rewrite of SQLSolver's prover, on sqleq's frontend |
| `qed_original` | QED's prover with its own parser, which reads each pair in a JVM of its own |
| `sqleq_cvc5` | cvc5 (pinned by `tools/build_cvc5.sh`), a proof over tables of any size |
| `sqleq_cvc5_bounded` | cvc5 looking for a counterexample of at most k rows a table, k = 0, 1, 2, … until the time is up |
| `verieql` | VeriEQL in its own timeout mode: bound 1, 2, 3, … until the time is up |
| `polygon` | Polygon (PLDI 2025), counterexamples up to a fixed bound, with its authors' bounds per set |
| `sqlution` | SQLution (VLDB 2027), bounded verification: bound 1, 2, 3, … until the time is up, behind `patches/sqlution-sqleq-input.patch`: not SQLution as shipped ([below](#what-the-patches-change)) |
| `sqlwitness` | SQLWitness (SIGMOD 2027), counterexamples it generates and confirms on PostgreSQL 17 |
| `parseval` | ParSEval (PVLDB 2025) as of v1.1.0, its rewrite: databases built to cover the branches of the two queries, each checked on PostgreSQL 17 |

Runs from before sqleq-check dropped the QED prover have an eleventh, `sqleq_qed`: that prover on
sqleq's frontend. No run starts it any more; `compare.py` and the page still show it for a run
that has its rows.

The last four only refute, and each has its own runner, `run_TOOL.sh SET`, which writes one line a
pair in one format:

```json
{"case": "all/00012.sql", "verdict": "NEQ", "k": 2, "seconds": 0.41,
 "cex": ["INSERT INTO \"shops\" (\"id\", \"city\") VALUES (1, NULL);"], "note": ""}
```

`verdict` is `EQ`, `NEQ`, `BOUNDED` (no counterexample up to `k` rows a table), `UNKNOWN`, `TIMEOUT`,
`UNSUPPORTED` or `ERROR`. Polygon reads VeriEQL's own schema and constraints; the other three read the
case files.

All get the same seconds per pair (`T`, default 10), and the same pairs at once (`J`, default 16).
They run one after the other: every limit is wall clock, so two at once would cost each other answers.

### What the patches change

Two tools are run behind an input layer of ours, which is more than a reader. Their rows are those
tools with that layer, not the tools as their authors ship them.

- **`patches/sqlsolver-sqleq-input.patch`** (seven commits on SQLSolver):
  - reads the case file and hands SQLSolver a schema in its own spelling, without CHECK constraints;
  - answers `proved-literal` when both sides plan to one Calcite tree, without asking the prover;
  - refuses pairs SQLSolver would otherwise answer, where Calcite reads the SQL differently than
    the case file means it (commits 3 and 6: volatile functions, aggregates Calcite lacks, and more);
  - gives every Z3 call the pair's time budget, where SQLSolver ships a limit of 10 s a call.
- **`patches/sqlution-sqleq-input.patch`**:
  - reads the case file without its CHECK constraints, which SQLution's schema reader cannot parse,
    so a counterexample of SQLution's can break one;
  - refuses a pair Calcite does not plan, where SQLution would go on;
  - raises the bound 1, 2, 3, … within the pair's time, and answers `BOUNDED` with the last bound
    that finished when a later one fails, with the reason in `note`;
  - answers `EQ` only from SQLution's literal-equality shortcut, which is not a proof by search.

### What the tables cannot yet say

The page states these among its caveats; the tables do not carry them. They hold for this
directory's runs; [`bench/suite/`](../suite/README.md) says what it does about each.

- **Spider is judged on another engine than it is written for**, as the note at the top says,
  and on LeetCode only sqleq reads the pairs as MySQL does; the other solvers read the same text
  as their own front ends take it.
- **The limits differ by tool.** Start-up is outside the limit for the JVM tools and inside it for
  the Python ones. A pair is killed at `T` + 2 s to `T` + 20 s, depending on the runner, and a
  claim past `T` is turned into a timeout afterwards from each tool's own clock. `qed_original`
  has `T` to parse and then `T` to prove. Its parser starts anew for every pair, since in a JVM
  that has parsed other pairs its answer depends on which they were; the classes it loads for
  the parse are then inside its time, as SQLSolver's are. cvc5's own limit is `T` only up to
  `T` = 16 s. SQLWitness and ParSEval each run all their workers on one PostgreSQL server. Only
  SQLution's JVM has a memory limit, and nothing records CPU time.
- **The constraints differ by tool.** VeriEQL and Polygon read VeriEQL's own constraint list. The
  others read the case file, which leaves out what a `CREATE TABLE` cannot state
  (`manifest.jsonl` says which, pair by pair). Each runner then drops or adds what its tool cannot
  be told: QED loses the foreign keys, SQLution the CHECKs, SQLWitness the CHECKs beyond the simple
  forms, Polygon `imply`, `inc`, `consec` and comparisons across tables, and on SQLution's sets
  VeriEQL is told a UNIQUE that may be NULL as a primary key.
- **"No counterexample up to k"** is exactly k rows in every table for VeriEQL, every mix of 0 to k
  rows for `sqleq_cvc5_bounded`, k distinct rows of any multiplicity for SQLution, and k rows with
  each operator's output cut to a limit for Polygon.
- **The truth is built from the answers.** A pair counts as equivalent when some solver proves it
  and nothing shows it differs, so one unrefuted proof scores as correct. `sqleq-fuzz`, which is
  not in the tables, is one source of the counterexamples and gets 20 s where the solvers get `T`.
- **LeetCode's 23,994 pairs come from 56 problems.** A count of pairs overstates the sample.

### Installed, and run only from `bench/suite/`

`setup.sh` also installs two tools that no runner of this directory reads, so neither has a row in
its tables. [`bench/suite/`](../suite/README.md) runs both:

| tool | what it is | where |
|---|---|---|
| LASSO ([arXiv 2610.38294](https://arxiv.org/abs/2610.38294)) | From a schema and one query it generates test databases, and its execution tester runs both queries on each: it only refutes. The tester runs SQLite in process and MySQL on a server. For PostgreSQL's dialect it runs PGlite, a PostgreSQL compiled to WebAssembly, under Node.js, and no PostgreSQL server | `xdata-lasso/lasso` at `473ab8af`: `$LASSO_DIR`, its venv `$LASSO_PY` |
| SPES (VLDB 2022) | Proves pairs written in Calcite's SQL over four tables of its own. Linux x86_64 only: it is built against z3 4.6.0, which has no arm64 build | `georgia-tech-db/spes` at `8049f98d`: `$SPES_DIR`, z3 in `$SPES_Z3` |

- **LASSO's checkout is partial.** The repository carries its published results and copies of the
  tools it was compared with, 5 GB in all; `setup.sh` fetches the pinned commit without them.
- **LASSO's packages are not its authors' versions.** Its `requirements.txt` pins nothing, so
  `lasso-requirements.txt` has what resolved on the day of the pinned commit, and `lasso-pglite/`
  the PGlite that npm resolved that day. The tester would otherwise install PGlite with npm the
  first time a PostgreSQL pair runs.
- **SPES has no build of its own for z3.** Its `pom.xml` does not name z3, so `setup.sh` takes the
  other libraries from Maven and compiles the sources with `javac` against z3 4.6.0's Java
  bindings. Its entry point, `SimpleQueryTests.SimpleAnalysis`, reads
  `testData/calcite_tests.json` under the working directory and writes its answers there:

```sh
BENCH=bench/verieql-comparison; . $BENCH/config.sh
mkdir -p /tmp/spes/testData && cp "$SPES_DIR/testData/calcite_tests.json" /tmp/spes/testData/ && cd /tmp/spes
LD_LIBRARY_PATH=$SPES_Z3 java -Djava.library.path="$SPES_Z3" \
  -cp "$SPES_DIR/target/classes:$(cat "$SPES_DIR/target/classpath.txt"):$SPES_Z3/com.microsoft.z3.jar" \
  SimpleQueryTests.SimpleAnalysis       # calciteProve.txt, cannotProve.txt, cannotCompile.txt, bug.txt
```

## The engines

An answer about a pair is judged on one database engine, the one
[`bench/compare/suites.toml`](../compare/suites.toml) names for its set: MySQL 8.4 for LeetCode,
PostgreSQL 17 for Calcite, literature and the Spark SQL sets. `suite_engine.py SET` says which.

- **Spider is the exception.** `suites.toml` names SQLite, the engine Spider is written for, but
  its case files are written for PostgreSQL only, so `ENGINE_OVERRIDES=spider=postgres` in
  `config.sh` keeps PostgreSQL its judge until they are written for SQLite too.
- **A set MySQL judges is written twice.** `cases/` is in PostgreSQL's spelling, as for every set,
  and every runner but sqleq's reads it. `cases-mysql/` holds the same pairs under the same paths
  in MySQL's spelling, with `-- dialect: mysql` on top: `run_sqleq.sh` reads it, so sqleq lowers
  the pair as MySQL reads it and sqleq-fuzz runs it on MySQL, and so does the replay.
  `digests.json` has a SHA-256 over each.
- **MySQL is a server that is already up**, as sqleq-fuzz's MySQL engine wants it
  ([docs/fuzz.md](../../docs/fuzz.md#the-mysql-engine)): `SQLEQ_MYSQL_URL` names it, and
  `BENCH_MYSQL_CLIENT` the client for the replay where none is on `PATH`. Point it at a server
  that is yours to lose. PostgreSQL is a cluster the replay starts and throws away.
- **sqleq's MySQL mode was developed against these LeetCode problems**, so its answers there are
  not on unseen pairs.

## What `run.sh` does

1. `make_cases.py SET`: downloads VeriEQL's published results for the set (pinned commit, checked
   digest) and writes each pair as a case file, `cases/<problem>/<index>.sql`, and for LeetCode
   `cases-mysql/<problem>/<index>.sql` too. VeriEQL itself is run on the benchmark files of its
   checkout, so with the checkout there the script first checks that every pair's two queries are
   the ones of that file; the one query of the published results that is not (literature's pair
   11, where a `WHERE` reads `FROM`) is written as the benchmark file has it, for every solver.
   For SQLution's sets, `make_cases_sqlution.py SET` reads SQLution's checkout (checked digests)
   and writes `cases/all/<id>.sql`, and the same pairs as VeriEQL's JSON lines for VeriEQL and
   Polygon.
2. `make_sample.py leetcode N SEED`, if `SAMPLE=N`.
3. `run_sqleq.sh SET fuzz`: sqleq-fuzz's counterexamples on the set's engine, for the truth.
4. The solvers: `run_sqleq.sh SET <axis>`, `run_sqlsolver.sh`, `qed_original.py`, `verieql_run.sh`,
   `run_polygon.sh`, `run_sqlution.sh`, `run_sqlwitness.sh`, `run_parseval.sh`.
5. The replay. `witnesses.py` writes every counterexample (VeriEQL's, this run's and, on VeriEQL's
   sets, its published 600 s run's; cvc5's; the four tools') as rows in the engine's spelling, and
   [`bench/compare/validate.py`](../compare/README.md) loads them on the set's engine under the
   pair's schema, keys and constraints, as the case file states them. The engine compares the two
   results itself, as bags, so `2.0` and `2.00` are one value:

   | the two results | replay says |
   |---|---|
   | one bag | `equal` |
   | two bags, or different numbers of columns | `differ` |
   | one bag, in two orders that both queries' sorts decide | `differ-in-order`: no difference of bags |
   | columns the engine cannot compare (on PostgreSQL an `integer` against a `text`) | `incomparable`: confirms nothing |
   | a result that changes with the order the rows are stored in | `nondeterministic`: confirms nothing |

   The rows are stored twice, in the order given and in reverse, which is what tells the last
   line from a difference. A reference is counted by a query once every row is in, so rows may
   come in any order; one whose parent table neither query reads is not counted, unless that
   parent has a CHECK or a reference of its own, which the parent row a child needs could break.
   `bench/compare/engine_accepts.py`: the pairs with a query the engine rejects even on empty
   tables, and the files that are not two single queries. Nothing here can refute those, so a
   proof of one is unconfirmed and the pair is never known equivalent.
6. `compare.py`, then `gen_report.py`: every set the WORK has results for, not only this run's.

Every step resumes but SQLSolver's, which writes its results once all its pairs are done and so
starts over: run `run.sh` again after an interruption.

`test_converters.py` checks the converters on made-up input, with no download and no engine; CI
runs it.

Truth, as the set's engine sees it: a pair differs if sqleq-fuzz or a replayed counterexample
shows it. It is equivalent if some solver proves it, the engine takes both queries, and nothing
shows it differs. A proof of a pair that differs is a wrong proof.

## Settings

All in `config.sh`, each one overridable from the environment:

```sh
SETS=literature T=5 J=8 sh run.sh             # a quick look
WORK=/data/cmp SAMPLE=500 SEED=7 sh run.sh   # elsewhere, another sample
```

Keep `J` at or below the number of cores, counting a core with two hyperthreads once. Every limit
is wall clock, and with more pairs at once than cores a pair takes longer than it does alone,
several times longer for the solvers that start a JVM a pair. An answer that comes after `T` is
counted as a timeout, so a tool's row then says how loaded the machine was. `run.sh` warns when
`J` is above the cores it counts. For a machine with tens of cores, see [On many cores](#on-many-cores).

A `WORK` holds one LeetCode run: the full set, or one sample. `run.sh` stops rather than mix
them, so a new sample, or the full set after a sample, needs another `WORK`. SQLution's sets can
join a `WORK` that has VeriEQL's: the page then shows all six.

Tools built somewhere else, and the MySQL server, go in `config.local.sh` (not committed), for
example:

```sh
VERIEQL_DIR=$HOME/VeriEQL
QED_PROVER=$HOME/qed/target/release/qed-prover
SQLEQ_MYSQL_URL=mysql://root:secret@127.0.0.1:3306      # a MySQL 8.4 that is yours to lose
BENCH_MYSQL_CLIENT='docker exec -i -e MYSQL_PWD=secret a-container mysql -uroot'   # if no mysql is on PATH
```

### On Linux

What a clean Ubuntu 26.04 x86_64 machine needed before `setup.sh`, beyond git, curl, unzip, cmake,
a C++ compiler, libclang and Python 3.11 or later:

```sh
sudo apt-get install openjdk-21-jdk-headless maven postgresql-17 mysql-client nodejs npm
curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
docker run -d --name mysql84 -e MYSQL_ROOT_PASSWORD=secret -p 127.0.0.1:3306:3306 mysql:8.4
```

`sh bootstrap_ubuntu.sh` does these three (with a password it makes and keeps in a file of your
own) and prints the lines below. In `config.local.sh`:

```sh
PATH=$HOME/.cargo/bin:$PATH; export PATH
JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64; export JAVA_HOME     # QED's parser, SQLSolver and SQLution all build on 21
QED_JAVA_HOME=$JAVA_HOME
SQLEQ_PG_BIN=/usr/lib/postgresql/17/bin                            # see below
SQLEQ_MYSQL_URL=mysql://root:secret@127.0.0.1:3306
J=${J:-7}                                                          # 8 cores, 16 hyperthreads
```

`config.local.sh` is read before the environment, so a plain `J=7` there would win over
`J=4 sh run.sh`: write it as above.

- **PostgreSQL.** The PostgreSQL 17 that sqleq's build fetches needs `libxml2.so.2`, which Ubuntu
  26.04 no longer has. The build says so in a warning and goes on, and nothing that starts a
  PostgreSQL works until `SQLEQ_PG_BIN` names another 17: sqleq-fuzz, the replay, SQLWitness and
  ParSEval all take it from there. `postgresql-17` comes from apt.postgresql.org; to keep its
  install from starting a server of its own, put `create_main_cluster = false` in a file under
  `/etc/postgresql-common/createcluster.d/` first. The page names the version that judged.
- **SQLution's z3.** On Linux `config.sh` takes the `libz3` and `libz3java` that SQLution ships
  in `sqlution/lib`; `setup.sh` downloads them only for macOS.
- **Node.js.** Only LASSO's PGlite needs it, 18 or later with npm. The machine `setup.sh` ran on
  had Node.js 22 already, so the `nodejs npm` of the line above has not been tried.
- **A SQLution checkout from before its pin moved.** `setup.sh` leaves a tool's directory that is
  already there as it is, and says so when it is at another commit. `run_sqlution.sh` and
  `make_cases_sqlution.py` refuse such a checkout: remove `$TOOLS/SQLution` and run `setup.sh`
  again, which clones the pinned commit, applies the patch and builds it.
- **A ParSEval from before its pin moved.** The pin went from v1.0.1 to v1.1.0, which is another
  program: a new repository history, a new `disprove`, psycopg 3 where v1.0.1 had SQLAlchemy.
  `run_parseval.sh` refuses v1.0.1's checkout and its venv: move `$TOOLS/ParSEval` and
  `$TOOLS/parseval-venv` away (or remove them) and run `setup.sh` again. A `parseval.jsonl` that
  v1.0.1 wrote is not continued either way: `run_parseval.sh` resumes whatever file is there, so
  start v1.1.0 in a new `WORK` or without the old file.

### On many cores

On a machine with tens of cores `run.sh` is the wrong tool. `J` pairs at once share whatever cores
are free, and a JVM sizes its compiler and collector threads for the whole machine, so the solvers
that start one for every pair lose answers to each other. `run_slots.sh` gives every pair cores of
its own:

```sh
SETS="literature calcite spider sparksql sparksql_eq leetcode" sh run_slots.sh ~/runs/pass1
```

- **Slots.** `slots.py table` cuts the machine into slots of `SLOT_CORES` physical cores (2) with
  their hyperthreads, each on one NUMA node, and keeps `SLOT_RESERVE` cores (2) of each node for the
  system, the MySQL server and the script. A slot is a cgroup: its CPUs, `SLOT_MEM` of memory (16G),
  no swap. While the slots run, everything else on the machine is confined to the reserved cores.
  This needs cgroup v2 and sudo; `SLOT_PIN=taskset` pins the cores only.
- **Slices.** Each set's pairs are dealt to the slots at random (`SLOT_SEED`), so the slots finish
  together. With `SAMPLE`, LeetCode's sample is what is dealt.
- **Steps.** sqleq-fuzz, then each solver: every slot runs the step on its slice, one pair at a
  time, with the runner `run.sh` uses, and the next step starts when every slot is done. A solver's
  neighbours are then the same solver.
- **The rest, once.** `merge_slots.py` joins the slots' results and checks that every pair has one
  row for every solver. `run.sh` (`STEPS="replay tables"`) replays the counterexamples and writes
  the tables and the page under `PASS/merged`. `provenance.py` writes `PASS/provenance.json`: the
  machine, the slots, every pin, and for each step its seconds and each slot's peak memory and OOM
  kills.

It resumes where it stopped. A machine that was paused in the middle of a step spoils that step's
timings: the script stops and names the step, and `REDO="calcite.cvc5" sh run_slots.sh PASS` runs
it afresh. `sh run_slots.sh --release` gives the machine its cores back after a crash.
`stability.py PASS PASS...` compares passes: the pairs a solver answers in one and not in another.

Each slot runs with `J=1`, which a plain `J=...` in `config.local.sh` would override (see above).

## Outputs, under `$WORK` (default `target/verieql-comparison`)

| path | what |
|---|---|
| `verieql/SET/` | the case files (`cases/`, and `cases-mysql/` where MySQL judges the set), `digests.json`, `manifest.jsonl`, VeriEQL's published `SET.out`; for SQLution's sets, `SET.out` is the pairs in VeriEQL's format, and `left_out.json` the ids left out |
| `runs/SET/` | one file per solver (`cvc5.jsonl`, `sqlsolver_original.csv`, `verieql.jsonl`, …); per source of counterexamples, `witnesses-NAME.jsonl` and its replay `replay-NAME.jsonl`; `engine-accepts.jsonl`; beside the last two, `.meta.json` with the engine's version and settings |
| `data/summary.txt` | the tables as text; `summary.json` and `cactus.json` as data |
| `report/index.html` | the page, with `report/cactus.json` |

## Licenses

| what | license | here |
|---|---|---|
| VeriEQL, its code and its benchmarks | CC BY-NC-SA 4.0 (non-commercial) | downloaded at run time, never committed; the page names pairs by case file only |
| Spider (its queries and schemas), in SQLution's checkout | CC BY-SA 4.0; DAIL-SQL's predictions Apache-2.0 | read from the checkout at run time, never committed; pairs named by case file only |
| SQLution's Spark SQL sets | Apache-2.0: SQLSolver's pairs, from Apache Spark's tests, and SQLution's mutants | the same |
| SQLSolver | Apache-2.0 | cloned by `setup.sh`; `patches/` is our reader for sqleq's case files |
| QED's prover and parser | MIT | cloned by `setup.sh` |
| Polygon | CC BY 4.0 (its Zenodo artifact; the GitHub repository has no licence) | downloaded by `setup.sh` |
| SQLution | Apache-2.0 (its own code; the checkout also holds VeriEQL's, Polygon's and benchmark data under their own licences) | cloned by `setup.sh`; `patches/` is our reader for sqleq's case files |
| SQLWitness | Apache-2.0 | cloned by `setup.sh` |
| ParSEval | none stated at the pinned commit (v1.1.0 has no licence file and names none in `pyproject.toml`); v1.0.1 was Apache-2.0 | cloned by `setup.sh`; nothing of it is in this repository |
| LASSO | Apache-2.0 (its own code; the repository also holds other tools and benchmark data under their own licences, which `setup.sh` does not fetch) | fetched by `setup.sh` |
| PGlite, for LASSO | Apache-2.0 | installed by `setup.sh` with npm, from `lasso-pglite/package-lock.json` |
| SPES | Apache-2.0; z3 4.6.0, which it is built against, MIT | cloned and downloaded by `setup.sh` |
