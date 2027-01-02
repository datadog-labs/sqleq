# Changelog

Notable changes to sqleq, newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html): before 1.0, a minor version may change
the command line, the IR or the library's API.

## [Unreleased]

### Added

- **`sqleq-fuzz --budget SECONDS` and `--further N`: further rounds past the fixed trials (#604).**
  The fixed trials are over in about a second, draw tables of five rows, and hold a table with a
  one-column key to three, since a key is drawn from three values. A pair that differs only on
  a larger table (`HAVING count(*) >= 5`, the rows past a `LIMIT`), or on an instance a few
  more trials would reach, had no counterexample. With a budget, a pair the fixed trials found
  nothing for is run on further rounds until it has had that long: each round is the engine's
  whole schedule at another size (12, 40, 24 and 80 rows a table, in turn) and a seed of its
  own, with a repeated key given a value of its own so that the table holds the rows drawn,
  and a statement given one second. A round counts toward nothing: it changes the answer only
  by a counterexample, which the report then names (`further: round 2 (40 rows, 16 trials)`),
  and `--further 2` runs it again on any machine. Off by default, so a pair is answered as
  before without it, and the DuckDB engine runs no round.
  `sqleq-check --fuzz-budget SECONDS` passes a budget on and records it and the round
  (`f_raw.budget_s`, `f_raw.further`); it is refused with `--expect pinned`, whose pins are
  answers of the fixed trials, and with `--portfolio`. The suite harness's `sqleq_fuzz` row
  takes its budget from the run's new setting `FUZZ_BUDGET` (8 of a limit of 10 seconds in
  `run.toml`; `"0"` for the fixed trials alone). See "Further rounds, up to a time limit" in
  `docs/fuzz.md`.
- **An `UPDATE … FROM` may return columns of its `FROM` list.**
  `UPDATE t SET a = u.x FROM u WHERE u.k = t.c RETURNING t.id, u.s` was refused (a `RETURNING`
  item that may read the `FROM` list). Such a statement is now read over its join, under the
  assumption goal an `UPDATE … FROM` whose `SET` reads the list already has (no row of the
  target matches twice), and its list is the pair's `returning` goal: the query over the
  matches of the join, with each assigned column written as the value stored. Two lists of one
  text are still read, each over its own statement's join. Refused, each by name: a bare `*`
  or `u.*`, a whole row, a subquery, a system column. A `DELETE … USING` whose list reads the
  `USING` list stays refused. See "An `UPDATE … FROM` whose `RETURNING` reads the `FROM` list"
  in `docs/SOUNDNESS.md`.
- **A statement that writes several tables is compared, table by table.** A pair such as
  `WITH gone AS (DELETE FROM p … RETURNING id) DELETE FROM c WHERE pid IN (SELECT id FROM gone)`
  against another spelling of it was refused (a second statement that writes). Each statement
  of such a statement, a binding or the statement itself, reads the tables as they were and the
  rows the bindings before it return, so the pair is now a goal `rows:<table>` for each table
  the two write and `result` where both return rows. The goals are matched by the table,
  whichever statement of a side writes it and in whatever order. A bare
  `UPDATE … RETURNING` or `DELETE … RETURNING` is compared with the query over a binding that
  is that statement. Refused, each by name: one table written twice, two written tables of
  which one is not shown by the DDL to keep its rows in a heap of its own (a partitioned
  table, one another inherits from, a view), two written tables each at an end of a foreign
  key with an action (`CASCADE`, `SET NULL`, `SET DEFAULT`, on delete or on update), an
  `INSERT` in a binding or as the statement, two statements that do not write the same
  tables, and one that returns rows beside one that returns none. `sqleq-fuzz` on PostgreSQL
  now compares a query one of whose bindings writes with a statement that writes and returns
  rows. PostgreSQL only. See "Several statements that write" in `docs/SOUNDNESS.md`.
- **A query under a `WITH` binding that writes is compared.** A pair of statements such as
  `WITH w AS (UPDATE t SET … WHERE … RETURNING …) SELECT … FROM w JOIN u …` was refused whole
  (`WITH clause that is not inlined`). Postgres runs such a binding once and to the end, and
  every scan in the statement reads the rows as they were before it, so the pair is now
  two goals: `rows`, what the two bindings leave, compared as two `UPDATE`s or two `DELETE`s
  are, and `result`, the two queries with each binding read as the rows it returns (the rows a
  `DELETE` removes, as they were; the rows an `UPDATE` matched, as it leaves them). The pair's
  final `ORDER BY` is the queries'. Read so far: one binding that writes on each side, an
  `UPDATE` or a `DELETE` whose `FROM` or `USING` only filters, under a statement that is a
  query. Refused, each by name: an `INSERT` in a binding, a second binding that writes, a
  statement under the `WITH` that writes itself, a binding on one side only, a binding whose
  target or whose relations are called as a binding of the same `WITH` in a way a query would
  read otherwise, and whatever in such a statement tells that the binding has run other than
  the rows it returns: a row-locking clause, which skips the rows the statement itself wrote, a
  read of `xmax`, `cmin` or `cmax`, which the write stamps on a row the statement still reads,
  and a call of `pg_current_xact_id_if_assigned()` or `txid_current_if_assigned()`.
  `sqleq-fuzz` on PostgreSQL now observes such a statement by its rows and by the tables it
  leaves, where it had compared the rows alone, and answers `not-comparable` where it reads one
  of those three columns. PostgreSQL only. See "A `WITH` binding that writes" in
  `docs/SOUNDNESS.md`.
- **`ctid` is read as the place of a row: a `tid`, never NULL, and the key of a table whose
  scans read one heap.** A pair that named `ctid` got a nullable column of an opaque type whose
  `=` was not known to be identity, and no key. So nothing tied two scans of one table through
  it, and the usual way to delete or update a bounded set of rows was never proved against the
  statement it stands for: `DELETE FROM t WHERE ctid IN (SELECT ctid FROM t WHERE p)` against
  `DELETE FROM t WHERE p`, the same with `USING` or `EXISTS`, a join of a table to itself on
  `ctid`. And `ctid::text` was refused, as a cast that might tell two equal values apart. On a
  table the DDL creates, `ctid` is now a `tid`, a type whose `=` is identity, and `NOT NULL`;
  where the DDL shows the table neither partitioned nor inherited from, it is a key as well. A
  partitioned table's scan reads one heap for each partition, and two rows of two partitions
  may share a `ctid`, so there it is no key, nor on a table another inherits from (a pair of
  each kind, not equivalent on PostgreSQL 17 and 18, is pinned). Under a catalog inferred from
  the queries alone it is as opaque as before. An `UPDATE` that reaches its rows the same way
  is read and not yet proved. `sqleq-fuzz` gives a `tid` parameter a `tid` (`(0,1)`), where it
  gave it a digit and reported an error. See "`ctid` is the place of a row, and the key of one
  heap" in `docs/SOUNDNESS.md`.
- **An `UPDATE … FROM` whose `SET` reads its `FROM` list is compared, under an assumption the
  plan states.** Such a pair was refused (`SET value that may read the FROM list`): when several
  rows of the list match a row of the target, Postgres takes the new values from an unspecified
  one of them. The statement is now read over its target left-joined to the list, where a row
  that matched takes its values from the row beside it, and that reading is the statement
  exactly where no row of the target matches twice. So each side read this way adds a goal to
  the pair, `determinacy-a` or `determinacy-b`, with the new role `assumption`: its two queries
  are the target's rows once for each match and once for having one, and they are equal exactly
  where the statement is determinate. A pair is proved only where its claims and its
  assumptions are; `UPDATE t SET a = u.x FROM u WHERE u.k = t.c` is, against the same statement
  written another way, where `u.k` is a key. An unproved assumption decides nothing: `sqleq-cvc5`
  answers the assumptions first and reports a model as a candidate while one of them stands
  unproved. Plans carry `"role": "assumption"` on such a goal, and a reader refuses a role it
  does not know. Still refused: a `RETURNING` item that may read the list, a statement of this
  kind that uses `q_m` or `q_match` (the names of the frontend's match marker) itself, a pair of
  this kind whose two `WITH` clauses are not the same, and a MySQL or SQLite pair of such
  statements, as before. See "An `UPDATE … FROM` whose `SET` reads
  the `FROM` list" in `docs/SOUNDNESS.md`.
- **Two `RETURNING` lists that differ are compared as the queries they are.** A pair of
  `UPDATE`s or of `DELETE`s whose `RETURNING` lists were not one list was refused (`RETURNING
  that differs between the two queries`), whatever the lists were: `RETURNING *` against the
  columns written out, `RETURNING id` against `RETURNING $1` under `WHERE id = $1`, a column
  against the value assigned to it. Each list is now read over the rows its statement returns
  from: the rows a `DELETE` deletes, as they were, and the rows an `UPDATE` matched, as it
  leaves them. That pair of queries is the pair's second goal, beside the rows the statements
  store. An assigned column is read as the value Postgres stores, the cast to the column's
  declared type: after `SET i = 2.5` over an `integer` column, `RETURNING i` is `3` and not
  `2.5`. Still refused: a list on one side only, two lists of different widths, a list that
  differs and holds a subquery, a system column or the target's whole row, an `UPDATE` of a
  table with a generated column, and an `INSERT` whose lists differ. A pair whose lists are one
  list is compared as before, and a MySQL or SQLite pair of such statements is refused as
  before. See "Two `RETURNING` lists that differ are two queries" in `docs/SOUNDNESS.md`.
- **`ONLY t` is read where the pair names the table no other way, and `OPERATOR(pg_catalog.=)` as
  `=`.** Every table reference with `ONLY`, and every operator written by name, was refused, and
  with them the statements Postgres itself runs for a foreign key (`DELETE FROM ONLY u WHERE $1
  OPERATOR(pg_catalog.=) t_id`). *`ONLY`.* `ONLY t` reads the rows of `t` itself and the bare `t`
  those of the tables that inherit from it too. The frontend has one relation for a table, so a
  pair that names `t` both ways stays refused. A pair whose every reference to the table says
  `ONLY` is over one relation, the rows of `t` itself, and is lowered as if the marker were not
  there, with what the catalog says of `t`: its own rows meet its keys. `ONLY` of a partitioned
  table, which holds no row of its own, and of a name the DDL declares no table by are refused.
  `t *` is the bare `t`. *An operator written by name.* A comparison, an arithmetic operator and
  `||` written `OPERATOR(pg_catalog.op)`, or `OPERATOR(op)`, is the bare operator, in parentheses:
  Postgres gives every `OPERATOR(..)` one precedence, so `a OPERATOR(pg_catalog.+) b
  OPERATOR(pg_catalog.*) c` is `(a + b) * c`. The parser ranks the form one level lower, and the
  shapes where the two readings part are refused (`a OPERATOR(pg_catalog.=) b || c`, `x LIKE a
  OPERATOR(pg_catalog.||) b`). A name in another schema is an operator of the user's, refused as
  before. `sqleq-lean` reads neither marker nor name, as before. See "`ONLY` is read where the
  pair names the table no other way" and "An operator written by name" in `docs/SOUNDNESS.md`;
  the pairs are `tests/pairs/dml/*only*`, `schemas/only_*`, `schemas/table_star_*`,
  `comparisons/named_operator*`, `params/named_operator_types_its_parameter` and
  `refusals/named_operator_*`, `refusals/only_of_a_partitioned_table`.
- **A row is read in an ordering and in `IS [NOT] DISTINCT FROM`, and `SET (a, b) = (x, y)` as
  its assignments.** `(a, b) < (x, y)`, `<=`, `>` and `>=` were refused (`row comparison with
  Lt`), and with them the query that pages through a table by a keyset, `WHERE (created_at, id)
  > ($1, $2) ORDER BY created_at, id LIMIT 100`. So were `(a, b) IS DISTINCT FROM (x, y)`, the
  guard of an `UPDATE` that skips the rows already holding its values, and `UPDATE t SET (a, b)
  = (x, y)` (`row assignment`). Each is now what Postgres computes, written out over the fields.
  An ordering is decided by the first pair of fields that is not two equal values, NULL where
  one of that pair is, so `(a, b) <= (x, y)` is `a < x OR (a = x AND b <= y)`. Two rows are
  distinct where some field is distinct from its partner, and that is never NULL. A row
  assignment gives each column the field at its place, every field read off the row as it was
  before the statement. The provers see comparisons of scalars and nothing new. A parameter
  that is a field of a row takes its partner's type, as it does in the comparison written out;
  it took none, in a row `=` either. A row against anything but a row the query writes out is
  still refused, and so is `SET (a, b) = (SELECT …)`. A MySQL or SQLite pair refuses a row as
  before. See "A row is not a scalar" and "A row assignment is the assignments of its fields"
  in `docs/SOUNDNESS.md`; the pairs are `tests/pairs/comparisons/row_order_*`,
  `pagination/keyset_after_a_row_against_its_expansion`, `dml/update_row_*`,
  `dml/delete_rows_*` and `nulls/row_not_distinct_is_not_row_equality`.
- **`sqleq-cvc5` reads a row slice it has no term for as `sqleq-solver` does.** A slice whose `ORDER
  BY` leaves rows tied, or whose `LIMIT` or `OFFSET` is no constant, was refused
  (`unsupported-sort`) wherever it stood, and with it every statement that works through a table a
  page at a time: `DELETE FROM t WHERE id IN (SELECT id FROM t WHERE … ORDER BY created_at LIMIT
  $1)`. Two things change. *The same slice on both sides is one table.* A slice is read as a
  function of its source's rows, its keys and its counts ("A row slice is taken as deterministic" in
  `docs/SOUNDNESS.md`), and `sqleq-solver` proves over that reading: each such slice is matched with
  one on the other side that has the same keys and counts, the two sources are asked about as a pair
  of their own, and where they are proved to return the same bag both slices are replaced by one
  table that may hold anything the source's keys and `NOT NULL` columns allow. `sqleq-cvc5` now does
  the same, by the same code (`src/opaque.rs`), asking about two sources within half of what is left
  of the pair's time and five seconds at most. A proof over that table is a proof. A model over it
  is a candidate and says why: the table is held to none of the rows a slice returns. *A count no
  row changes has a term.* In a PostgreSQL pair, under keys that contain a key of the rows, `LIMIT
  $1 OFFSET $2` keeps the rows placed from `$2` up to `$2 + $1`, a NULL `LIMIT` being no limit and a
  NULL `OFFSET` none; it is asked for where a slice has no partner, so `… ORDER BY id LIMIT $1`
  against `… ORDER BY id NULLS FIRST LIMIT $1` is proved, which `sqleq-solver` refuses. A pair in
  which some slice has neither is refused as it was. *What it costs.* cvc5 answers where it refused,
  and where it does not answer, the pair runs out of its time where it was refused at once. Two
  sources that cvc5 is still preprocessing at their limit, which it does not act on there (#514,
  "Known limits" in `docs/CVC5.md`), cost the pair that limit and no more: the driver asks about two
  sources in a process of its own, itself started again on the plan with `--sources`, and ends it
  shortly after the limit (#562). The library's `cvc5::check` asks in its caller's thread, and
  `cvc5::check_asking` hands the question to the caller. See "A row slice with no term" in
  `docs/CVC5.md`; the pairs are `tests/pairs/pagination/slice*`, `two_slices_*`,
  `rows_computed_over_one_slice_two_ways` and `filter_over_a_slice_*`, and the driver's tests are
  `tests/cvc5/sources.rs`.
- **`unnest` of closed arrays in a select list is read as the call in the `FROM`.** `SELECT a,
  unnest($1::int[]) FROM t` and `INSERT INTO t (a, b) SELECT unnest($1::int[]),
  unnest($2::text[])`, the other spelling of a batch statement over arrays, were refused
  (`set-returning function UNNEST in scalar position`). The calls of a select list return their
  rows side by side, for each row of the `SELECT`, which over arrays that name no column is that
  row joined with the rows of one call of `unnest` over all the arrays. The calls are now moved
  into the `SELECT`'s `FROM` as that one call, where the rule below reads it, in a `SELECT` that
  computes its list row by row: Postgres expands the calls after grouping, aggregates and window
  functions, so a `SELECT` with any of those is refused as it was, and so are `DISTINCT ON`, a
  bare `*` beside the call, a call inside an expression or in an `ORDER BY`, and a call in a
  `RETURNING` or a `SET`, where Postgres accepts none. See "The rows of an array" in
  `docs/SOUNDNESS.md`; the pairs are `tests/pairs/unnest/listed_*`.
- **`= ANY` over a parameter's array is membership in the rows of `unnest` of it.** `WHERE id =
  ANY($1::bigint[])` and `WHERE id IN (SELECT * FROM unnest($1::bigint[]))` are one statement
  under two spellings, and were a pair no prover could decide: the first asked a symbol of the
  parameter and the second the table the plan declares for the call. In a pair that reads the
  call's rows, `x = ANY($n::T[])` is now `x IN` the elements of that table wherever only whether
  it is TRUE is read: a filter, the condition of a `WHEN`, which is what an `UPDATE`'s `WHERE`
  is read as, and an aggregate's `FILTER`. The two differ only over a `NULL` array, `NULL`
  against FALSE, which no such position tells apart; under a `NOT`, as `<> ALL` and wherever the
  value is returned they stay two terms, and so does an array under another element type than
  the call's. `IN (SELECT unnest(A))`, which was read as `= ANY(A)` in a filter, is read so in
  the condition of a `WHEN` and in a `FILTER` as well, so `UPDATE … WHERE x IN (SELECT
  unnest($1))` against `UPDATE … WHERE x = ANY($1)` is decided. See "The rows of an array" in
  `docs/SOUNDNESS.md`.
- **`unnest` of closed arrays in a `FROM` is read as its rows.** A table function in a `FROM`
  was refused, and with it the batch shapes that key a statement by arrays: `WHERE (a, b) IN
  (SELECT * FROM unnest($1::int[], $2::text[]))`, a join with `unnest($1::bigint[]) AS u (id)`.
  A call whose arguments name no column is now a relation of the pair. Over parameters cast to
  array types it is a scan of a table the plan declares for the call, with the position as its
  key and one column for each array; the table is named by the call, so one call is one table on
  both sides, and it is not tied to another call over the same parameters, which costs proofs
  and no soundness. Over `ARRAY[..]` constructors of
  constants and parameters it is the `VALUES` list of the elements, a shorter array padded with
  `NULL`. `WITH ORDINALITY` is read in both. A cvc5 model of a plan that reads a parameter's
  table is a candidate, since the plan does not hold the table to the parameter (`left_out`).
  PostgreSQL only, and under a declared or seeded catalog; an array that names a column, a call
  that mixes the two kinds and an element type the DDL declares stay refused. See "The rows of an array" in `docs/SOUNDNESS.md`; the pairs are in
  `tests/pairs/unnest`.
- **The provers cross-check the gather family.** An `INSERT … VALUES` against an `INSERT` over
  `unnest` of parameters has `$1` as a value on one side and an array on the other, and is
  refused with `$N` bound alike. Under the gather rule, the binding Lean proves such a pair
  under, the `unnest` side's array `$j` is column `j` of the `VALUES` rows. Asked to
  (`sqleq-frontend --gather`, `sqleq::gathering()` in the library), the frontend now lowers the
  pair under that rule: it writes the `VALUES` rows where the call of `unnest` stands and lowers
  the result as any two `INSERT`s. The plan says `"binding": "gather"`. The rule's conditions are
  `docs/LEAN.md`'s on plain cells (a parameter, a parameter cast to its column's type, `NULL`),
  on types and on where each parameter sits; a generated or computed cell stays refused. The
  `unnest` side may be any query over the one call, so a projection, a filter or a `WITH` around
  it is now something `sqleq-solver` and cvc5 are asked about. `sqleq-check` asks for the rule on
  every PostgreSQL pair and words each claim on such a plan by it: `proved-gather` and
  `proved-literal-gather` from `sqleq-solver` and the cvc5 axes, `emit-gather` and
  `emit-reflexive-gather` from the frontend. These are a cross-check and decide nothing: none
  passes `--expect equivalent`, none is what a `--portfolio` verdict rests on, none is evidence
  for a pinned truth. Each is a claim all the same: an alarm beside a `counterexample-gather` or
  a cvc5 model of the plan, and a false proof on a pair pinned not equivalent under a gather
  binding. A caller that does not ask gets the refusal it always got. A reader of a plan reads
  `binding` or refuses the plan (`ir::binding`); `sqleq-solver` and `sqleq-cvc5` echo it on each
  row, and `sqleq-check` counts a proof or a model only from a row that does. See "The gather
  rule: a second binding" in `docs/SOUNDNESS.md`.
  The pairs under `tests/pairs/insert_unnest` are now headed `-- catalog: inferred-seeded`, so
  that what each pins is the rule's answer and not the declared catalog's refusal of a `$N`.
- **A pair of `INSERT`s is compared by its rows in order where their order shows.** Two things
  make the order of an `INSERT`'s rows part of what it does: a column both statements leave out
  whose default is drawn for each row in turn (a sequence, an identity column, a random value),
  and an `ON CONFLICT` clause, under which a row meets the rows the statement stored before it.
  Both were refusals. Such a pair is now reduced to the question whether the two sources yield
  the same rows in the same order: each row is given its place as a first column, and the two
  lists are compared as bags. Two statements that write the same columns under the same clause
  do the same with each row, so the same rows in the same order leave one table. The order has
  to be in the source's text: a `VALUES` list, or a `SELECT` with no `FROM`, which yields one
  row at most. A query's rows come in the order the database reads them in, so every other
  source stays refused, with a reason that says so. Two `ON CONFLICT` clauses are the same where
  they name the same things: a column under Postgres's folding of names, the target under the
  name each statement gives it, a function's unquoted name in any case. A clause on one side
  only, and two clauses that differ in anything else, stay refused. A column whose every cell is
  `DEFAULT` is now read as a column the statement leaves out, whatever its default is. Under
  `ON CONFLICT` the question asked is more than the pair's (a row that always collides with an
  earlier one changes the list and not the table), so such a pair may be equivalent and not
  proved. And under a clause the values the two statements store are compared by their spelling
  and not by `=`, since the clause reads the rows it is given: an index it arbitrates by may be
  over `(n::text)`, and `DO UPDATE` reads the row as `excluded`. So `2.0` against `2.00` in a
  `numeric` column is not proved there, one parameter or one literal on both sides is, and a
  value read from a row is refused. See [SOUNDNESS.md](docs/SOUNDNESS.md), "Where the order of
  an `INSERT`'s rows is part of what it does".

- **`POSITION(a IN b)` is read, as the call `strpos(b, a)`.** The frontend refused the keyword
  form, which the parser reads as a node of its own (`unsupported: expr: Position { … }`). It is
  now rewritten with the other special forms into the call it is to PostgreSQL's grammar,
  `position(b, a)`, under the name of the function that is the same one over text, `strpos`. The
  quoted call `"position"(b, a)` takes that name too, so `position('a' in s)`,
  `"position"(s, 'a')` and `strpos(s, 'a')` are one plan. `pg_catalog.position(b, a)` keeps the
  symbol of its qualified name, and the MySQL and SQLite dialects refuse the form as before.
  (#528)

- **A pair of `INSERT`s need not write one column list.** The `INSERT` reduction compared two
  sources only under one explicit list in one order, and refused the rest. It now compares the
  rows the two statements add over the columns either of them writes. Two lists over the same
  columns in two orders are put in the DDL's order, so `(id, a) VALUES (1, 2)` and `(a, id) VALUES
  (2, 1)` are the same row. A statement with no list writes the table's first columns, as many
  as its source has, where its text says how many (a `VALUES` row, a list of expressions,
  `SELECT *` from one declared table). A column one side writes and the other leaves out is
  compared with the value the DDL gives it on the side that leaves it out: NULL, or the column's
  own default where that default written in the row stores the same value, which the catalog
  now keeps (`Table::omitted`): a number, a boolean, a clock function, or a string for a type
  whose input reads nothing but the string. A string default of a date or time type is not one:
  Postgres reads it when the DDL runs, so `DEFAULT 'now'` for a timestamp column is the time the
  table was made. A `VALUES` cell `DEFAULT` is that same value. Where the DDL states no such
  value for the column (also a sequence, an identity or generated column, a domain's default)
  the pair is refused. A list that is not
  as long as its source, a source wider than the table, and `VALUES` rows of two lengths, which
  Postgres rejects, are refused as `schema` errors; they were lowered before. See
  [SOUNDNESS.md](docs/SOUNDNESS.md), "An `INSERT` is compared by the bag it adds".

- **A plan lists the goals of a pair that asks more than one question.** Two `UPDATE … RETURNING`
  are compared on the table each leaves and on the rows each returns, and the plan stated both
  in one `UNION ALL` under a tag. It still does, in its two `queries`, and now states each as a
  plan of its own beside them, in a `goals` field (`[{"name": "rows", "role": "claim", "plan":
  {…}}, {"name": "returning", …}]`): the same claim, since the tag partitions the union.
  `sqleq-solver` and `sqleq-cvc5` answer the list, goal by goal, and call the pair proved where
  every goal is; the row of a pair that is not names the goal (`goal`). A list a driver does not read in full, with a goal it has no
  plan of or a role it does not know, is refused (`goals:…`) and not skipped. cvc5 often runs
  out of time on one table split in two by a union, and answers the two halves within it. The
  list is also the form later goals (an assumption a rewrite rests on, a second table written)
  are stated in.
  See `docs/SOUNDNESS.md`, "Shapes that look like something simpler", and `docs/CVC5.md`.

- **The provers read an `INSERT` whose `VALUES` rows hold a query.** `INSERT INTO t (k, v)
  VALUES (1, (SELECT max(a) FROM u))` lowered to a `values` node with a query in a cell, which
  sqleq-solver and cvc5 refuse (`values-nonliteral`). Such a list is now a `UNION ALL` of
  one-row projections (see #546 under Fixed), which both read: the statement is proved against
  `INSERT INTO t (k, v) SELECT 1, (SELECT max(a) FROM u)`, which is the same plan, and against
  its rows written in another order or under another column order, and is not proved against
  the same statement over `max(b)`.

- **The SQLite dialect reads a column outside the `GROUP BY` that the keys determine** (#484).
  SQLite takes such a column from one row of the group, so the query has one answer where every
  row of a group has the same value there. That is read where the column is equal to a key in
  every row grouped (`x = y` between two columns of one kind, a conjunct of `WHERE` or of the
  `ON` of an inner join), where `WHERE` holds it to a value written out, and where it is a column
  of a table whose key is among such columns: `SELECT t.title, COUNT(*) FROM staff s JOIN team t
  ON s.team = t.id GROUP BY s.team`. The plan groups by the column too, as in the MySQL dialect.
  A `PRIMARY KEY` or `UNIQUE` key that does not say `NOT NULL` holds any number of rows with a
  NULL in it, which are one group, so such a key counts only where each of its columns says
  `NOT NULL` or stands in one of those equalities, which hold of no NULL. With no `GROUP BY` the
  rows are one group, and SQLite returns NULL for a column of a table in the `FROM` where there
  is no row: such a column that `WHERE` makes one value is read there as its `MIN`. A column of
  a query in the `FROM` is not, since over no row SQLite computes the expression behind it
  (`7 AS x` is 7). Refused as before: a column whose rows differ within a group, SQLite's rule
  beside one `MIN` or `MAX`, and what would follow from the `ON` of an outer join, an equality
  of two kinds or with a float, or `IS NOT NULL`.
  `tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each reading; see `docs/SOUNDNESS.md`,
  "A column outside `GROUP BY`".

- **`sqleq-solver` proves a `CASE` against the `UNION ALL` of its branches.** `SELECT CASE WHEN
  d > 0 THEN c ELSE d END FROM t` against `SELECT c FROM t WHERE d > 0 UNION ALL SELECT d FROM t
  WHERE (d > 0) IS NOT TRUE` is one sum over `t` on one side and two on the other, and the bag
  congruence rung matched sums of terms one to one only. Sums of terms it cannot match that way
  are now compared row by row where every summand is a sum over the same rows: renamed to one
  set of vars, with the same tables in each, the two sides must count the same at every row,
  which Z3 decides as an equality of two integer sums of 0/1 terms. That also proves one split of
  a table against another, a table against its split, three branches, a split of a join over
  the same join, and an `UPDATE` (one `CASE` over the table) against the rows it writes under
  `UNION ALL` with the rows it leaves. A split that drops the rows whose `d` is NULL, counts a
  row twice, returns another value in a branch or uses `UNION` is not proved, and neither is a
  summand that reads a table twice or joins on another column, nor a row deleted and inserted
  again against the row updated. See [SQLSOLVER.md](docs/SQLSOLVER.md).

- **The SQLite dialect reads a comparison of two kinds, by affinity** (#484). SQLite converts
  one side of a comparison by the affinity of the other before it compares: a column has the
  affinity of its declared type, and a value that is computed or written out has none. Over
  typed rows the kinds and the affinities of the two sides say what that comes to, and the plan
  holds it in place of the comparison PostgreSQL would make. `name = 1` over a column of strings
  is `name = '1'`; `pay = ' 7 '` over a column of integers is `pay = 7`; `pay > 2.5` and
  `pay > '2.5'` are `pay > 2`, and `pay = '2.5'` holds of no row. Where one side stays a number
  and the other a string the comparison is true wherever neither is NULL, or nowhere, since a
  number is below every string: `pay < 'abc'`; `SUBSTR(name, 1, 4) = 2014` and
  `STRFTIME('%Y', x) > 2010`, where neither side is a column; and a column declared a date
  against a number or a string that spells one (`joined >= '2020'`). A date column against a
  string that spells no number is the comparison of two strings (`joined = '2020-01-01'`,
  `joined BETWEEN '2020-01-01' AND '2020-12-31'`). `BETWEEN`, `IN` over a list of values written
  out and the `CASE` of a value are read as the comparisons they are. Refused by name: what the
  rows decide (a column of numbers against a string that is read or computed, a column of
  strings against a number that is computed, an order of a date column and such a string); a
  string that spells a number with an exponent or in more digits than a number written out has;
  a float below 0.001 or of more than 12 digits against a column of strings, since SQLite 3.55
  writes `0.000986` as `0.0009859999999999999`; an integer against a float that is not written
  out; two values written out (`'1' = 1`); and a comparison of two kinds where the plan does not
  tell a column from a value, which is over a `CAST`, `MIN`, `MAX` or a column of a set
  operation, and anywhere in a pair with a float times `1.0`, a `CAST` of a number written out
  or of a float to REAL, a value read as a condition or an `IN` list of values that are not
  written out. Outside a
  comparison two kinds do not meet, as before. `tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0
  of each reading; see `docs/SOUNDNESS.md`, "Two kinds in one comparison".

- **The SQLite dialect reads the date and time functions** (#484). `STRFTIME`, `DATE`, `TIME`,
  `DATETIME` and `JULIANDAY` are functions of their arguments, which are strings: a time value,
  the modifiers after it and, of `STRFTIME`, the format before it. Each returns a string, and
  `JULIANDAY` a float. `DATE(x)` of a time value alone is one plan with `STRFTIME` of it under
  `%Y-%m-%d`; `TIME(x)` and `DATETIME(x)` are functions of their own, since of the time value
  `subsec` they write a fraction that no format of theirs does. Arithmetic over a `STRFTIME`
  under a format that writes digits alone (`%Y`, `%m`, `%d`, `%H`, `%M`, `%S`, `%j`, `%W`, `%w`)
  reads the integer the digits spell, so `STRFTIME('%Y', a) - STRFTIME('%Y', b)` is one plan
  with the difference of the two casts to an integer; `%J` and `%s`, which write a fraction of
  some arguments, are not read so, and neither is a string under `ABS` or `ROUND`, which make a
  float of it. The provers are told nothing of where a date function is NULL: it is NULL of a
  NULL and of a string that is no date. Refused by name: the clock and the time zone of the
  machine (`'now'`, `'localtime'`, `'utc'` or `'subsec'` written anywhere in a query that calls
  a date function, a date function with no time value, `CURRENT_DATE`, `CURRENT_TIME`,
  `CURRENT_TIMESTAMP`), a number as a time value, which is a day of the Julian calendar to
  SQLite, and `UNIXEPOCH` and `TIMEDIFF`. A query may still compute one of those words and a
  column may hold it: a proof is of the two queries run at one moment on one machine.
  `tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each reading; see `docs/SOUNDNESS.md`,
  "Dates in SQLite".

- **The SQLite dialect reads `LIKE`, `||` and the functions of strings** (#484). `x LIKE
  'pattern'` ignores the case of the ASCII letters and has no escape: it is in the plan as the
  `LIKE` that tells case apart, of SQLite's `LOWER` of the value and of the pattern in lower
  case, so `'%al%'` and `'%Al%'` are one plan, `name LIKE 'ann'` and `LOWER(name) = 'ann'` are
  proved equal by `sqleq-cvc5`, and `name = 'ann'` is another query. `LOWER`, `UPPER`, `LENGTH`,
  `INSTR`, `REPLACE`, `TRIM`, `LTRIM` and `RTRIM` are functions under names of the dialect's
  own, `||` of two strings is the provers' own, and so is `SUBSTR` (also spelled `SUBSTRING`)
  where its start and length are written out and not negative; from the end, or for a length
  that is computed, it is a function of the dialect's. `CAST(x AS INTEGER)` and `CAST(x AS
  REAL)` of a string are the number the string begins with. `sqleq-solver` and `sqleq-cvc5` are
  told that each of these but `REPLACE` is NULL where an argument is and of no other arguments
  (`REPLACE(x, '', NULL)` is `x`). Refused by name: a number where a string is read (`pay ||
  ''`, `LENGTH(pay)`, `pay LIKE '1%'`), which SQLite takes as the text it writes the number as;
  `||` beside arithmetic outside parentheses, which SQLite ranks above `*`; a `LIKE` pattern that
  is no string written out or holds a backslash, `ESCAPE`, `GLOB`, `REGEXP` and `MATCH`;
  `SUBSTR` from or for a float or a string. `tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of
  each reading, and PostgreSQL of its `SUBSTRING` and `LIKE` over the same strings; see
  `docs/SOUNDNESS.md`, "Strings in SQLite".

- **The SQLite dialect reads arithmetic, `AVG`, casts between numbers, and a condition as the
  integer it is** (#484). `+`, `-`, `*`, `/` and `%` are in the plan under names of the dialect's
  own, functions to every prover: SQLite's `+` of two integers is a float past 64 bits, its `/`
  and `%` are NULL of a zero divisor, and beside a float an integer is made one. `CAST(a AS
  REAL) / b`, `a * 1.0 / b` and `a / CAST(b AS REAL)` are one plan, and `a / b`, which cuts, is
  another. `AVG` of integers is the float of their sum over their count, `CAST(x AS INTEGER)`
  the integer of a float, `ROUND` always a float, and `ABS` the provers' own. A condition where
  a value stands (`SELECT a > 1`, `SUM(a > 1)`) is the `CASE` that returns 1, 0 or NULL, and a
  number where a condition stands (`WHERE a`) the comparison with 0. Past 64 bits a result is a
  float that `=` calls equal to an integer and arithmetic tells from it, so arithmetic over a
  result reads the arithmetic that made it, and what would compute with the result as a value
  is refused: a `/` or `%` of one, a `SUM` or `AVG` of one, arithmetic over a column or a `CASE`
  that returns one. Refused as before: arithmetic over a string, `SUM` and `AVG` of floats, an
  integer column against a float, a `CAST` to a string, `TRUE` and `FALSE`; and a condition as
  an operand outside parentheses, since SQLite ranks `=` below `<`. An integer written out and
  compared with a float is now the float written out, so `rate > 2` and `rate > 2.0` are one
  plan. `tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each reading; see
  `docs/SOUNDNESS.md`, "Arithmetic in SQLite".

- **The SQLite dialect reads `LIMIT`** (#484). `LIMIT n`, `LIMIT n OFFSET m` and SQLite's
  `LIMIT m, n` (the count last) are read wherever a query is, with counts written out in digits,
  and become the slice every dialect has, each key carrying SQLite's placement of NULLs: first
  where it ascends. An offset of 0 is left out. A subquery used as a value may be a query cut
  to a row by `LIMIT 1`, and the first row of a column sorted by itself is lowered as its `MAX`
  or `MIN` where no NULL can come first, as in PostgreSQL. A slice of groups sorted by an
  aggregate that is no select item (`GROUP BY team ORDER BY COUNT(*) DESC, team LIMIT 1`), which
  the lowering refuses elsewhere, is lowered in this dialect as the query with the aggregate in
  its select list, sliced, and projected back. Refused by name: a count SQLite reads otherwise (a
  negative one is no bound, a whole float or a numeric string is that number), `LIMIT ALL`, and
  an `OFFSET` with no `LIMIT`.

  Ties are **not** read as in the other dialects, where a slice is a function of its rows. Of the
  rows that tie where a `LIMIT` cuts, SQLite keeps the ones it reads first, and the same join
  written with its tables the other way round keeps another row under the same `ORDER BY … LIMIT
  1`. So a slice is read only where the plan says no tie can change the rows it keeps: it keeps
  no row, or its `ORDER BY` holds columns no two of its rows agree on (a key of a table that
  holds no NULL, the keys of a grouping, the columns of a `DISTINCT`, a key of each table of a
  join), or the rows that tie are alike in every column. `ORDER BY pay DESC, id LIMIT 1` is
  read; `ORDER BY pay DESC LIMIT 1` and a bare `LIMIT 3` are refused, also where both queries end
  in them alike. One exception: two queries that are one statement spelled twice (alike but for
  the case and the quotes of a name, the names their tables go by, and the words `AS`, `INNER`,
  `OUTER` and `ASC`) are one program to SQLite, which keeps the same rows twice, and are read
  whatever they leave to a tie. `tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each
  reading; see `docs/SOUNDNESS.md`, "A `LIMIT` in SQLite".

- **The SQLite dialect reads SQLite's own spellings of what the plan states** (#484). `==` is
  `=`; `IIF` is the `CASE` of its conditions and values, with an `ELSE` where a value is left
  over; `IFNULL` is `COALESCE` of two; a comma between tables is a join with no `ON`, grouped
  with the joins beside it from the left as SQLite groups it, so that the `ON` of a join after
  it reads the table before it. A name in double quotes that names nothing is the string of its
  text, as SQLite has it, where the text is written nowhere else in the pair but inside
  strings, comments and other such names, so that no table, column, alias or select item can be
  called by it; anywhere else the name is left a name. `VIRTUAL`, and `MATCH` where no value
  stands before it, are names, as they are to SQLite's grammar there. `CREATE INDEX` over
  columns of a table is read, and a `UNIQUE` one is a key of the table, which a `FOREIGN KEY`
  of a later table may point at. Refused by name: an index over part of a table, over an
  expression, or over a name in double quotes that is no column (to SQLite an index over a
  string), and a table or an index named `sqlite_…`, which SQLite does not create and the
  reader took for a table until now. `tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each
  reading; see `docs/SOUNDNESS.md`, "A name in double quotes" and "A keyword that is a name".

- **`--dialect sqlite`: a pair written in SQLite, read as SQLite reads it or refused** (#484).
  `sqleq-frontend --dialect sqlite`, `sqleq-check --dialect sqlite` and a pair file headed
  `-- dialect: sqlite` ask whether two queries are equivalent to SQLite 3.55.0 with foreign keys
  enforced, **over typed rows**: databases whose values are of the kind their column declares
  (an integer, a float, a string, a date as text), or NULL. SQLite stores any value in any
  column, and a proof says nothing of a database that does. The reader (`src/sqlite.rs`) follows
  the MySQL one: a list of the tokens and the constructs it reads, the one PostgreSQL lowering,
  and an audit of the finished plan that gives every column a kind and refuses an operation over
  two. It reads joins, derived tables, `WITH`, `GROUP BY`, `HAVING`, `DISTINCT`, set operations,
  `IN`, `EXISTS`, comparisons of two values of one kind, `CASE`, `COALESCE`, `COUNT`, `MIN`,
  `MAX` and `SUM` of integers, and a final `ORDER BY` with a NULL first as SQLite sorts it. It
  states what SQLite holds a table's rows to: a primary key holds NULL unless it says `NOT NULL`
  or is the row id, a `VARCHAR(n)` has no length, every integer type is of 64 bits. It refuses
  by name what SQLite means otherwise: two kinds in one comparison, arithmetic, `||`, `LIKE`,
  `CAST`, `LIMIT`, a condition read as a value, a column outside the `GROUP BY`, a select alias
  named in `WHERE`. The plan says `"dialect": "sqlite"`; `sqleq-solver` and `sqleq-cvc5` echo
  it, and `sqleq-check` runs the fuzz axis of such a pair on `sqleq-fuzz --engine sqlite`, which
  now compares the two lists of a pair the dialect reads. `--other-dialects-as` takes `sqlite`,
  and a suite's `sqlite` pairs are no longer passed over. Pins in `tests/pairs-sqlite`; see
  `docs/SOUNDNESS.md`, "A pair written in SQLite".

- **`sqleq-fuzz --engine sqlite`: a pair as SQLite reads it** (#484). A fourth engine runs a pair
  of `SELECT` statements on SQLite 3.55.0, compiled into the binary behind the new `sqlite`
  feature (off by default; no server, nothing downloaded; needs Rust 1.89). Its verdict is a
  claim about that SQLite, with foreign keys enforced and every other setting as SQLite ships
  it: `7 / 0` is NULL, `LIKE` ignores the case of ASCII letters, a NULL sorts first, a column of
  strings is compared with a number as text, `"x"` is a string where no column is called `x`.
  Rows are typed: each column holds values of the kind its declared type names (an integer, a
  float, a string, a date as text), or NULL, and a table with a column of another type is
  `NOT-COMPARABLE`. Only a `SELECT` over the pair's own tables is run, which SQLite's authorizer
  holds it to, and a side that reads the clock is `NOT-COMPARABLE`. Results are compared as bags
  under SQLite's `=`. The choices SQLite makes among rows (a column outside the `GROUP BY`, a
  subquery used as a value that returns several rows, `GROUP_CONCAT`) are no difference, and each
  side is run three times per instance, with its rows read in other orders, so a result that
  order chose is not compared. A side that ends in `ORDER BY … LIMIT n` is asked, on each
  instance, whether rows tie across the cut: where none do its rows are compared, and where
  some do, the number of rows. See `docs/fuzz.md`.

- **`sqleq-check` takes a benchmark suite whose pairs are written in several dialects.** A case
  whose `-- dialect:` header names `spark`, `calcite`, `cockroach`, `tsql` or `standard` is
  passed over, with one `note:` line that counts such cases by dialect, where it was a setup
  error before. `--other-dialects-as postgres` (or `mysql`, `sqlite`) reads them as that dialect
  instead: the answers are then about the text as that dialect reads it. Under `--expect pinned`
  such a case is still an error, and any other name still is one everywhere. A pair's header may
  carry a suite's `-- id:` and `-- note:`; neither is read. `bench/compare`'s reader takes the
  same dialect names.

- **The MySQL dialect reads `ROUND`** (#402), to a whole number of digits from 0 to 3 written out.
  MySQL rounds a quotient off the digits it keeps, not off the four it shows:
  `ROUND(2499 / 20000, 2)` is `0.12`, of `0.124950000`, where the quotient is shown as `0.1250`,
  and the same quotient rounded through a column of a derived table MySQL wrote first is `0.13`.
  So `ROUND` of a division written in the call (`ROUND(a / b, 2)`, `ROUND(AVG(x), 2)`), of two
  numbers of scale 0, is one function of the dividend and the divisor, `q_my_round_div_<n>`, with
  no quotient in the plan: an exact number wherever the call stands, compared, grouped by, sorted
  by and aggregated as one. `ROUND` of an integer is the integer, and of any other exact number
  `q_my_round_dec_<n>` of it. Refused: `ROUND` of a quotient it reads any other way (through a
  column, by a `HAVING` alias, under `IFNULL` or a minus), of a quotient of a `DECIMAL` of another
  scale, of a string or a date, and to any other count of digits (past three MySQL returns a
  quotient as shown). See `docs/SOUNDNESS.md`.

- **Lean proves `VALUES` cells that compute a value, under a verdict of their own** (#221).
  `sqleq-lean` refused an `INSERT … VALUES` pair whose cells compute something
  (`now() + make_interval(days := $2)`, a scalar subquery, a literal) against an `unnest` side that
  supplies that column's array (`VALUES cell is not a parameter, a cast parameter, NULL or a
  generator`). Such a pair is now proved by the generated cells' theorem, `EquivGatherGen`, through
  a checker of its own (`checkGatherComp`), and answered `proved-gather-computed`, or
  `no-witness-computed` where no witness shows the `VALUES` side can succeed. The claim: the
  `unnest` side reproduces the `VALUES` side when given what those cells evaluated to. It is weaker
  as a rewrite than a generated cell's, since the cell reads parameters the `unnest` side never
  receives, and the clock and the database at statement time, so nothing credits it that credits
  `proved-gather-generated`: `--portfolio` says `equivalent-gather-computed`, and a pinned pair
  states its truth under `-- binding: gather-computed`. A computed cell is read only where it can
  do nothing but give a value: calls of a short list of built-ins that are not volatile, no
  operator written by name, subqueries that are plain `SELECT`s over tables the DDL creates.
  Refused still: `nextval`, `clock_timestamp()` or any function off the list inside such a cell; a
  cast over a bare parameter that is not one of the parameter cells (`$1::varchar(8)::uuid`); a
  parameter shared with another cell; a cell in a `GENERATED ALWAYS` column; and any pair whose
  DDL holds more than `CREATE TABLE`, `INDEX`, `SCHEMA` and `SEQUENCE` statements, enum types and
  `INSERT`s, since a function, an aggregate, an operator, a cast, a domain, a view, a rule or a
  policy can make Postgres run something the cell's text does not show. A cell's type is not checked
  against its column's: a cell the column always rejects leaves a vacuous proof credited, which
  `tools/lean_replay.py` reports. That script now evaluates each computed cell on the `VALUES`
  side and gives the `unnest` side those values, in one transaction. See `docs/LEAN.md`.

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
  to 2^64 (unsigned), a null test on a date where a `DATE` column is `NOT NULL` or on a
  `COALESCE` that may return the zero date, a scalar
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
  answer only when its `engine:` line names the engine of the pair's dialect; the Lean axis
  answers `unsupported`. See
  [docs/SOUNDNESS.md](docs/SOUNDNESS.md#a-pair-written-in-mysql), and the pairs under
  [`tests/pairs-mysql`](tests/pairs-mysql/README.md).
- **A `GROUP BY` position** (`GROUP BY 1`, `GROUP BY (1)`) is read, in both dialects, as the select
  item at that position, where it was refused. A position past the select list, of an item with
  an aggregate in it, or at or after a `*` is refused, and in a PostgreSQL pair so is every other
  constant, which PostgreSQL rejects (see Fixed).
- **The `cvc5-bounded` axis** (`sqleq-check --cvc5-bounded`, `--cvc5-bound N`, default 3): cvc5 as
  a model finder. `sqleq-cvc5 --bound=N` makes each table a bag of exactly 0 to `N` symbolic rows,
  the smaller databases first, and reports the first database on which the two encodings differ.
  `no-model` (none that small) is no proof. Under `--portfolio` it runs beside the cvc5 axis on the
  same plan; its model is an alarm against a proof, and decides nothing alone. A pin of it carries
  its bound on a `-- cvc5-bound: N` line, which `--bless` writes and `--expect pinned` asks the pair
  at. See `docs/CVC5.md`.
- **A `CHECK` of a pair written in MySQL reaches the cvc5 axes** (#408), as one written in
  PostgreSQL does: the reader admits its condition as it admits a `WHERE`, and the plan of the rows
  it refuses passes the same walk a query's does. A `CHECK` MySQL computes otherwise than the plan,
  such as one that compares strings with no string column among them (MySQL compares those
  without case), and one `NOT ENFORCED`, is left out. One MySQL rejects for a value, a subquery,
  an aggregate, a column not there or one a foreign key's action writes, or a name taken twice is
  refused with its table. One over a function MySQL does not take there (`CURDATE()`, 3814) is
  left out, as every function the dialect does not read. See `docs/SOUNDNESS.md#check-in-mysql`.
- **A `FOREIGN KEY` of a pair written in MySQL reaches the cvc5 axes** (#408), as one written in
  PostgreSQL does, where InnoDB compares the values the plan compares: to a `PRIMARY KEY` or
  `UNIQUE` key of a table created before it, between columns of one type. One between columns
  InnoDB compares by other bytes (two `DECIMAL`s of other scales, a `DATE` and a `MEDIUMINT`) is
  left out, and so is a `REFERENCES` on a column, which MySQL 8.4 ignores and which the reader
  used to refuse; one MySQL rejects (a table created later, a key's columns out of order, an `INT`
  against a `BIGINT`, a name taken twice) is refused with its table. See
  `docs/SOUNDNESS.md#foreign-key-in-mysql`.
- **The cvc5 axes assert a table's `CHECK` and `FOREIGN KEY` constraints.** The plan carries
  them as two optional fields of a table's schema, `violations` and `references`, which only
  `sqleq-cvc5` reads, ordinary and bounded tables alike. Only what Postgres holds every row the
  queries read to is carried, and only after a DDL of statements the reader follows whole:
  `CREATE TABLE`, `CREATE INDEX`, `ALTER TABLE` that adds, validates, drops or renames a constraint
  or renames the table or a column, and `DROP TABLE`. Any other statement (a rule, a trigger, a
  setting, a partition, a domain, a transaction) and no table keeps either. None under
  `--catalog inferred`, which reads no DDL; no `CHECK` that reads the clock, a setting or a text
  other than a plain ISO date, time or timestamp, nor a `timestamptz`, `timetz` or `money` column;
  no reference once any key on its columns is gone (`docs/SOUNDNESS.md`). The pairs in
  `tests/pairs/constraints/` that are equivalent only under one move from `model` to `proved`.
- **`sqleq-check --fuzz-seed N`** runs `sqleq-fuzz` at another seed than 0. Another seed draws
  other instances, so it can refute a pair seed 0 finds no counterexample for. The trial count is
  unchanged, a run that names no seed is the run it was, and `--expect pinned` takes no seed but
  0, the one the pins were blessed at.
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
- **`sqleq-fuzz` draws values its small domain left out** (#329): a negative integer and one of
  two digits, a fraction, a string of more than one character or in upper case.
  And a column of a range, a multirange, a `bit(n)` or `bit varying`, an enum or a composite type
  now holds values of that type: it was drawn as an integer or a string, PostgreSQL rejected every
  such row, and the table stayed empty, or NULL in that column. A pair that differs only on such a
  value got `no-counterexample`: `abs(a)` against `a`, `round(x)` against `x`, `upper(r) IS NULL`
  against `r IS NULL`. They are drawn on the PostgreSQL engine in another `--trials / 4` trials,
  from a stream of their own after every other trial, so a pair can only gain a counterexample.

### Changed

- **`sqleq::solver::card` and `sqleq::solver::opaque` are `sqleq::card` and `sqleq::opaque`.** The
  cardinality analysis and the congruence for nodes a prover cannot read are built with either
  prover (the `solver` or the `cvc5` feature) and no longer with `sqleq-solver` alone; the old paths
  still name them. `opaque::abstract_opaque` takes an `opaque::Reader`: the prover's own word on
  which nodes it refuses, and its own proof that two sources return the same bag. The table that
  stands for two matched nodes carries a `left_out` entry, so a database found over it is reported
  as a candidate by any reader of the plan. `Reader::proves` is also told which two nodes the
  sources are of, by their places among the refused nodes of their queries, and `opaque::sources`
  returns the pair at two places: for a prover that asks about it somewhere else than where it met
  it.
- **`sqleq-cvc5 --plan` reads a plan as a job's is read.** `--plan -` reads the plan from the
  standard input, and a plan nested deeper than a JSON reader goes by default is read as far as a
  job's plan is (`NOTRANS`, `nesting-too-deep`, past that) where the driver ended with an error.
  `--sources=I,J[/I,J]...` is the driver's own flag: with it the row is about the sources of two row
  slices of the plan, named by their places, carries a print of that pair as `sources` and no model,
  and tier 0 is not applied to the plan's own two queries.
- **A cvc5 proof decides a `--portfolio` verdict.** Two things change together.
  *A cvc5 `proved` under bags is a prover's proof.* A pair only cvc5 proves is `equivalent`
  (`equivalent-unordered` for `proved-unordered`), the verdict's `by` names `cvc5`, and
  `--expect equivalent` passes on it; before, it was `undecided`. A case on which cvc5 alone was
  cut off is `timeout` and is re-run, where it was `undecided`. A cvc5 `proved` pin is evidence
  for a pinned pair's truth, so such a pair needs no `argument:`. `proved-sets` still claims
  nothing, a `model` still decides nothing alone, and the bounded search (`cvc5-bounded`) is
  unchanged: experimental, no evidence, asked only by name. `docs/CVC5.md`, "What a proof counts
  for", says what a cvc5 proof rests on: sqleq's encoding, and the bag reasoning of a cvc5 built
  at a pinned commit of a branch no cvc5 release has yet, with no proof checked. Two readings of
  that encoding gave false proofs and are closed with this change (under Fixed, below).
  *A portfolio whose backends are left to the default asks cvc5 when `sqleq-cvc5` is found.* The
  default is the frontend, sqleq-solver and sqleq-fuzz, and cvc5 beside them where the binary is
  (`--cvc5-bin`, `--bin-dir`, `$SQLEQ_CVC5_BIN`, `PATH`, this checkout's build). Where it is
  not, the run goes on without cvc5 and says so: a `note:` on stderr, a `without cvc5` line in
  the summary, and `cvc5_not_found` in the JSON report's `meta.portfolio`. `--cvc5` and `cvc5` in
  `--axes` still make a missing binary a setup error, and an `--axes` list is exact.
  The summary's `proved by` line counts cvc5 beside sqleq-solver. Outside `--portfolio` nothing
  changes: `--expect equivalent` reads sqleq-solver, and cvc5 is a second opinion. The portfolio
  no longer asks the QED prover, which it used to ask by default: that axis is gone (under
  Removed, below).

- **`--infer` and `--infer-seeded` against a pair file's `-- catalog:` header are a usage error**
  (#519). `sqleq-frontend --infer` on a file headed `-- catalog: inferred-seeded` lowered it
  against the inferred catalog without a word. It now exits 2 and names the header and the flag:
  the two are statements about one file, and one of them is wrong. That holds for a header that
  says `declared` too. A flag that agrees with the header changes nothing, a header that names
  none of `declared`, `inferred` and `inferred-seeded` is the same usage error with or without a
  flag, and a file with no such line is lowered as the flag says, as before. `sqleq-check
  --catalog` is unchanged: it is the default for the files of a run that have no header, and the
  frontend is handed the header's own flag.

- **`--dialect` and `--engine` against a pair file's `-- dialect:` header are a usage error**
  (#509). `sqleq-frontend --dialect mysql` on a file headed `-- dialect: sqlite` lowered it as
  MySQL without a word, and `sqleq-fuzz file --engine postgres` ran it on Postgres. Both now exit
  2 and name the header and the option: the two are statements about one file, and one of them is
  wrong. An option that agrees with the header changes nothing, `--engine duckdb` goes with a
  PostgreSQL header, and `$SQLEQ_FUZZ_ENGINE` is a default that a header overrides without an
  error. A file whose header names a dialect there is no reading of (`spark`, `calcite`,
  `cockroach`, `tsql`, `standard`) was read as PostgreSQL by both tools; it is now an error unless
  `--dialect` or `--engine` says what to read it as, which is what `sqleq-check
  --other-dialects-as` passes. A line meant as the header and not read as one (`-- Dialect:
  mysql`, a header below the first statement) is an error to both, as it was to `sqleq-check`.
  `sqleq-check --dialect` is unchanged: it is the default for the files of a run that have no
  header.

- **`sqleq-cvc5` holds a row to its time limit itself** (#514). cvc5 is given the limit as
  `tlimit-per` and acts on it only while it searches: a check that is preprocessing, or deep in
  one step of a theory, runs on for seconds or for minutes, and where it was seen to come back,
  it came back `unknown`. A grace period waited after the limit is then pure cost. The driver now waits 250 ms past
  `--timeout-ms` before it writes the row as `HANG` and exits (it was 5 s; `--grace-ms` still
  sets it). `sqleq-check` gives a case's driver all of the case's time but half a second (it kept
  back up to 4 s), with a grace of a quarter of a second (it was up to 2 s), so a case cvc5 does
  not come back on costs its limit and no more, and cvc5 has more of the limit to answer in.
  The process is still killed at the case's deadline. A bounded search the driver stops waiting
  for keeps what it had ruled out: `bound` on the `HANG` row, and `after none with at most k
  rows a table` in `sqleq-check`'s note, where such a row said nothing. For that,
  `sqleq::cvc5::check_bounded_with` is `check_bounded` with a callback for each size done.

- **A final `ORDER BY` that is not shown the same on both sides is no longer `provable`** (#473,
  #474). sqleq dropped the `ORDER BY` a query ends in wherever no slice read it, also when the two
  sides ordered their rows differently: `SELECT a FROM t ORDER BY a` against `ORDER BY a DESC`,
  against another key and against no `ORDER BY` were all `proved`, and `sqleq-fuzz`, which compares
  bags, found nothing. A pair in which a query ends in an `ORDER BY` is now answered about the
  list: the same rows in the same order, up to rows that tie on every key.
  - **The frontend** compares the two final orderings and writes what it finds at the top of the
    plan, in a new `order` field: `{"finding": "same"}`, or `{"finding": "unordered", "reason":
    …}` with the reason `one-side` (one query ends in an `ORDER BY`, the other in none), `differs`
    (a key's column, direction, placement of NULLs, or the number of keys) or `not-compared` (a
    key it does not read, a key no returned column holds that it cannot add to the plan, a key
    that calls a volatile function such as `random()`, a string under a declared collation).
    A plan of a pair in which neither query ends in one has no such field and is byte for byte
    what it was. One ordering spelled two ways (`ORDER BY a`, `ORDER BY 1`, `ORDER BY t.a`) is
    `same`, and a key that orders nothing is no key. A refused pair that is one query says it on
    stderr, `order: unordered (<reason>)`, after the reflexive note. Beside the finding the
    field lists the columns of its result each query sorts by (`sorted`), which no prover reads
    and the fuzzer compares the two lists by.
  - **Sort keys a query does not return are proved.** Where the two orderings pair off key for
    key, in direction and placement of NULLs, and some key is a value its query does not return
    (`SELECT a FROM t ORDER BY b`), the finding is `{"finding": "keys", "added": n}` and the
    plan is of the pair with those `n` values as columns after each query's own: `SELECT a FROM
    t ORDER BY b` is lowered as `SELECT a, b FROM t`. A proof of that plan says the two results
    hold the same rows with the same sort keys, which is the same list, so its word is a plain
    `proved`. A plan that is not proved leaves the pair undecided. A cvc5 `model` of it refutes
    that plan, as every model does, and its note says the two queries may differ on it in a key
    alone; the benchmark drivers answer UNKNOWN for it.
    Only a key of a plain select is added (in MySQL only a column), of the type of the key it is
    paired with, with no parameter in it (as a select item it could type the parameter
    differently), and only one that orders something (after a unique `id`, no further key does);
    where the pair with the keys does not lower or is refused by a check, the plan is the pair's
    own and the finding `not-compared`. `sqleq-frontend --order ignore` adds no key, and
    `sqleq-check --order ignore` passes it down.
  - **`sqleq-check`** puts the finding on every word that claims equivalence of an `unordered`
    pair: `proved-unordered` and `proved-literal-unordered` (sqleq-solver, cvc5,
    cvc5-bounded), `emit-reflexive-unordered` and
    `reflexive-unordered` (the frontend), `no-counterexample-unordered` (the fuzzer), and
    `equivalent-unordered` under `--portfolio`. Each still claims the same rows, so one beside a
    counterexample is an alarm as before. None satisfies `--expect equivalent`: **such a pair now
    exits 1**. `--order ignore` compares the rows alone and gives the words and exit codes of
    before; `--expect pinned` refuses it. Each case's JSON row carries the finding as `order`.
  - **`sqleq-fuzz`** compares the two results as bags, and then, on the PostgreSQL and the MySQL
    engine, as lists. On an instance where the two queries return the same rows, each list is
    held against the columns the other query sorts by: a list sorted by some columns holds the
    same values in them at each place, however its ties fall, so a place where the two differ is
    an order one query returns and the other never does. That is a new verdict,
    `NOT-EQUIVALENT-ORDER` (`counterexample-order` in `sqleq-check`), with the instance. It is
    looked for whatever the frontend found, so it also checks a `same`. `ORDER BY a` against
    `ORDER BY a DESC` is refuted by two rows; rows that tie refute nothing; a sort key that no
    returned column holds is not compared (on a `keys` pair the verdict is `NO-COUNTEREXAMPLE`,
    with a last line `order: keys`). Where no instance tells the rows or the lists apart
    and the finding is `unordered`, it prints `NO-COUNTEREXAMPLE-UNORDERED` and an `order:` line,
    on its own or under `sqleq-check`; `--order ignore` compares no list and prints
    `NO-COUNTEREXAMPLE`. A query that sorts a level over grouping sets with a pinned column is
    not read for its order: PostgreSQL 17 sorts it without that column.
  - **Under `--portfolio`** a `counterexample-order` makes the pair `not-equivalent`. It says the
    rows are the same, so it is an alarm only against a proof that claims the order too, one
    without `-unordered`.
  - **Pinned pairs** have a third truth, `equivalent-unordered`: the same rows, and two lists.
    A plain proof contradicts it, as a counterexample in the rows does, and
    `expect fuzz: counterexample-order` stands for its `witness:`. A `counterexample-order`
    contradicts `truth: equivalent`.
  - **The library** has `sqleq::Order`, `sqleq::Unordered`, `sqleq::Orderings`,
    `sqleq::SortKeys`, `sqleq::pair_order`, `sqleq::pair_orderings`,
    `sqleq::reflexive_order` and `sqleq::rows_alone`; the fuzz engines have `test_pair_pg_sorted` and
    `test_pair_mysql_sorted`, which take the columns to compare the lists by, and
    `Verdict::NotEquivalentOrder`.
  - **The benchmark drivers.** `bench/suite` gives an `-unordered` proof a verdict of its own,
    `EQ-UNORDERED`, whatever the reason, and its tables an outcome of its own, `proof-unordered`,
    counted as decided. Such a proof grades a pair as proved only for the reason `one-side`,
    where the engines compare no order either; a confirmed counterexample contradicts it, and a
    source's "not equivalent" does only for that reason. `bench/verieql-comparison` counts an
    `-unordered` proof as a proof for the reason `one-side` and as no answer otherwise.
    `bench/suite` reads a `counterexample-order` as a refutation, with its instance, and for the
    reason `one-side` as no answer.

  See `docs/SOUNDNESS.md`, "And the order they come in".

- **The first row of a sorted column is lowered as its minimum or maximum** (#415). A scalar
  subquery that reads the first row of its own sorted column, `(SELECT e FROM … ORDER BY e LIMIT
  1)`, was a `Sort` with a count, which no prover reads, so it was never proved equal to
  `(SELECT min(e) FROM …)`, the same value. It is now lowered as that aggregate, and `ORDER BY e
  DESC` as `max(e)`: under a scalar subquery only, for a literal `LIMIT 1` with no `OFFSET`, where
  the first key written is the one output column (after the keys that order nothing, so `WHERE
  tenant = $1 … ORDER BY tenant, e` counts), and where NULLs sort last or there are none: `ASC`,
  `DESC NULLS LAST`, or any order under a conjunct `e IS NOT NULL` or over a column declared `NOT
  NULL`. Beside it, a `FROM`-less row of scalar subqueries that each aggregate the same source
  with no `GROUP BY` is lowered as the one aggregation: `SELECT (SELECT min(a) FROM t WHERE p),
  (SELECT max(b) FROM t WHERE p)` is `SELECT min(a), max(b) FROM t WHERE p`. The plan of such a
  subquery and of such a row changes; nothing else does. Left as written: `NULLS FIRST` (and
  plain `DESC`) over a column that may be NULL, a key before the column that orders rows, any
  other count or an `OFFSET`, and the same slice under `EXISTS`, `IN` or in a `FROM`. PostgreSQL
  only. See `docs/SOUNDNESS.md`.

- **`sqleq-fuzz` compares a slice whose tied rows return alike** (#415). A `LIMIT`, `OFFSET` or
  `FETCH` was taken for determined only under an `ORDER BY` that is a total order on the rows;
  any other made the pair nondeterministic, and `NONDET-SKIP` wherever a level above could read
  the kept rows, such as under a scalar subquery. The rows a slice keeps are also determined when
  the rows that tie under its `ORDER BY` are one row in what the level returns: its select list
  reads no column but those the `ORDER BY` columns and the columns the `WHERE` pins determine,
  with no window function, `GROUP BY` or subquery in it. So `(SELECT ts FROM t WHERE k = $1 ORDER
  BY k, ts LIMIT 1)`, the least `ts` whichever row holds it, is run against `min(ts)`, and the
  same slice sorted by an unpinned column first is refuted; with no `ORDER BY` at all, `SELECT 1
  FROM t WHERE k = $1 LIMIT 1` is determined too, and so is `SELECT n FROM t WHERE id = $1 LIMIT
  1` by the key. With more cuts compared whole, the reader of a bare `ORDER BY` name is now
  PostgreSQL's own: an alias is matched with its quoting (`ORDER BY A` was taken for the alias
  `"A"`, where PostgreSQL sorts by the column `a`), an item with no alias by the name PostgreSQL
  gives it (`x::text` is `x`, so `ORDER BY x` beside it sorts by the text), and a position after
  a `*` is not read. See `docs/fuzz.md`.

- **A quantified comparison over the rows of a set-returning function is read** (#315). A
  set-returning function in an expression was refused wherever it stood (`set-returning function …
  in scalar position`), also where only the set of its rows is asked: `x IN (SELECT
  jsonb_array_elements(j) ->> $1)` against the same with a `DISTINCT`, or `x NOT IN (SELECT
  unnest($1::text[]))` against `x <> ALL (SELECT unnest($1::text[]))`. `IN`, `= ANY`, `NOT IN` and
  `<> ALL` over a subquery that is nothing but such a call (and a `DISTINCT`) are now lowered as
  `= ANY` over the array of its rows, an uninterpreted function of the call's argument that is
  never NULL; the two negative spellings are that under a `NOT`, so `x NOT IN (..)`, `NOT x IN
  (..)` and `x <> ALL (..)` are one plan. The functions: `unnest` of one array, `jsonb_array_elements`,
  `jsonb_array_elements_text` and the two `json_` ones, alone or under one `->` or `->>`. `x = ANY
  (SELECT unnest(A))` in a filter is `x = ANY(A)`, as `x IN (SELECT unnest(A))` already was; outside
  a filter the two stay two terms, since they differ over a NULL `A`. Still refused: a subquery
  with a `FROM`, `EXISTS`, a row on the left, any other function or expression over the call, and
  a `jsonb` argument where the two sides are not one plan. PostgreSQL only. See
  `docs/SOUNDNESS.md`.

- **The same locked subquery in two places is the same lock** (#211). A pair was refused
  (`row-locking clause … not identical on both sides`) whenever a lock clause sat on another query
  node on each side, though both sides locked the same subquery: `DELETE … WHERE id IN (SELECT …
  LIMIT $2 FOR UPDATE SKIP LOCKED)` against `DELETE … USING (the same subquery) AS v WHERE …`, or
  against the subquery in a `WITH`. The clauses are now dropped when the two sides carry them on
  the same subqueries, as many times. Two subqueries are the same when each lowers on its own,
  reading nothing of the statement around it, to the same plan; the select list of an `EXISTS` is
  not compared. Still refused: a clause on one side only, under another strength or wait, on the
  statement's own query, with an `OF` list or `NOWAIT`, on a subquery that reads the statement
  around it or holds another locked subquery, and two subqueries that differ in a filter, an order
  or a count. PostgreSQL only. See `docs/SOUNDNESS.md`.

- **A sort key that cannot order two rows of a slice is not part of the slice** (#415). Two
  queries that take the same rows under `ORDER BY … LIMIT` lowered to two different `Sort` nodes
  whenever their keys were spelled differently, and no prover matched them. Two such differences
  order nothing, and the frontend no longer writes them. A key the `WHERE` equates to a literal or
  a parameter (`WHERE tenant = $1 … ORDER BY tenant, ready_at` is `ORDER BY ready_at`): every row
  the slice reads ties on it. And every key after the keys so far hold a `NOT NULL` key of the one
  table the select reads (`ORDER BY id, ready_at` is `ORDER BY id`): no two rows tie before it.
  The plan of a slice with such a key changes, to the plan of the slice without it; a slice with
  none is as it was. Kept as written: an expression, a column the filter only bounds, a tiebreak
  after a column that is no key, a nullable unique column, and every key over a join, a grouping
  or a derived table. PostgreSQL only. See `docs/SOUNDNESS.md`.

- **A `LATERAL` subquery that only filters one table is read as the join on its filter** (#316).
  Every `LATERAL` item was refused (`LATERAL derived table`). One form of it is a join written
  another way: `[LEFT] JOIN LATERAL (SELECT cols FROM t a WHERE p) x ON q` returns, for each row of
  the left side, the rows of `t` on which `p` and `q` are true, which is what `[LEFT] JOIN (SELECT
  cols FROM t a) x ON p AND q` returns. The frontend now reads it so, before lowering. The derived
  table stays, so `x` shows the columns the list names and no other; a column the filter reads and
  the list leaves out is carried under a name no input can spell, and only where the query does
  not read `x` whole. The list may be `*`, and a bare name in the filter is the table's where the
  DDL says the table has that column. Still refused: a subquery with a `LIMIT`, `ORDER BY`,
  `DISTINCT`, `GROUP BY`, an aggregate, a join or a subquery of its own; a filter that names
  something the `ON` could not (a bare name that is not the table's, an item outside the join
  chain); a comma item, a `USING`, `NATURAL`, `RIGHT` or `FULL` join; a `LATERAL` function; and
  every `LATERAL` in MySQL mode. See `docs/SOUNDNESS.md`.

- **A table the DDL declares bare and names through a schema is one table** (#91). A pair that
  reads `t` on one side and `s.t` on the other was refused as `unknown table s.t (the catalog has
  t)`: a bare name beside its qualified form may be two tables, and nothing says which schema a
  bare name lands in. The DDL can say it. Where it declares `t` with no schema and then names
  that table `s.t` itself (`CREATE INDEX … ON s.t`, `ALTER TABLE s.t`, `REFERENCES s.t`), it runs
  only where a bare name lands in `s`, so the two spellings are one table and the pair lowers.
  This is the shape of captured DDL whose tables lost their schema and whose indexes kept it, and
  the reading `sqleq-fuzz` already loads it under. Still refused: a qualifier only the queries
  write, a second qualifier on either side, and a DDL that names the table through two schemas,
  declares another relation of the name, or sets a search path. A `CREATE INDEX` the parser rejects (`ON
  ONLY`) names its table too, and gives no key as before. `Catalog` has a new public field,
  `also`, and a method, `also_named`.

- **`sqleq-fuzz` binds a parameter to NULL** (#382). An equivalence is claimed for every binding
  of the parameters, and NULL is one, which is how the provers read a parameter already. Every
  draw for a parameter was of a value, so a rewrite that holds for every value and not for NULL
  had no proof and no counterexample: `a = $1` against `a IS NOT DISTINCT FROM $1`, or against
  the optional filter `$1 IS NULL OR a = $1`. On the PostgreSQL engine a last `--trials / 4`
  trials now each bind one parameter to NULL, the parameters in turn, written with the
  parameter's type (`CAST(NULL AS integer)`). They count toward nothing, as the row and the
  extended trials do not, so a pair can only gain a counterexample: one answered
  `NO-COUNTEREXAMPLE` before may now be `NOT-EQUIVALENT`, with `$N=NULL` in its witness. Not
  under the gather rule, not for a parameter that counts rows (`LIMIT $1`), and not on the
  DuckDB and MySQL engines. See "A parameter may be NULL" in `docs/fuzz.md`.
- **Building `sqleq-solver` needs cmake 3.26 or newer** (was 3.16): the vendored Z3 is 5.4.1 since
  `z3` 0.22 (#262, #283). Ubuntu 22.04 ships cmake 3.22, on which 0.1.0 built and this does not.
  `CMAKE` chooses the cmake the build runs.
- **`catalog::build` reads nothing of a DDL it refuses.** A DDL that drops, renames or moves what
  it declared, runs code, or has an `ALTER TABLE IF EXISTS` is not read (#368, #371, #374, #377),
  and its catalog now has no table and says why (`Catalog::unsupported`), where it held the
  tables the reader made of it. The code that followed drops and renames is gone: the builder's
  `DROP` and `ALTER INDEX … RENAME` arms, the rename and constraint-drop operations of `ALTER
  TABLE`, and the constraint names only they read. No pair lowers differently: each such DDL was
  refused already.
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
- **The cvc5 pin moves to `c445480c`**: `28dd0643` with cvc5/cvc5#13196, whose rewriter writes
  out the `table.group` and `table.aggr` of a table of known rows, as the cvc5-bounded axis's
  tables are. Run `tools/build_cvc5.sh` again. The cvc5 axis's pins hold on it unchanged.
- **An ISO date literal is the day it names on the cvc5 axes** (`'2019-07-27'` read as a `DATE`),
  where it was an uninterpreted conversion; one that names no day (`'0000-01-01'`, `'2019-02-29'`)
  makes the pair `unsupported`, as Postgres refuses it. `d >= '2019-07-01'` against
  `d > '2019-06-30'` moves from `no-proof` to `proved`, and a model that differs on a date is
  exact, a `model` rather than a candidate: the pinned pairs `literals/off_by_one_date` and
  `literals/literal_in_a_case_arm` move from `no-proof` to `model`. A column of a date, a time or
  a timestamp against one of another type is `no-proof`, as Postgres never returns the two as one
  column: `SELECT DATE '1970-01-02'` against `SELECT 1` is not proved, nor is
  `SELECT COALESCE(DATE '1970-01-02')`. A temporal value the plan types `VARBINARY` that meets
  another type inside a query, `COALESCE(ts, now()) > DATE '1970-01-02'`, makes the pair
  `unsupported`.
- **`sqleq-solver` builds on `z3` 0.25.1** (was 0.25.0), the release that closes
  [RUSTSEC-2026-0725](https://rustsec.org/advisories/RUSTSEC-2026-0725): safe code could hand the
  objects of two Z3 contexts to one call and read freed memory. `sqleq-solver` makes no context of
  its own, so each of its threads has the one the crate gives it and nothing of sqleq's could mix
  two; no answer changes, and Z3 itself is still 5.4.1.

### Removed

- **The QED prover is no longer an axis of `sqleq-check`** (#531). `sqleq-check --qed` asked the
  external [QED](https://github.com/qed-solver/prover) prover about the lowered plan, as a second
  opinion beside sqleq-solver. It was asked only on request once a cvc5 proof counted in a
  portfolio, no CI job installed it, so its pins drifted between reviews, and the harness kept
  a reading of its own for each thing in a plan it does not read (`numeric` arithmetic, the bag
  set operations, the gather binding). It is removed and not replaced: sqleq-solver is the run's
  prover, and cvc5 the second opinion.
  *What is gone.* The axis `qed`; the flags `--qed`, `--prover`, `--smt-timeout`,
  `--retry-smt-timeout` and `--qed-mem-gib`; the variable `$QED_PROVER`, which nothing reads now;
  the `expect qed` line of every pinned pair and example that had one; and the report's
  `Second opinion — the QED prover` table. In the JSON and CSV reports: the case statuses
  `provable`, `provable-unordered`, `unprovable` and `panic`; the case fields `prove_wall`,
  `complete_fragment`, `smt_timed_out` and `nontrivial_perms` (CSV columns too), `stats`,
  `qed_unasked`, `q_tail` and `q_rc`; `meta.prover` and `meta.smt_timeout_ms`; and `qed` as a
  value of `meta.decided_by`. In the cross-tool benchmark under `bench/`, the solver `sqleq_qed`,
  which ran this axis, went with it; QED run on its own parser (`qed`) is still one of that
  benchmark's solvers.
  *What an old script or pair file sees.* Each of the five flags is a usage error (exit 2).
  `--axes …,qed` is `unknown axis qed` (exit 2). An `expect qed` line in a pair file is a header
  error, "the axis `qed`, the QED prover, was removed; delete the line", and the pair fails its
  run until the line is deleted. `--expect equivalent` in a run whose `--axes` leave sqleq-solver
  out is a setup error (exit 2) that names sqleq-solver; with `qed` among those axes, such a run
  used to read the QED prover's proofs.
  *What is unchanged.* The plan: the frontend still lowers a pair to the QED prover's `Input`
  JSON, with every spelling it chose for that reader, and sqleq-solver and sqleq-cvc5 read it as
  before, so no other axis's answer or pin moves. A case's `status` is the frontend's outcome
  (`lowered`, `refused`, `timeout`, `error`), as it was in every run that did not ask QED.
  `--no-retry`, `--retry-timeout` and `--retry-jobs` stay, for a frontend's timeout or crash and
  for the portfolio's re-run.

- **The JVM cross-check of `sqleq-solver` is gone.** `sqleq-check --sqlsolver-jvm` asked the
  original SQLSolver in sqleq-solver's place, through a Java bridge in `tools/sqlsolver/` over a
  fork of SQLSolver that is not published. It never decided a verdict, no CI job ran it, and it
  has known false proofs, so it is removed and not replaced.
  *What is gone.* The axis `sqlsolver-jvm`; the flags `--sqlsolver-jvm` and `--sqlsolver-tree`;
  the variables `$SQLEQ_SQLSOLVER` and `$SQLEQ_SQLSOLVER_DEPS`, which nothing reads now;
  `tools/sqlsolver/` (`IrDriver.java`, `IrToRel.java`); and the `expect sqlsolver-jvm` line of
  every pinned pair and example that had one; and the licence rows of the two Java libraries the
  bridge was compiled against (`guava`, `jackson-databind`). The rule "one SQLSolver per run" went
  with it.
  *What an old script or pair file sees.* Either flag is a usage error (exit 2).
  `--axes …,sqlsolver-jvm` is `unknown axis sqlsolver-jvm` (exit 2). An `expect sqlsolver-jvm`
  line in a pair file is a header error, "the axis `sqlsolver-jvm`, the JVM fork of the original
  SQLSolver, was removed; delete the line", and the pair fails its run until the line is deleted.
  *What is unchanged.* `sqleq-solver`, its answers and its pins; the job
  `sqleq-frontend --sqlsolver --ir` packages, with its MySQL DDL and its refusal of a plan whose
  tables share a name; `sqleq-solver`'s command line and result rows, which were the bridge
  driver's; the axis name `sqlsolver-rust`, still read as `sqleq-solver`; and every other axis's
  pins. In the reports the SQLSolver section is always the prover's (`Prover — sqleq-solver`),
  and the JSON report's `meta.sqlsolver.impl` is always `sqleq-solver`. A pair written in MySQL or SQLite has one axis that does not read it,
  `lean`, where it had two. `docs/SQLSOLVER.md` keeps what is known of the original, its false
  proofs among them, and says what the bridge was.

### Fixed

- **A cvc5 model of two `INSERT`s under `ON CONFLICT` is a candidate** (#560). Such a pair is compared
  by its rows in order, which is more than the pair asks: a row the clause drops may differ and leave
  the same table. `sqleq-cvc5` called a model of the two lists exact all the same, so `VALUES (1, 5),
  (1, 7)` against `VALUES (1, 5), (1, 8)` under `ON CONFLICT (k) DO NOTHING`, which leave one table,
  answered `model`. The plan of such a pair now lists what it does not carry of the statements in
  a `left_out` of its own, as each of its tables does, and `cvc5` answers `no-proof` and
  `cvc5-bounded` `unknown`, with the reason in the note. This holds of pairs that are not equivalent
  too. No proof changes. In the library, `ir::Input` has the list as its `left_out`.
- **`sqleq-fuzz --budget`: a pair is through by its budget where its schema is slow to put in
  place and away** (#609). A further round was begun whenever more than 150 ms of the budget
  were left. A round puts the pair's schema in place over again, in a database of its own, and
  puts it away at its end, and nothing held either to the budget. On a schema of many tables,
  on a MySQL server busy with other pairs (21 tables and 22 pairs at once: over a second to
  create, and nearly two to drop), a pair ran up to two seconds past its budget, and
  `sqleq-check --fuzz-budget 8 -t 10` cut at 10 s a pair that the fixed trials alone answer.
  Both are now timed on the pair itself (the drop by the MySQL engine, the one engine with a
  database to drop); a round is begun only with more left than twice what the schema costs,
  and its trials are over in time for the schema to be put away by the budget's end. A round
  that no longer fits is not begun, so such a pair ends before its budget, by up to that cost.
- **`sqleq-fuzz`: a table its own constraints kept empty now holds rows** (#603). Every row
  was drawn column by column, from a small domain or from a value the pair names. A table with
  a `NOT NULL` column under `CHECK (state IN ('on', 'off'))` or `CHECK (level >= 10)` took none
  of those rows, and a table that must name a row of another by a key of several columns
  hardly one, so on PostgreSQL and MySQL the pair was compared with that table empty on every
  trial: `SELECT id FROM gadget` against `SELECT id FROM gadget WHERE level > 10` was
  `NO-COUNTEREXAMPLE`, with the caveat `no generated row of gadget was accepted`. Where the
  schema has a `CHECK` that holds a column against constants, or a foreign key, a last
  `--trials / 4` trials, from a stream of their own after every other block, now draw by them:
  a held column takes the values its `CHECK` accepts (`level >= 10` gives 10 to 13, a list
  gives the list, `yr > 1701 AND yr < 2100` gives both ends) and the pair's own literals as far
  as the `CHECK` leaves room, and a foreign key takes all its columns from one row the engine
  accepted into the table it references, the tables loaded one by one. The engine still
  decides which rows are valid: nothing evaluates a `CHECK`, and what is read off one only says
  where to draw. These trials count toward nothing, as the row and the extended trials do not,
  so a pair can only gain a counterexample, every earlier trial draws exactly what it drew, and
  a pair whose schema has no such `CHECK` and no foreign key runs the trials it ran. The caveat
  is no longer said of a table these trials got a row into. On the PostgreSQL, MySQL and SQLite
  engines (on SQLite the foreign keys are what is new: it read a `CHECK`'s constants already);
  the DuckDB engine enforces neither constraint and runs none. See "Rows the schema's
  constraints let in" in `docs/fuzz.md`.
- **`sqleq-solver` asks Z3 the same thing in the same way on every run** (#599). The encoder kept
  its Z3 terms in hash maps, whose order changes from one process to the next, and Z3 followed
  that order twice. The facts that keep constants of different values apart were numbered, and
  given, in it. And the terms of one question were released in it: Z3 gives a new term the
  number of the one released last, so the next question, the same text letter for letter, was
  built of terms numbered another way and took another time to answer. Under the rungs' time
  limits another time is another answer: a `MIN` pushed through a `UNION ALL` over a nine-column
  table was proved in about 4 s on some runs and ran out of the last rung's time on others, same
  binary and same file. The terms are now kept, given and released in the order the encoder made
  them. What this does not reach: on some questions Z3's own time depends on where its memory
  lies, which the system moves on every run, so a pair whose proof is within a second of a limit
  can still be proved on one run and not on the next.

- **`sqleq-fuzz`'s SQLite engine has SQLite's mathematical functions** (#600). The crate that
  compiles SQLite into `sqleq-fuzz` leaves them out unless the build asks, so a pair that calls
  `CEIL`, `FLOOR`, `SQRT`, `POW`, `LN` or any other of them was an `error`
  (`no such function: CEIL`), where the SQLite shell, Python's module and the distributions'
  packages run it. The build now asks (`LIBSQLITE3_FLAGS = "-DSQLITE_ENABLE_MATH_FUNCTIONS"` in
  `.cargo/config.toml`), and a side may call them (`MATH_FUNCS` in `src/fuzz/lite.rs`):
  `SELECT id, CEIL(pay) FROM emp` against `SELECT id, FLOOR(pay) FROM emp` over a float column
  is a `counterexample`. The engine refuses to run on a SQLite compiled without them, as it
  refuses another version, so a build made outside the repository, or with a `LIBSQLITE3_FLAGS`
  of its own, says what it lacks and does not answer for another SQLite. They are SQLite's,
  with SQLite's answers, and two pins say where those part from PostgreSQL's: `CEIL` of an
  integer is that integer, so `CEIL(pay) / 2` divides integers, and `SQRT` of a negative number
  is NULL. The frontend still refuses them in the SQLite dialect (#515).

- **A function the DDL creates is read by its declaration** (#591). A call of a function the
  frontend does not know is read as a function of its arguments, and so was a call of one the
  pair's own DDL creates otherwise. Beside `CREATE FUNCTION r() … AS 'SELECT random()'`, which
  is volatile unless it says `IMMUTABLE` or `STABLE`, both provers proved `SELECT r() = r() FROM
  t` against `SELECT true FROM t`; under a volatile `f` that sums the table, cvc5 proved
  `UPDATE t SET a = (SELECT f())` against `UPDATE t SET a = f()`, which leave 30, 30 and 30, 50
  over two rows on PostgreSQL 17 and 18; and beside a function that `RETURNS SETOF`, or an
  aggregate of the DDL's, both proved `SELECT count(*) FROM (SELECT g() FROM t) AS s` against
  `SELECT count(*) FROM t`. A pair is now refused when a statement of it calls a function its
  DDL creates volatile, as returning a set (`RETURNS SETOF`, `RETURNS TABLE`), or as an
  aggregate; one it alters, other than in its owner; and one it creates in a statement the
  frontend's parser does not read. The call is found by the last part of its name, anywhere in
  the statement, a `RETURNING` list the two statements share included. A function created
  `IMMUTABLE` or `STABLE` that returns one value is read as before, and so is a function no
  statement of the DDL creates. `sqleq-fuzz` answers `NONDET-SKIP` of a pair that calls a
  function of a DDL one of whose functions calls `random()`, a sequence or a moving clock,
  where it reported a counterexample between a query and itself under `WHERE true`. The library
  has `sqleq::beside_ddl`, for the reflexive check beside a DDL of its own. See "A function the
  DDL creates is read by its declaration" in `docs/SOUNDNESS.md`.
- **A parameter beside two Postgres types the plan types alike is refused** (#584). Postgres
  types an untyped `$N` at its first use, statement by statement, and converts between a `real`
  and a `double precision`, and between a `date`, a `timestamp` and a `timestamptz`, by itself.
  So `SELECT id FROM t WHERE r < $1 AND f < $1`, over a `real` `r` and a `double precision`
  `f`, runs with `$1` a `real`, and with its conjuncts the other way round with `$1` a
  `double precision`; `0.1` is not the same number as the two, and the first returns a row with
  `f = 0.1` that the second does not. The plan has one opaque class for the two floats, types a
  parameter as one of `date` and `timestamp` for the whole pair, and under an inferring catalog
  gives the result of a cast to a float no class at all, so sqleq-solver and cvc5 proved that
  pair and five more: `d < $1 AND ts < $1`, `ts < $1 AND tz < $1`, `r < $1 AND r * 2 < $1`
  (`r * 2` is a `double precision`), `a::double precision < $1 AND b::real < $1` and
  `a::double precision < $1 AND b / $1 > 1`, each against its conjuncts the other way round.
  PostgreSQL 17 and 18 tell each apart. The frontend now reads, for each inferred parameter,
  the type of every value beside it as Postgres has it, from the declared type of a column,
  the target of a cast, and what Postgres computes float arithmetic with, and refuses one that
  meets two floats of two widths or a float and another number, two of `date`, `timestamp` and
  `timestamptz`, or a value whose type nothing names beside any of these. `x = ANY($1)` counts
  as a comparison with `x`. A parameter the query casts is not asked, since every use of it
  must state the cast's type already: `ts::date = $1` against
  `ts >= $1::date AND ts < $1::date + 1` lowers as before. Neither are two types Postgres does
  not convert between, a `timestamp` and an `interval` or a `date` and an integer, where a
  statement that typed the parameter the other way would not run. A cast to or from a date or
  a time that the query wrote is now marked as the other written casts are, until the plan is
  emitted. See "Two Postgres types can be one type to the plan, or none" in
  `docs/SOUNDNESS.md`.

- **A parameter the two statements type differently is not divided, nor read by a function**
  (#583). Postgres types an untyped `$N` at its first use, statement by statement, and the plan
  types it once for the pair. `SELECT a FROM t WHERE n < $1 AND $1 / 2 > a`, over a `numeric`
  `n`, makes `$1` a `numeric`; with the two conjuncts the other way round the division comes
  first, `$1` is an integer, and `3 / 2` is `1`. sqleq-solver and cvc5 proved the two
  equivalent, and PostgreSQL 17 and 18 tell them apart on `t = {(1, 1, 0.5)}` with `$1 = 3`.
  The same held of a select list against a derived table, of `sqrt($1)` (a `double precision`
  in one statement and a `numeric` in the other, whose roots differ in the last digit), and of
  a parameter that is a float in one statement and a `numeric` in the other, which a sum
  (`0.2 + 0.1`) and a comparison with a long literal read two ways. The frontend now finds the
  classes of number an inferred parameter may be typed as, from its own type and the operands
  beside it, and for one of two classes refuses a division with no operand that is no integer
  whatever the parameter is, a function over its value other than `abs`, `mod`, `round`,
  `ceil`, `floor`, `trunc` and `sign`, and any parameter that is a float in one statement and
  not in the other. An inferred integer or `numeric` parameter that is an argument of a
  function as it stands is refused too, since an untyped argument is a `double precision`
  there (`sqrt($1) > 0 AND a < $1` was proved against `a <= $1 - 1`), except where Postgres has
  one candidate and it reads an integer (`left(s, $1)`). A cast the query wrote types the
  parameter beside it whichever use comes first, so `a::numeric / $1` beside `n < $1` still
  lowers, and `b / $1` beside `a::numeric < $1` does not: the lowering marks such a cast for
  this check and takes the mark off before the plan is emitted. Sums, products and comparisons
  of a parameter typed as an integer in one statement and a `numeric` in the other are the
  same number in both, and lower as before. Two Postgres types the plan types alike beside one
  parameter are the entry above (#584). See "The plan has one type for a parameter, and
  Postgres one for each statement" in `docs/SOUNDNESS.md`.

- **A parameter is typed where Postgres first meets it, whether or not anything reads that
  use** (#582). Two kinds of text are analysed by Postgres and were not typed by the frontend.
  A `WITH` binding nothing reads and the `ORDER BY` of a subquery that takes no row slice are
  dropped before the pair is typed: in
  `WITH c AS (SELECT id FROM t WHERE n < $1) SELECT a FROM t WHERE a < $1` the binding makes
  `$1` a `numeric`, the plan typed it as an integer, and cvc5 proved the query against the
  same with `a <= $1 - 1`, which `t = {(1, 2, 0)}` and `$1 = 2.5` tell apart; and
  `WITH c AS (…n < $1…) SELECT $1 / 2 FROM t` against `SELECT $1 / 2 FROM t` was settled as
  one query written twice, where the two return `1.5` and `1`. A `RETURNING` list or an
  `ON CONFLICT` clause that is the same text on both sides is not lowered either: in
  `RETURNING n < $1, $1 / 2` the list makes `$1` a `numeric`, unless an earlier part of one
  statement made it an integer, and both provers proved an `UPDATE`, a `DELETE` and an
  `INSERT` whose two sides return `1` and `1.5`. The frontend now refuses a parameter named in
  a dropped part of a statement and in another part of it, and a parameter of a shared
  `RETURNING` list or `ON CONFLICT` clause that either statement names anywhere else. A
  parameter named only in such a part lowers as before, and so does one in the statement's own
  `ORDER BY`, `LIMIT` or `OFFSET`, which Postgres reads last. The cost is a `DELETE` or an
  `UPDATE` whose shared list names a parameter of its `WHERE`. See "A parameter is typed where
  Postgres first meets it" in `docs/SOUNDNESS.md`.

- **A `RETURNING` list that reads a system column its own statement sets is refused** (#576). A
  list the two sides share is not read: the returned rows are taken to be a function of the rows
  the statement adds, matches or removes, which are compared. `ctid`, `xmin`, `cmin`, `xmax` and
  `cmax` of a row an `INSERT` or an `UPDATE` writes are no such function. `ctid` is where the
  new version landed, which follows the order the rows were written in, and the rest are the
  transaction and the command that wrote it. So sqleq-solver and cvc5 proved
  `INSERT INTO t VALUES (1, 10), (2, 20) RETURNING id, ctid` against the same over
  `(2, 20), (1, 10)`, and `UPDATE t SET a = 0 RETURNING id, ctid` against the same `UPDATE`
  joined to an ordered subquery of `t`, which PostgreSQL 17 and 18 tell apart on a table of two
  and of three rows. A `DELETE` stamps `xmax`, `cmin` and `cmax` on the row it removes before
  its `RETURNING` reads it. The frontend now refuses a `RETURNING` that names one of the five
  in an `INSERT` or an `UPDATE`, or one of those three in a `DELETE`, anywhere in the list.
  `ctid` and `xmin` of a deleted row, `tableoid`, and every system column in a `WHERE` or a
  query are read as before. `sqleq-fuzz` answers `not-comparable` for the same lists, where it
  reported a counterexample for any pair, a statement against itself included: its two sides
  run as two commands of one transaction, the second after the first was rolled back. See "A
  system column the statement itself sets is no value of a row" in `docs/SOUNDNESS.md`; the
  pairs are `tests/pairs/refusals/*_returning_ctid_in_two_orders`,
  `refusals/update_returning_xmin`, `refusals/delete_returning_xmax` and
  `dml/delete_returning_ctid_and_xmin`.

- **A parameter under `IS [NOT] DISTINCT FROM` takes its partner's type** (#566). Postgres
  resolves `IS DISTINCT FROM` through `=`, so an untyped `$1` under it is typed where it meets
  its partner: in `n IS DISTINCT FROM $1`, over a `numeric` `n`, as a `numeric`. Type inference
  read no type off the two operators, and the check that keeps an inferred integer parameter
  from meeting a `numeric` (#122) did not name them. So in `WHERE n IS DISTINCT FROM $1 AND
  $1 > 0 AND $1 < 1` the parameter was an integer, from the literals, and sqleq-solver and cvc5
  proved the query equivalent to `WHERE false`, which PostgreSQL 17 and 18 tell apart on `n = 1`
  with `$1 = 0.5`. A parameter under either operator is now unified with its partner, as under
  `=`, and an inferred integer one next to a `numeric` or float operand there is refused. Two
  columns under either are typed as before. See "A parameter has the type Postgres gives it at
  its first use" in `docs/SOUNDNESS.md`; the pairs are
  `tests/pairs/params/*distinct_parameter_next_to_*`.

- **A row type written through its schema is a row, whatever its name** (#549). The frontend
  kept the row types of a DDL by their last name and dropped every name Postgres predefines a
  type under, since a bare `point` is the geometric type whatever the DDL declares. Written
  through its schema the name is the DDL's: beside `CREATE TABLE public.point (x int, y int)` a
  column `p public.point` holds rows, and it was read as a value of a type the frontend does not
  know, a scalar. QED, sqleq-solver and cvc5 proved `WHERE p IS NULL` against `WHERE NOT (p IS
  NOT NULL)`, which PostgreSQL 17 and 18 tell apart on the row `(1, NULL)`, neither NULL nor NOT
  NULL. The same held of a composite type and of a view under such a name, of a cast to one, and
  of a domain over a row type that the frontend does not follow to its base: one created under
  two schemas, one under a predefined name, and in a schema file one the parser rejects (it
  rejects a domain with `NOT NULL`). All are now rows, and a query that reads one is refused as
  any row is. A name written bare or through `pg_catalog` is read as before. And a column of a
  system catalog's row type (`pg_class`, `information_schema.tables`), which no DDL declares, is
  a row too. See `docs/SOUNDNESS.md`, "A row is not a scalar".

- **A type that shares its last name with a domain of another schema is not read as the
  domain's base type** (#550). A column's type is followed to a domain's base by the last part
  of its name, and was wherever one `CREATE DOMAIN` had that part. So beside `CREATE DOMAIN s1.d
  AS integer`, a column of the range `s2.d` (`CREATE TYPE s2.d AS RANGE (subtype = numeric)`)
  was an integer, whose `=` is identity. QED, sqleq-solver and cvc5 proved `SELECT a.p::text
  FROM items a JOIN items b ON a.p = b.q` against the same query returning `b.q::text`, which
  PostgreSQL 17 and 18 tell apart on the equal ranges `[1.0,2.0)` and `[1.00,2.00)`; a table's
  row type under the domain's name was an integer the same way. A name that anything else of
  the DDL makes a type under, in any schema, is no longer followed: the column keeps its name,
  a type the frontend does not know, or is a row where the name is a row type's. That costs the
  proofs over a domain whose name a table, a view or a `CREATE TYPE` of the DDL shares.

- **A query in a `VALUES` cell is numbered after the rows that enclose the list** (#546). A
  `VALUES` cell was lowered in an empty scope, which is right for a literal and wrong for a
  query: under an enclosing query the plan numbers a query's columns after the enclosing row's,
  and the one in the cell numbered its own from 0, onto them. `SELECT x.k, (SELECT c FROM (VALUES
  (COALESCE((SELECT max(a) FROM u), 0))) AS w(c)) FROM x` and the same over `max(b)` so both
  read `x`'s columns in the cell, and sqleq-solver and QED proved the pair, which PostgreSQL
  tells apart on `x = {(1, 1)}`, `u = {(5, 7)}`. A list with a cell that names a column or
  holds a query is now lowered where it stands, each row as the `FROM`-less `SELECT` of its
  cells (a projection over `singleton`) and the list as their `UNION ALL`, in the types the
  list gives its columns. A cell may name a column of an enclosing row, which was refused as
  unresolved (`x.v IN (VALUES (x.k), (1))`), and an aggregate in such a cell is refused
  (`aggregate in a VALUES list`). A list of closed cells is the `values` node it was, and a
  list at the top of a statement was numbered right already. See `docs/SOUNDNESS.md`, "Shapes
  that look like something simpler".

- **A `LIMIT` or `OFFSET` count that holds a query is refused under an enclosing query** (#547).
  The count is lowered in an empty scope too, and a query in it was numbered from 0 the same
  way. QED proved `SELECT x.k, (SELECT count(*) FROM (SELECT a FROM u LIMIT (SELECT max(a) FROM
  u u2)) s) FROM x` against the same over `max(b)`, which return `(1, 1)` and `(1, 0)` on `x =
  {(1, 1)}`, `u = {(1, 0)}`, and proves them numbered right as well. A count that names a column
  or holds a query, in a query that another encloses, is now refused (`LIMIT/OFFSET count that
  holds a query or names a column, in a query that another encloses`), in every dialect. A
  closed count there, and any count where nothing encloses the query, are lowered as before.

- **A value an `UPDATE` or an `INSERT` stores is no longer compared by `=` alone where the
  statement or the table reads it again** (#534). The two sides' stored rows are compared by
  `=`, under which `2.0` and `2.00` are one value, and a `RETURNING` list both sides share was
  dropped as computed from those rows. So `UPDATE t SET n = 2.0 RETURNING n::text` and the same
  with `2.00` lowered to one plan, which cvc5 proved, while the first returns `'2.0'` and the
  second `'2.00'`; the same for an `INSERT`. A generated column reads the stored value the same
  way: with `s text GENERATED ALWAYS AS (n::text) STORED`, `SET n = 2.0` and `SET n = 2.00`
  leave two tables, and so do `SET n = 2.0 WHERE k = 1` and the same under `AND n IS DISTINCT
  FROM 2.0` over a row that held `2.00`. A column that a `RETURNING` expression or a generated
  column's expression names is now held to the rule a store through a cast to text is held to:
  the value stored in it is read by its spelling (`q_exact_<type>`), so two literals are two
  values and one parameter is one, and a pair that stores there a value read from a row is
  refused (`a value of type numeric read by a RETURNING expression once it is stored in n,
  …`). A table another inherits from, and a partitioned table with a generated
  column, are taken to have a generated column over every column. Unchanged: a `RETURNING` item
  that is a column or a `*`; a column of a type whose `=` is identity; a `numeric(p, s)`
  column, which stores one spelling of each value; a `DELETE`. Two statements that store `2.0`
  and `2.00` and return a function of the value (`n + 1`) are equivalent and no longer proved.
  See `docs/SOUNDNESS.md`.

- **An `UPDATE` of a key that a foreign key acts on holds the new key to its spelling** (#536).
  The pair was compared on the updated table alone, where `3.0` and `3.00` are one key.
  PostgreSQL takes a referenced key to have changed when its bytes have: `UPDATE p SET n = 3.00
  WHERE n = 3` over a row that holds `3.0` runs the key's action, and the same with `3.0` does
  not. The two were one plan, which cvc5 proved, and under `c (n numeric REFERENCES p (n) ON
  UPDATE SET NULL)` one leaves `c` a NULL; `SET DEFAULT` leaves the default, and `CASCADE`
  writes the new key as it is spelled, where a generated column may print it. The catalog now
  reads which columns a key with one of those three actions references (`Stated::followed`),
  and an `UPDATE` that stores a value of a type whose `=` is not identity in one reads it by its
  spelling, or is refused where the value is read from a row. A key that references a partition
  or a table that inherits is followed from the partitioned table or the parent too, and a
  statement that says such an action and is not read counts for every column of every table.
  Unchanged: a key of a type whose `=` is identity (an integer, a `uuid`, text), a
  `numeric(p, s)` key, an `INSERT`, `ON UPDATE NO ACTION` and `RESTRICT`, and every `ON DELETE`
  action.

- **A row stored under a partition key that is an expression is held to its spelling** (#539).
  `PARTITION BY LIST ((n::text))` puts `2.0` and `2.00` in two partitions, and two statements
  that store the one and the other were compared as the rows of the partitioned table and
  proved by cvc5. Where any partition key in the DDL is more than plain columns, every column of
  a partitioned table now counts as read again (`Stated::routed`), in an `UPDATE` and in an
  `INSERT`. A key of plain columns (`RANGE (n)`, `HASH (n)`) is unchanged.

- **DML on a table is refused for a trigger or rule on a partition of it, on a table that
  inherits from it, or on the table it is a partition of** (#540). The mark that keeps DML on a
  triggered table out of the reductions was set on the table the trigger names alone. A
  statement on a partitioned table runs its partitions' triggers, and one on a table those of
  the tables that inherit from it: with a `BEFORE UPDATE` trigger on the partition `pt_a` that
  counts updates, `UPDATE pt SET n = 1` and the same under `WHERE n IS DISTINCT FROM 1` were
  proved by sqleq-solver and cvc5, and leave different rows. The mark now reaches every table
  that `INHERITS`, `PARTITION OF`, `ATTACH PARTITION` or `ALTER TABLE … INHERIT` ties to the
  named one, and every table where such a statement is not read.

- **`UPDATE … FROM u … RETURNING u` is refused** (#535). An `UPDATE … FROM` is compared as a
  filter on its target, which is right where nothing it computes reads the `FROM` list, and a
  `RETURNING` item naming a column of `u` was refused for that. One naming `u` itself, its whole
  row, was not: two statements that join each target row to a different row of `u` and return
  it were one plan, and `sqleq-solver` and cvc5 proved it. A bare name of a `FROM` relation is
  now a read of it, in `RETURNING` and in `SET`.

- **`sqleq-solver`: a proof no longer comes and goes with the number of a parameter.** `UPDATE t
  SET c = $2 WHERE id = $1` against the same statement with `AND c IS DISTINCT FROM $2` was proved
  for some numberings of the two parameters and not for others, and never without the `WHERE`,
  where `c` may be NULL. The guarded side stores `CASE WHEN … THEN $2 ELSE c END`, whose nullness
  is a sum with one term per branch that yields NULL. The encoding read a selection only where
  every guard was a single 0/1 term, so that sum made the whole value an uninterpreted function
  of its summands, equal on the two sides only where both listed them in one order; the order is
  the normalizer's, which follows the names in the terms, a parameter's number among them. A
  guard that is a sum of 0/1 terms is now read as "one of them holds", with the obligation that
  no two hold at once proved alongside the claim (`Encoder::with_sum_guards`); where that
  reading fails a question, it is asked again as before. The pair is proved under every numbering
  tried (`$1` to `$9`, a key parameter numbered before or after), for an integer and a text
  column, nullable or not, with `WHERE id = $1`, `WHERE id > $1` and without. The same pair
  guarded by `c <> $2`, by another column, by another parameter or by `IS NOT DISTINCT FROM` is
  not proved. See [SQLSOLVER.md](docs/SQLSOLVER.md).

- **cvc5: two false proofs, found before its proof was let decide a verdict.** Both were readings
  `docs/CVC5.md` listed, and each let cvc5 prove a pair PostgreSQL 17 tells apart.
  *A sum over a `numeric` was a sum of reals.* `x + y < y` holds of every two reals with `x < 0`,
  and `-1 + 'NaN'` is `NaN`, which PostgreSQL orders above every number: `WHERE x < 0 AND y > 0
  AND (SELECT SUM(v) FROM (SELECT x AS v UNION ALL SELECT y) u) < y` was proved equal to the
  query without the last conjunct, which returns the row `(-1, 'NaN')` where the first does
  not. The question a proof answers now folds a `SUM` or an `AVG` over a REAL by the
  uninterpreted `numeric:+` that the binary `+` already is, and is asked first: `unsat` there is
  the proof. Where it is not proved, the reals' question is asked, within what is left of the
  time, for a model, which is a database of numbers as before; `unsat` of that one is
  `no-proof`, with a note that says the queries agree where every number summed is finite. A
  problem with no such sum, a sum of integers and the bounded search are asked once, as before.
  The cost is the proofs that need the arithmetic of the sum (`SUM` over `VALUES (1.5), (2.5)`
  against `4`), and the first question's time where a pair with such a sum is not proved.
  *cvc5's alphabet ends at U+2FFFF, and PostgreSQL's does not.* `s >= U&'\+02FFFF'` and `s LIKE
  U&'\+02FFFF%'` under `COLLATE "C"` were proved one predicate, which the string U+30000 tells
  apart; and two one-character strings above U+2FFFE were proved one string. A string literal now
  stops at U+2FA1F, where the characters Unicode assigns in that plane end: one with any of the
  1,504 characters above it is `unsupported`, as one above U+2FFFF already was. A proof then
  holds of every database with at most 1,504 distinct characters above the pair's own. Three
  pins, `aggregates/numeric_sum_below_an_addend` and `literals/character_at_the_end_of_the_smt_lib_range`
  and `literals/characters_above_the_last_but_one_of_the_smt_lib_range`; see `docs/CVC5.md`, "A
  sum over a `numeric` is not the reals' in a proof" and "What the encoding approximates".

- **`sqleq-fuzz`: a `LIKE` pattern matched against a column takes a wildcard** (#520). A parameter
  that is a `LIKE` pattern has patterns of its own to take (`%`, `%a%`, `a%`), and took them only
  where it is matched against an expression. Matched against a bare column, `c LIKE $1` links the
  parameter to `c` as `c = $1` does, so every trial drew it from the values the column holds, none
  of which has a wildcard in it: `LIKE` was `=` on every trial. `SELECT id, body FROM idx WHERE
  id LIKE $1` against `... WHERE id = $1` was `NO-COUNTEREXAMPLE` at every seed and at 1,920
  trials, and so was the same pair of `DELETE`s, where `lower(id) LIKE $1` against `lower(id) =
  $1` was refuted with `$1='%'`. A last `--trials / 4` trials, from a stream of their own after
  every other block, now draw such a parameter about half the time as `%`, `_`, or a string the
  column holds in that trial with `%` before it, after it or both (`LIKE ANY ($1)` too, each
  element). Nothing is escaped and no backslash is added, so a pattern raises no error the string
  it is made from would not. The parameter is the pattern of a `LIKE`, an `ILIKE` or a `SIMILAR
  TO` in either statement that the pair links to a text column, read off the pair
  (`typing::like_params`) and not off the slot's one `Need`, which `c = $1` read first takes.
  Like the NULL trials these count toward nothing, so a pair can only gain a counterexample, every
  earlier trial draws exactly what it drew, and a pair with no such parameter runs the trials it
  ran. On the Postgres and the DuckDB engines; the MySQL and SQLite engines bind no parameter.
  Two pins, `like_param_against_equality` and `like_param_against_equality_in_a_delete`. See
  [A `LIKE` parameter may be a pattern](docs/fuzz.md#a-like-parameter-may-be-a-pattern).

- **`sqleq-frontend` reads a pair file's `-- catalog:` header** (#519). Only `sqleq-check` read
  it, and turned it into `--infer` or `--infer-seeded` for the frontend. Run by hand on a file
  headed `-- catalog: inferred`, the frontend lowered the pair against the declared catalog: a
  pair with a `$1` was refused (`unsupported: literal Placeholder("$1")`) though the file said how
  it is to be read, and a pair that lowers either way got the declared plan, with the keys and
  the `NOT NULL`s the inferred catalog is not told, so a prover run on it could answer otherwise
  than `sqleq-check` does for the same file: `SELECT id FROM staff` against `SELECT DISTINCT id
  FROM staff` over `id INTEGER PRIMARY KEY` is proved from the first plan and not from the
  second. The frontend now reads the line with the reader `sqleq-check` uses
  (`check::inputs::header_catalog`) and lowers the pair against the catalog it names, with
  `--ddl` too. A file with no such line is lowered as before: as the flag says, else against the
  declared catalog. `--csv` reads no pair file and takes the flag alone. `sqleq-fuzz` and
  `sqleq-lean` choose no catalog and are not affected.

- **`sqleq-frontend`, `sqleq-fuzz file` and `sqleq-lean` read a pair file's `-- dialect:` header**
  (#509). Only `sqleq-check` read it, and turned it into `--dialect` and `--engine` for the tools
  it runs. Run by hand on a file headed `-- dialect: sqlite` or `-- dialect: mysql`, the frontend
  lowered the pair as PostgreSQL and wrote a plan that names no dialect, which `sqleq-solver` and
  QED then proved: `SELECT owner FROM badge WHERE code IS NOT NULL` against `SELECT owner FROM
  badge` over `code TEXT PRIMARY KEY`, which SQLite tells apart on a row whose key is NULL.
  `sqleq-fuzz file` ran such a file on Postgres and gave Postgres's verdict, and `sqleq-lean`
  parsed it as PostgreSQL. All three now read the header with the reader `sqleq-check` uses
  (`check::inputs::header_dialect`): the frontend lowers the pair in the header's dialect and
  writes that plan, the fuzzer runs it on that dialect's engine (or says the build has not got
  it), and `sqleq-lean` answers `unsupported` in the words of the check's Lean axis, without
  parsing the file; it has a new `--other-dialects-as postgres`. A file with no header is read
  as before: as `--dialect` or `--engine` says, else as PostgreSQL.
- **`sqleq-fuzz` says when an error is the engine's refusal of a query** (#472). A pair whose second
  query names a column the schema has not, and a pair the fuzzer failed on, were both an `ERROR`,
  and both a `crash` in `bench/suite`. On the PostgreSQL, MySQL and SQLite engines the first now has a
  line of its own, `engine refused: <the engine's message>`, which `sqleq-check` keeps in the record
  (`f_raw.engine_refused`), and the library has `fuzz::pg::Timing::engine_refused`. The verdict is
  an `ERROR` as before, with the refusal as its message. `bench/suite` files such a pair under a
  status of its own, `engine-refused`, and a pair the fuzzer does not read (`$f0`, one query and not
  two) as `UNSUPPORTED`; any other `ERROR` is a `crash` as before.
- **The SQLite dialect read a name off a query around, where SQLite reads it off a derived
  table's column** (#501). SQLite names a derived table's column after the column it selects,
  in parentheses too, and any other column with no alias after its text as written: the column of
  `(SELECT (id) FROM team)` is `id`, and that of `(SELECT id - 0 FROM team)` is `id - 0`, which
  `"id - 0"` or `[ID - 0]` reads. The reader gave both a name nothing spells, so a name that
  SQLite reads there was read farther out: `SELECT id FROM staff WHERE EXISTS (SELECT 1 FROM
  (SELECT (id) FROM team) AS d WHERE id = 1)` got the plan of `… WHERE staff.id = 1`, where SQLite
  reads `d.id`, and the two were proved equivalent. A column in parentheses is now read as the
  column and named after it. A bare name that may be the text of a select item (one in quotes that
  is no plain word, one that begins with a digit, `null`) is refused where a derived table or
  `WITH` query in reach computes a column with no alias (`Scope::no_text_name`), and in an `ON`
  where a table after its join does.
- **The SQLite dialect read a name in an `ON` off a query around, where SQLite reads it off a
  table after the join** (#500). SQLite looks a name of an `ON` up in the whole `FROM` of its
  select, the tables to the right of the join among them, and only then in the queries around;
  the lowering reads an `ON` over the tables up to its join, as PostgreSQL does. A name that
  only a later table has was out of reach and refused, but one a query around has too was read
  as that query's column: `SELECT id, (SELECT COUNT(*) FROM team a JOIN team b ON b.id = pay JOIN
  staff c ON c.id = 1) FROM staff` got the plan of `… ON b.id = staff.pay …`, where SQLite reads
  `c.pay`, and the two were proved equivalent. An `ON` that names what a table after its join
  answers to is now refused (`lower::sqlite_on_names_no_later_table`): by a qualifier or by a
  column, after a comma too, of a derived table or a `WITH` query, and in a subquery of the `ON`.
  Also refused now: a `HAVING` in a query with no `GROUP BY` and no aggregate among its select
  items (`SELECT 1 FROM staff HAVING COUNT(*) > 0`), which SQLite rejects and the frontend
  lowered where the `HAVING` itself held an aggregate.

- **A cvc5 model's values are ones their columns hold** (#470). The plan says `REAL` of a
  `NUMERIC(2,0)` column and nothing of its scale, so `sqleq-cvc5` answered `SELECT course_id FROM
  course WHERE credits > 4` against `... WHERE credits >= 5` with a row whose `credits` is `19/4`,
  and `model_exact: true`. PostgreSQL stores that row with 5, and the two queries are equivalent.
  The same held of a precision (`x >= 100 AND x < 200` over a `NUMERIC(3,1)`), of a `VARCHAR(n)`'s
  length (`s LIKE '____'` over a `VARCHAR(3)`) and of an integer's range (`x > 32767` over a
  `SMALLINT`; `x + x > 254` over MySQL's `TINYINT`), each against a query with no row: the engine
  refuses the model's row. The plan now carries what each column's declared type holds, as
  `limits` in the table's schema (`types::Limit`, read where the catalog reads the column, a
  domain followed to its type; MySQL's integer widths from its own reader, which writes each of
  them as `INT`). `sqleq-cvc5` claims no model with a value outside its column's limit: it asks
  the problem again with every row held to them (`Encoder::assert_limits`), where `unsat` is a
  proof, since every database meets them, and a model is one the engine holds as written. The
  first question is unchanged, so a pair whose model is within the limits, or that has none, pays
  nothing; bounded model finding carries the limits on to the larger sizes. The pairs above are
  now `proved`, and `no-model` on the bounded axis, but for the precision's. A filter no row can
  fail is proved to change nothing: `seq <= 9223372036854775807` over a `BIGINT`, which the
  model's row failed with 9223372036854775808. A PostgreSQL `numeric(p, s)` column holds `NaN`
  beside its numbers, above every one of them (`x >= 100` returns its row), so the upper bound of
  a precision is no fact of every database there: it is left out of the question a proof may come
  from, and asserted only in a further one whose model is a database of numbers and whose `unsat`
  is reported as no answer, with the value cvc5 told the queries apart at (`no-proof`; `unknown`
  on the bounded axis). MySQL's `DECIMAL` has no `NaN`, and its precision proves. A limit is
  asserted of every row, so it is read only off a type known exactly: through a domain only where
  the column's type can be nothing but that domain (`Domains::known`; a column `status` beside
  `CREATE DOMAIN s1.status AS varchar(1)` and `CREATE TYPE status AS ENUM (..)` has none, and its
  table is on `left_out`). Under an inferred catalog no limit is carried and a table that declares
  one is on `left_out` whole. Still not said of a value: that a PostgreSQL `numeric`'s may be
  `NaN`, the ranges of `DATE` and `TIMESTAMP`, the bytes of a MySQL `TEXT`.
- **A partition is not read once its partitioned table is altered** (#470). `ALTER TABLE p ALTER
  COLUMN a TYPE varchar(9)` changes the column of every partition of `p`, and `... DROP NOT NULL`
  drops theirs, but the reader follows no statement from a table to its partitions: a table attached
  with `ATTACH PARTITION` kept the type and the `NOT NULL` it was declared with. `SELECT a FROM c
  WHERE a IS NULL` was proved to return no row of a partition `c` whose parent had dropped the `NOT
  NULL`, and with a column's limits in the plan `a = 'abc'` was proved to return none of one still
  read as `varchar(2)`. The catalog now remembers each `ATTACH PARTITION` (`Builder::attached`), and
  a statement that alters the partitioned table in a way that may lose a fact leaves its partitions
  unread, theirs included: a pair over one is refused (`unknown table c (declared, but its columns
  are not read)`). A statement that only adds a fact, or attaches another partition, leaves them
  read. Every partition attached is now on `left_out` for its bound, where the second one attached
  to a table was not, and a model with a row outside its bound was called exact.
- **A cvc5 model with rows a constraint the plan lacks may refuse is a candidate** (#462). In
  MySQL mode, `CHECK (CASE WHEN team > 0 THEN 'pos' ELSE 'neg' END = 'POS')` holds exactly of a
  row with `team > 0`, and does not lower. The plan carried nothing of it, so `sqleq-cvc5`
  answered `SELECT id FROM staff WHERE team > 0` against `SELECT id FROM staff`, equivalent on
  MySQL, with a row whose `team` is 0, and `model_exact: true`. A constraint was dropped in
  silence at many places between the DDL and the problem: a `CHECK` that does not lower or that
  the MySQL reader does not admit, a reference between columns that are not of one identity
  type, a `DEFERRABLE` key, a `NOT VALID` constraint, a unique index over part of the table or
  over an expression, a domain's constraint, every `CHECK` and reference of a DDL with a
  statement the reader does not follow. The plan now says what it lacks: each table's schema
  lists as `left_out` what the DDL holds its rows to and the plan does not carry, with the fewest
  rows that can break it, worked out by subtraction from a count of what the DDL states
  (`catalog::Stated`). `sqleq-cvc5` adds what it passes over itself, and a model that holds that
  many rows of such a table is not exact: `model_exact: false`, with the reason in the new
  `model_inexact`, bucketed `no-proof` (`unknown` under `--bound`) with the note
  `candidate model, the plan lacks ...`. No proof changes, and a plan that lacks nothing is byte
  for byte what it was. Twenty-five pinned pairs whose model held rows of a table the plan lacks a
  constraint of are re-pinned as candidates, each after its rows were replayed on its engine:
  PostgreSQL or MySQL refuses the rows of fifteen, and takes those of ten, where the constraint
  happens to hold of them or to bind nothing. See `docs/CVC5.md`.
- **A cvc5 model's strings are ones the engine holds, written whole** (#463). `sqleq-cvc5`
  answered `s > 'a'` against `s >= 'b'` under `COLLATE "C"` with the row `'a'`, on which the two
  queries agree. cvc5's string there is `'a'` followed by U+0000, the least string above `'a'` in
  its alphabet, and the API hands a string back as an array that ends at its first zero.
  PostgreSQL's text cannot hold U+0000, so the model was no database either, and a pair no
  PostgreSQL string tells apart (`s > 'a'` against `s >= 'a' || U+0001`) was answered `model`,
  with `model_exact: true`. A string is now read off the term as cvc5 prints it, character for
  character. A model with a string the engine's text does not hold (U+0000 in PostgreSQL, a
  surrogate in either engine) is no longer reported: the problem is asked again with the tables'
  strings held to the engine's alphabet, so the answer is a model the engine can load, a proof, or
  `timeout`. No other pair's problem changes. `Input` carries the plan's `dialect`. See
  `docs/CVC5.md`.

- **`sqleq-cvc5` encodes every constraint of the tables a pair can reach** (#414). A `FOREIGN KEY`
  was asserted only when the queries read both its tables, so a row of a table read could name a
  parent the problem knew nothing of, and the model was no database PostgreSQL would load:
  `c=[(0,1,-1); (2,-2,-1)]` for `c(id, p_id NOT NULL REFERENCES p, v)`. The problem now declares
  every table a reference reaches from the tables read, and from those in turn, with its `NOT
  NULL` columns, keys, `CHECK`s and references, unbounded and under `--bound` alike, and the model
  lists their rows after the tables read: `c=[(0,1,-1); (2,-2,-1)] p=[(1); (-2)]`. A parent's
  `CHECK` then reaches the rows that refer to it, which can prove a pair. Under `--bound=N` such a
  table is the unbounded one, its constraints as unbounded, within a row for each reference into it
  from a row of another table: `(bag.subbag p (bag.union_disjoint (bag p__r1 1) ..))`. So it may
  be empty, and may hold more than `N` rows: `N` bounds the tables the queries read. A `UNIQUE` over a
  column that may be NULL reaches `sqleq-cvc5` too, as a new field of the plan, `unique`, which
  only it reads: no two rows agree on it where none of its columns is NULL. And under set semantics
  a key is asserted at all, as no two rows that agree on it and differ elsewhere. A reference the
  plan does not carry, over `NUMERIC` say, or over text with a stated collation, is still not in
  the problem, so a model may still lack its parent. The cost is a larger problem: over a chain of
  references, or several references into one table, the unbounded cvc5 axis can run out of time
  where the tables read alone gave a model at once, and so can `--bound` where a table read refers
  to a table no query reads. See `docs/CVC5.md`.

- **`sqleq-cvc5` answers where cvc5 raised an error or ended the process** (#418, #419). `SUM` and
  `AVG` over a sort cvc5 has no addition for (an interval, `money`, the result of `abs(n)` or
  `round(n)`, which the encoding leaves uninterpreted) were handed to cvc5, which answered
  `expecting an arithmetic subterm`: an `error` on both cvc5 axes. They are refused,
  `unsupported:SUM over values of sort …`, as unary minus over such a value is. And cvc5 can answer
  `sat` with a model that does not satisfy what was asserted (`MIN(DISTINCT s)` against `MIN(s)`
  over strings at two rows a table, `abs` of a `CASE`); its `check-models` reports that by ending
  the process, so the driver died with no row. The driver no longer sets that option: it asks
  cvc5 for the value of each assertion in the model, and one that comes out `false` makes the
  answer `unknown` (`cvc5's model does not satisfy the problem: …`), after which bounded model
  finding goes on to the next size. A driver that a signal does end is noted by the signal and
  the first line cvc5 wrote. `docs/CVC5.md` also says why a model can be a database Postgres
  refuses as printed (#414): it lists only the tables the queries read, and a `UNIQUE` over a
  nullable column is not in the plan.

- **`sqleq-fuzz` no longer refutes a pair with PostgreSQL 17's wrong rows over grouping sets**
  (#433). PostgreSQL 16 and 17 take a grouping column that a `WHERE` holds to one value for that
  value in the rows a grouping set leaves it out of, where it is NULL: `SELECT DISTINCT a FROM t
  WHERE a = 7 GROUP BY CUBE (a)` loses the total's row, which PostgreSQL 18 keeps, and the fuzz
  reported a counterexample for a pair `sqleq-solver` rightly proves. The same goes for `DISTINCT
  ON`, an `ORDER BY` under a `LIMIT` and a window function at that level. A pair with such a level
  is now `NOT-COMPARABLE` on the Postgres engine: grouping sets, something that reads their rows
  by value, and a `WHERE`, a join condition or a `FROM` entry that is no declared table, any of
  which may pin a column. Grouping sets with nothing filtered, or with nothing but a `HAVING`,
  are compared as before. See `docs/fuzz.md`.

- **Two false proofs off the parser's reading of a keyword** (#420). `and`, `or`, `like` and
  `ilike` may be bare column labels, so Postgres reads `SELECT true and FROM t` as `SELECT true
  AS "and" FROM t`; the parser read the operator, with `FROM` for a column and no `FROM` clause,
  and under `EXISTS`, in a query that has a column `"from"`, the pair with the plain query was
  proved. An unquoted reserved word of Postgres that the parser hands over as a name is now
  refused: Postgres never reads one there. And `SELECT 1 end FROM t`, a row for each row of `t`
  to Postgres and to MySQL, was `SELECT 1` to both dialects: sqlparser's statement loop stops at
  an unquoted `END` where a statement should have ended and returns what came before, with no
  error and without the statements after it. Every text is now parsed by a loop that reads to
  the end or fails (`src/parse.rs`), in the frontend, the fuzz and `sqleq-lean`, and `clippy.toml`
  disallows the two parser methods that cut. See `docs/SOUNDNESS.md`.

- **`IN (SELECT unnest(A))` is no longer `= ANY(A)` where `A` holds an aggregate** (#434). The
  rewrite of that subquery in a filter kept `A` and dropped the subquery around it, and with it
  the query an aggregate in `A` is computed in: `HAVING g IN (SELECT unnest(ARRAY[count(*)]))`
  compares `g` with 1, the one row of a `SELECT` with no `FROM`, and was read as `HAVING g = ANY
  (ARRAY[count(*)])`, the count of the group. The pair of the two was answered `reflexive`, one
  query written twice, though PostgreSQL 17 returns different rows. An `A` that holds an aggregate
  (a built-in one, one the input declares, a call with `FILTER` or `WITHIN GROUP`) or a window
  function now stays in its subquery, and the pair keeps its refusal.

- **`sqleq-lean` refuses a target with a rule on it, and a target column of a row type** (#431).
  Two pairs were proved whose sides PostgreSQL 17 tells apart. A rule on the target
  (`CREATE RULE … ON INSERT TO t DO ALSO …`) rewrites the `INSERT`, and its `NEW.column` is the
  cell's expression, not the value the row got: beside a `nextval` or `DEFAULT` cell the `VALUES`
  side draws the sequence a second time, and stores a different row than the `unnest` side given
  the same ids. `CREATE RULE` parses, so the table counted as read in full and nothing looked for
  the rule. And a column whose type is a composite, a table's or a view's row type, or a domain
  over one, passed the comparison of element types (`pair[]` against `pair`), though `unnest` in
  `FROM` returns one column for each field of such an element and Postgres will not prepare that
  side. Both are now `unsupported`: the first whatever the cells are, and where the rule could
  not be parsed too. A column written `point` beside a table named `point` is still Postgres's
  own type, which it finds first, and is proved as before; written `public.point` it is the row.
- **`sqleq-solver` keeps NOT NULL and keys through a slice both sides hold** (#416). The same
  `ORDER BY … LIMIT` of equal sources on the two sides is replaced by one fresh table, and that
  table was declared with every column nullable and no key. A slice returns rows of its source,
  so the table now keeps the columns the source never returns NULL in and the keys of the source.
  `NOT IN` against `NOT EXISTS` over such a slice, and `IN` against a join with it, were not
  proved though they are without the slice, and are now. Which slices are matched is unchanged.
- **`sqleq-fuzz` fills the tables its tables reference** (#380). The PostgreSQL engine drew rows
  for the tables the two statements name and for the ones that inherit from them, and left a
  table those reference through a `FOREIGN KEY` empty when neither statement named it. Postgres
  then refused every drawn row that held a reference: all of them where the reference is
  `NOT NULL`, so the pair was compared over an empty table (`NO-COUNTEREXAMPLE`, with the
  `caveat` of #381), and all but the rows with a NULL there otherwise, with nothing said. Every
  table reached through a foreign key, as the catalog holds the constraints once the DDL has
  run, now gets rows, and an instance is loaded with a referenced table before the ones that
  reference it, so a chain of three is filled in one pass. A counterexample shows the
  referenced rows. A pair with no such table draws what it drew before.
- **The false proofs QED gave over `numeric` arithmetic are gone with its axis** (#234). A
  `numeric` is REAL in the plan, with `+`, `-`, `*` and `%` kept as operators, and QED read them
  over the reals: it proved `WHERE amt + 1 > amt` and `WHERE amt * 0 = 0` equal to
  `WHERE amt IS NOT NULL`, which differ on `NaN` and on an infinity, the last false proof of
  that family (`sqleq-solver` and `sqleq-cvc5` were fixed in their own translations).
  `sqleq-check` no longer asks the QED prover (under Removed, above). The plan keeps the
  operators, so a reader of it must not take them for the real numbers'.
- **`sqleq-check` keeps `sqleq-fuzz`'s caveat** (#381). The fuzz axis read the verdict, the
  counterexample and the partial-trial line, and dropped the `caveat:` line, so a
  `no-counterexample` reached over a table no generated row of was accepted, empty on every
  trial, was recorded like any other. The caveat is now in the record (`f_raw.caveat`), is the
  note of a verdict with no counterexample, and the report's fuzz section names each
  `no-counterexample` that compared the pair over an empty table. The verdict's word is unchanged.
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
- **The merged column of a `JOIN … USING` over two types is not read as the left side's** (#385).
  Postgres gives the merged column of `USING (k)` the two sides' common type, and the frontend read
  an unqualified `k` as the left side's column, so over an `integer` and a `numeric` `k`, `SELECT k
  / 2` and `SELECT c.k / 2` were one plan while Postgres returns `0.5` against `0`; so too for a
  `date` and a `timestamp`, a `timestamp` and a `timestamptz`, a `real` and a `double precision`.
  An unqualified reference to such a column is now `unsupported`, unless the two sides have one
  frontend type and one declared type, or a type whose `=` holds only between identical values; a
  qualified one names its side, as before.
- **An unquoted `current_role`, `current_schema` or `system_user` is refused** (#372). The
  parser reads the three as names, and name resolution found a column of that name, so `owner =
  current_role` and `owner = "current_role"` lowered to one plan and were reported equivalent,
  while Postgres compares the first with the session's role. In the pair's own two statements an
  unquoted one now refuses the pair as `unsupported`; qualified (`t.current_role`) it is the
  column and called (`current_schema()`) the function, as before. A `CHECK` that names one is not
  carried.
- **A name of more than 63 bytes is refused** (#370). Postgres cuts an identifier to its first
  63 bytes, and the reader compared whole names, so three tables whose names differ only after
  the 63rd byte were three to the reader and one to Postgres, and the key of the first stood
  after a `DROP TABLE` by the second. An identifier longer than 63 bytes, quoted or not, anywhere
  in the pair file or a schema file, now refuses the pair as `unsupported`; a long word in a
  string literal or a comment is not an identifier.
- **Beside `--ddl`, a pair file holds the pair** (#373). The pair file's statements before its
  two were dropped without a word when the schema came from `--ddl`, so an `ALTER TABLE p DROP
  CONSTRAINT p_pkey` there left `p` its key, and a pair was proved on it. Such a statement now
  refuses the pair as `unsupported`: a `SET search_path`, a `DROP`, a temporary table, a new table,
  an index. A `CREATE TABLE` of a permanent table that lists its columns, at a name the schema
  file declares, is still passed over, the schema file's declaration standing for it; a query or a
  DML statement is a third statement of the pair, refused as before.
- **A `CREATE TABLE`, `CREATE INDEX` or `ALTER TABLE` that calls what the reader does not know
  carries no `CHECK` or reference** (#375). Such a statement was followed whole whatever its
  expressions call, so a `CHECK` or a `DEFAULT` calling `set_config('session_replication_role',
  'replica', false)`, which turns off the triggers that check a reference before they fire, left
  the reference carried and a pair proved on it. The statement is now followed only when every call
  in it is of a short list of built-ins that change no setting and write no row: the `IMMUTABLE`
  ones a `CHECK` may call, and those a `DEFAULT` commonly calls (`now`, `CURRENT_TIMESTAMP`,
  `nextval`, `random`, `gen_random_uuid`, the `uuid_generate_*` family, …). Otherwise the DDL
  carries its keys and no `CHECK` or reference. A quoted `"LOWER"` is a function of the user's,
  here and in a `CHECK`.
- **A schema file holds DDL, and is read as written** (#376). On the `--ddl` route and a
  corpus row's DDL, a query or a DML statement counted as a statement the reader follows, as a
  pair file's two do, so a schema file that turned off the reference triggers with `set_config`,
  inserted an order with no customer and turned them back on still carried the reference, and a
  pair was proved on it. A query or a DML statement in a schema file is now `unsupported`, `SELECT
  … INTO` and a call of a function included; the two lines `pg_dump` writes (`SELECT
  pg_catalog.set_config('search_path', …)` and `SELECT pg_catalog.setval(…)`) are read. A schema
  file's backslashes are no longer unescaped: `\n`, `\t` and `\"` are undone only in a field
  wrapped in double quotes, as an escaped corpus field arrives, so `CHECK (s <> 'a\tb')` is about
  the four characters Postgres reads and not about a tab. The Lean axis hands Postgres a pair
  file's DDL as written too.
- **A `CREATE TABLE IF NOT EXISTS` whose outcome the reader cannot tell is not read** (#369).
  The reader compared names as written, so `CREATE TABLE IF NOT EXISTS p` after `CREATE TABLE
  public.p` made a second table, with the key the statement declares, where Postgres finds `p` and
  makes nothing; a pair over `p` was proved on that key. Postgres decides by the place the name
  finds, and for a bare name that place is the search path's. Where a relation of the same
  persistence has the table's last name, the statement is still skipped when the name is the same
  and no search path was set between the two, and still makes a second table when both names are
  written with a schema. Any other case (`public.p` and `p` in either order, `s.p` and `p`, a bare
  name across a `SET search_path`) is `unsupported`.
- **A DDL that drops, renames or moves what it declared is not read** (#368, #371, #374, #377).
  The schema reader followed such statements in order, and was wrong about them in ways that gave
  a table a key or a reference Postgres did not have: an `ALTER TABLE IF EXISTS nosuch.p` applied
  to `p`, a constraint's rename that renamed an index of its name, a constraint name that `DROP
  TABLE … CASCADE` had dropped and a later statement reused, a schema dropped with its tables and
  made again. It no longer follows them. A pair over a DDL with one is refused as `unsupported`,
  whichever tables it reads: every `DROP`; an `ALTER TABLE` that drops a constraint or a column,
  renames the table, a column or a constraint, or sets its schema; an `ALTER` of any other object
  that renames or moves it; `ALTER TABLE IF EXISTS`; and `DO` and `CALL`, which run code. That
  includes a `DROP TABLE IF EXISTS t` written in front of `CREATE TABLE t`. `CREATE` statements,
  `ALTER TABLE … ADD CONSTRAINT`, `SET NOT NULL` and `DROP NOT NULL`, defaults and what a schema
  dump writes are read as before. `RENAME COLUMN`, `RENAME TO`, `RENAME CONSTRAINT`, `DROP
  CONSTRAINT` and `DROP TABLE` are off the list of statements after which `CHECK`s and references
  are carried, where `RENAME COLUMN` never belonged, and `docs/SOUNDNESS.md` says that a dumped
  schema, whose constraints are `ALTER TABLE ONLY … ADD CONSTRAINT`, carries keys only. The Lean
  axis refuses the same DDL.
- **The cvc5 axes' test of temporal values agrees with what the encoder computes** (#379). A
  function the frontend names after a temporal or an opaque operand (`q_arith_sub_varbinary_date`)
  and types `VARBINARY` was taken for arithmetic the encoder interprets, and a pair with one over
  a date was `unsupported`. Only `+`, `-`, `*`, `/`, `%` and the frontend's functions over INTEGER
  and REAL are arithmetic to it; any other is a function it does not interpret, and such a pair
  is encoded. Three shapes the frontend never writes, each of which the encoder read as a day
  counted as a number and proved equal to `1`, are now `unsupported` in a plan that has them: a
  column reference that states another type than its column has, where either is temporal; a
  `CAST` between a temporal type and another; and interpreted arithmetic over a temporal operand.
  `docs/CVC5.md` says what the test covers: values and the sorts that carry them, so a `NULL`
  that states a type is still the NULL of any type.
- **`COALESCE`, `NULLIF`, `GREATEST` and `LEAST` over dates and timestamps have their arguments'
  common type** (#378). With a `date`, a `timestamp` or a `timestamptz` argument the call was typed
  opaque and its arguments were left as written. A `timestamp` and a `timestamptz` are both
  `TIMESTAMP` in the plan, so the two met with no conversion between them, where Postgres reads the
  `timestamp` in the session's zone: `WHERE COALESCE(ts, tz) = COALESCE(ts2, tz) AND tz IS NULL`
  against `WHERE ts = ts2 AND tz IS NULL` was proved by `sqleq-cvc5`, and two local times an hour
  apart can be one instant. `NULLIF(ts, tz) IS NULL AND NULLIF(ts2, tz) IS NULL AND ts <> ts2`
  was proved empty by `sqleq-solver` as well. Such a call over arguments that are each a `date`, a
  `timestamp` or a `timestamptz` now has the type Postgres gives it, the last of the three among
  them, and each argument is converted to it as a comparison's operand is
  (`q_conv_timestamp_timestamptz`). So a call inside another one no longer hides its type, and a
  call over one type is a value of that type: `COALESCE(d, d2)` is a `DATE`. `NULLIF` returns its
  first argument as it was given and compares at the common type, so `NULLIF(ts, tz)` and
  `NULLIF(d, ts)` are `unsupported`, as `NULLIF` over an integer and a numeric is; `NULLIF(tz, ts)`
  converts its second argument. A temporal argument beside one of any other type leaves the call
  as it was.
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
