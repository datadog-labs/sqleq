# Comparing the tools: the engines that judge an answer

A comparison of SQL-equivalence tools is only as good as what decides who is right. This directory
holds that part: it replays a counterexample on a real database engine, the one the benchmark's
queries were written for, and says whether the two queries differ there. It is the first piece of
the harness tracked in [#405](https://github.com/datadog-labs/sqleq/issues/405).

```sh
# is this counterexample real on the suite's own engine?
python3 -I bench/compare/validate.py --suite leetcode --cases cases/ witnesses.jsonl out.jsonl
# which pairs does the engine take at all?
python3 -I bench/compare/engine_accepts.py --suite leetcode --cases cases/ accepts.jsonl
```

Why the engine matters: the same text can be equivalent on one database and not on another. To
MySQL `1 / 2` is `0.5000` and a NULL sorts first; to PostgreSQL `1 / 2` is `0` and a NULL sorts
last. `tests/test_engines.py` runs such pairs on every engine and expects different answers.

## The input: a case file

Every tool of the comparison starts from one file per pair, the one `sqleq-check` reads
([docs/check.md](../../docs/check.md)): a comment block, the schema as `CREATE TABLE` statements,
and two queries.

```sql
-- dialect: mysql

CREATE TABLE `shops` (`id` INT NOT NULL, `city` VARCHAR(255), PRIMARY KEY (`id`));
SELECT city FROM shops;
SELECT DISTINCT city FROM shops;
```

The last two statements are the pair. The schema is written in the spelling of the engine that
judges it. `lib/casefile.py` reads the file, and `lib/sqltext.py` cuts it into statements by the
dialect's own quoting; text that does not lex is refused, never cut by a guess.

## `validate.py`: one counterexample, one answer

Each input line names a case and gives the rows a tool says tell its two queries apart, as single
`INSERT` statements (`[]` is the empty database):

```json
{"case": "175/00012.sql", "witness": ["INSERT INTO shops VALUES (1, NULL)"], "tool": "a-tool"}
```

Each output line repeats the input's other fields and adds `outcome` and `detail`:

| outcome | meaning |
|---|---|
| `differ` | the two results differ as bags, or in their number of columns |
| `differ-in-order` | one bag, both queries end in an `ORDER BY`, and the two lists differ however the rows are stored |
| `equal` | one bag |
| `breaks-constraint` | the engine refuses a row for a key, a `NOT NULL` or a `CHECK`, or a row refers to no parent row |
| `not-loadable` | the rows are no rows of this schema: another table, a value of no such type, something that is not one `INSERT` |
| `schema-fails` | the engine refuses the case's schema |
| `query-fails` | a query fails on the loaded rows, or runs past the time limit |
| `incomparable` | both queries run, and the engine cannot compare their columns (an integer against a text) |
| `nondeterministic` | a query's rows, or the comparison, change with the order the rows are stored in |
| `no-case` | the file is not a case |

Only `differ` says the pair is not equivalent on that engine.

- **The engine compares the results itself**, by its own equality: `2.0` is `2.00`, and a NULL
  matches a NULL. Nothing is compared as printed text.
- **Rows are stored twice, in the order given and in reverse.** A `LIMIT` with no `ORDER BY`, or a
  sort with ties, can return other rows the second time, and then the counterexample confirms
  nothing. This is a probe: it catches what depends on the order rows went in, and proves nothing
  about a query that passes.
- **A reference is counted by a query once every row is in**, so rows may come in any order. It is
  not counted when neither query names its parent table and that table has no `CHECK` and no
  reference of its own: such a parent can always be given the rows its children need.

`out.jsonl.meta.json` records the engine, its version and the settings it ran under.

## `engine_accepts.py`: which pairs an engine takes

Each case's schema and both queries run on empty tables. A pair the reference engine rejects
cannot be refuted there, so a proof of it is one nothing can check, and such pairs are counted
apart. The output has the engine's error for the schema, or for each query it rejects. A file
that is not a case is reported as `no-case`: it does not lex in the suite's dialect, or it does
not end in two single queries (a `;` inside one of them, a pair of `UPDATE`s).

## The engines

| engine | which | how it is reached | what is pinned |
|---|---|---|---|
| `postgres` | PostgreSQL 17 | a cluster of its own, started for the run and thrown away; binaries from `$SQLEQ_PG_BIN`, `$PG_BIN` or `PATH` | `--locale=C`, UTF8, time zone UTC. The clock is not pinned |
| `mysql` | MySQL 8.4 | a server that is already up: `$BENCH_MYSQL_CLIENT` (a `mysql` client's whole command line) or `$SQLEQ_MYSQL_URL` | the session `sqleq-fuzz --engine mysql` pins ([docs/fuzz.md](../../docs/fuzz.md#the-mysql-engine)): default `sql_mode`, `utf8mb4_0900_bin`, UTC, the clock at 2020-01-02 12:00:00 |
| `sqlite` | the SQLite that Python links | a database in memory | foreign keys off, each reference counted by a query |

A server of another version is refused unless `--any-version` is given: the semantics move between
series. **The MySQL server is someone's.** Point the harness at one that is yours to lose. It
creates and drops databases named `bench_cmp_…`, and sends only `CREATE TABLE`, `CREATE INDEX`,
`ALTER TABLE` and `DROP TABLE` as a schema and single `INSERT`s as rows.

## The suites

[`suites.toml`](suites.toml) names the engine that judges each suite: LeetCode on MySQL, Spider on
SQLite, sqleq's pinned pairs each on their own, and the others on PostgreSQL. A suite written for
an engine that is not here (Calcite, Spark SQL) is judged on PostgreSQL 17, which is a choice and
not a fact about the suite. `--engine` replays on a second engine, to find the pairs on which the
engines agree.

## What is not here yet

- **The tools.** The eleven solvers of [`bench/verieql-comparison/`](../verieql-comparison/README.md)
  are not run from here. Its replay and its tables do go through `validate.py` and
  `engine_accepts.py`, on the engine `suites.toml` names for each set, Spider excepted: its case
  files are not yet written for SQLite. [`bench/suite/`](../suite/README.md) runs the tools over
  the benchmark suite, whose own `check/validate.py` replays their counterexamples.
- **Floats.** A `FLOAT` or `DOUBLE` result is compared exactly, by the engine. `sqleq-fuzz` compares
  them to a tolerance, because a sum's last digits depend on the order it is added in.
- **Constraints a `CREATE TABLE` cannot state.** A counterexample is checked against the schema as
  the case file has it.

## Tests

```sh
python3 -I bench/compare/tests/test_sqltext.py    # no engine
python3 -I bench/compare/tests/test_engines.py    # SQLite always; PostgreSQL and MySQL where they are named
python3 -I bench/compare/tests/test_commands.py   # the two commands from end to end, on SQLite
```

Standard library only, Python 3.11 or later.
