# Changelog

Notable changes to sqleq, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html): before 1.0, a minor version may change
the command line, the IR or the library's API.

## [Unreleased]

### Added

- **`--dialect mysql`** on `sqleq-frontend` and `sqleq-check`, and a `-- dialect: mysql` header in
  a case file: the pair is read as MySQL 8.4 reads it, under its default `sql_mode` and the
  collation `utf8mb4_0900_bin`. The default is `postgres`, and a PostgreSQL pair lowers to the
  plan it lowered to before. This first step is sound by refusal. It reads what the two dialects
  mean alike (joins, `IN`, `EXISTS`, `COUNT`, `SUM`, `MIN` and `MAX`, `CASE`, `COALESCE`, set
  operations, typed date literals) and what MySQL reads otherwise and a plan can state: a `NULL` sorts first,
  a string may be in double quotes, a column is named in any case, a name may be in backticks.
  It refuses, by name, everything MySQL computes otherwise than the plan's operator of that name:
  `||`, a string compared with a number, or with a date unless it is a date written out, a string
  used as a condition, a product of decimals, and every function but a short list. MySQL's
  division is read as functions of its own that the provers read as nothing more, each NULL of a
  zero divisor: `a DIV b` and `a % b` (and `MOD(a, b)`), which are exact and read wherever a value
  is, and `a / b` and `AVG(x)` (as `SUM(x) / COUNT(x)`, which MySQL computes alike) of a number of
  scale 0, only where the quotient is a select item that nothing reads on its way to the result.
  MySQL keeps more digits of a quotient than it shows (`1 / 3 = 0.3333` is false), and which of
  them a query reads depends on how MySQL runs it, so a quotient compared, computed with,
  aggregated, grouped, made distinct, sorted by (an `ORDER BY … LIMIT` written alike on both
  sides included), or put through a set operation or a subquery is refused, and so is the quotient
  of a `DECIMAL` of another scale. Seven spellings
  only MySQL has are read as the ones both dialects have: `IFNULL(a, b)` as `COALESCE`,
  `IF(c, a, b)` as a `CASE`, `ISNULL(a)` as `a IS NULL`, `a <=> b` as `IS NOT DISTINCT FROM`,
  `CONCAT` over strings as `||`, `JOIN` without `ON` as `CROSS JOIN`, and `LIMIT a, b` as
  `LIMIT b OFFSET a`. A condition used as a number is the integer MySQL makes of it (`SUM(a = 1)`),
  and a number used as a condition is true where it is not 0 (`WHERE x`); the plan says both in
  so many words. A condition as the operand of another operator is read in parentheses only, and
  `TRUE` or `FALSE` as a key of `GROUP BY` or `ORDER BY` is refused. MySQL's dates are read:
  `DATEDIFF`, `DATE`, and a date moved by a whole number of days (`DATE_ADD` and `DATE_SUB` of
  `INTERVAL n DAY`, `ADDDATE`, `SUBDATE`, `d + INTERVAL n DAY`, `d - INTERVAL n DAY`), each a
  function of its own that the provers read as nothing more (MySQL's `DATE_ADD` is NULL past
  `9999-12-31`), and a date written out in a string (`'2019-01-05'`) compared with a date is that
  date; moved by days, it is the string MySQL computes (`'2019-01-06'`). Another unit than `DAY`,
  a day count MySQL rounds or reads from text, an `INTERVAL` before the date, any of these over
  other strings, a string beside a date in `IN` or `BETWEEN` with a value that is no date (MySQL
  then compares all of them as dates), a simple `CASE` over a string with a date in a `WHEN`,
  `DATEDIFF` and `DATE_ADD` of a date that may have been moved by days (MySQL's computed zero
  date, which a date of the year 0 moved forward is too), and `DATE` of the value of `MIN` or
  `MAX` are refused, as are two spellings the reader makes one (`IFNULL` and `COALESCE`, `IF` and
  `CASE`, a date moved forward and one moved back, a date written out moved by days and the date
  it gives or another move that gives it, `CONCAT` over `CONCAT` and `CONCAT` of three values)
  where MySQL would match one with the other as a `GROUP BY` key, or under `DISTINCT` as an
  `ORDER BY` key. MySQL matches those as
  written, and so does the lowering in this dialect: two expressions that lower to one value but
  are written apart (`d = '2019-01-05'` and `d = DATE '2019-01-05'`) are not one key. It also
  refuses what MySQL does to a value the plan has no word for: a sum of decimals past the 65
  digits a `DECIMAL` holds, a comparison of two numbers of two scales where neither is a constant
  (joined on, an `INT` and a `DECIMAL(10,2)` are cut to one type), a comparison of a column with
  a constant its type may not hold (`2.5` for an `INT`, a second's fraction for a `DATETIME`:
  read off a key, the column is compared with the constant rounded), a comparison of a column
  with a string MySQL may compute once that may be longer than the pair's shortest `VARCHAR` (a
  subquery, a column whose derived table spells the string: read off a key, the column is
  compared with the string cut to the key's length), a table with a key over an expression, an
  `OFFSET` in the subquery of `EXISTS` (MySQL 8.4 skips rows of the subquery without its
  `DISTINCT`), a column declared `NOT NULL NULL`, a whole number from 2^63 up
  to 2^64 (unsigned), a null test on a date where a `DATE` column is `NOT NULL`, a scalar
  subquery that returns a date off a column, and a `CASE` or `COALESCE` that returns a date `MIN`
  or `MAX` may take off a column (MySQL reads the zero date as NULL in all three). It refuses
  two forms MySQL's optimizer returns other rows for: a derived table or `WITH` query it merges,
  on the side of an outer join that may be NULL, that selects more than columns (MySQL reads
  `1 + 1 AS x` there as 2 on a row the join fills with NULL), and a null test that is not a
  condition of its own where a column of a `UNION` is in reach (MySQL reads `x IS NULL OR x = 0`
  off the union's key as one row). And it
  refuses a name MySQL looks up elsewhere than the lowering does: a column two tables of the query
  have, named without its table, and a column of the query's own tables in `HAVING` that is not
  among the select items and the `GROUP BY` keys. `GROUP BY` is read as MySQL reads it under
  `ONLY_FULL_GROUP_BY`: a column outside the keys is one value in each group where the keys
  determine a `UNIQUE` key of `NOT NULL` columns of its table, or an equality in `WHERE` or in the
  `ON` of an inner join ties it to one that is (`ON t.id = s.team`, `WHERE id = 3`); a key that
  is an expression is matched with a whole select item or `ORDER BY` key and no part of one
  (`SELECT (team + 1) * 2 … GROUP BY team + 1` is ERROR 1055), written alike, parentheses that
  group nothing and a chain of `AND` or `OR` however grouped aside (`a - (b - c)` is not
  `a - b - c`); an expression that holds a query is matched with nothing written alike, the item
  being its own key only by its position or alias; a name of `HAVING` is the select
  alias of that name before it is a column, and the column where a `GROUP BY` key is written as
  it; a number that is no position (`1.5`, `-1`) is a constant in `ORDER BY` as in `GROUP BY`; and
  an `ORDER BY` without a `LIMIT` is read before it is dropped, so that a key MySQL rejects there
  (1055, 3065, 1054, 1052) or the frontend cannot read is refused; a page both sides take alike
  is kept for the lowering to read where its key holds a query, and a position in parentheses
  is a position to it, in both dialects (`ORDER BY (2)`). A position of 2^32 or more,
  which MySQL reads modulo 2^32, is refused, and so is a key MySQL may read as a select item
  of another value: one written as an item that reads a column of a query around, and a simple
  `CASE` beside a searched one of one list of arguments in one select, which MySQL takes for
  one another, and merges as two keys. A select alias inside an
  aggregate or a subquery of `HAVING`, one whose `GROUP BY` key is another alias or the position of
  an item that is the column of its name, a name that two select items answer to (1052), and a
  dependence MySQL reads off the `ON` of an outer join or a derived table's keys are refused. A line that names a
  dialect and is not the header (`-- Dialect: mysql`, `--dialect: mysql`) is a setup error and
  not a comment. The plan says `"dialect": "mysql"`; `sqleq-solver` and `sqleq-cvc5` repeat it in their answer, and
  `sqleq-check` takes no proof that names another dialect than its pair. `sqleq-check` runs
  `sqleq-fuzz --engine mysql` on a MySQL pair, and never the Postgres engine, and it takes a fuzz
  answer only when its `engine:` line names the engine of the pair's dialect; the Lean axis and
  the JVM fork answer `unsupported`. See
  [docs/SOUNDNESS.md](docs/SOUNDNESS.md#a-pair-written-in-mysql), and the pairs under
  [`tests/pairs-mysql`](tests/pairs-mysql/README.md).
- **A `GROUP BY` position** (`GROUP BY 1`, `GROUP BY (1)`) is read, in both dialects, as the select
  item at that position, where it was refused. A position past the select list, of an item with
  an aggregate in it, or at or after a `*` is refused, and in a PostgreSQL pair so is every other
  constant, which PostgreSQL rejects (see Fixed).
- **`sqleq-fuzz --engine mysql`** runs a pair of `SELECT` statements on a MySQL 8.4 server and
  reads them as MySQL does: `1 / 2` is `0.5000`, `a || b` is `a OR b`, a `NULL` sorts first, and
  `'1.0' = 1` holds. Its verdict is a claim about MySQL 8.4 under its default `sql_mode` and the
  binary collation `utf8mb4_0900_bin`, so strings compare by identity, and its output says
  `engine: mysql 8.4.N`. It is the `mysql` cargo feature, off by default, and runs on a server
  that is already up, named by `SQLEQ_MYSQL_URL`; it creates a database per pair there and drops
  it. It runs only what parses as a `SELECT` over the pair's own tables that calls built-in
  functions of their arguments, each one through `PREPARE`, and no mutation, parameter, view or
  routine: those pairs are `NOT-COMPARABLE`. Each instance is read by statements prepared for it,
  since MySQL 8.4 may return other rows the second time it runs a prepared statement than the
  first (a `WITH` query read in `FROM` and under `NOT IN` loses some, which made a counterexample
  of an equivalent pair). A `FLOAT` or a `DOUBLE` is compared as a number, to
  a tolerance. See [docs/fuzz.md](docs/fuzz.md#the-mysql-engine).
- **`sqleq-check --fuzz-seed N`** runs `sqleq-fuzz` at another seed than 0. Another seed draws
  other instances, so it can refute a pair seed 0 finds no counterexample for. The trial count is
  unchanged, a run that names no seed is the run it was, and `--expect pinned` takes no seed but
  0, the one the pins were blessed at.
- **`sqleq-fuzz` draws values its small domain left out** (#329): a negative integer and one of
  two digits, a fraction, a string of more than one character or in upper case.
  And a column of a range, a multirange, a `bit(n)` or `bit varying`, an enum or a composite type
  now holds values of that type: it was drawn as an integer or a string, PostgreSQL rejected every
  such row, and the table stayed empty, or NULL in that column. A pair that differs only on such a
  value got `no-counterexample`: `abs(a)` against `a`, `round(x)` against `x`, `upper(r) IS NULL`
  against `r IS NULL`. They are drawn on the PostgreSQL engine in another `--trials / 4` trials,
  from a stream of their own after every other trial, so a pair can only gain a counterexample.

### Changed

- **The `duckdb` feature links DuckDB 2.0.1,** where it linked 1.5.6 (the `duckdb` crate, now
  1.20001). A verdict from `--engine duckdb` is a claim about the engine's own semantics, and
  names the version. The build puts the library in `target/<profile>/`, beside the binaries, where
  it was under `deps/`.
- **The cvc5 axis needs a cvc5 where an empty table has no group** (cvc5/cvc5#13151), and
  `tools/build_cvc5.sh` builds one, `28dd0643` on `bags-algebra-partition`. `GROUP BY` is now a
  bare `table.aggr`, and an aggregate without it a fold, one row also over an empty table. On the
  previous cvc5 this encoding gives false proofs, so `cargo build --features cvc5` refuses a cvc5
  the script installed at another commit: run the script again after a pull that moves the pin.
  The axis's answers are not comparable with the previous pin's: the pinned pairs
  `joins/self_join_on_a_key_is_not_distinct_from`, `windows/rank_partitioned` and
  `windows/rank_two_keys` are no longer proved.

### Fixed

- **A constant key of `GROUP BY`, `ORDER BY` or `DISTINCT ON` is read as PostgreSQL reads it.**
  PostgreSQL reads an integer constant as a position in the select list, through parentheses and
  under a `-` its grammar folds into the constant, in each base it writes integers in, and rejects
  every other constant. The frontend lowered `GROUP BY (1)`, `GROUP BY -(-1)`, `ORDER BY -(-1)` and
  `DISTINCT ON (-(-1))` as the numbers, which sort and group nothing, and `GROUP BY -1`, `'a'` or
  `NULL` and `ORDER BY 'a'` as constants, which PostgreSQL rejects; so `SELECT max(b) FROM t
  GROUP BY (1)`, which PostgreSQL rejects (an aggregate in `GROUP BY`), lowered to one group of all
  the rows. It rejected `GROUP BY 0x1` and `ORDER BY 0x1`, positions to PostgreSQL. Each is now a
  position or an error, as PostgreSQL has it. And a page both sides take alike is read so too
  before it is dropped: `SELECT (2) AS k … ORDER BY (2) LIMIT 1` on both sides, an error
  (42P10), was taken for a page over the item `(2)` and proved.
- **`sqleq-solver` answers inside its cap where one normalization round runs for minutes** (#326).
  Normalization's 25 seconds were read between rounds only, and one round on a term well inside
  the size budget can run for minutes: `SELECT g, max(a) FROM t WHERE a IN (…) GROUP BY g` against
  the same under `DISTINCT`, with 64 constants, and a full join under a `DISTINCT`, ended at the
  driver's cap as `timeout`. The time is now read inside a round. The step it runs out in is
  abandoned, and the rungs get the term the last finished step gave, which is equivalent to the
  input as the term a round ends on is. The first pair now answers `no-proof` and the second is
  proved, each inside the cap.
- **A proof by `sqleq-solver`'s lifted attempt no longer depends on how fast a round ran** (#360).
  The attempt normalizes with the squash lift for a second, read between rounds, and compares the
  term it has then. A round that began inside the second and outgrew the size budget dropped the
  attempt, with the term the round before it had left. So `SELECT DISTINCT g, max(a) FROM t WHERE
  a IN (…) GROUP BY g` against the same without `DISTINCT` was proved for a list of 16 constants,
  whose first round ends as the second does, and not for one of 32, whose first round is faster.
  Such a round is now taken not to have started, and the term before it is compared.
- **`SELECT … INTO p` among raw DDL's statements makes a table** (#352). PostgreSQL creates `p`
  from the query's columns, as `CREATE TABLE p AS` does. The frontend did not read the statement,
  so with a keyed `s.p` declared a bare `p` was read as `s.p`, and `SELECT DISTINCT id FROM p`
  was proved to be `SELECT id FROM p` over a table with no key. The statement now makes a
  relation whose columns are not read, temporary where it says `INTO TEMP`, and a pair over it
  is refused. A pair file was not exposed: there the statement is a third query.
- **A search path the DDL sets is no longer ignored** (#351). With `p` and `s.p` declared, `SET
  search_path = s, public` makes a bare `p` the table `s.p` to PostgreSQL. The frontend did not
  read the statement and took the bare name for the table declared bare, with its key, and it
  gave that table the key of an `ALTER TABLE p ADD PRIMARY KEY (id)` that came after the `SET`.
  Once the DDL sets a search path, a bare name that more than one declared relation answers to
  is now refused in a query, and a later DDL statement about it leaves each of them unread. A
  name only one relation has, and a name written with its schema, are read as before.
- **A temporary table is no longer read as the table of its name** (#350). In the session that
  made it, PostgreSQL reads a temporary relation in place of another of that name. The frontend
  did not tell the two apart. A table, a view or a `CREATE TABLE … AS` made under `pg_temp` was a
  relation of a schema named `pg_temp`, so a bare `p` was the permanent table, with its key. And
  after `CREATE TEMP TABLE p (id INTEGER PRIMARY KEY)` beside a keyless `p`, `DROP TABLE p` left
  the temporary table's key on the permanent one. Where a temporary relation and another share a
  bare name, a pair that reads the name is now refused, whatever a later statement drops or
  renames. A temporary relation alone is read by its bare name, however it was made temporary.
- **An index renamed with `ALTER TABLE <index> RENAME TO` is renamed** (#348). PostgreSQL takes
  `ALTER TABLE` on an index's name. The frontend looked the name up among the tables, found none
  and changed nothing, so the key kept its old name, a `DROP INDEX` of the new one left it, and
  `SELECT DISTINCT id FROM p` was proved to be `SELECT id FROM p`. The rename is now followed as
  `ALTER INDEX … RENAME TO` is.
- **A statement that a `ROLLBACK` undid is not read** (#349). The DDL's transaction statements
  were not followed, so `BEGIN; ALTER TABLE p ADD PRIMARY KEY (id); ROLLBACK;` gave `p` a key,
  and `SELECT DISTINCT id FROM p` was proved to be `SELECT id FROM p`. They are followed now, as
  PostgreSQL runs them: `START TRANSACTION`, `ABORT`, savepoints with `ROLLBACK TO` and `RELEASE`,
  `AND CHAIN`. Where a transaction is not followed, as a two-phase one is not, no table of the DDL
  is read. `sqleq-lean` reads the same statements.
- **`sqleq-check --bless` no longer overwrites a pin it has just added** (#346). A run that pinned
  an axis with no `expect` line and re-pinned a later axis whose answer had moved wrote the second
  where it had stood before the first went in above it. The header was left without the new line
  and with two lines for the later axis, which every later pinned run refused.
- **Two key declarations of one `CREATE TABLE` over the same columns are one key** (#345).
  PostgreSQL makes one constraint and one index of them: `CONSTRAINT u UNIQUE (k), PRIMARY KEY (k)`
  is a primary key named `u`. The frontend kept two keys, so after `DROP CONSTRAINT u` the table
  still had one, and `SELECT DISTINCT k FROM p` was proved to be `SELECT k FROM p`. They are now
  folded as PostgreSQL folds them, with its name for the result. The keys of an `ALTER TABLE` are
  not folded, as PostgreSQL makes an index for each.
- **`ALTER TABLE c INHERIT p` leaves `p` no key wherever it is written** (#347). A scan of `p`
  reads `c`'s rows from then on, so `p`'s key says nothing of what it reads. The statement was
  read only where `INHERIT` was its one operation and the reader still read `c`'s columns. With
  a second operation (`INHERIT p, ALTER COLUMN …`), on a `c` made with `LIKE` or altered before,
  and on a foreign table, `p` kept its key, and `SELECT DISTINCT id FROM p` was proved to be
  `SELECT id FROM p`. A table the reader has stopped reading is also still renamed by `RENAME TO`:
  left under its old name, it gave the new one to another schema's table of that name.
- **`a::char` is no longer one plan with `a::bpchar`** (#327). PostgreSQL reads a bare `char`,
  `character` or `nchar` as `character(1)`, which keeps the first character, and `bpchar` is the
  type with no length, which keeps the string. Both are one type to the IR, and the two casts
  were one `CAST` to it. A bare `char` is now the cast `char(1)` is, over a date or a timestamp
  too, and a cast to `char(n)`, `citext`, `box`, `circle`, `lseg` or `line`, or to an array of
  one, is named after its target: `a::bpchar[]` was one plan with `a::bpchar`.
- **`ROW(a, b) IS NOT NULL` is no longer proved the negation of `ROW(a, b) IS NULL`** (#323). A
  row is NULL where every field is and NOT NULL where none is, so a row with one NULL field is
  neither, and the provers read both tests as a scalar's. `ROW(a, b)` is now the row `(a, b)` is:
  read in `=`, `<>` and `IN` against another row, field by field, and refused everywhere else but
  as the operand of a cast (`ROW(a, b)::text`), which reads it whole. A
  column of a row type the DDL declares (a composite type, a table's row type, a domain over one,
  an array of one) is a row too, where it was a value of a type the frontend does not know: a
  query that reads one is refused, and so is a cast to such a type and a call of a function that
  returns a row. A pair over a composite column passed every axis, the fuzz included.
- **`"coalesce"(a, 0)`, the name in quotes, is no longer read as `COALESCE(a, 0)`** (#328).
  PostgreSQL reads `COALESCE`, `NULLIF`, `GREATEST` and `LEAST` as forms by keyword, so in quotes
  each is a function the schema defines, with whatever meaning it gives it. The pair was one plan.
  Such a call is now refused, and so is a call of a function named `trim_both`, `trim_leading`,
  `trim_trailing` or `qcast<n>`, the names the frontend gives `TRIM` and the casts it keeps:
  `sqleq-cvc5` read a schema's `trim_both` as PostgreSQL's `TRIM`.
- **`sqleq-fuzz` compares a `char(n)` or `bit(n)` result whole** (#331). Where two results print
  differently it reads each value back and compares under PostgreSQL's `=`, through a cast to the
  column's type. A result's type comes with no length, and `character` and `bit` so named are
  `character(1)` and `bit(1)` as a cast's target, so each value was compared by its first
  character, or its first bit: two queries that differ after it got `no-counterexample`.
- **A set-returning function is refused whichever one it is** (#322). The frontend's list of them
  had fourteen names, and every other was lowered as a scalar, one value for each row:
  `regexp_matches`, `string_to_table`, `json_each`, `json_object_keys`. The list is now every
  function PostgreSQL 17 marks as returning a set, with those of the extensions it ships
  (`sqleq::SET_RETURNING_FUNCTIONS`). And an `ORDER BY` key that changes its query's rows is no
  longer dropped as ordering only: `ORDER BY unnest(a)` returns a row for each element, and
  `ORDER BY count(*)` makes a query with no other aggregate one row. Both were one plan with the
  query without the `ORDER BY`.
- **`to_hex(a)` and `to_hex(b)` are no longer proved equal under `a = b`** for an `integer` and a
  `bigint` column (#320). The IR has one type for every integer width, and PostgreSQL prints a
  negative number at the width of its type: `ffffffff` and `ffffffffffffffff` for `-1`. A call of
  a function that reads its argument's type is now refused: `to_hex`, `to_bin`, `to_oct`,
  `pg_typeof`, `pg_collation_for`, `pg_column_size`, `pg_column_compression` and
  `pg_column_toast_chunk_id`.
- **`upper(r) IS NULL` over a range column is no longer proved the filter `r IS NULL`** (#321).
  `sqleq-solver` and `sqleq-cvc5` read a few functions as `NULL` exactly when an argument is, by
  name. `upper` and `lower` of a range are its bounds, `NULL` where it has none or is empty, and
  `to_char` of a timestamp or a date is `NULL` for an infinite one and for an empty format. Each
  name is now read so only over the operand types it is such a function for: `upper` and `lower`
  of a string, `to_char` of a number, `substring` with integer positions.
- **`SELECT q ISNULL FROM t` is no longer one plan with `SELECT q FROM t`** (#324). The parser read
  Postgres's postfix `ISNULL` after a select item as an alias. The frontend now reads it as the
  `IS NULL` it is, in a select list and everywhere else, so a pair that writes `x ISNULL` in a
  `WHERE` is lowered where it was refused. An alias written without `AS` that Postgres cannot
  read as one, because the word is a keyword it does not take for a bare column label, is refused:
  `a::nchar varying`, a cast to `varchar`, was read as `a::nchar AS varying`.
- **`s ~ r || 'a'` is no longer one plan with `s ~ (r || 'a')`** (#325). Postgres ranks the
  regular-expression operators with `||`, so the bare spelling is the text `(s ~ r) || 'a'`; the
  parser ranks them with the comparisons. A match beside an operator the two group differently
  is refused, on either side (`p = s ~ r` is `p = (s ~ r)` to Postgres, and was `(p = s) ~ r`).
  Parenthesised, either grouping is lowered. `a == b` is refused where it was read as `a = b`.
- **A build from a checkout with cargo 1.100 or later finds the PostgreSQL it fetched.** Cargo
  1.100 changed where a build script's output goes, and the build script counted directories up
  from it: the PostgreSQL landed under `target/<profile>/build/`, where `sqleq-fuzz` and its tests
  did not look, so they fell back to the one on `PATH` or reported none. The `duckdb` feature did
  not build on that cargo at all before the move to DuckDB 2.0 above.

## [0.1.0] - 2026-11-13

The first release, published on crates.io as `sqleq`: `cargo install --locked sqleq`.

sqleq decides whether two SQL queries are equivalent. It aims to return a proof when they are and a
concrete counterexample when they are not, by independent machinery, so each checks the other.
Query equivalence is undecidable in general, and many pairs come back undecided.

### Added

- **`sqleq-check`**, the command you run. It asks the backends you choose about each pair (files, a
  directory of them, or a corpus CSV) and reports what each answered. With `--portfolio` it runs them
  on each pair at once, under one deadline, for one combined verdict. A pair one backend proves and
  another refutes is an `alarm`, and fails the run. `--expect` policies make a directory of rewrites
  you expect to be safe into a CI test.
- **`sqleq-frontend`** reads PostgreSQL queries and DDL. It resolves names against the schema, types
  the expressions, and lowers each pair to an IR that provers read. The IR carries the schema's keys
  and nullability. It covers `SELECT` pairs (joins, grouping, subqueries, set operations, ordering
  with limits) and pairs of `INSERT`, `UPDATE` or `DELETE` statements. What it cannot lower
  faithfully it refuses, with the reason, rather than approximate.
- **`sqleq-solver`**, the default prover. It is a Rust rewrite of
  [SQLSolver](https://github.com/SJTU-IPADS/SQLSolver)'s proof engine over the frontend's IR, with
  Z3 compiled from source and linked in.
- **`sqleq-fuzz`**, the refuter. It runs both statements on PostgreSQL 17 over generated tables that
  honour the schema's constraints, and reports a difference as the rows that show it. DuckDB is a
  second engine, behind the `duckdb` feature.
- **Optional axes:**
  - the [QED](https://github.com/qed-solver/prover) prover, an external binary, as a second opinion
    (`--qed`);
  - the Lean axis (the `lean` feature, from a checkout). It proves pairs of `INSERT … VALUES` against
    `INSERT … SELECT * FROM unnest(…)`, and the Lean kernel checks each proof;
  - an experimental cvc5 axis (the `cvc5` feature, from a checkout).

[Unreleased]: https://github.com/datadog-labs/sqleq/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/datadog-labs/sqleq/releases/tag/v0.1.0
