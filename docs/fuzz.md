# sqleq-fuzz

A **license-clean concrete differential tester** — the `fuzz` axis of `sqleq`, and the only axis
that can *refute*. It is a SQL non-equivalence disprover, and so also an independent
oracle/soundness check on the axes that prove under the same parameter binding it tests:
`sqleq-solver` (a Rust rewrite of SQLSolver) and `sqleq-cvc5`. The approach has already earned
its keep: an earlier prototype of it found a genuine soundness bug in the
[QED](https://github.com/qed-solver/prover) prover, an axis at the time.

It is normally run through [`sqleq-check`](check.md), as `--axes fuzz` or beside
the provers under `--portfolio`; the [Usage](#usage) below is for running it on its own.

## What it does

For a query pair `(A, B)` under a schema, it repeatedly:

1. generates a small **valid** random database instance — honouring `NOT NULL` and *every* `UNIQUE` /
   `PRIMARY KEY` / `UNIQUE INDEX`, wherever the DDL states it — with every table at full size in most
   trials and empty or nearly so in the rest;
2. binds `$N` parameters to random typed values, **consistently across A and B**, biasing each param
   toward a value that actually occurs in the column it is compared against (so equality filters
   match rows) — but only where that consistency is something the row supports, see
   [Parameter binding](#parameter-binding-is-an-assumption-not-a-given) below; and, on the
   Postgres engine, binds one parameter at a time to NULL in a last block of trials
   ([A parameter may be NULL](#a-parameter-may-be-null));
3. sets the clock (`now()`, `current_*`) to one instant per trial and skips truly nondeterministic
   functions;
4. runs both statements on **PostgreSQL 17**, in a private cluster it starts for the run (see
   [Engines](#engines)) — or, with `--engine duckdb`, on DuckDB, as DuckDB evaluates them, or,
   with `--engine mysql`, on a MySQL 8.4 server, as MySQL does ([The MySQL engine](#the-mysql-engine)),
   or, with `--engine sqlite`, on SQLite 3.55.0, as SQLite does ([The SQLite engine](#the-sqlite-engine));
5. compares the outputs as **sorted multisets** (bag semantics). Where the two results are the
   same rows and a query ends in an `ORDER BY` on columns it returns, the PostgreSQL and the
   MySQL engine then compare the two lists by those columns: the same rows in an order the other
   query's `ORDER BY` rules out are a counterexample of their own, `NOT-EQUIVALENT-ORDER`. Where
   the two results are not shown to come in one order, finding none is said as
   `NO-COUNTEREXAMPLE-UNORDERED`
   ([The order of the rows](#the-order-of-the-rows)). `SELECT` compares the result set; `UPDATE`/`DELETE`/`INSERT` compares final table state,
   and the returned rows as well when both sides carry `RETURNING`. A query one of whose `WITH`
   bindings writes (`WITH w AS (UPDATE … RETURNING …) SELECT …`) compares both, its rows and the
   final table state, on the PostgreSQL engine. A pair with no one observable
   to compare — a query against a mutation, `RETURNING` on one side only, or an `EXPLAIN` — is
   reported `NOT-COMPARABLE` instead of run, and so is a pair the engine cannot evaluate faithfully
   (see [Engines](#engines) and the rules below).

Any difference on a valid, deterministic instance is a **sound counterexample** ⇒ the pair is
**non-equivalent**. This is a disprover: it can show non-equivalence (with a witness), never prove
equivalence. The rows are the server's, so a statement the server itself is known to compute
wrongly is not run for a verdict ([the rules below](#soundness-rules-a-false-positive-is-a-bug)
name the one such shape).

## Engines

`--engine postgres`, the default, runs both statements on PostgreSQL itself, so there is nothing
to emulate: what Postgres computes is the answer. `--engine duckdb` runs them on DuckDB instead, as
DuckDB evaluates them: nothing makes DuckDB compute what Postgres computes, so a DuckDB
counterexample shows the two statements differ under DuckDB, not that they differ under Postgres
(DuckDB binds `->>` looser than `AND`, reads a bare `float` as a 4-byte `REAL`, divides integers as
floats, and has no name for many Postgres functions). It also builds its tables from its own reading
of the DDL, which enforces `NOT NULL`, primary keys and unique constraints but not `CHECK` or
`FOREIGN KEY` constraints, and has no table inheritance: a pair over a table that `INHERITS`
another, or that another inherits from, is `NOT-COMPARABLE` there. Its output always says
`engine: duckdb`, and `sqleq-check` never runs it. `--engine mysql` runs them on a
MySQL server, as MySQL reads them; it has a section of its own, [The MySQL engine](#the-mysql-engine).
`--engine sqlite` runs them on the SQLite that is compiled into the binary, as SQLite reads them:
[The SQLite engine](#the-sqlite-engine).
An engine that is not in the build, or that has no server to run on, is an error: no engine stands
in for another.
The Postgres engine starts a private PostgreSQL 17 cluster for the run — from `$SQLEQ_PG_BIN`, else
the PostgreSQL the build fetched (a digest-pinned prebuilt PostgreSQL 17 for Linux and macOS on
x86_64 and arm64, unless `SQLEQ_PG_DOWNLOAD=0`) if it runs there, else the `postgres` on `PATH`; any
other major version is refused — serves it on a unix socket in a fresh
temp directory, and stops and removes it when the run ends (or when the process is killed). The
first run builds a template cluster under `$SQLEQ_PG_CACHE` (default `~/.cache/sqleq`); every later
one copies it. `$SQLEQ_FUZZ_ENGINE` sets the default for a run that names no `--engine`.

A pair file says what it is written in, in a `-- dialect: <name>` line in the comment block it
opens with, and `file` mode reads it ([check.md](check.md#a-pair-written-in-mysql) has the
header's rule): the pair runs on that dialect's engine, `mysql` for `-- dialect: mysql` and
`sqlite` for `-- dialect: sqlite`, with no `--engine` and whatever `$SQLEQ_FUZZ_ENGINE` is. The
variable is a default, set for no file in particular, so the header wins over it without a word;
a header that names PostgreSQL leaves `duckdb` in force, since DuckDB runs PostgreSQL's pairs.
`--engine` is a statement about the pair, as the header is: `--engine` for another dialect than
the header's is a usage error, exit 2, that names both, and nothing is run. A header that names a
dialect no engine reads (`spark`, `calcite`, `cockroach`, `tsql`, `standard`) is an error unless
`--engine` says where to run the pair. `csv` and `row` read a corpus, which has no header.

`sqleq-check` always names an engine, from the dialect of the pair and from nothing else:
Postgres, MySQL for [a pair written in MySQL](check.md#a-pair-written-in-mysql), or SQLite for
[a pair written in SQLite](check.md#a-pair-written-in-sqlite). It never names DuckDB.

How the Postgres engine differs from the DuckDB one:

- **The DDL runs as written**, once per pair, inside a transaction rolled back at the end, so every
  constraint it declares — `CHECK` and `FOREIGN KEY` included, which the DuckDB engine does not
  read — is Postgres's to enforce, and a generated row Postgres refuses is not in the instance.
  Captured DDL is made to run only in ways that add no constraint: a schema it names is created, an
  unqualified table that the rest of the DDL names by one schema is created there (a schema in which
  the DDL creates a table of that name itself does not count: an unqualified `t` beside an `s.t` is
  `public.t`), a table the queries name by one other schema is moved there, a type nothing declares
  is read as `text`, and a column default that calls a function nothing declares is dropped. The
  last two are reported as a `caveat`, since a verdict then rests on more than the DDL says. Where
  the build's `uuid-ossp` cannot load, its functions are defined under their own names instead:
  `uuid_generate_v4()` and the time-based `uuid_generate_v1()` and `uuid_generate_v1mc()` draw a
  fresh random uuid (no pair can depend on which), and `uuid_generate_v3()`, and
  `uuid_generate_v5()` where pgcrypto loads, are computed exactly. A pair no trial could run after a
  default calling a function of such an extension was dropped is `NOT-COMPARABLE`, naming it.
- **The rows are rows of the tables the DDL leaves.** Once the DDL has run, each table's rows are
  generated from Postgres's catalog: its own columns under their own names, every one filled, and
  `NULL` in some rows exactly where Postgres admits a `NULL`. Whatever the DDL did on the way —
  a `DROP NOT NULL`, a `RENAME COLUMN`, a `CREATE TABLE … (LIKE …)`, a `DO` block — is what the
  catalog holds. Every table that `INHERITS` from one the queries read gets rows too, since a scan
  of a table reads its children's. So does every table one of those references through a
  `FOREIGN KEY`, and each table that one references in turn, as the catalog holds the constraints
  once the DDL has run: Postgres accepts a row only where the row it references is there, so a
  referenced table left empty would keep out every row that holds a reference, which is every
  row where the reference is `NOT NULL`. These tables are drawn after all the others, so a pair
  with none draws what it always drew, and every instance is loaded with a referenced table
  before the ones that reference it. No statement names them: a counterexample shows their rows,
  and they are not among the tables a mutation's result is compared on, nor among the ones whose
  defaults and triggers are looked at. The cut and tie rules below read the keys Postgres enforces on
  every statement (not partial, not deferred), and a table that others inherit from has none for
  them, since its key does not bind its children's rows.
- **Each `$N` is typed as Postgres types it.** Both statements are prepared, and each placeholder
  gets the type Postgres infers for it — with the column the heuristics link it to declared as a
  hint where Postgres cannot infer one — and one type across the pair: a side that leaves `$N`
  untyped, or that Postgres merely reads as `text` (`SELECT $1 AS x`), takes the other side's type;
  a side that casts it keeps its cast. A `$N` that is an array on one side and a scalar on the
  other is `NOT-COMPARABLE`, unless the pair is one the gather rule binds
  ([below](#the-gather-rule)). Values are still written into the statement, cast to that type,
  rather than bound as parameters: captured SQL writes a `$N` where no parameter may stand
  (`interval $1`).
- **Rows are compared under Postgres `=`.** Bags whose text is the same are the same; two bags of
  one size whose text differs are compared again in Postgres, so `1.0` and `1.00` are one value
  while their text is not. A column whose type has no `=` (`json`, `xml`, `point`, ...) is compared
  by its text, since no two such values are one under `=`: `true` and `1` are two `json` values.
  Each value is read back whole: a `char(n)` result as a `bpchar` and a `bit(n)` one as a
  `varbit`, since the type's own name with no length is `character(1)` or `bit(1)` to a cast, and
  would keep one character or one bit of it. `char(n)`'s `=` still ignores trailing spaces.
- **The clock is an input of each trial.** Every read of it, in both statements and in the DDL's
  column defaults, reads one instant the trial sets: in turn, one before every generated date and
  timestamp (1970), one among them (a generated timestamp, read off the generator's domain), and
  one after them (2100). Against the first and last, a comparison with the clock holds for every
  generated row that is not at an infinity or for none, so a side that drops one is seen; against the middle one, `<` and
  `<=` differ. A counterexample names its clock. Each sequence is reset before each side that can
  write.

### The MySQL engine

`--engine mysql` runs a pair of `SELECT` statements on MySQL and reads them as MySQL does. Its
verdict is a claim about **MySQL 8.4, under its default `sql_mode` and the binary collation
`utf8mb4_0900_bin`**, and about nothing else. The same text can be equivalent to one database and
not to the other: to MySQL `1 / 2` is `0.5000` where Postgres has `0`, `a || b` is `a OR b`, a
`NULL` sorts first, a condition is the number `1` or `0`, and a string compared with a number is
compared as a number, so `'1.0' = 1`. `tests/fuzz/mysql_engine.rs` runs such pairs on both engines.
It is the `mysql` feature, off by default. `sqleq-check` runs it on a pair written in MySQL
(`-- dialect: mysql`, [check.md](check.md#a-pair-written-in-mysql)) and on no other.

- **The server is one that is already up**, named by `SQLEQ_MYSQL_URL`
  (`mysql://user:password@host:port`). MySQL has no small build to fetch and takes seconds to
  start, so the engine does not start one. It must be a MySQL 8.4, since the semantics move
  between series, with `lower_case_table_names = 0`, so a table's name is its name to the letter;
  any other server is refused. The account creates and drops databases named `sqleq_fz_…`. The
  engine never repeats the URL, which holds a password. For one on this machine:
  `docker run -d -e MYSQL_ROOT_PASSWORD=… -p 127.0.0.1:3306:3306 mysql:8.4`.
- **The session is pinned.** Every setting a statement's meaning rests on is set to its 8.4
  default on each connection, whatever the server was started with: the `sql_mode` written out
  in full (`ONLY_FULL_GROUP_BY` and the strict mode are on, `PIPES_AS_CONCAT` and `ANSI_QUOTES`
  are off), `utf8mb4` and `utf8mb4_0900_bin` for the connection, the time zone at UTC,
  `div_precision_increment`, `group_concat_max_len`, `default_week_format` and the rest
  (`PINNED` in `src/fuzz/my.rs`). A `SELECT` is given ten seconds; one that runs longer is the
  pair's `ERROR`.
- **A pair is given two minutes, and any statement one.** The ten seconds are MySQL's to keep,
  and it keeps them for a `SELECT` alone: a `CHECK` that takes a minute to evaluate holds up
  every `INSERT`. So the engine waits sixty seconds for any answer, five for a lock, and stops
  a pair's trials after two minutes; the verdict is then of the trials that were run, and its
  `partial` line says so. A statement that was not answered in its minute is the pair's `ERROR`.
- **A connection that is lost is opened again.** The pair it was lost under is tested again,
  once, on a new connection, and the session of the old one is killed and its database dropped.
  If no connection can be opened the pair is an `ERROR`; in a batch that worker stops, the rows
  it did not reach are left without a verdict, and the run fails saying how many.
- **Strings are compared by identity.** Under `utf8mb4_0900_bin`, which does not pad, `'a'`,
  `'A'` and `'a '` are three values, as they are to Postgres. Under MySQL's own default collation
  (`utf8mb4_0900_ai_ci`) they are fewer, and a `DISTINCT` or a `GROUP BY` then returns whichever
  spelling it met first, which nothing determines. So each pair's database is created with the
  binary collation; a column that ends up with another one (a `COLLATE`, or a `CHARSET` without
  one, in its DDL) makes the pair `NOT-COMPARABLE`, and so does a statement that names a
  collation or a character set (`COLLATE`, `CONVERT(… USING …)`, `_latin1'…'`, `N'…'`), or
  whose strings get another one unnamed: `CAST(… AS NCHAR)` is `utf8mb3_general_ci`, under which
  `'a' = 'A'`, and the string of a JSON value (`->`, `->>`, the `JSON_…` functions) is compared
  with padding. A pair equivalent here can still differ under a case-insensitive collation, and
  the reverse.
- **Only a `SELECT` over the pair's own tables is run.** The server is someone's, and the
  account may be its root. Each DDL statement must parse as a `CREATE TABLE`, `CREATE INDEX`,
  `ALTER TABLE` or `DROP TABLE` that names no other database, no variable, no file's place on
  the server and no other table to copy; each side must parse as one `SELECT` over tables and
  functions named without a database, with no `INTO`, no locking clause, no `?`, no `@variable`,
  no `/*! … */` and no optimizer hint, and no `TABLE t`, which reads a table no check on a
  `SELECT`'s tables sees. Anything else is `NOT-COMPARABLE` and nothing of it is
  sent. What is sent goes through `PREPARE`, which takes one statement, so that a side is one
  statement is MySQL's own reading too. Each instance is read by statements prepared for it:
  MySQL 8.4 may return other rows the second time it runs a prepared statement than the first (a
  `WITH` query read in `FROM` and under `NOT IN` loses some). So there are no mutations, no parameters, and no views,
  routines or triggers on this engine.
- **Only a function known to be one of its arguments is called.** A server has functions of its
  own registering (a default MySQL 8.4 has `asynchronous_connection_failover_add_source` and
  its like, which write to the server), and a plugin adds more. So a call is checked against a
  list of MySQL 8.4's built-in functions that return what their arguments determine
  (`KNOWN_FUNCS` in `src/fuzz/my.rs`); a function that is not on it is `NOT-COMPARABLE`. A
  name is a call whatever quotes it is in: `` `rand`() `` is `RAND()` to MySQL, and
  `NONDET-SKIP` here.
- **A side is read as MySQL reads it, or not at all.** What the engine reads of a statement
  (its conditions, for the rows a `LIMIT` may choose among) it reads off sqlparser's tree, and
  two operators bind there as they do not in MySQL. `||` is MySQL's `OR`, so the parser is
  handed `OR` in its place, and the server the text as written. `XOR` binds between `AND` and
  `OR`, where sqlparser has no operator, so a side with one is `NOT-COMPARABLE`. So is a side
  nested more than 1024 levels deep, which no walk of the tree is given the stack for.
- **One database per pair.** MySQL commits at each DDL statement, so the schema cannot be rolled
  back; the pair gets a database of its own, dropped when the pair is done. One a killed run
  left behind is dropped by the next run: a session holds a named lock while it lives, and a
  database whose lock is free has no owner.
- **The DDL runs as written, and the rows are MySQL's to accept.** The tables are read back from
  `information_schema`, rows are drawn for every one of them, the tables a foreign key
  references first, and a row MySQL rejects (a key, a `CHECK`, a foreign key, a value the strict
  mode will not store) is left out. An `ENUM` column is drawn from its labels. Each trial is a
  transaction rolled back, so a table that is not InnoDB is `NOT-COMPARABLE`. A `caveat` line
  says when no generated row of a table was accepted.
- **The values.** The small domains of the other engines, then, in another `--trials / 4` trials
  each, the literals the pair compares a column with (a number's text too, for a string column)
  and the values MySQL treats as no ordinary one: a negative number and a fraction, the empty
  string, an upper-case letter and a trailing space, the strings `'1'`, `'01'` and `'1.0'`, a
  letter of two bytes (`LENGTH` is not `CHAR_LENGTH`), the last date and timestamp a type holds,
  a negative `TIME`. Where the schema has a `CHECK` that holds a column against constants, or a
  foreign key, a last `--trials / 4` trials draw by them
  ([Rows the schema's constraints let in](#rows-the-schemas-constraints-let-in)).
- **The clock is an input**, as on Postgres: `SET timestamp` holds `NOW()`, `CURDATE()`,
  `UNIX_TIMESTAMP()` and every other reading of the statement's start to one of three instants in
  turn (1970, 2020-01-02 12:00:00 among the generated values, 2037). `SYSDATE()` reads the real
  clock whatever is set, so it is `NONDET-SKIP` with `RAND()` and `UUID()`.
- **Rows are compared under MySQL's own equality.** Bags whose text is the same are the same.
  Two of one size whose text differs are compared by MySQL: `(A) EXCEPT ALL (B)` and the
  reverse, on the instance as loaded, so `2.0` and `2.00` are one value and nothing takes a
  round trip through text. The columns compare at the type MySQL's set operations give them,
  which for a number against a string is a string: `1` and `'1.0'` are two values there.
- **A `FLOAT` or a `DOUBLE` is compared as a number, to a tolerance.** Neither its text nor
  `EXCEPT ALL` compares it as `=` does, or as one computation in two orders needs: `-0` is sent
  as `-0`, is another row to `EXCEPT ALL`, and equals `0`; and a sum, an average or a variance
  is accumulated in the order the rows are read in, which two statements need not share, so
  `VAR_POP` over `1, 2, 1` is `0.2222222222222222` and over `1, 1, 2` it is
  `0.22222222222222224`. Two values of such a column are one when they are within a billionth
  of the larger of them, or of 1 where both are smaller, and a NULL is one with a NULL alone.
  The other columns of such a result are still MySQL's to compare, where the floats of the two
  results are the same to the digit; where they are not, and another column differs too, the
  trial is `uncomparable`. A difference smaller than the tolerance is not reported.
- **A choice among tied rows is no difference**, by the rules [below](#soundness-rules-a-false-positive-is-a-bug),
  with two of MySQL's own. An equality between a string and a number fixes neither (`s = 1`
  holds for `'1'`, `'01'` and `'1.0'`), so it makes no row a single row and no order total.
  And `GROUP_CONCAT` in an order its own `ORDER BY` does not settle, `ANY_VALUE`,
  `JSON_ARRAYAGG` and `JSON_OBJECTAGG` leave only the number of rows to compare where the
  statement's select list alone reads them, and `NONDET-SKIP` anywhere else: in a subquery of
  the select list too, whose value a `GROUP BY` can name.
- **A value MySQL chose of a group is no difference.** Under `ONLY_FULL_GROUP_BY` MySQL returns
  a column a query does not group by where an equality of its conditions makes the column a
  function of the grouped ones, and takes an equality that converts for one:
  `SELECT s FROM t WHERE s = k GROUP BY k` is accepted, `'a'`, `'b'` and `'0'` all equal the
  number `0`, and which of them the group returns is the plan's. The engine does not follow a
  dependence through aliases, derived tables and subqueries; it reads the statement as a whole,
  and wide. A pair is `NONDET-SKIP` when some level of a side is grouped and names, outside its
  aggregates, a column that its `GROUP BY` does not list as written (a dependence on a key is
  one such, and so is a column a subquery of the select list names), *and* some `=`, `<>`,
  one-element `IN` or `BETWEEN` in a `WHERE` or an `ON` of that side compares a column with what
  it is not known to compare with as it is, or a join is `NATURAL` or `USING` such a column.
  Known to compare as they are: two values of one family (numbers, strings, dates, timestamps,
  times), a string or a temporal column and a quoted string. A column is known by its name
  alone: a name is of a family where every column of the pair's tables called it is, and
  everything the statement gives the name to (an alias, a derived table's or a CTE's column
  list, an arm of a set operation). What a name is given to is read off the way it is written,
  by the types MySQL 8.4 answers with: `MIN`, `MAX`, `LAG` and `LEAD` of a value are of its
  family, as are a `CASE`, an `IFNULL` or a `COALESCE` over one family; a count, a sum, a rank,
  a comparison and any arithmetic are numbers, `d + 1` of a date too; a `DATE` moved by an
  interval of whole days is a `DATE`; a subquery that is a value is its column's. Anything else
  is of no family, and so is a name that has to be quoted, which may be the text MySQL named an
  item by. An equality with an expression that names a table of its own level is none MySQL
  takes, and is passed over. A side MySQL does not take at all is an `ERROR` before any of
  this is asked.

What it does not do yet: sqlparser's MySQL dialect does not parse an infix `MOD`, `!`, `LOCK IN
SHARE MODE` or a trigger's body, so a pair that uses one is `NOT-COMPARABLE`. And the last digits
of a sum of `FLOAT` or `DOUBLE` values are no difference only where the sum is what is returned:
a statement that rounds one, or holds one against a bound (`HAVING SUM(f) > 0.3`), can still
answer differently in two orders, as on the other engines. The generated values of such a column
are sums of halves, which add up exactly in any order, so it takes a literal of the pair or an
arithmetic of its own (`SUM(f / 3)`) to get there.

### The SQLite engine

`--engine sqlite` runs a pair of `SELECT` statements on SQLite and reads them as SQLite does. Its
verdict is a claim about **SQLite 3.55.0, with foreign keys enforced and every other setting as
SQLite ships it, on rows of the kinds their columns declare**, and about nothing else. The same
text can be equivalent to one database and not to another: to SQLite `7 / 0` is NULL where
Postgres raises an error, `LIKE` does not tell `a` from `A`, a NULL sorts first, a condition is
the number `1` or `0`, `"x"` is the string `'x'` where no column is called `x`, a column of
strings is compared with a number as text (`s = 1` holds for `'1'` and not for `'01'`), and a
query may return a column it does not group by. `tests/fuzz/sqlite_engine.rs` runs such pairs on
both engines. It is the `sqlite` feature, off by default. `sqleq-check` runs it on a pair written
in SQLite ([check.md](check.md#a-pair-written-in-sqlite)), and the frontend's SQLite dialect is a
claim about the same database ([SOUNDNESS.md](SOUNDNESS.md#a-pair-written-in-sqlite)). The engine
runs far more of SQLite than the frontend reads: it needs no plan.

- **The engine is compiled in.** SQLite's own source, at 3.55.0, is built with the crate (the
  `rusqlite` crate's `bundled` source) and linked into `sqleq-fuzz`. There is no server to start
  or to name, nothing is downloaded, and the engine is the same on every machine; a build that
  links another SQLite is refused. It is compiled with SQLite's mathematical functions
  (`SQLITE_ENABLE_MATH_FUNCTIONS`), as the SQLite shell and the distributions' packages are.
  The crate leaves them out unless the build asks, and `.cargo/config.toml` asks, through
  `LIBSQLITE3_FLAGS`: a build made outside the repository, or with a `LIBSQLITE3_FLAGS` of its
  own in the environment, has to carry `-DSQLITE_ENABLE_MATH_FUNCTIONS` itself, and the engine
  refuses to run on a SQLite compiled without it. Each pair runs in a database of its own, in
  memory, that is gone with the pair. The feature needs Rust 1.89, one release above the
  crate's own floor: that is `rusqlite`'s.
- **The settings are pinned.** Every setting a statement's meaning rests on is set on each
  connection to the value SQLite ships with (`SETTINGS` and `PRAGMAS` in `src/fuzz/lite.rs`):
  a double-quoted string is read, `LIKE` ignores the case of ASCII letters, a `CHECK` is
  enforced, a scan runs forwards. One is not SQLite's default: foreign keys are enforced, as
  the crate that builds it has them. `PRAGMA case_sensitive_like` is never run, whichever way:
  running it makes SQLite register `LIKE` again, as a function it no longer knows to be one of
  its arguments.
- **Typed rows.** SQLite stores any value in any column. The engine draws, for each column, a
  value of the kind its declared type names, or NULL, and no other:

  | declared type | a row holds |
  |---|---|
  | a name containing `INT` | a 64-bit integer |
  | `REAL`, `FLOAT`, `DOUBLE` | a float |
  | `TEXT`, `VARCHAR(n)`, `CHAR(n)`, `CLOB` | a string of any length (SQLite enforces none) |
  | `DATE`, `DATETIME`, `TIMESTAMP` | a string that does not read as a number, which SQLite would store as one |

  The kind is found by SQLite's own rule for a type's name, in its order, so a `CHARINT` is an
  integer. A table with a column of any other type (`NUMERIC`, `DECIMAL`, `BOOLEAN`, `BLOB`,
  none) is `NOT-COMPARABLE`. What SQLite holds is read back after each load, and a value it
  stored as another kind ends the trial. So a counterexample is a database of typed rows, and
  `NO-COUNTEREXAMPLE` says nothing of a database that holds `'abc'` in an `INTEGER` column.
- **Only a `SELECT` over the pair's own tables is run.** Each DDL statement is a `CREATE TABLE`,
  a `CREATE INDEX`, a `DROP TABLE` or a `DROP INDEX`, and each side is one `SELECT`, with no
  parameter (`?`, `:x`, `@x`, `$x`). That is read off the text first, and then held by SQLite
  itself: its authorizer is asked about every table, function and action while a statement is
  compiled, and lets a side read the pair's tables and call the functions below, and the DDL
  create and drop tables and indexes of the pair's database. A view, a trigger, a virtual or
  a temporary table, a generated column, `CREATE TABLE … AS`, `ATTACH`, a `PRAGMA`, the schema
  tables, a table-valued function: none is run, and the pair is `NOT-COMPARABLE`. So is a
  statement that names a collation (`COLLATE`), and a side that names the `rowid` (or `oid`,
  `_rowid_`) where no column of every table declares that name: it is the order the rows were
  stored in. So there are no mutations, no parameters and no views on this engine.
- **Only a function known to be one of its arguments is called**: the scalar and window
  functions of `KNOWN_FUNCS` in `src/fuzz/lite.rs`, the mathematical ones of `MATH_FUNCS`
  (`CEIL`, `FLOOR`, `TRUNC`, `SQRT`, `POW`, `MOD`, `EXP`, `LN`, `LOG`, `PI` and the trigonometric
  and hyperbolic ones), the aggregates `AVG`, `COUNT`, `GROUP_CONCAT`, `MAX`, `MIN`,
  `STRING_AGG`, `SUM` and `TOTAL`, and the date and time functions. The mathematical ones are
  SQLite's own, with SQLite's answers: `CEIL` of an integer is that integer and no float, and
  `SQRT` of a negative number is NULL and no error. `EXP`, `LN`, `POW` and the trigonometric
  ones are the C library's, both sides of a pair run on the one library, and two floats that
  agree to one part in a thousand million are one value.
  A test lists every function this SQLite has and fails on one that is neither on a list nor
  left out by name, so a new SQLite cannot add one unseen. `random()` and `randomblob()` are
  `NONDET-SKIP`. `changes()`, `sqlite_version()` and the others that read the connection or the
  library are `NOT-COMPARABLE`, and so are the JSON, full-text and R-tree functions, which no
  pair has been checked against. A side that calls a function this SQLite does not have (`REGEXP`,
  which an application registers, or one an extension brings) is an `ERROR`, SQLite's own, with
  no `engine refused: …` line, since the application's SQLite may take it.
- **The clock is not read.** SQLite gives no way to hold it. A side that reads it
  (`CURRENT_DATE`, `CURRENT_TIME`, `CURRENT_TIMESTAMP`, `date('now')`, a date function with no
  time value, which means now, and one whose time value is `'subsec'` or `'subsecond'`, which
  means now as well and is a modifier in any other place) is `NOT-COMPARABLE`, and so is one
  that reads the machine's time zone (`'localtime'`, `'utc'`). Where the word is not in the text
  (`date(c)` over a column that holds `'now'`, `date('n' || 'ow')`, `'now'` followed by a NUL,
  where SQLite stops reading), the function itself refuses it: `date`, `time`, `datetime`,
  `julianday`, `unixepoch`, `strftime` and `timediff` are replaced, on the pair's connection, by
  ones that refuse those arguments and hand every other call to SQLite's own.
- **A side is cut and read as SQLite does.** `file` cuts the file into statements as SQLite's
  lexer does: `"…"`, `` `…` `` and `[…]` quote a name, `''` is the only escape in a string, and
  a `;` ends a statement whatever parentheses it is in. Text that SQLite and the parser may read
  two ways is refused: a `$…$` string, a string with a letter before its quote, a byte order
  mark inside a word. A side nested more than 1024 levels deep is `NOT-COMPARABLE`, as on
  MySQL.
- **The DDL runs as written, and the rows are SQLite's to accept.** The tables are read back
  from SQLite (`PRAGMA table_xinfo`, `index_list`, `foreign_key_list`), so a `PRIMARY KEY`
  column may hold NULL unless it says `NOT NULL`, is the `INTEGER PRIMARY KEY` that is the
  table's `rowid`, or is of a `WITHOUT ROWID` table. Rows are drawn for every table, the tables
  a foreign key references first, and a row SQLite rejects (a key, a `CHECK`, a foreign key)
  is left out, so every instance is one the DDL allows. A `caveat` line says when no generated
  row of a table was accepted. One table never has a row: a `FOREIGN KEY` that names no key of
  its parent is a table SQLite creates and then, with foreign keys enforced, compiles no
  `INSERT` into (`foreign key mismatch`).
- **The values.** The small domains of the other engines, then, in another `--trials / 4` trials
  each, the literals the pair compares a column with and the values SQLite treats in a way of
  its own. Of the literals: a number and its two neighbours for an integer column, the number,
  one less and one more for a float column, the text of a number for a string column, a day
  either side of a date, and what a `LIKE` or `GLOB` pattern is without its wildcards, in the
  case it is written in and in the other. A literal counts for a column where an expression of
  the column is held against it too (`a + b > 10`, `CAST(strftime('%Y', d) AS INTEGER) = 2014`),
  and where a `CHECK` of the DDL holds the column to it, which also gives the numbers two and
  three away, so that more than one value is on the side the `CHECK` allows. A part of a date
  stands for dates: `'2014'` for the first and last day of that year, one in between and the
  days either side of it, `'2014-05'` for the same of the month, two digits for a date of that
  month and of that day. A date column takes them from any literal it is held against, a
  string column from one an expression of it is held against (`substr(s, 1, 4) = '2014'`) and
  from a pattern, since the string `'2014'` is itself a value it may hold. After the trials
  that draw half their cells from these values comes a block of as many that draw nine in ten,
  since a query that puts three conditions on a row is met only by rows nearly all of whose
  cells are; with the default 120 trials that is 30 and 30, and 30 more on SQLite's own values,
  each block on a stream of random numbers of its own. Of SQLite's own: the two ends of the
  64-bit integers, where `+` turns into a float; a float that is no integer; strings that
  differ by the case of an ASCII letter or a trailing space, and the strings `'1'`, `'01'` and
  `'1.0'`; a leap day, the last date, and a date with and without a time. Where the schema has
  a `CHECK` that holds a column against constants, or a foreign key, a last `--trials / 4`
  trials draw by them alone: a held column from the values its `CHECK` accepts in every cell,
  and a foreign key from a row of the table it references
  ([Rows the schema's constraints let in](#rows-the-schemas-constraints-let-in)).
- **Rows are compared under SQLite's own equality.** SQLite has no `EXCEPT ALL`, so the two
  bags are compared by the engine, by SQLite's rule for `=`: the integer `1` and the float
  `1.0` are one value, a string is never a number (`'1'` is not `1`), and two NULLs are the
  same row, as they are to `DISTINCT`. Rows of two widths are not the same rows.
- **A float is compared as a number, to a tolerance.** A sum or an average of floats is
  accumulated in the order the rows are read in, which two statements need not share. Two
  floats are one value when they are within a billionth of the larger of them, or of 1 where
  both are smaller. A difference smaller than that is not reported. Rows with floats are paired
  off one to one where sorting does not line them up, in results of up to 512 rows; a trial with
  more is `uncomparable`.
- **A choice among rows is no difference**, by the rules
  [below](#soundness-rules-a-false-positive-is-a-bug), read with SQLite's equality. An equality
  fixes a column of strings only against a literal: `s = 1` and `s = '1'` each hold of one
  string, and `s = n`, for a column of numbers `n`, holds of `'1'`, `'01'` and `'1.0'` alike.
  SQLite makes three more choices, and where the rows do not settle one the trials compare the
  number of rows alone, or the pair is `NONDET-SKIP`:
  - *A column outside the `GROUP BY`* takes its value from some row of its group, and beside
    one `MIN` or `MAX` from a row that holds that least or greatest value. It is no choice
    where every such row holds one value: the column is grouped by, or is the argument of that
    `MIN` or `MAX`, or follows from those (a table's other columns once a key of it is among
    them, a column held equal to one of them). Otherwise, where the statement's own select list
    or `ORDER BY` reads it, the trials compare the number of rows; read anywhere else (a
    `HAVING`, under a `DISTINCT`, in a subquery) the pair is `NONDET-SKIP`.
  - *A subquery used as a value* returns its first row where it has several. It is read as
    the same subquery under `LIMIT 1`, and that cut by the rules for any other, unless it is
    one aggregate with no `GROUP BY`, which returns one row.
  - *`GROUP_CONCAT` and `STRING_AGG`* join their values in the order SQLite met them.
- **A side's own `LIMIT` is asked about on each instance.** `ORDER BY score DESC LIMIT 1` is
  how these pairs ask for the top row, and by the rules it is a choice wherever two rows can
  tie on `score`, which is nearly always: read off the text, such a pair compares the number
  of rows and nothing else. On one instance it is a fact whether rows tie across the cut. So
  for a side that ends in `LIMIT n`, with `n` written out and no `OFFSET`, and that leaves
  nothing else to the order of its rows, the engine runs the side twice more on each instance,
  with every column it returns added to its `ORDER BY`, ascending and then descending. The
  rows that tie across the cut are one group, of which the first run takes those with the
  least columns and the second those with the greatest: where the two runs return the same
  rows, every row of the group returns the same columns, the result is the same whichever
  SQLite takes, and the instance compares the rows. Where they differ it compares the number
  of rows, as before. Under `DISTINCT` this is asked only where every sort key is a returned
  column (SQLite sorts the others by the key of whichever duplicate it kept), and never under
  an `OFFSET`, where rows that tie across both ends of the window would pass.
- **Each side is run three times on each instance**: as it is, with SQLite reading every
  unordered scan backwards (`PRAGMA reverse_unordered_selects`), and with the rows stored in
  the opposite order. A side whose three results differ returned what the order of its rows
  chose, and that trial is not compared; a pair with no trial left is `NONDET-SKIP`. This is a
  net under the rules above, which find such a choice from the text: three runs find one
  often, and not always.
- **A pair ends.** A statement has ten seconds, a result a million rows, a value 16 MB, and a
  pair two minutes; the verdict is then of the trials that were run, and its `partial` line
  says so.

What it does not do yet. The two lists of a pair that ends in an `ORDER BY` are compared only
where the frontend's SQLite dialect reads the pair ([below](#the-order-of-the-rows)). sqlparser's
SQLite dialect does not parse `CROSS JOIN … ON`,
so a pair that uses one is `NOT-COMPARABLE`. And one choice nothing here finds: where a `DISTINCT`, a
`GROUP BY` or a `UNION` meets the integer `1` and the float `1.0` in one column it keeps the one
it met first, and a query that tells the two apart afterwards (`typeof`, `/`, `||`) returns what
that order chose. The three runs catch it where the two values are stored in one column, which
typed rows never do; it takes two columns of two kinds under one `UNION`, or an arithmetic that
turns an integer into a float.

## The order of the rows

A query that ends in an `ORDER BY` returns a list. The tester compares two results as bags
first: it sorts both before it compares them, and a difference there is a `NOT-EQUIVALENT`,
whatever the pair's order. Where the bags agree, the PostgreSQL, the MySQL and the SQLite engine
go on to the two lists.

**What a query sorts by.** Before it runs a pair, `sqleq-fuzz` asks the frontend's library
(`sqleq::pair_orderings`; [SOUNDNESS.md](SOUNDNESS.md#and-the-order-they-come-in)) for two
things: the finding about the order of the pair's results, the same one `sqleq-frontend` writes
in the pair's plan, and the columns of its result each query sorts by. Those are its leading sort
keys, up to the first one that no returned column holds: `SELECT a, b FROM t ORDER BY b, a` sorts
by columns 2 and 1, `SELECT a FROM t ORDER BY a, c` by column 1, and `SELECT a FROM t ORDER BY c`
by none. Both are read off the pair's text, by the dialect of the engine: it needs no
`sqleq-frontend`, and it is the same on every seed.

**What is compared.** A list sorted by some columns holds the same values in them at each place,
whichever way the database orders the rows that tie, since rows that tie hold the same values
there. So on a trial whose two results are the same rows, and for each query that sorts by
columns it returns, both lists are cut down to those columns and compared place by place, under
the engine's `=`. A place where they differ shows a list of the other query that this query
returns on no run, and the pair is `NOT-EQUIVALENT-ORDER`, with the instance:

```
NOT-EQUIVALENT-ORDER
counterexample: order: the same rows, and B's are not in the order of A's ORDER BY (column 1 of the result)  |  t=[('1'); ('0'); ('2'); (NULL); (NULL)]
engine: postgres 17.11
order: unordered (differs)
```

Each query's columns are tried against the other's list. Rows that tie refute nothing, since
only the sort columns are read: `ORDER BY a` against `ORDER BY a DESC` is refuted by any two rows
with two values of `a`, and by no instance whose rows all hold one. Of `ORDER BY a` against
`ORDER BY a, b`, the second query's list is always one the first may return, and refutes
nothing; the first's does where two rows that tie on `a` come out of the order of `b`, which the
second never returns. The trials go on after such an instance, and one that tells the rows apart
makes the verdict `NOT-EQUIVALENT`, the stronger finding.

The last line is the frontend's finding. The lists are compared whatever it is, so the
comparison checks the frontend too: under `order: same` the frontend has shown the two
orderings to be one, a `NOT-EQUIVALENT-ORDER` contradicts that, and `sqleq-check` reports it as
an alarm against a proof of the pair.

**Where the lists are not compared.** Each of these only leaves a difference in the order unseen:

- A sort key that no returned column holds, and every key after it. A pair the frontend reads
  no plan for has no columns either, nor has one it lowers only against a catalog inferred from
  the pair's own text: a table there holds the columns the pair names, and a `*` over it is not
  the `*` the database returns.
- A mutation, whose `RETURNING` rows come in no order.
- A trial whose rows are not compared as they are: one of a pair marked *nondeterministic*, one
  that compares only how many rows there are, and one under [the gather rule](#the-gather-rule).
- On PostgreSQL, a sort column the two queries return under two types.
- On PostgreSQL 17, a query that sorts a level over `CUBE`, `ROLLUP` or `GROUPING SETS` with
  something that can pin a column ([the rule below](#soundness-rules-a-false-positive-is-a-bug)
  on the server's mistake): 17 sorts such a level without the pinned column, so its list is not
  the query's. The rows of such a pair are still compared.
- On SQLite, a pair the frontend's SQLite dialect does not read, which for now is much of what
  the engine runs ([#484](https://github.com/datadog-labs/sqleq/issues/484)): the frontend then
  names no column a query sorts by, and the finding is read off the text. Where a query ends in
  an `ORDER BY`, such a pair with no counterexample is `NO-COUNTEREXAMPLE-UNORDERED`, with
  `one-side` where the other does not and `not-compared` where both do. On a pair the dialect
  reads, the lists are compared under SQLite's `=`, a float to the tolerance its rows are
  compared to, and no column after the first float.
- On MySQL the lists are compared from the texts the server sent, with no further question to
  it, so only on a trial whose two results are the same texts, or the same but for the last
  digits of a `FLOAT` or `DOUBLE`. An integer, a decimal, a date, a time and a string are read
  as their texts (this engine holds every string to a binary collation, and a zero printed with
  a sign is the zero without one); a float as a number, to the tolerance its rows are compared
  to, and no column after the first float; a `JSON`, a `BIT` or a geometry column ends the
  reading, and so does a column the two queries return under two types.
- The DuckDB engine compares bags only.

**Where it finds none**, the verdict says what the frontend found. Where neither query ends in an
`ORDER BY`, or the frontend shows the two orderings the same, it is `NO-COUNTEREXAMPLE`.
Otherwise it is `NO-COUNTEREXAMPLE-UNORDERED`, and the last line it prints gives the reason:

```
NO-COUNTEREXAMPLE-UNORDERED
engine: postgres 17.11
order: unordered (one-side)
```

`one-side`: one query ends in an `ORDER BY` and the other in none. `differs`: both do, by keys
that differ. `not-compared`: both do, and the frontend did not compare them (a key it does not
read, for one). The verdict claims what `NO-COUNTEREXAMPLE` claims of the rows, and of the order
only that no trial told the two lists apart by the columns read.

Where the two queries sort by values they do not return (`SELECT a FROM t ORDER BY b` on both
sides), the frontend's finding is `keys`: it puts those values into the pair's plan, for a
prover to compare. The tester runs the two queries as they are written, and reads no list by a
value a query does not return. So its verdict there is `NO-COUNTEREXAMPLE`, about the rows and
about the returned columns the queries sort by first, if any, and the last line says what was
left to the proof:

```
NO-COUNTEREXAMPLE
engine: postgres 17.11
order: keys
```

`--order ignore` reads no ordering: no list is compared, and these pairs get
`NO-COUNTEREXAMPLE`.

## Soundness rules (a false positive is a bug)

A reported counterexample is only valid if the instance is valid *and* both queries are
deterministic, on either engine. The rules:

- **Enforce every uniqueness constraint.** Missing one lets us fabricate an instance no valid
  database admits. On Postgres the DDL itself enforces them. The DuckDB engine reads them inline,
  as table constraints (a table-level `PRIMARY KEY` makes its columns `NOT NULL` too), from
  `CREATE UNIQUE INDEX`, and from `ALTER TABLE … ADD PRIMARY KEY | UNIQUE` and `ALTER COLUMN … SET
  NOT NULL`, and applies the DDL in the order it is written: a `DROP NOT NULL`, `DROP CONSTRAINT`,
  `DROP INDEX`, `DROP COLUMN` or rename changes the table as it stands there, and a `LIKE` copies
  the named table as it stands there (its columns and their `NOT NULL`s, and its keys with
  `INCLUDING INDEXES`). A drop whose key cannot be told for sure — a name Postgres generated may be
  another's — drops nothing, which only shrinks the valid space. A `serial` column (`smallserial`,
  `bigserial`, `serial2/4/8`) and an identity column (`GENERATED … AS IDENTITY`) are `NOT NULL`,
  and draw distinct values, as a fresh sequence does (that is not a key: Postgres lets an explicit
  value repeat one). A unique index over an expression is
  created as a DuckDB unique index on that expression (or, where DuckDB will not index it, checked
  after each insert), and `NULLS NOT DISTINCT` admits at most one NULL key. `CREATE UNIQUE INDEX` that the parser drops is recovered by a regex fallback over the raw
  DDL; partial indexes are treated as *total* (conservative — only shrinks the valid space). A
  uniqueness statement nothing can read withholds every pair over its table (`NOT-COMPARABLE`).
- **A table is the table Postgres resolves.** `public.t` and `t` are one table (the default
  `search_path`), so `public.` is dropped from the queries. Tables of one name in two schemas
  (`s1.t`, `s2.t`) draw rows of their own. Any other second spelling of a table in a mutation pair
  (`s.t` beside a DDL's `t`) is withheld, since a write through one spelling would not show
  through the other.
- **One clock for everything a trial reads.** `now()`/`statement_timestamp()`/
  `transaction_timestamp()` and the bare `current_timestamp`/`localtimestamp` keywords, and
  `current_time`/`localtime`/`current_date`, all read one instant, so `now()::time = localtime`
  holds as in Postgres; otherwise A and B (run microseconds apart) disagree spuriously. A clock
  spelled inside a string literal or a comment is left alone. On Postgres the instant is the
  trial's (see [Engines](#engines)), and it is read by the DDL's defaults too, an old dump's
  `('now'::text)::date` included, so an insert that writes `now()` and one that leaves it to the
  default agree. A function body that reads the clock (a trigger stamping a row) would read the
  real one, so a pair that reads the clock is withheld when one does, and so is one whose stored
  default still reads the real clock. The DuckDB engine freezes the clock at 2020-06-01 12:00:00
  UTC.
- **A function of the DDL that draws a random value.** A pair that calls `random()`, a sequence
  or a moving clock is `NONDET-SKIP`: run twice, one statement returns two lists. So is a pair
  that calls a function the DDL creates, in a DDL one of whose `CREATE FUNCTION` statements
  calls such a function in its text, its body included. Which of the DDL's functions makes the
  call is not followed (one calls another), so every function of such a DDL is taken to; that
  can only skip a pair it need not. Before, `SELECT r() FROM t` and the same query under
  `WHERE true` were a counterexample, `r` being a function over `random()`. A function of the
  DDL that calls none of them is run like any other: a volatile function that reads the table
  its statement writes returns the same rows on every run, and a pair it tells apart is refuted.
- **`LIMIT`/`OFFSET` over an unordered set.** The clauses are read off the parse, so `LIMIT (1)`,
  `FETCH FIRST ROW ONLY` and `LIMIT ($1)` count. A count that is a bare `$N` and nothing else is
  bound so that it cuts nothing: a `LIMIT` large, an `OFFSET` to 0 — except in half the
  small-instance trials, where it is bound so that it does cut (and those trials compare only
  cardinality), so a cut on one side alone is still seen. Any other cut, and a
  string-flattening aggregate, marks the pair *nondeterministic*, after which only **cardinality**
  differences (which stay deterministic) are trusted — unless the cut's `ORDER BY` is provably a
  total order (it determines a row of every table through a NOT NULL key, the join's equalities and
  the columns `WHERE` pins), or the rows that tie under it are one row in everything the level
  returns: its select list reads no column but those the `ORDER BY` columns and the pinned ones
  determine, and there is no window function, `GROUP BY` or subquery in it. `SELECT ts FROM t WHERE
  k = $1 ORDER BY ts LIMIT 1` is the least `ts` whichever row holds it, and `SELECT 1 FROM t WHERE
  k = $1 LIMIT 1` is `1` if any row has that `k`. In both cases the rows the cut keeps are
  determined and are compared whole. The rule is about columns, where the generated values make
  equal mean the same; a computed item the `ORDER BY` sorts by (`SELECT lower(s) AS l … ORDER BY
  l`) ties on values that are equal and may still be two, and is not taken this way.
  A bare name in the `ORDER BY` is read as the engine reads it, an output column before an input
  one. On PostgreSQL that is an alias, compared with its quoting (`ORDER BY A` is not the alias
  `"A"`), or the name PostgreSQL gives an item with no alias (`x::text` is `x`, a function call is
  its function, a `CASE` is its `ELSE`'s name or `case`); on MySQL it is an alias, compared without
  case. A name that is an output column's only up to case, or beside an item whose name is not
  derived here, is no known column, and the cut is not taken for determined.
  The cardinality stays deterministic only while nothing above the cut can tell which tied rows it
  kept. Postgres keeps the tied rows that come first in the order it reads them, so two equivalent
  sides that read the same rows in different orders (through a join, a `DISTINCT`, a `UNION ALL`)
  keep different ones, and a `WHERE` above lets a different number of them through. So a cut that
  is not determined is compared by cardinality only where how many rows it keeps fixes how many the
  result has, whichever rows they are: every level above it is parentheses, a `UNION ALL` branch,
  an `ORDER BY`, or a `SELECT` that reads the cut's rows only in its select list (no `WHERE`, join
  condition or `LATERAL` entry that reads them, no `GROUP BY`, `HAVING`, `DISTINCT` or
  set-returning function), up to the statement itself, an `INSERT`'s source with no `ON CONFLICT`,
  or an `EXISTS`, which reads only whether there is a row. Anywhere else (under a filter or a join
  on its rows, a grouping or a slice, in an `IN` or scalar subquery, a CTE, an `UPDATE` or a
  `DELETE`) it makes the pair `NONDET-SKIP`; a bare `$N` count there is compared only on the trials
  that bind it so that it cuts nothing.
- **Ties in `DISTINCT ON` and in a window `ORDER BY`.** These choose among tied rows too: the row a
  `DISTINCT ON` keeps per key, and the order an order-sensitive window function (`row_number`,
  `lag`, `first_value`, a `ROWS` frame, ...) numbers or reads them in. Postgres chooses by physical
  order, so it can choose differently on the two sides of an equivalent pair. A choice is compared
  whole when the tied rows cannot be told apart in the result -- its order is total, or every
  column the level's select list reads is one the tied rows agree on. Otherwise a `DISTINCT ON` at
  the top level (or in a `UNION ALL` branch of it) is compared by cardinality, which is its number
  of keys, and anything else makes the pair `NONDET-SKIP`.
- **Canonicalize arrays.** `array_agg`/`unnest` element order is nondeterministic without `ORDER BY`,
  so list elements are sorted before comparison.
- **Compare numbers by value, not by type.** A declared `bigint` is materialized as DuckDB `INTEGER`,
  so `c` and `c::bigint` come back as different DuckDB types carrying the same number, and a
  `numeric` of another scale does the same. Cells are compared by numeric value, which can only merge
  them, never split them — inside a record, a map or an array as well, where a record's field names
  are not compared either. An interval is compared by its span (a month as 30 days, a day as 24
  hours), as `=` compares intervals in DuckDB and in Postgres, so `'1 day'` and `'24 hours'` are one
  cell.
- **Read placeholders off the tokens.** `$N` is found by the tokenizer, never inside a string literal
  or a comment, and substituted at those positions only. A placeholder Postgres would reject (`$0`,
  a number past `u32`) makes the pair `ERROR`.
- **Cut statements where Postgres does.** A pair file, and DDL the parser cannot read whole, are cut
  at the `;`s the tokenizer reads as Postgres's lexer does: not inside a literal (`E'…'` with its
  backslash escapes too), a quoted name, a dollar-quoted body or a nested comment, nor inside
  parentheses or a routine's `BEGIN ATOMIC` body, as psql does. Text it cannot lex is never cut on
  every `;`: `file` mode stops with an error, and DDL is `NO-SCHEMA`. The DDL is read as written,
  with no backslash sequence unescaped first, and a `CREATE TABLE` the parser rejects is read over
  the same tokens, so a key or `NOT NULL` after a dollar-quoted or `E'…'` default is still seen; one
  in text that does not lex is a table read as unreadable.
- **Do not take the server's mistake for the statement's meaning** (#433). PostgreSQL 16 and 17
  treat a grouping column that the level's conditions hold to one value (`WHERE a = 7`, a join's
  `ON`, `a IN (7)`, `a = $1`) as that value in every row the level returns. Under `CUBE`, `ROLLUP`
  or `GROUPING SETS` the column is NULL in the rows of the sets that leave it out, and what reads
  those rows by value at the same level is planned as though it were constant: `SELECT DISTINCT a
  FROM t WHERE a = 7 GROUP BY CUBE (a)` loses the total's row, a `DISTINCT ON` keeps another row,
  an `ORDER BY` under a `LIMIT` sorts without the column, and a window function partitions and
  orders without it. PostgreSQL 18 returns the rows the standard says, and 17's rows were
  a counterexample against a right proof. A verdict here is a claim about
  PostgreSQL 17, so such a level gets none, on the Postgres engine: the pair is `NOT-COMPARABLE`
  when a `SELECT` of either side has, at one level, (1) a `CUBE`, `ROLLUP` or `GROUPING SETS` in
  its `GROUP BY`, (2) a `DISTINCT`, a `DISTINCT ON`, a window function, or an `ORDER BY` beside a
  `LIMIT`, `OFFSET` or `FETCH`, and (3) something that can pin a column: a `WHERE`, a join with a
  condition, or a `FROM` entry that is not a table of the DDL (a filter inside a subquery, a CTE
  or a view is pulled up). Which condition pins a column is the planner's to find, so the third
  test is whether there is one at all: a filter that pins nothing costs the pair its verdict
  too. What is still compared: grouping sets with nothing filtered, a `HAVING` (those versions
  keep it above the grouping), a level that only returns or sorts its rows, and a reader one
  level up, over a derived table that groups. A level that sorts its rows returns the right
  rows in the wrong order (`SELECT a, count(*) FROM t WHERE a = 7 GROUP BY ROLLUP (a) ORDER BY a
  NULLS FIRST` puts the total's row last), so with (1), (3) and an `ORDER BY` at one level the
  rows are compared and the two lists are not ([The order of the rows](#the-order-of-the-rows)).
  The shapes were replayed on 16.15, 17.11 and 18.7; the rule goes when the engine moves to 18.
- **Don't invent a parameter correspondence.** See the next section.

The frontend faces the same question from the proving side, where the consequence is a false *proof*
rather than a false counterexample; [`docs/SOUNDNESS.md`](SOUNDNESS.md) is that argument.

## Parameter binding is an assumption, not a given

Substituting one value per `$N` puts the same value in A's `$N` and B's `$N`. That is **index
binding** — `$1` on the left is `$1` on the right because they share a number. What the caller means
is **intended binding**: `$1` on the left is whichever placeholder on the right the application fills
from the same value. A `(A, B, DDL)` row does not record the call site, and a rewrite that drops, adds
or reorders a placeholder renumbers everything after it.

Where the two queries mention **different sets of `$N`** and both are parameterized, index binding is
visibly not the caller's, and **neither verdict transfers**: a difference is a difference between two
queries the caller never paired, and an agreement is agreement about the wrong pair. Those report
`PARAM-MISALIGNED` with the evidence, instead of a claim. A pair that was already reporting `ERROR`
keeps it rather than being relabelled, because untestability is true whatever the numbering is and is
the half a reader can act on. Some of those errors are ones no binding could have produced — a name or
a type DuckDB does not have — and others are parameter-typing errors the identification may or may not
have provoked, since the crate's `VType::Integer` fallback produces the same message on well-aligned
pairs. Separating those two would need the counterfactual re-run `sqleq-frontend`'s
`params::root_cause_lowered` does, and it would change a label, never a claim.

**This test is deliberately stricter than the prover side's.** `sqleq-frontend`'s `params::check_arity`
runs the same comparison and exempts sets that differ *disjointly* — no shared index — because for a
**prover**, quantifying the two queries' parameters independently is a statement *stronger* than the
caller's, so proving it is sound and only ever costs completeness. For a **disprover** the same move is
fatal in the other direction: a witness anywhere in the wider space need not lie on the caller's
diagonal. `WHERE a = $1` against `WHERE a = $2` shares no index, and drawing `1` for `$1` and `2` for
`$2` fabricates a counterexample to an equivalent pair — which is what sqleq-fuzz did before the rule
landed (pinned by `disjoint_parameter_sets_are_misaligned_too`). So the condition here is *any* index
in one query and not the other. It exists for the argument, not for any measured yield.

### A parameter may be NULL

Two statements are equivalent when they agree under every binding of their parameters, and NULL
is a binding: it is what a driver sends for a `None`, a `nil` or an optional argument left out.
So a rewrite that holds for every value and not for NULL is not an equivalence. These four differ
when `$1` is NULL and under no other binding:

```sql
-- the optional filter
SELECT id FROM t WHERE a = $1;
SELECT id FROM t WHERE ($1::int IS NULL OR a = $1);

-- a comparison that reads NULL as a value
SELECT id FROM t WHERE a = $1;
SELECT id FROM t WHERE a IS NOT DISTINCT FROM $1;

-- a count of the parameter
SELECT COUNT($1::int) FROM t;
SELECT COUNT(*) FROM t;

-- a guard on the parameter
UPDATE t SET note = $1 WHERE id = $2;
UPDATE t SET note = $1 WHERE id = $2 AND $1 IS NOT NULL;
```

The provers read a parameter the same way: none of them assumes it is not NULL, and none proves
these (`tests/pairs/params/` pins the four). Every draw for a parameter is of a value, though, so
before #382 no trial bound one to NULL and such a pair had neither a proof nor a counterexample.

On the Postgres engine a last `--trials / 4` trials, from a stream of their own after every
other block, the extended trials included, each bind **one** parameter to NULL, the parameters
in turn. The rows and the other parameters are drawn as in a literal trial (the pair's literals
half the time, where it compares a column with one), since what the NULL changes is seen on the
rows the rest of the statement selects.

- **The NULL is written with the parameter's type**, `CAST(NULL AS integer)`, which is how a
  parameter of that type bound to NULL is read. A bare `NULL` is of no type, and Postgres picks
  an operator or a function for it otherwise than for a typed parameter. So a parameter takes
  part only where each side that uses it has a type for it (see
  [how `$N` is typed](#engines)).
- **An array parameter is NULL as a whole**: `a = ANY($1)` is then NULL, and
  `unnest($1)` no row. An array with a NULL element is not drawn here.
- **A parameter that counts rows keeps its count** (`LIMIT $1`, `OFFSET $1`). It is not drawn
  as a value in any trial (the cut rules above bind it), and `LIMIT NULL`, which is no limit, is
  not tried either.
- **Not under the gather rule**, where a parameter is a cell of a stored row and the rule reads
  NULL cells itself, **nor for a pair whose parameters do not line up**.

Like the row and the extended trials, these are not counted among the trials that ran, in the
pair's verdict or in the trials and rows the run reports: a pair can only gain a counterexample.
One in which a statement raises is skipped and not reported (a key bound to NULL is refused by
both statements, which says nothing of the pair), and one in which a statement does not finish
in time ends them. They are not run once a special, a row or an extended trial has run out of
time, nor where no trial before them ran both statements. A pair with no such parameter runs
exactly the trials it ran without.

The DuckDB and the MySQL engines bind no NULL yet: on them a parameter is always a value. The
SQLite engine binds no parameter at all.

### A `LIKE` parameter may be a pattern

`c LIKE $1` links `$1` to the column `c`, as `c = $1` does, so the parameter is drawn from the
values `c` holds, or from the column's type. None of those has a wildcard in it, and under a
pattern with no wildcard `LIKE` is `=`:

```sql
SELECT id, body FROM idx WHERE id LIKE $1;
SELECT id, body FROM idx WHERE id = $1;
```

Before #520 this pair had no counterexample at any seed or number of trials, and no prover proves
it. (Matched against an expression, `lower(id) LIKE $1`, the parameter is linked to no column and
has always been one of `%`, `%a%`, `a%`.)

A last `--trials / 4` trials, from a stream of their own after every other block, draw the rows and
the parameters as a literal trial does, and such a parameter, about half the time, as a pattern
with a wildcard: `%`, `_`, or a string the column holds in that trial with `%` before it, after it
or both. Each element of an array of patterns (`c LIKE ANY ($1)`) is drawn the same way. Nothing is
escaped and no backslash is added, so a pattern raises no error the string it is made from would
not.

- **Which parameter**: the pattern of a `LIKE`, an `ILIKE` or a `SIMILAR TO` in either statement
  (under parentheses or a cast to text, and whatever else the parameter is compared with), that
  the pair links to a text column, where no cast makes it anything but text. On the Postgres
  engine the type Postgres gives the parameter must fit text as well.
- **Not for a pair whose parameters do not line up**, nor, on the Postgres engine, **under the
  gather rule**.

Like the NULL trials, these are not counted among the trials that ran: a pair can only gain a
counterexample, and every trial before them draws exactly what it drew. One in which a statement
raises is skipped and not reported, and on the Postgres engine one in which a statement does not
finish in time ends them. They are not run where no trial before them ran both statements, nor, on
the Postgres engine, once a special, a row, an extended or a NULL trial has run out of time. A pair
with no such parameter runs exactly the trials it ran without.

The Postgres and the DuckDB engines run these trials. The MySQL and the SQLite engines bind no
parameter.

### The gather rule

One shape of pair is bound another way: an `INSERT … VALUES` against an
`INSERT … SELECT * FROM unnest(…)` on the same table and column list, each source that and nothing
else, the `VALUES` cells parameters (cast or not) or `NULL`, the `unnest` arguments parameters cast
to arrays.

```sql
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (a, b) SELECT * FROM unnest($1::int[], $2::text[]);
```

The `VALUES` side's `$1` is a value and the `unnest` side's an array, so index binding has nothing to
compare. The Postgres engine runs such a pair under the gather rule instead, the binding the Lean
axis proves under ([`docs/LEAN.md`](LEAN.md)): the `unnest` side's array `$j` is column `j`
of the `VALUES` rows, in row order, whatever position its argument has. Each trial draws values for
the `VALUES` side's parameters, typed as Postgres types them, and builds the arrays from them, so
here `$1 = [$1, $3]` and `$2 = [$2, $4]`. What the two sides show is then compared as for any other
pair, and the labels say which binding was used: `NOT-EQUIVALENT-GATHER` and
`NO-COUNTEREXAMPLE-GATHER`.

Four things differ from index binding, all in this mode only:

- **Fresh values.** The draws repeat a handful of values, shared with the generated tables, so the
  rows an `INSERT` writes mostly meet a row already there, or each other, on a key, and both sides
  raise. On every other trial each parameter instead takes a value of its own that the tables do not
  hold (an integer, a number, a string or a uuid moved out of those domains), so that the two sides
  have rows to compare. A value keeps its own where the move would not fit a type it meets: a number
  past a `numeric(p, s)`'s digits before the point, a string past a `char(n)` or `varchar(n)`. Those are the trials that run in `America/New_York`, below.
- **Values past a narrower type.** Some trials give a parameter a value just past the narrowest type
  its value meets on either side: one past an integer type's range, a string one character longer
  than a `char` or `varchar(n)`, one more decimal place than a `numeric(p, s)`, an integer a `real`
  does not hold. Where a `timestamp` and a `timestamptz` meet, every other trial runs in
  `America/New_York`, where a local time inside the spring gap does not survive the round trip, and
  a value with an explicit offset is read apart by the two types.
- **One side raising is an outcome.** Both sides run on every trial, and one raising while the other
  does not is a counterexample, when nothing but the two statements explains it: the error is about
  the values or the statement (SQLSTATE class 21, 22, 23 or 42, but not a missing table, column,
  function, type or parameter, which incomplete DDL explains as well), the side that ran and the
  `VALUES` side both prepare as written (the `unnest` side casts every parameter, so its failing to
  prepare is its own), the DDL ran without a repair, and no target table has a trigger or a rule.
  Otherwise the trial is skipped, as every failed trial is under index binding.
- **What cannot be bound is said.** A pair of the shape with a cell the rule has no parameter for (a
  generated cell such as `DEFAULT` or `now()`, or a literal), an `unnest` argument `$p` with no
  column `p`, or a parameter outside the cells and the arguments is
  `NOT-COMPARABLE:gather: …`.

A value drawn that its own parameter's type does not hold is no binding at all, so such a trial is
skipped before it runs. The DuckDB engine does not bind this way: such a pair stays
`NOT-COMPARABLE` there.

### What the withdrawn claims actually were

Refusing costs verdicts, so a withdrawn claim is classified by what evidence the pair carries about
its own numbering, rather than left in one lump:

| what the pair shows | withdrawing the claim is |
| --- | --- |
| a shared `$N` provably compares against **disjoint columns** on the two sides | a **correction** — the claim was about the wrong pair |
| one side's indices have a **gap**, so that side was not renumbered | probably a cost — but exempting it would be unsound, see below |
| **pagination-shaped**: every orphan is a `LIMIT`/`OFFSET` count and shared roles agree | probably a cost |
| no evidence either way | unknowable; refusing is the only sound move |

The corrections are the ones that justify the rule on their own. A shared `$N` that compares
against disjoint columns on the two sides — or that is a boolean on one side and a row count on the
other — was never one pair to begin with, so a prover's proof of it and sqleq-fuzz's
`NO-COUNTEREXAMPLE` beside it would both answer the wrong question, and so would a
`NOT-EQUIVALENT`.

Two things this test does **not** cover, both stated rather than papered over:

- A pure **permutation** — the same set on both sides with two indices swapped — is invisible to an
  *arity* test like this one, and index binding then compares the wrong diagonal with nothing to flag.
  This is the residual hole. It is not invisible to a *role* test: a pair such as
  `first_name = $4 AND last_name = $5` against `last_name = $4 AND first_name = $5` can report
  `NO-COUNTEREXAMPLE`, because two `text` columns rarely separate under a swap. The analogue of the
  prover side's `check_roles`, built on per-query `param_cols` evidence, is the next step.
- A genuinely benign renumbering loses its verdict, and that is a real share of the withdrawn claims.
  The obvious rescue is the **gap** test: a side whose indices skip a number cannot have been
  renumbered, since renumbering is contiguous. It is unsound, because a pair can carry a gap and a
  swap at once: `SELECT $1` rewritten as `SELECT 1` leaves `B`'s set `{2,…,6}`, gapped at `$1`, with
  its `$4`/`$5` swapped all the same. A *leading* gap says nothing about the order of what follows.
  So the gap rows stay refused, and the other tempting refinement ("the orphans all sit above every
  shared index") falls to the same kind of pair.

## Usage

sqleq-fuzz is the crate's `fuzz` feature, on by default. The DuckDB engine is the `duckdb` feature,
off by default; its first build downloads DuckDB's release library. The MySQL engine is the
`mysql` feature, off by default too; it compiles a MySQL client and downloads nothing. The SQLite
engine is the `sqlite` feature, off by default as well; it compiles SQLite 3.55.0 from the source
its crate carries, downloads nothing, and needs Rust 1.89.

```
cargo build --release                                                # the Postgres engine
cargo test --no-default-features --features duckdb --lib --bins --test 'fuzz_*'   # the suite below, both engines
cargo build --release --features mysql                               # and the MySQL engine
SQLEQ_MYSQL_URL=mysql://… cargo test --no-default-features --features mysql --lib --test mysql_engine
cargo build --release --features sqlite                              # and the SQLite engine
cargo test --no-default-features --features sqlite --lib --test sqlite_engine
```

Running pairs needs a PostgreSQL 17, found as [Engines](#engines) says — a build from a checkout
fetches one for the common platforms, and an installed one uses the one on `PATH` or in
`SQLEQ_PG_BIN`; `--engine duckdb` needs none, but a build with the `duckdb` feature;
`--engine mysql` needs a build with the `mysql` feature and a MySQL 8.4 server in
`SQLEQ_MYSQL_URL`. The MySQL tests are skipped without that server, unless `SQLEQ_MYSQL_REQUIRED`
is set. `--engine sqlite` needs a build with the `sqlite` feature and nothing else; its tests
ask Postgres too, for the pairs the two databases answer differently.

`sqleq-check` passes the trial budget explicitly (`--trials 120 --rows 5 --seed 0`), so a change to
the defaults below cannot move its answers. Its `--fuzz-seed N` passes another seed, for a second
look at pairs that seed 0 does not refute: a counterexample is sound whatever seed found it, and
a `no-counterexample` is the verdict of the seeds that were tried. Its `--fuzz-budget SECONDS`
gives each pair that long for further rounds past those trials
([Further rounds, up to a time limit](#further-rounds-up-to-a-time-limit)). On its own:

```
sqleq-fuzz csv  <corpus.csv> <names.txt> [out.json]   # batch (rows are a,b,ddl); names are pairNNNN
sqleq-fuzz row  <corpus.csv> <index>                  # one corpus row (counting from 0)
sqleq-fuzz file <pair.sql>                            # DDL (CREATE, ALTER, DROP) + exactly two statements

options: -j/--jobs N (csv workers, default 1)  --trials N (default 120)  --rows N (default 5)
         --seed N (default 0)  --engine postgres|duckdb|mysql|sqlite (default $SQLEQ_FUZZ_ENGINE, else postgres)
         --order compare|ignore (default compare)
         --budget SECONDS, --further N (further rounds past those trials; off by default)
```

`--budget` and `--further` are described under
[Further rounds, up to a time limit](#further-rounds-up-to-a-time-limit).

On the MySQL engine, `file` cuts the file into statements as MySQL's lexer does (a backslash
escapes in a string, `"…"` is a string, `#` starts a comment), and on the SQLite engine as
SQLite's does ([The SQLite engine](#the-sqlite-engine)). The engine of a file with a
`-- dialect:` header is that dialect's ([Engines](#engines)), so `sqleq-fuzz file pair.sql` is
enough for it.

`row` and `file` print the verdict on the first line. A `NOT-EQUIVALENT` is followed by a
`counterexample: …` line holding the instance, and a `NO-COUNTEREXAMPLE` that only some trials
reached by a `partial: K trials compared both sides; last error: …` line. An `engine: postgres
17.N` (or `engine: duckdb …`, `engine: mysql 8.4.N`, or `engine: sqlite 3.55.0`) line follows, and with the Postgres engine
a `caveat: …` line when the verdict rests on a stood-in type or a dropped default, or, with it,
the MySQL or the SQLite engine, when the database accepted no generated row of a table, which
every trial then compared empty. A `NOT-EQUIVALENT-ORDER` is followed by the same `counterexample: …` line, whose
text begins with `order: ` and says which query's `ORDER BY` the other's list broke, before the
instance. It ends, as a `NO-COUNTEREXAMPLE-UNORDERED` does, with a line for the frontend's
finding: `order: unordered (<reason>)` or, with a counterexample only, `order: same`
([The order of the rows](#the-order-of-the-rows)). `sqleq-check` reads all of these lines: the
caveat goes into its record (`f_raw.caveat`), is the note of a verdict with no counterexample, and
its report names each `no-counterexample` that compared the pair over an empty table; the order
goes into `f_raw.order`.

With the Postgres, MySQL or SQLite engine, `row` and `file` end with an `engine refused: …` line when
the `ERROR` is the engine's refusal of one of the two statements as written (a column that is not
there, a cast it has not), and not an error of a trial. The line repeats the message of the `ERROR`,
and `sqleq-check` keeps it in `f_raw.engine_refused`. A file with a `declare … function` line gets
none, since the fuzzer does not make that function.

On Postgres the line is there only where the statement raised the error in a trial (the message's
first line is compared), and raises it again when Postgres is asked to plan the statement as written.
So a refusal of the second statement is not seen where that statement never runs, because the first
raises in every trial. Some refusals are left out, because the statement may be fine in the
application's own database:

- a setting, role or collation that is not there;
- a date out of range (`'25/12/2023'`, where the application reads the day first);
- a name qualified with its database (`appdb.public.t`);
- an ambiguous call;
- a missing function, in a pair with a dropped default;
- any error, in a pair with a stood-in type;
- beside a `$n`, any error but a syntax error or a missing column, table or schema.

On SQLite a missing function is left out too: the application may register it (`REGEXP`), or
load an extension that has it.

`csv` mode takes each name in `names.txt` to the corpus row its digits number (`pairNNNN` is row
`NNNN`), prints a `name: LABEL Tms` line per row as it finishes (with `(ok=K/N)` after the label when
only some trials compared both sides), and writes `{ "pairNNNN": { "verdict": "...", "ms": ... } }`
to `out.json` (default: beside the corpus, its extension replaced by `.fuzz.json`), adding
`ok_trials` and `trial_error` for a partial run, `engine`, `order` (the finding, as the frontend
writes it in a plan) for a pair in which a query ends in an `ORDER BY` and whose verdict is no
counterexample or a `NOT-EQUIVALENT-ORDER`,
and with the Postgres, the MySQL or the SQLite engine, where there is one, `caveat`. A name whose digits number no row gets `NO-ROW`. A
panic while testing one row is that row's `ERROR:panic: …`, and the run goes on to the next one.

Verdicts: `NOT-EQUIVALENT`, `NOT-EQUIVALENT-ORDER` (the same rows, in an order one query's
`ORDER BY` rules out), `NO-COUNTEREXAMPLE`, `NO-COUNTEREXAMPLE-UNORDERED` (none in the rows, and
the two results not shown to come in one order: [The order of the rows](#the-order-of-the-rows)),
`NOT-EQUIVALENT-GATHER`, `NO-COUNTEREXAMPLE-GATHER` (the first two, under
[the gather rule](#the-gather-rule)), `ERROR:...`,
`PARAM-MISALIGNED:...`, `NOT-COMPARABLE:...`, `NO-SCHEMA`, `NO-TABLES`, `NONDET-SKIP`. The three that
carry a message after a `:` still bucket correctly for a consumer that splits on the first one.
`NOT-COMPARABLE` is a withheld verdict: the two sides share no observable, a `$N` is an array on one
side and a scalar on the other, a pair of the gather rule's shape cannot be bound by it, no value
drawn for one of its parameters is of the type Postgres gives it, a pair needs an ICU collation, a
side has a level over grouping sets that PostgreSQL 17 computes wrongly, or the generated instances
cannot stand for the DDL.

The exit code is `0` whatever the verdict, `NOT-EQUIVALENT` included; `1` when the input cannot be
read or an argument is missing (a missing file, a row out of range, a file that does not lex or
has other than two statements besides its DDL, `row` without an index), when the engine named is
not in this build or has no server to run on (it is never replaced by another), or when a `csv`
worker died and left rows without a verdict; `2` when the mode is missing or unknown, or the
engine is none of the three, after printing the usage.

### The generated value domain (and the literals added to it)

Column values are drawn from a deliberately small domain — `0,1,2` for integers, doubles and
numerics, `'a','b','c'` for strings, `true`/`false`, three dates, three timestamps, three UUIDs,
a few small JSON documents, and, on the Postgres engine, three values each for the times of day,
`inet`, `cidr`, `macaddr`, `macaddr8`, `hstore` and the transaction ids, and `money` as a number —
so that joins, `GROUP BY` and `DISTINCT` actually collide on small instances. A type with no domain
of its own is drawn as a string, which Postgres may reject. Every table gets `--rows` rows in each of `--trials` trials; another `--trials / 4`
trials, interleaved with those and drawn separately, give each table between 0 and `--rows` rows,
mostly 0 or 1, which is where an aggregate over no rows, `EXISTS` or a scalar subquery tells two
queries apart.
Parameters are additionally biased toward a value the column really holds; the pattern of a
`LIKE` on a column takes a wildcard in trials of its own
([A `LIKE` parameter may be a pattern](#a-like-parameter-may-be-a-pattern)). A literal outside the
domain, `status = 'active'` or `334 <= c`, would be satisfied by no generated row, so on the
Postgres engine the literals the two statements compare a column with (in a comparison, a
`BETWEEN`, an `IN` list or an `IS [NOT] DISTINCT FROM`) join that column's domain, an integer or a
date with the values one either side of it, so that `334 <= c` and `334 < c` are told apart by the
row `c = 334`. A column takes them in another `--trials / 4` trials, drawn from a stream of their
own after the others, in about half its rows; a pair that compares no column with a literal runs
exactly the trials it ran without. A literal is matched to columns by name, a qualifier dropped.
The DuckDB engine, which does not enforce a `CHECK` a literal's neighbour may break, draws no
literals: there a predicate against a literal outside the domain is satisfied by no generated row,
and a non-equivalent pair can report `NO-COUNTEREXAMPLE`. Write pairs for it against the generated
domain, as the committed [`examples`](../examples) are.

Some values no small domain of ordinary ones stands for, because arithmetic and comparisons treat
them as no ordinary value is treated: `infinity` and `-infinity` of a date or a timestamp
(`'infinity'::date + 1` is `infinity`), `NaN`, `Infinity` and `-Infinity` of a `numeric` or a float
(`NaN * 0` is `NaN`), and the empty string. On the Postgres engine a column or a parameter of such
a type takes them in another `--trials / 4` trials, drawn from a stream of their own after the
literal ones: a column in about half its rows, a parameter about half the time. A `numeric(p, s)`
column takes `NaN` alone, since it holds no infinity. The clock is never one of them. A trial of
these in which a statement raises is skipped and not reported, since it says nothing of the pair:
`'infinity'::date - 'infinity'::date` is an error. One in which a statement does not finish in time
ends them, unreported as well: a recursion that stops at a date never ends once that date is
`infinity`. A pair with no such column or parameter runs exactly the trials it ran without. The
DuckDB engine draws none.

A pair can also hold a column against a literal without comparing the two: `coalesce(c, 0) <= -2`
compares `-2` with an expression of `c`, `CASE c WHEN '2001-01-13' …` holds `c` against its arm,
and `c < CAST('-1.7305e-12'::float8 AS int8)` compares `c` with `0`, which is not the text inside
the cast. So on the Postgres engine the literals are read a second, wider way:

- a literal joins the domain of every column under the side it is compared with, outside a
  subquery;
- the operand of a simple `CASE` takes its `WHEN` arms;
- a constant built of literals with a cast or arithmetic in it is asked of the server once, and
  joins as its value.

A literal held against an expression need not be a value of the column under it (`EXTRACT(year
FROM ts) = 2020`), so one the column's type does not read is left out. Where this reading gives a
column a value the literal trials lack, a last `--trials / 4` trials, from a stream of their own
after every other, draw from both. The literal trials keep their own pools, so a pair again can
only gain a counterexample. A boundary an expression moves is not found: `c + 5 <= -2` and
`c + 5 < -2` differ at `c = -7`, and `-7` is nowhere in the pair.

Each parameter is drawn on its own: toward a value its column holds, and not toward the values of
one row. Where a difference shows only on a row that several parameters must select, `tenant = $1
AND status = $2 AND kind = $3 AND created_at::date = $4`, the chance that they agree on one falls
with every parameter. So on the Postgres engine, where parameters are compared with two or more
columns of one table, a last `--trials / 4` trials, from a stream of their own after every other,
bind them to the values of one row the table holds. One column alone, however many parameters
meet it, is what every other trial draws toward already, and gets none:

- the row is one Postgres accepted, and among those one with the fewest NULLs in the columns the
  parameters are compared with; a parameter keeps the value it was drawn where the row holds NULL;
- a parameter whose comparison holds of the column's own value is bound in every one of these
  trials: `=`, `>=`, `<=`, `IS NOT DISTINCT FROM`, and a `BETWEEN`, `IN`, `= ANY` or `LIKE` that is
  not negated. One under `<`, `>`, `<>` or `IS DISTINCT FROM` is bound in every other one. The
  row's value is the one such a comparison excludes, which is a boundary of its own: a guard
  `c IS DISTINCT FROM $1` tells two statements apart where `$1` is what the row holds. Bound there
  every time, `created_at >= $2 AND created_at < $3` would be an empty range on every trial, so
  in the other half `$3` stays as it was drawn;
- a date parameter takes a timestamp column's value, whose date it reads; an array parameter takes
  the row's value as an element;
- the columns the parameters are bound from take their special values in these trials too, since
  the row that tells two statements apart is often one that holds one; other columns do not, so a
  test of them (`deleted_at IS NULL`) keeps its odds;
- parameters compared with two tables each take a row of their own table, which is exact for one
  table and no worse than before for a join.

Which column a parameter is compared with is read off the parsed statements for these trials, as
Postgres resolves a column reference, and not by a name in the text as everywhere else here. So a
quoted name is read (`"tenant" = $1`), a qualified one goes to the table its qualifier names in the
nearest `FROM`, by alias where there is one, and a bare one to the one table there that has the
column. A reference to a derived table, a CTE or a function, and a bare name two tables of the
`FROM` have, bind nothing, and neither does a statement that does not parse. A column read through
a cast is bound from as well (`created_at::date = $4`), where the value it holds is one the type
Postgres gave the parameter reads. An assignment (`SET status = $1`) is no comparison, and binds
nothing.

A trial of these in which a statement raises, or does not finish in time, is not reported, and
none is counted among the trials that ran, in the pair's verdict or in the trials and rows the
run reports: a pair can only gain a counterexample. Not under the gather rule, whose parameters
are the rows a statement stores.

The small domain also leaves ordinary values out, and a pair that differs only on one of them
agrees on every trial above: a negative integer (`abs(a)` is `a` on `0`, `1` and `2`), an integer
of more than one digit (`10` is below `2` as text), a fraction (`round(x)`), a string of more than
one character or in upper case (`left(c, 1)`, `lower(c)`). And a column of a range, a multirange, a
`bit(n)` or `bit varying`, an enum or a composite type, or of a domain over one, has no domain of
its own: it is drawn as an integer or a string, Postgres rejects every row that holds one, and its
table stays empty, or NULL wherever that column is. So on the Postgres engine a column or a
parameter of such a type takes these extended values in a further `--trials / 4` trials:

- an integer takes `-1`, `-2`, `10` and `-10`, small values on purpose, since a large one that
  sets a row count or the length of a string has a statement return gigabytes; a `numeric` or a
  float `-1`, `0.5`, `-0.5` and `1.5`, and a `numeric(p, 0)`, which holds no fraction, `-1` alone;
  a string `ab`, `ba`, `abc` and `A`, and a `citext`, to which `A` is `a`, the first three;
- a range takes `[lo,hi)`, `[lo,)`, `(,hi)`, `empty` and `(,)` over two ordinary values of its
  subtype, where that is an integer, a number, a date or a timestamp, and a multirange `{}`,
  `{[lo,hi)}` and `{[lo,lo],[hi,)}`;
- a `bit(n)` takes `n` zeros, `n` ones and `1010…` to that length, for an `n` up to 4096, and a
  `bit varying` the empty string, `1` and `10`;
- an enum takes its labels, eight at most;
- a composite takes a row of the first ordinary value of each field, that row with its first
  field NULL, and the row with every field NULL; it takes none where a field has no ordinary
  domain;
- a domain takes what the type it is over takes, and an array one to three of what its element
  type takes.

What a column's type is made of is read off the catalog once the DDL has run, and a value is kept
only where the column's declared type reads it (`pg_input_is_valid`): a `varchar(1)` takes `A`
alone, and a domain nothing its check refuses. A column with an ordinary domain takes one of these
in about half its cells. A column without one takes one in every cell, but for the NULL a nullable
column holds at the usual rate. A parameter of an integer, a number or a string type takes one
about half the time, and a parameter of any other type takes none.

These trials are drawn from a stream of their own after every other block, the row trials
included, so each trial before them is the trial it was. Like the row trials, they are not counted
among the trials that ran, in the pair's verdict or in the trials and rows the run reports: a pair
can only gain a counterexample. One in which a statement raises is skipped and not reported, since
`1 / (a + 1)` at `-1` is an error, and one in which a statement does not finish in time ends them,
unreported as well: a recursion that counts down to zero never gets there from `-1`. They are not
run under the gather rule, nor for a pair whose parameters do not line up; nor once a special or a
row trial has run out of time; nor where no trial before them ran both statements, since that
pair's verdict is the error those raised. A pair with no such column or parameter runs exactly the
trials it ran without. The DuckDB engine draws none.

Two more blocks bind a parameter as no domain does: to NULL
([A parameter may be NULL](#a-parameter-may-be-null)) and to a pattern
([A `LIKE` parameter may be a pattern](#a-like-parameter-may-be-a-pattern)). The last block of all
draws the rows themselves another way:
[Rows the schema's constraints let in](#rows-the-schemas-constraints-let-in).

### Rows the schema's constraints let in

Every draw above is of one column on its own, from a small domain or from a value the pair
names. Two kinds of table take no such row, or hardly one:

- **A table a `CHECK` holds to other values**: a `NOT NULL` column under
  `state IN ('on', 'off')` or `level >= 10` takes none of `'a'`, `'b'`, `'c'` or `0`, `1`, `2`.
- **A table whose rows must name a row of another by several columns**: each column of the
  foreign key is drawn on its own, so all of them seldom agree with one row of the table it
  references.

Such a table was empty on every trial. The run said so (`caveat: no generated row of gadget was
accepted`), and a pair that differs only on a row of it had no counterexample (#603):

```sql
CREATE TABLE gadget (
  id int PRIMARY KEY,
  state varchar(8) NOT NULL CHECK (state IN ('on', 'off')),
  level int NOT NULL CHECK (level >= 10)
);
SELECT id FROM gadget;
SELECT id FROM gadget WHERE level > 10;
```

Where the schema has a `CHECK` that holds a column against constants, or a foreign key, the
Postgres, the MySQL and the SQLite engines run a last `--trials / 4` trials, the constraint
trials, from a stream of their own after every other block:

- **A column a `CHECK` holds takes the values the `CHECK` accepts**, in every cell that is not
  NULL. A `CHECK` is read off the DDL as a conjunction of comparisons of a column with a
  literal, of `BETWEEN`s and of `IN` lists, and each says on which side of its constants the
  rows are:
  - `c >= 10` gives `10` to `13`, `c > 10` gives `11` to `14`, `c <= 10` gives `10` down to `7`
    and `c < 10` gives `9` down to `6`;
  - two ends give what both accept: `yr > 1701 AND yr < 2100` gives `1702` to `1705` and `2096`
    to `2099`;
  - `c IN ('on', 'off')` and `c = 5` give the list, and nothing else;
  - a constant anywhere else in a `CHECK` (`c <> 7`, under an `OR`, a `NOT` or a function) gives
    itself and its two neighbours, since which side the rows are on is not read;
  - a date is stepped by the day, a timestamp by whole days, and a string is taken as it is. A
    boolean, a JSON and an array column take nothing.

  The pair's own literals for the column stay among its values as far as the `CHECK` leaves
  room: inside the range, and none beside a list. So `yr = 2009` is still met by a row. A
  column that may be NULL is NULL in one cell in five.
- **A foreign key is filled from a row of the table it references.** The tables are drawn and
  loaded one by one, a referenced table first, and a row's foreign key takes all its columns
  from one row the engine has accepted into that table. Two keys over one column agree where a
  row lets them. A key that may be NULL is left NULL one time in five. A key to the table itself
  takes a row drawn before it.
- **Every other column is drawn as in a literal trial**: from the pair's literals for it in
  about half its cells, and from its small domain otherwise. On the Postgres engine a column of
  a type with no ordinary domain (an enum, a range) takes its extended values.
- **The engine still decides which rows are valid.** Nothing here evaluates a `CHECK`: what is
  read off one only says where to draw, and a row the engine rejects is left out, as in every
  other trial. A `CHECK` read wrongly costs rows, never a false counterexample.

These trials count toward nothing, as the row and the extended trials do not: none is among the
trials that ran, in the pair's verdict or in the trials and rows the run reports, so a pair can
only gain a counterexample. One in which a statement raises is skipped and not reported
(`100 / (level - 10)` raises on the row `level = 10`, which says nothing of the pair), and one in
which a statement does not finish in time ends them. They are not run where no trial before them
ran both statements, nor once an earlier block has run out of time; on the Postgres engine not
under the gather rule, nor for a pair whose parameters do not line up. One thing they change
beside a counterexample: the `no generated row of … was accepted` caveat is no longer said of a
table these trials got a row into, since the pair was then not compared over an empty one.

Every trial before them draws exactly what it drew, and a pair whose schema has no such `CHECK`
and no foreign key runs exactly the trials it ran without. What is not read: a `CHECK` that
compares two columns (`a <= b`) or an expression of one (`length(s) > 3`), the `CHECK` of a
Postgres domain, and anything a trigger enforces. On the MySQL engine a `REFERENCES` written on
a column is no foreign key, as it is none to MySQL. The DuckDB engine enforces neither
constraint, and runs none of these trials.

### Further rounds, up to a time limit

The trials above are a fixed schedule: the same for every pair, on every machine, and over in
about a second. Two kinds of difference they do not reach (#604):

- **One that needs a larger table.** `HAVING count(*) >= 5`, the third row of a `LIMIT 3`, a
  window five rows wide: no table of five rows shows it, and a table with a one-column key does
  not even hold five, since its key is drawn from three values.
- **One that a few more instances would show.** Another seed finds what seed 0 does not
  (`sqleq-check --fuzz-seed`), and so do more trials at the same seed.

`--budget SECONDS` goes on where the fixed schedule found no counterexample, with **further
rounds**, until the pair has had that long. It is off by default, and without it a pair is
answered exactly as before.

- **A round is a run of the engine's whole schedule at another size and seed**: its ordinary,
  small, literal, special and constraint trials, and on the Postgres engine the others too. The
  rounds go through four sizes in turn, and each has a seed of its own:

  | round | rows a table | trials (`--trials`) |
  |-------|--------------|---------------------|
  | 1, 5, 9, …  | 12 | 40 |
  | 2, 6, 10, … | 40 | 16 |
  | 3, 7, 11, … | 24 | 24 |
  | 4, 8, 12, … | 80 | 8  |

  Every size is past the fixed schedule's five rows: measured on pairs known to differ, a round
  of five-row tables found the least of any size, since that is where the fixed schedule has
  already looked, and the larger sizes about as much as one another. With `--rows` and
  `--trials` other than their defaults, both columns scale by the same factor.
- **A repeated key keeps its row.** In a round, a row that repeats an earlier row of its table
  on a key (a primary key, a `UNIQUE`, a unique index, or a sequenced column) takes a value of
  its own in one column of the key: `3`, `4`, … for a number, `d`, `e`, … for a string, the
  days after the date domain for a date or a timestamp. A table with a one-column key then
  holds as many rows as the round draws. The other columns keep their small domains, so a
  column that refers to the key still meets it, and many rows share a value of it.
- **A statement gets one second**, where a trial of the fixed schedule gives it ten, and never
  more than half of what is left of the budget. One that is not through ends the round, and the
  next goes on at another size.
- **A round counts toward nothing.** Its only way to change the answer is a counterexample.
  Whatever else it comes to (an error, a statement out of time, no difference) is dropped, and
  the pair is answered as the fixed schedule left it: the same label, the same `partial:` and
  `caveat:` lines. So with a budget a pair can only gain a counterexample.
- **The report names the round.** A counterexample from one is followed by
  `further: round 3 (24 rows, 24 trials)`. No such line means a trial of the fixed schedule
  found it.

`--further N` runs `N` rounds however long they take. The rounds are fixed by the seed and their
number, so `--further 3` runs again what `further: round 3` was found by under a budget, on any
machine. The one thing that can differ between two runs is a statement that ran into its limit
on one and not on the other. Both options together run at most `N` rounds within the budget.

The budget is counted from the start of `sqleq-fuzz` in `file` and `row` mode, its database
server's start included, since that is what a caller's own time limit is counted from; in `csv`
mode from the start of each row. A round that is under way at the end stops before its next
trial, so `sqleq-fuzz` is through about when the budget is, and a caller that kills it should
leave a second or two past it.

**When a round is begun, and when its trials end.** A round puts the pair's schema in place
over again, in a database of its own, and puts it away at its end. Nothing holds either to the
budget, since a round's statement limit is for its `SELECT`s, and on a schema of many tables,
on a MySQL server busy with other pairs, each takes a second or two. So the engine times the
set-up on the pair itself, and the MySQL engine the drop of the pair's database as well
(PostgreSQL rolls a pair's transaction back, and a SQLite database is the pair's own). With the
longest of each, over the fixed schedule and the rounds so far:

- a round is begun only with more left of the budget than twice what the schema costs to put
  in place and away, which leaves its trials at least as long as that, and never with 150 ms
  or less;
- a round's trials are over before the budget's end by what putting the schema away takes.

A round begun with less ran past the budget by up to that cost, without a trial (#609).

What a budget does not change: which pairs are compared (a pair the fixed schedule withdrew, or
could not run, gets no round), the gather rule's pairs, and the DuckDB engine, which has no
limit to hold a statement over a large table to and runs no round.

`sqleq-check --fuzz-budget SECONDS` passes a budget on, and records it, and the round of each
counterexample that is from one, in the answer (`f_raw.budget_s`, `f_raw.further`). It refuses
one with `--expect pinned`, whose pins are answers of the fixed schedule, and with `--portfolio`.

## Validation

`cargo test` runs a self-contained suite (no corpus) covering the bag-semantics, uniqueness-recovery,
time-freezing, and non-equivalence-detection rules. Its answer on every pinned pair is pinned as
well, and CI checks those pins with `sqleq-check --expect pinned --axes fuzz`
([`tests/pairs/README.md`](../tests/pairs/README.md)). How a counterexample is played against the provers'
proofs, and what that cross-check has caught, is in [`docs/VALIDATION.md`](VALIDATION.md).

## Notes

- Clean-room; shares no code with the NonCommercial VeriEQL.
- DuckDB is linked from its own release library (`duckdb` crate, MIT). The build downloads it once
  into `target/duckdb-download/`, or links the one `DUCKDB_LIB_DIR` names; the build copies it
  into `target/<profile>/`, beside the binary, which finds it there through an rpath relative to
  itself, so a built tree can be moved. Parsing uses `sqlparser` (the same parser as
  `sqleq-frontend`); `regex`, `rand`, `csv` and `serde_json` complete the dependency set — all
  permissive licenses.
