# What a verdict rests on

`sqleq` answers "are these two queries equivalent?" — and a `proved` answer is only worth the
argument behind it. This document is that argument: what the tool refuses to do rather than guess,
why refusing is the right trade, what a proof leaves out, and the two places where it assumes
something it cannot check.

Read [VALIDATION.md](VALIDATION.md) first if you want the method — how the axes check each other,
and the defects it has caught. This page is the narrower question of what any one verdict means.

## What "the same rows" means

Two queries are equivalent when they return the same bag of rows, where two rows are the same if
their values are equal under SQL `=`. So `2.0` and `2.00` are one value, though Postgres prints them
differently, and so are `-0` and `0` as floats, `'1 day'` and `'24 hours'` as intervals, and
`'{"a": 1.0}'` and `'{"a": 1.00}'` as `jsonb`. A type with no `=` at all (`json`, `xml`, `point`, ...)
puts no two values in one class, so its values are the same only when they are identical: `true` and
`1` are two `json` values, and so are `'{"a":1}'` and `'{"a": 1}'`, though they are one `jsonb`. That
is the comparison the provers can make, since they read the IR's `=` as identity, and `sqleq-fuzz`
compares numbers by value and a value with no `=` by its text. What the rule does not allow
is putting one such value for the other *inside* an operation that can tell them apart, such as a cast
to text; how the frontend keeps that out is [below](#values-that--calls-equal-and-that-are-still-two-values).

### And the order they come in

A query that ends in an `ORDER BY` returns a list, and a pair in which one does is answered about
the list. There `proved`, `reflexive` and `equivalent` mean the same rows in the same
order, up to the order of rows that tie on every sort key, which no `ORDER BY` fixes. Where sqleq
shows the rows the same and does not show the two results ordered alike, every part of it says so
in its word, which ends in `-unordered`: `proved-unordered`,
`reflexive-unordered`, `no-counterexample-unordered`, and `equivalent-unordered` for the pair.
That is a proof of the rows, and neither a proof nor a refutation of their order. A refutation
of the order has a word of its own, the fuzzer's `counterexample-order`: an instance on which the
two queries return the same rows, and one of them in an order the other's `ORDER BY` rules out.
The pair is then `not-equivalent`.

The provers never see the ordering itself. A plan carries an `ORDER BY` only where a slice or a
`DISTINCT ON` reads it; the one a query ends in changes no row, so `SELECT a FROM t ORDER BY a` and
`SELECT a FROM t ORDER BY a DESC` lower to one plan and normalize to one tree. The frontend
therefore takes the two final orderings aside before anything rewrites them, resolves each key as
the lowering resolves it, and compares the two (`src/order.rs`). What it finds is the plan's
`order` field, and a line beside the reflexive note for a pair it refuses:

| the two queries | `order` | a proof of the plan shows |
|---|---|---|
| neither ends in an `ORDER BY` | no field | the rows, which is all the queries return |
| both do, by the same keys: key by key the same returned column, direction and placement of NULLs | `same` | the rows and their order |
| both do, key by key in the same direction and placement of NULLs, and some key is a value its query does not return | `keys`, with `added`, the number of such keys | the rows and their order: the plan carries those keys as columns |
| one does, the other does not | `unordered`, reason `one-side` | the rows |
| both do, and the keys differ in a column, a direction, a placement of NULLs or their number | `unordered`, reason `differs` | the rows |
| both do, and the frontend does not compare them | `unordered`, reason `not-compared` | the rows |

Beside the finding, the field lists the columns of its result each query sorts by (`sorted`, one
entry a query): its leading sort keys, up to the first one that no returned column holds, counted
from 0, with the number of columns the result has (`{"columns": [1, 0], "of": 2}`), and `null`
for a query with none. No prover reads them. The fuzzer compares the two lists by them (below).

What counts as the same keys:

- One ordering may be spelled several ways. `ORDER BY a`, `ORDER BY 1`, `ORDER BY t.a` and
  `ORDER BY x` under `a AS x` are one key, the returned column it sorts by, and so is a key
  under `SELECT *`. Directions and the placement of NULLs are compared with their defaults
  written out.
- A key that orders nothing is no key (`lower::DeadKeys`): one that a `WHERE` holds to a single
  value, and one after a key no two rows tie on. An `ORDER BY` whose every key orders nothing is no
  ordering: beside a query that ends in none the pair is `same`. Two orderings written the same
  way are one, whatever in them orders nothing: they are compared as written first, and only
  where they differ without those keys.
- Two queries that are one text are ordered alike, whatever their keys.
- `same` over two different queries rests on the proof it comes with: the key is the same
  column of both results, the proof says the two columns hold the same values, and one direction
  over the same values is one order, up to ties.

A key that no returned column holds (`SELECT a FROM t ORDER BY b`) is one value in both queries
where the two are one text but for their orderings and the key is one expression in both, unless
it calls a volatile function: two queries that sort by `random()` return one list only where they
are one query. (In the MySQL dialect no such pair gets this far: the dialect reads no function of
that kind, `RAND()` and `UUID()` among them, and refuses the pair.) Over two different queries the
frontend cannot say, and hands the question to the provers (`keys`):

- The pair is lowered with the two values of each such pair of keys as one more column of each
  query, after its own. `SELECT a FROM t ORDER BY b` against `SELECT a FROM t WHERE true ORDER
  BY t.b` is lowered as `SELECT a, b FROM t` against `SELECT a, b FROM t WHERE true`. A key one
  query returns and the other does not is read again as a column on the one side.
- A proof of that plan says the two results hold the same rows with the same values of those
  keys. Sorted by them in the same directions, the two lists differ at most in rows that tie on
  every key. So the word is a plain `proved`.
- A plan that is not proved leaves the pair undecided: nothing then compared its rows alone. A
  cvc5 `model` of such a plan refutes the plan, not the pair: the two queries may differ on it
  in a key alone, and two queries can return one list sorted by two values (by a `numeric`
  column `n` and by `n + 1`). It still contradicts a proof of the same plan.
- Only a key the query's select list can take is added: one of a plain select (no `DISTINCT`,
  no grouping, no set operation) that lowers in the scope of its `FROM`, of the same type as
  the key it is paired with. In MySQL only a key that is a column, which MySQL reads as the
  lowering does.
- A key that holds a parameter (`ORDER BY state = $1`) is not added. PostgreSQL types a
  parameter where it first meets it, and reads the select list before the `WHERE` clause and
  the `ORDER BY` after it, so the key as a select item could type a parameter differently
  than the key in its place does.
- Only keys that order something are added, where the two orderings pair off without the rest:
  `ORDER BY id, b` against `ORDER BY id, c` over a unique `id` carries `id` alone.
- Where the pair with the keys does not lower, or a check refuses it that passes the pair
  without them, the plan is the pair's own and the finding is `unordered`, reason
  `not-compared`: what it was before the keys were read.
- `sqleq-frontend --order ignore` adds no key, and `sqleq-check --order ignore` lowers with it.

What is not compared: a key no returned column holds that the select list cannot take (a grouped
select's `ORDER BY max(b)`), or whose value is of another type than the key it is paired with, or
that holds a parameter or calls a volatile function; a key the frontend does not read (`ORDER BY
a USING <`); one returned column of two types; and a string key of two different queries where a
column the pair reads declares a collation, since two columns of equal strings may then sort in
two orders. A pair in MySQL or in SQLite that the lowering refuses is read off its text alone,
where the dialect's own rules for a key's name are not followed, so two orderings there are not
compared either.

A slice does not settle the order of what it returns: `ORDER BY a OFFSET 0` and
`ORDER BY a DESC OFFSET 0` are one plan, since `OFFSET 0` drops nothing, and two lists. So the
rule covers every `ORDER BY` a query ends in, sliced or not. A statement that changes a table
returns no list, and has no finding.

`sqleq-check` puts the finding on every axis's word, and its default policy passes only a pair
shown equivalent as lists ([check.md](check.md#the-order-of-the-rows)). `sqleq-fuzz` compares the
two results as bags of rows and then, where the bags agree, as lists, by the columns each query
sorts by ([fuzz.md](fuzz.md#the-order-of-the-rows)). A list sorted by some columns holds the same
values in them at each place, however the rows that tie are ordered, so a place where the two
lists differ in those columns is a list one query returns and the other never does:
`NOT-EQUIVALENT-ORDER`. That holds whatever the finding, so it also checks a `same`: against a
proof of such a pair it is an alarm. Where the fuzzer tells no two lists apart it says
`NO-COUNTEREXAMPLE-UNORDERED` if the finding is `unordered`. A sort key that no returned column
holds is not compared by it: on a `keys` pair it reads the two lists by the returned columns
they sort by first, if any, and the rest is the proof's.

## The frontend refuses rather than guess

The provers are taken to be sound: each proves only genuinely equivalent pairs **given faithful IR**
(the original SQLSolver, which `sqleq-check` no longer asks, has known exceptions, listed in [SQLSOLVER.md](SQLSOLVER.md)). That is said of
`sqleq-solver` and of `sqleq-cvc5` under bags, the two whose proof decides a
`--portfolio` verdict; neither has its proofs checked, and
[CVC5.md](CVC5.md#what-a-proof-counts-for) says what a cvc5 proof rests on. So, short of the
two assumptions below, a false positive can only come from unfaithful lowering. The frontend
therefore **refuses** (returns an error) any construct it cannot lower faithfully — window
functions (but for the one `RANK()` shape described below), `HAVING` it can't express, correlated columns it can't resolve,
`LIKE ... ESCAPE`, set-returning functions (they expand one row into many, so modelling the call as
a scalar understates cardinality; one shape is read, described below, and `unnest` of closed arrays as an item of a select list, [below](#the-rows-of-an-array-unnest-in-a-from)), `LATERAL` (but for the one form described below), `TABLESAMPLE`/`WITH ORDINALITY` (but for `unnest` of closed arrays in a `FROM`, [below](#the-rows-of-an-array-unnest-in-a-from)), `FETCH ... WITH
TIES`, a `WITH` it cannot inline (`RECURSIVE`, or one with a data-modifying binding in a shape
other than the one read below),
etc. — rather than emitting best-effort IR. It never panics or exits on bad input: a statement whose
expressions or set operations nest more than 1,024 levels deep, which the parser builds with a loop
from a long chain such as `a + a + … + a`, is refused before any pass recurses on it.

`INTERSECT ALL` and `EXCEPT ALL` keep multiplicities, so they have IR nodes of their own,
`intersectAll` and `exceptAll`, apart from the set operations `intersect` and `except`: a prover over
sets refuses them (`sqleq-solver` answers unsupported).

`GROUPING SETS`, `ROLLUP` and `CUBE` are rewritten into constructs the IR has, under guards that keep
the rewrite exactly what SQL defines them as, and refused outside them
(`lower::expand_grouping_sets`). The query becomes the union of one plain `GROUP BY` per grouping
set; the empty set is `GROUP BY ()`, one group and so exactly one row, of an empty table too; the
columns a set leaves out are NULL of their type in its rows (a typed NULL for every type, an
INTEGER's spelled as `NULL::integer` is, so that a string literal beside it does not decide the
type of its call); and `GROUPING(..)` is the bit mask of its arguments the set leaves out. A
`DISTINCT` is over the whole result, so several branches are joined by `UNION`, and a single set
keeps it. An expression is a grouping expression when it *lowers* to the value one lowers to in
the `FROM` scope, the way `GROUP BY` and `ORDER BY` keys are matched, so `a` and `t.a` are one
column and `s = 'A'` and `s = 'a'` are two expressions; two spellings that lower alike are
accepted as one only if both are column references, and otherwise refused, since the lowering can
identify expressions Postgres keeps apart. Each expression is matched from the top down, so the
`a / 10` kept by a set is not entered to null the `a` inside it. Refused: a grouping expression
that reads no column of the query's own tables (a constant, an output alias of one), a wildcard, a
subquery in the select list or `HAVING`, `DISTINCT ON`, a grouping construct nested in another, and
a `GROUPING` inside an aggregate. A `GROUPING` over more than 31 arguments, or over one that is not a
grouping expression, is what Postgres rejects, and is refused as input it rejects. Only the
grammar's own constructs count: a quoted `"rollup"(a)` or `"grouping"(a)` is a call of a function.
The expansion writes placeholders and a marker of its own, all of them reserved names: every
identifier of the input that begins with `__sqleq_` is refused before any rewrite runs.

Two constructs that turn on an ordering are lowered rather than refused. A row slice — `LIMIT`,
`OFFSET`, `FETCH FIRST` — becomes the prover's `Sort` node, carrying the whole `ORDER BY` in clause
order (`src/lower.rs`, `apply_pagination`). `DISTINCT ON` becomes a group whose every output column
is an uninterpreted aggregate over the candidate rows and the values that order them
(`lower::distinct_on`); it keeps one row per key *chosen by* `ORDER BY`, so it drops values, not
just duplicates, and an uninterpreted aggregate admits more behaviours than the real operator, never
fewer. `DISTINCT ON` over an aggregate query or under a set operation is still refused. Both rest on
one assumption the IR cannot avoid, and it is the one way either lowering can yield a proof the
database does not license; see [below](#a-row-slice-is-taken-as-deterministic). An `ORDER BY` without
a slice is no part of the plan. The one a query ends in orders the result, which the frontend
compares apart from the plan ([above](#and-the-order-they-come-in)); a subquery's still reaches
what reads the subquery's rows, and the frontend takes it to; see
[below](#a-subquerys-order-by-is-observable).

Refusing has a price, and it is paid deliberately. The set-returning-function guard, for instance,
gives up proofs the frontend once made, on pairs whose two sides are textually identical — which is
exactly why the understated cardinality cancelled and no unsound proof resulted. Such a pair is not
lost outright: when a refused pair's two sides normalize to one query, the frontend says so
(`sqleq::reflexive`), without lowering anything — a query is equivalent to itself, however
many `now()`s it contains. `sqleq-check` records that claim as `reflexive`; the pins and
`--portfolio` (as `equivalent`) credit it, while the default `--expect equivalent` policy, which
asks whether the run's prover (`sqleq-solver`, unless the axes leave it out) proved the pair, still
counts it as refused. The claim needs every
normalization to keep the number of times a call is evaluated, and `WITH` inlining does not: it
evaluates a binding read twice twice, where Postgres evaluates it once. So the check declines a pair
in which inlining would copy a volatile call such as `random()`.

Two queries that differ only in the names they give their table aliases normalize to one query too:
`normalize::canonical_aliases` renames each query's aliases, in the order it declares them, to
`__sqleq_alias_0`, `__sqleq_alias_1`, …, and every qualifier that names one with them. The renaming
goes by name, not by scope, so it has to leave the query's meaning alone, and it is skipped for a
query that declares one alias name twice, that reads a table of an alias's name without an alias, or
whose text, once renamed, still names an alias: a whole-row reference (`row_to_json(e)`), or a
qualifier naming the alias of an `UNNEST`, a function or a parenthesized join, none of which the
renaming reaches. The frontend's rewrites write identifiers of their own, these aliases among them,
so every identifier of the input that begins with `__sqleq_` is refused before any rewrite runs
(`lower::refuse_reserved_identifiers`), and none can be taken for one of them.

One window function is lowered rather than refused: `normalize::lower_rank_windows` writes `RANK() OVER (PARTITION BY p.. ORDER BY o..)` in the select list
of a query that reads one table and nothing else as what it is: one more than the number of the table's
rows in the row's partition that sort strictly before it,

```sql
1 + (SELECT COUNT(*) FROM t AS __sqleq_window
     WHERE __sqleq_window.p IS NOT DISTINCT FROM t.p AND <__sqleq_window sorts before t by o..>)
```

with each key in its direction and its nulls where the clause puts them (Postgres's default is last
ascending and first descending). Rows that tie on every key are peers and share a rank, which the
strict comparison gives them, and a frame clause does not change a rank. The window must see exactly
the table's rows, so the rewrite applies only to a select with one table in `FROM` (no join, no
table function, no alias column list) and no `WHERE`, `GROUP BY`, `HAVING`, `DISTINCT`, `QUALIFY` or
named window, whose partition and order keys are columns of that table, and whose `RANK()` takes no
argument and no `FILTER`. A select item with a subquery in it is left alone, since the walk would
otherwise reach a `RANK()` that ranks the subquery's rows, not this table's; the subquery, taken as a
query of its own, is rewritten against its own table under the same guard. Every other window call is
refused as before. The rewrite writes the identifier `__sqleq_window`, which no input spells (see
above).

One `LATERAL` item is lowered rather than refused: a subquery that only filters one table, on the
right of an `INNER`, `LEFT` or `CROSS JOIN`. `normalize::lateral_filters_to_joins` writes it as the
join on its filter,

```sql
[LEFT] JOIN LATERAL (SELECT L FROM T a WHERE p) x ON q      -- as written
[LEFT] JOIN (SELECT L FROM T a) x ON p' AND q               -- as lowered
```

where `p'` is `p` with each column of `a` written as the column of `x` that carries it. For one row
of the left side the item returns the rows of `T` on which `p` is true and the join keeps those on
which `q` is; the join on `p' AND q` keeps the rows of `T` on which both are, which are the same
rows, and a `LEFT JOIN` pads the same left rows. The derived table stays, so `x` shows the columns
`L` lists, under the names `L` gives them, and no other: a reference to a column `L` leaves out is
the error it was, and a bare name elsewhere resolves as it did. A column `p` reads and `L` leaves
out is added to the list as `__sqleq_lateral_N`, which no input spells (see above), and only where
the query does not read `x` whole (`*`, `x.*`, a bare `x`), which would show it.

The item is left as written, and refused as every other `LATERAL` is, unless nothing in the
subquery makes its rows depend on each other and every name in `p` means in the `ON` what it meant
in the subquery:

- the subquery is one `SELECT` over one plain table (no `TABLESAMPLE`, system relation or
  remaining `WITH` binding; an `ONLY` the frontend reads is the table by then, see "`ONLY` is read
  where the pair names the table no other way"), with no `DISTINCT`, `GROUP BY`, `HAVING`, window,
  `ORDER BY`, `LIMIT`, `OFFSET`, `FETCH`, lock, `WITH` or set operation. A `LIMIT 1` item, the top
  row for each row of the left side, is no join and stays refused;
- `L` is a lone `*` or `a.*`, or columns of the table, each under its own name or an alias, no two
  under one name;
- `p` holds no subquery, and each name in it is a column of the table or is qualified by an item
  earlier in the same join chain, which is all an `ON` can name. A bare name is the table's where
  the DDL says the table has that column, which is how Postgres resolves it in the innermost
  query; any other bare name, a three-part name, the item's own alias and a name from outside the
  chain leave the item in place. Under `*` a system column (`ctid`) does too, since `*` does not
  show it;
- the item has an alias with no column list, and the join is written with `ON` or is a `CROSS
  JOIN`. A comma item, a `USING` or `NATURAL` join, a `RIGHT` or `FULL` join and an item inside a
  parenthesized join are left.

A `LATERAL` function, and MySQL's `LATERAL`, are refused as before.

The same reasoning sets the direction of schema inference. A key or a `NOT NULL` *shrinks* the space
of instances the prover quantifies over, so inventing one could turn a non-equivalence into a
`proved`. Constraints are therefore only ever read off the DDL, never guessed; a missed one costs
completeness, not soundness. A key is read only over plain columns, every one of them the table's,
with no operator class or `COLLATE`: a constraint naming a column the reader cannot find, or a
unique index on `(a, lower(b))`, gives no key, not one over the columns it found. A `CREATE UNIQUE
INDEX` gives a key unless it is partial (`WHERE`), which makes it unique only over the rows it
covers, or says `IF NOT EXISTS`, under which Postgres creates nothing if the name is taken. Where a
constraint takes an index (`ADD CONSTRAINT … USING INDEX "Ix"`), the index is found by its name as
Postgres compares names, an unquoted one folded to lower case and a quoted one as written. Two key
declarations of one `CREATE TABLE` over the same columns in the same order are one key, as they are
one constraint and one index in Postgres.
`SERIAL` and an identity column are `NOT NULL`. And a key reaches a prover
only when every one of its columns is `NOT NULL`: a prover reads a key as "two rows agreeing on these
columns are one row", and Postgres admits any number of rows whose `UNIQUE` column is NULL, so
`SELECT u` and `SELECT DISTINCT u` over a nullable unique `u` are not one query. Such a `UNIQUE`
reaches `sqleq-cvc5` alone, as what it is: no two rows agree on it where none of its columns is
NULL (`Schema::unique`, [CVC5.md](CVC5.md#the-encoding)). Nor is a key read
from a `DEFERRABLE` constraint (`INITIALLY DEFERRED`, which implies it, included): Postgres checks
it when the transaction commits, or once a transaction defers it, so a query inside the
transaction can see two rows that agree on it. The `NOT NULL` a deferrable `PRIMARY KEY` implies is
checked at once, and is kept.

**A DDL that drops, renames or moves what it declared is not read.** The catalog reads the DDL in
order (`catalog::build`), and what follows a `CREATE TABLE` can add to what it said: a key, a `NOT
NULL`, a default. A statement that takes an object back, or moves it, is another matter. Following
those is where the reader was wrong, each time in the unsound direction: a constraint name that a
cascade had dropped and a later statement reused, an index renamed along with a constraint of its
name, a schema dropped with its tables, an `ALTER TABLE IF EXISTS` applied to a table Postgres had
not found. The reader does not follow them. A pair over a DDL that has one is refused,
`unsupported`, whichever tables the pair reads (`catalog::unsupported_ddl`):

- every `DROP`, of any kind of object, with or without `IF EXISTS` or `CASCADE`: a `DROP TABLE IF
  EXISTS t` in front of `CREATE TABLE t` included;
- an `ALTER TABLE` that drops a constraint or a column, renames the table, a column or a
  constraint, or moves the table to another schema;
- an `ALTER` of any other kind of object that renames it, moves it or drops a part of it;
- an `ALTER TABLE IF EXISTS`, which Postgres runs or skips by whether the name finds a table, and
  the reader finds a table by a name whose qualifier the DDL does not declare;
- `DO` and `CALL`, which run code that may do any of these.

The refusal is of the statement, wherever it stands: a `DROP` in a transaction that is then rolled
back is refused too. A schema dump has none of these, unless it was asked to clean first (`pg_dump
--clean`).

What is still followed can take a fact back, and no object: `ALTER COLUMN … DROP NOT NULL`, `DROP
DEFAULT`, `SET DEFAULT nextval(…)`. Missing one of those is the unsound direction, so what the
reader cannot follow loses facts rather than keeping them:

- An `ALTER TABLE` operation it does not read, one that adds or retypes a column among them, leaves
  the table *unread*: a query over it is refused.
- A table another inherits from keeps no key and no `NOT NULL`: a scan of it reads the other
  table's rows, which neither binds. The inheriting table, whose columns are partly its parent's,
  is unread, and a key added to a partitioned table alone (`ALTER TABLE ONLY`), which its partitions
  need not have, is not read. `ALTER TABLE … INHERIT` is read wherever it is written: beside the
  statement's other operations, on a foreign table, and on a table that is already unread.
- In raw DDL, which is parsed a statement at a time, a statement the parser rejects is read off its
  first words (`rejected_ddl`): refused, if they are those of a statement in the list above, and
  otherwise as a loss of what it names. An `ALTER TABLE` that may change columns leaves the table
  unread, pg_dump's `ALTER COLUMN … ADD GENERATED … (SEQUENCE NAME …)` makes the column an identity
  column, and an `ALTER DOMAIN` makes the domain's default count as a sequence's.

The DDL is taken as what the database ran, every statement in it having succeeded. A statement that
ran in a transaction that was then rolled back did not happen, and is not read: `BEGIN; ALTER TABLE
t ADD PRIMARY KEY (id); ROLLBACK;` gives `t` no key. The transaction statements are followed as
Postgres runs them (`catalog::in_effect`), savepoints included, and a `ROLLBACK` outside a
transaction undoes nothing. Where one is not followed, no table of the DDL is read: a two-phase
transaction (`PREPARE TRANSACTION`), a `ROLLBACK TO` a savepoint the transaction does not have, and
a rolled-back transaction that holds a query or a data-modifying statement, which in a pair file may
be the pair itself, run against what the `ROLLBACK` then undid. `sqleq-fuzz` does not run a DDL
that holds a transaction statement: it answers `error`.

### `ctid` is the place of a row, and the key of one heap

Postgres puts six system columns on every table, and no DDL declares them. A pair that names one
gets it as a column past the declared ones, which `*` does not return
(`catalog::add_system_columns`). Five of them are nullable, no key, and of the opaque type whose
`=` is not known to be identity. That says less than Postgres holds, which costs proofs and
nothing else. `ctid` is read as what it is, as far as the DDL shows it (`catalog::Ctid`):

- **On a table the DDL creates, a `tid` that is never NULL.** A `tid` is a block of the table's
  heap and a place in the block, and its `=` compares the two numbers: two that are equal print
  alike (`'(00,01)'` and `'(0, 1)'` are both `(0,1)`), so `ctid::text` is a function of the
  value, and it is read where it was refused. No user column can take the name. A relation no
  `CREATE TABLE` declares may be a view, which has no such column of the system's and may have
  one of that name of any type, so under a catalog inferred from the queries alone `ctid` is as
  opaque as it was.
- **On a table whose scans read one heap, a key.** A row a statement can see has one place in
  its heap, and no two rows share one. So `ctid` tells the rows of such a table apart as a
  `PRIMARY KEY` does: `DELETE FROM t WHERE ctid IN (SELECT ctid FROM t WHERE p)` deletes the
  rows `DELETE FROM t WHERE p` does, and `t JOIN t AS s ON t.ctid = s.ctid` is `t`. A scan of a
  partitioned table reads each partition's heap, and a scan of a table another inherits from
  reads that table's heap too, and a place in one heap is a place in the other. With one row in
  each of two partitions, both at `(0,1)`, the `DELETE … WHERE ctid IN (…)` above deletes both
  where `p` holds of one, on PostgreSQL 17 and 18. So `ctid` is a key only where the reading of
  the DDL keeps a table its declared keys and the table is not partitioned. The flag that takes
  a `PRIMARY KEY` from a table another inherits from takes this key with it, whichever
  statement showed the inheritance, a rejected one included.

A data-modifying statement may rest on the key because every scan in it reads the rows as they
were before it. The subqueries of a `DELETE` or an `UPDATE`, a `WITH` binding and the `FROM`
list all see the row the statement is about at the place it had: an `UPDATE` joined on `ctid`
to a binding over its own table updates the rows the binding selected, each once, on both
servers. The one read that sees a row after it is written is `RETURNING`, and there an `INSERT`
or an `UPDATE` that names `ctid` is refused (#576, under "Shapes that look like something
simpler"). A `WITH` binding that is itself an `UPDATE` or a `DELETE` hands its `RETURNING` on
to the rest of the statement, and that refusal is the binding's too: the list of such a binding
is refused where it names a system column, whether or not the query around it reads the list
(`tests/pairs/refusals/writing_binding_update_returning_ctid.sql`, where the place an `UPDATE`
returns is the place of no row the query can still see). A pair with an `INSERT` in a binding
is not read at all.

The pairs are `tests/pairs/constraints/ctid_*` (the key, and the two kinds of table that have
none), `tests/pairs/dml/delete_by_ctid_*` (the `DELETE`, and the same over a partitioned table
and through another table's `ctid`, each with rows that tell the two sides apart),
`tests/pairs/casts/ctid_cast_to_text_under_a_moved_filter.sql` and
`tests/pairs/params/ctid_compared_with_a_parameter.sql`. cvc5 reads the same key and answers
neither the join of a table to itself nor the `DELETE` in a minute, over `ctid` or over a
declared key, so those two carry no cvc5 pin.

The other five are left as they were. `xmin`, `xmax`, `cmin` and `cmax` are numbers of a
transaction and of a command, of which a plan says nothing: two rows written by one statement
share all four, so none is a key (`tests/pairs/constraints/xmin_is_no_key.sql`). `tableoid`
names an object. MySQL and SQLite have no such columns, and none is added in their dialects.

### `CHECK` and `FOREIGN KEY` constraints

The plan carries both, for `sqleq-cvc5` alone (`lib::attach_constraints`): `sqleq-solver` reads
none of it. Each shrinks the instances a cvc5 proof quantifies over,
so only what Postgres holds every row to after every statement is carried, and anything else is left
out, which costs proofs and nothing more.

**Only after a DDL the reader follows whole.** Postgres has many statements that can undo a
`CHECK` or a reference: a rule or a trigger can cancel a cascade, a partition or a child can bring
rows no constraint checked, a setting can turn a foreign key's triggers off, a domain can drop a
column and its `CHECK`, a transaction can roll a constraint back. The reader models none of them.
It carries `CHECK`s and references only when every statement of the DDL is one whose whole effect on
them it follows (`catalog::modelled`), and none at all, for any table, otherwise:

| followed | anything else, for instance |
|---|---|
| `CREATE TABLE` of a permanent table that lists its columns, with its column and table constraints | `CREATE RULE`, `CREATE TRIGGER`, `CREATE FUNCTION` |
| `CREATE INDEX` | `ALTER INDEX` |
| `ALTER TABLE … ADD CONSTRAINT`, `VALIDATE CONSTRAINT` | any other `ALTER TABLE` operation, `ALTER TABLE ONLY` |
| the pair's queries and DML | `SET`, `BEGIN`, `CREATE DOMAIN`, `CREATE VIEW`, `PARTITION`, `INHERITS`, a temporary table, a statement the parser rejects |

The first three are followed only when what they run is known (#375). A `CHECK`, a `DEFAULT`, a
generated column and an index expression run when a row is written, and a call there can do what a
statement does: `CHECK (set_config('session_replication_role', 'replica', false) IS NOT NULL)` turns
off the triggers that check a reference before they fire, and the order with no customer is kept.
So such a statement is followed only when every call in it is of a short list of built-ins that
change no setting and write no row, unqualified or in `pg_catalog`: the `IMMUTABLE` ones a `CHECK`
given to a prover may call (below), and those a `DEFAULT` commonly calls, the clock functions,
`nextval`, `random`, `gen_random_uuid` and the `uuid_generate_*` family among them. Its names are
compared as Postgres folds them, so a quoted `"LOWER"` is a function of the user's, here and in a
`CHECK`. A subquery or an operator of the user's takes the statement off the list too. Off it, the
statement's keys are read and the DDL carries no `CHECK` or reference.

A statement that drops or renames is on neither side: a DDL with one is not read at all (above).
`pg_dump` writes every constraint as `ALTER TABLE ONLY … ADD CONSTRAINT`, after `SET` lines of its
own, so from a dumped schema the keys are read and no `CHECK` or reference is carried.

**Beside a schema file, a pair file holds the pair** (#373). With `--ddl` the schema is the schema
file's, and the pair file's last two statements are the pair. A statement before them is one a
database ran between the two files, and the reader does not read it, so the pair is `unsupported`:
an `ALTER TABLE p DROP CONSTRAINT p_pkey` there used to be dropped without a word and leave `p` its
key. A `CREATE TABLE` of a permanent table that lists its columns, at a name the schema file
declares, is passed over: the schema file's declaration stands for it. A query or a DML statement
before the two is a third statement of the pair, which is refused as before.

**A schema file holds DDL, read as written** (#376). The pair's queries and DML are followed
because a pair file's two statements are the pair. In a schema file given with `--ddl`, or a
corpus row's DDL, a query or a DML statement is one a database ran before the pair's, which may
write a row past a constraint (`SELECT set_config('session_replication_role', 'replica', false)`,
then an `INSERT`) or call a function that changes what the DDL declared. Such a DDL is
`unsupported`, `SELECT … INTO` included. The two lines `pg_dump` writes are read: a lone `SELECT
pg_catalog.set_config('search_path', …)` and a lone `SELECT pg_catalog.setval(…)`. A backslash
in a schema file is a backslash: `\n`, `\t` and `\"` are undone only in a field wrapped in double
quotes, which is how an escaped corpus field arrives, so a `CHECK (s <> 'a\tb')` is about the four
characters Postgres reads.

```sql
CREATE TABLE customers (id INTEGER PRIMARY KEY);
CREATE TABLE orders (id INTEGER PRIMARY KEY, cid INTEGER NOT NULL REFERENCES customers (id));
-- the reference is carried. With this, nothing is: the rule cancels the cascade, and raises nothing
CREATE RULE keep AS ON DELETE TO orders WHERE old.id > 0 DO INSTEAD NOTHING;
```

The VeriEQL benchmarks' DDL is `CREATE TABLE` only, so the list costs nothing there. Within it:

- A `CHECK (c)` is the condition of `SELECT 1 FROM t WHERE NOT (c)`, lowered through the whole
  pipeline against the pair's catalog, and no row meets it. Postgres refuses a row on which `c` is
  false and takes one on which it is NULL, which are exactly the rows that query returns and those
  it does not: a `CHECK (a > 0)` over a nullable `a` admits a NULL. Only a table the pair scans
  carries its `CHECK`s, and none does under `--catalog inferred`, whose schemas hold only the
  columns the queries read, so the declared table's column positions are not the plan's. Left out:
  a `CHECK` added `NOT VALID`, which the rows before it may break; one that does not lower; and one
  that reads a subquery, a function outside a short list Postgres marks `IMMUTABLE`, a cast to
  anything but a number, a boolean or a date, time or timestamp without a zone, `||`, or a
  column of a type whose conversions read a setting, `timestamptz` and `timetz` (`TimeZone`) or
  `money` (`lc_monetary`). Postgres checks a row when it is written, under that session's clock and
  settings: `CHECK (d >= CURRENT_DATE)` held of a row then, not at the query, and
  `CHECK (tz > TIME '10:00')` over a `timetz` is stored as `tz > ('10:00'::time)::timetz`, a cast
  that reads the `TimeZone` of the row's session. A literal is read once, when the constraint is
  made: `CHECK (d > 'today')` is stored as the day it was made, and `CHECK (d > '01/02/2020')` as
  January or February by that session's `DateStyle`. So a `CHECK` is left out when any text it
  reads as a date, a time or a timestamp is not a literal of the plain ISO form, `2020-01-02` or
  `2020-01-02 10:30:00`, with no zone and no special word (`'today'`, `'now'`, `'tomorrow'`), typed
  (`DATE 'today'`) or not.
- A `FOREIGN KEY` is read as `MATCH SIMPLE`, the default: a row whose referencing columns are all
  non-NULL has a parent row holding those values. `MATCH FULL` holds a row to more, so this holds of
  it too. Its referenced columns, and the key on them that Postgres requires, are read at the
  statement that makes it, as Postgres reads them; with no column list, they are the parent's
  primary key then. Left out: a `DEFERRABLE` one,
  checked at commit, so a query inside the transaction can read a row with no parent; one added
  `NOT VALID`; one whose parent the reader does not read; and one between columns not of one
  declared type whose `=` is identity under the default collation (integers, booleans, dates,
  times, timestamps and text: a `timestamp` against a `timestamptz` matches under the writer's
  `TimeZone`).

  The DDL is taken as all that ran: a session, or a trigger function, that runs
  `SET session_replication_role = replica` or `ALTER TABLE ... DISABLE TRIGGER ALL` outside it (as
  `pg_restore --disable-triggers` does) can write rows no foreign key checked, and the reader reads
  neither sessions nor function bodies.
- Neither is read on a table another inherits from, whose scans read its children's rows.

### Dates and timestamps are not one integer

A DATE counts days, a TIMESTAMP counts microseconds, and an INTERVAL may count months. The frontend
used to lower all of them as `INTEGER`, and the provers then accepted pairs that are not equivalent:
`ts < d + 1` against `ts <= d` (over integers `x < y + 1` is `x <= y`, but `d + 1` is the next
*day*), and `CAST(ts AS DATE) = d` against `ts = d` (the cast truncates, and it was dropped as an
identity). One row with a mid-day `ts` separates each pair. Nothing in the pipeline disagreed about
these; they were found by probing the lowering directly, and the disprover confirms each witness.

The rule now is that a comparison of two values of one temporal type stays native, and every
*operation* on a temporal value is an uninterpreted function. Comparisons are exact: the values of
one type, `-infinity` and `infinity` included, form a bounded total order, so they embed
order-preservingly into the integers a prover reads them as. For `interval` it is an order of
classes, not of values: Postgres compares two intervals after counting a month as 30 days and a day
as 24 hours, so `'1 mon' = '30 days'`, and the two still add differently to a date
([below](#values-that--calls-equal-and-that-are-still-two-values)).

Arithmetic is not exact there, because of the infinities. Postgres leaves `infinity` unchanged under
`date + integer`, so `'infinity'::date + 1 = 'infinity'`, and it raises an error for `infinity -
date`. Read as integer addition, `d + 1 > d` would hold for every date, and `d >= $1 AND d < $1 + 1`
would mean `d = $1`; at `d = $1 = 'infinity'` neither does. So `date ± integer`, `date - date` and
all interval arithmetic (an interval may count months, and months have no fixed length) are
functions named after their operand types (`q_arith_add_date_integer`). So is every crossing between
two types — the promotion in `d < ts`, an explicit cast, a literal cast such as `'2024-01-01'::date`
(`q_conv_date_timestamp`) — and never a `CAST`, because a prover may erase a cast it considers
trivial (the original SQLSolver erases every one). A function nobody interprets can only cost a proof; a
prover that knows its Postgres meaning, infinities included, can interpret the name.

For the same reason a truncation is compared as it stands. `ts::date = $1` and the range written out
by hand, `ts >= $1::date AND ts < $1::date + 1`, look like the same predicate and are not: at
`ts = $1 = 'infinity'` the truncation holds and `ts < 'infinity'` does not. A restatement of one as
the other would have made the pair lower to one term and every prover call it equivalent.

An `UPDATE` of a temporal column converts the assigned value to the column's type, as Postgres's
assignment cast does, so `SET d = ts` and `SET d = ts::date` store the same thing. That is done
where the value's type is evident from its shape (a column, a literal, a parameter, a cast);
elsewhere the value keeps its own type, which costs exactness and not soundness. Where a relation
would put two temporal types in one column with no comparison to hang a conversion on — a set
operation, a `VALUES` list, `ts IN (SELECT d …)` — the pair is refused.

A call that returns one of its arguments (`COALESCE`, `NULLIF`, `GREATEST`, `LEAST`) has one type
in Postgres too, resolved across its arguments. Where each of them is a `date`, a `timestamp` or a
`timestamptz`, the call has that type, the last of the three among them, and each argument is
converted to it as a comparison's operand is: `COALESCE(ts, tz)` is a `timestamptz` and reads `ts`
through `q_conv_timestamp_timestamptz`. Left as written, the `timestamp` and the `timestamptz`, one
type to the provers, were one value, and Postgres reads the `timestamp` in the session's zone, where
two local times can be one instant (#378). `NULLIF` compares at that type and returns its first
argument as it was given, so it is lowered only where the type is the first argument's:
`NULLIF(tz, ts)` converts `ts`, and `NULLIF(ts, tz)` is refused. A temporal argument beside one of
any other type (a `time`, an `interval`, a call nobody declared) leaves the call opaque with its
arguments as written; the cvc5 axis, which would read the two in one unit, answers `unsupported`
where such a call meets another type (`docs/CVC5.md`).

More generally, a column of a set operation or a `VALUES` list has one type in Postgres, resolved
across its branches or rows, and the provers read the column with the first branch's type. So the
lowering gives each such column one type, or refuses. An integer beside a numeric is converted to
numeric, which is exact; a `NULL` is the null of the column's type, and an untyped parameter a value
of it; and a string literal beside an
integer or a boolean is read as one, as Postgres reads an untyped literal. Any other pair of types
is refused: Postgres rejects most of them (text beside an integer, a boolean beside an integer), and
a value of a type the frontend does not know beside any other would need a conversion keyed on that
value. Branches or rows of different widths are refused as Postgres refuses them.

### Types the provers would read with the wrong arithmetic or the wrong equality

A Postgres type is mapped onto an IR type only where the IR type's operations are the Postgres
type's. Both provers read REAL as exact rational arithmetic and any type's `=` as equality, so:

- **`numeric` is REAL, but its division is not exact, and REAL has no scale.** Addition,
  subtraction and multiplication of finite numerics are exact; division rounds to a finite scale
  (`1 / 3.0 * 3.0` is `0.99…990`), so `/` over a REAL is the uninterpreted `q_arith_div_real_real`.
  A `numeric(p, s)` column stores only numbers of its scale and precision, which widens what a
  proof is about and nothing more. A counterexample is another matter: the plan says what each
  column's declared type holds (`limits`), and `sqleq-cvc5` claims no model with a value outside
  it ([CVC5.md](CVC5.md#what-a-columns-declared-type-holds), #470). It proves nothing from a
  PostgreSQL precision's upper bound, which the column's `NaN` (next) is above.
- **`numeric` has `NaN`, `Infinity` and `-Infinity`, which REAL has not.** They are values of the
  type (`NaN` in any `numeric` column, the infinities in an unconstrained one), `NaN = NaN` holds
  and `NaN` sorts above every other value, so `=` and the order still behave as an order does. The
  identities of the real numbers that fail on them are the ones a prover must not use: `x * 0 = 0`
  (`NaN * 0` and `Infinity * 0` are `NaN`), `x - x = 0`, and `x + 1 > x`. `sqleq-solver` reads a
  product with a `numeric` in it as an uninterpreted function of which it knows only that it
  commutes, so nothing folds it to zero; it leaves sums uncancelled, and it does not interpret the
  order of REAL values. `sqleq-cvc5` reads each such operator as a function too
  ([CVC5.md](CVC5.md)). The plan itself keeps the operator, so the rule is its reader's to keep:
  the QED prover, whose plan format this is and which `sqleq-check` no longer asks, reads a
  native REAL operator as the real numbers', and from such a plan it proved
  `WHERE amt + 1 > amt` equal to `WHERE amt IS NOT NULL` (#234).
  A numeric's text shows its scale, `1.0` and `1.00` being one number and two strings, and so does
  the scale a division rounds to; what that costs is
  [below](#values-that--calls-equal-and-that-are-still-two-values).
- **Floats are opaque.** `real`, `double precision` and `float` round, and float addition is not
  associative: `(0.1 + 0.2) + 0.3` is `0.6000000000000001` and `0.1 + (0.2 + 0.3)` is `0.6`. A
  float is VARBINARY, and arithmetic over any opaque operand, a float or a range or a point, is an
  uninterpreted `q_arith_<op>_<left>_<right>`. Proofs that need float arithmetic, or a float's
  order against a constant, are given up with it. For the same reason an aggregate that adds in
  floating point is refused: `sum`, `avg` and the `stddev` and `var` family over a float add the
  rows in the order they arrive, and `corr`, `covar_*` and the `regr_*` but `regr_count` are
  declared over `double precision` only, so they do whatever they are given.
- **`citext` and `char(n)` are refused.** Their `=` ignores case or trailing spaces. No IR type has
  that equality: as VARCHAR, `'A'` and `'a'` would be different values, and as an opaque type
  their `=` would be the prover's equality, which substitutes equals for equals, so from
  `t.c = u.c` it would conclude `t.c::text = u.c::text`, which citext does not satisfy. A query
  that reads a value of either type is refused, unless the two queries lower to one plan, which
  computes the same thing however `=` is read, and no subquery's `ORDER BY` was dropped to get there
  ([below](#a-subquerys-order-by-is-observable)); a column of one that no query reads costs nothing.
  `SELECT *`, `DELETE` and `UPDATE` read every column of the table they touch.
- **`box`, `circle`, `lseg` and `line` are refused the same way.** Their `=` compares areas,
  endpoints or coefficients within a tolerance of `1e-6`, so it is not transitive: boxes of area 1,
  1.0000009 and 1.0000018 make `a = b` and `b = c` true and `a = c` false. Both provers read `=` as
  an equivalence on every type, and would prove `a = b AND b = c` the same filter as `a = b AND
  b = c AND a = c`, with no cast in sight. So is the result of a core function that returns one of
  them (`box(point, point)`, `circle(point, double precision)`, `lseg`, `line`, `bound_box` and the
  rest of `pg_proc`'s list), whether or not the input declares it. A function a user defines that
  returns one is a name like any other.
- **A row is not a scalar.** `r IS NULL` holds of a row where every field is NULL and `r IS NOT
  NULL` where none is, so over `(1, NULL)` both are false, and neither is the negation of the
  other. `count(r)` counts a row whose fields are all NULL, `COALESCE(r, s)` returns it, and
  `r IS NOT DISTINCT FROM NULL` is false of it. A prover reads each of those as a scalar's. So a
  row is read where its meaning is its fields' and refused everywhere else:
  - `ROW(a, b)` is the row `(a, b)` is, and both are read in a comparison and in `IN` against
    another row, field by field, which is what Postgres computes, a NULL field included. `=` is
    every pair of fields equal, and `<>` its negation. `<`, `<=`, `>` and `>=` read the fields
    from the left and are decided by the first pair that is not two equal values, NULL where one
    of that pair is and that pair's own comparison otherwise, so `(a, b) <= (x, y)` is
    `a < x OR (a = x AND b <= y)`, and `(1, NULL) < (2, 0)` is true: the NULL is never read.
    `IS DISTINCT FROM` is some field distinct from its partner and `IS NOT DISTINCT FROM` none,
    and neither is ever NULL. A parameter that is a field takes its partner's type, as it does
    in the comparison written out. Any other use is refused: a null test, `count`, `COALESCE`, an
    output column, a comparison with anything but a row the query writes out. So is
    `ROW(a)`, `ROW()` and `ROW(t.*)`, which the tree has no row for. One use is kept as it was: a
    `ROW(..)` that is the operand of a cast, `md5(ROW(a, b)::text)`. Nothing reads that row as a
    row, and what it gives the cast is a function of its fields, so it is lowered as one;
  - a column of a row type is a row: a composite type the DDL creates (`CREATE TYPE pt AS (..)`),
    a table's or a view's own row type, a domain over one, an array of one. A query that reads
    such a column is refused, and where the two queries lower to one plan too: what is misread is
    the null test, which the lowering itself reads as a scalar's. A column no query reads costs
    nothing;
  - a cast to such a type is refused, and so is a call of a core function that returns a row
    (`json_to_record`, `jsonb_populate_record`, `pg_input_error_info` and the rest of `pg_proc`'s
    list).

  Which types are row types is what the pair's DDL says, and the system catalogs, every relation
  of which has one (`pg_class`, `information_schema.tables`). A name Postgres predefines a type
  under (`point`, `box`, `text`) is that type where it is written bare or through `pg_catalog`,
  which is where Postgres looks a bare name up first, and the DDL's row type where it is written
  through another schema: beside `CREATE TABLE public.point (..)` a column `p point` is the
  geometric type and a column `p public.point` a row (#549). A domain is over a row type where
  any creation of its name is, in any schema, whether or not the frontend follows that domain to
  its base, and a `CREATE DOMAIN` the parser rejects is where its text names one. A type no DDL
  declares is a name like any other, read as a scalar, and so is every type where the catalog is
  inferred from the queries alone (`--infer`), which reads no DDL. A function a user defines that
  returns a row is a name like any other too.
- **`avg` and `sum` over an integer are `numeric`s.** Postgres's `avg` over `smallint`, `integer` or `bigint`
  returns `numeric`, so its result is REAL, not the integer its operand is: the mean of `{0, 1}` is
  `0.5`, and an integer mean would make `avg(a) = 0` the same filter as `avg(a) < 1 AND avg(a) > -1`.
  It has `numeric`'s `=` with the type: the mean of `{19999}` and the mean of `{39998, 0}` are both
  19999, printed `19999.0000000000000000` and `19999.000000000000`. So what reads it is sorted as
  [below](#values-that--calls-equal-and-that-are-still-two-values), and a pair whose two queries
  differ and that casts the mean to text or divides it is refused, as one over a `numeric` column
  is. `sum` over `smallint` or `integer` returns `bigint`, but over `bigint` it returns `numeric`,
  so `sum(g) / 2` over a `bigint` is a `numeric` division (`0.5` for `{1}`). The IR has one INTEGER
  for every integer width and cannot tell which, and `count`, a `bigint`, makes a sum over it the
  same. So an integer `sum` is REAL too: integer-valued, but a `numeric`. A `bigint` and an
  integer-valued `numeric` differ only where a division reads them, which is refused as above when
  the two queries differ; a comparison or `+` lowers. The cost is a `sum` over an `integer` divided,
  which Postgres computes as an integer division. `count`, `min` and `max` are integers, so they keep
  their operand's type.
- **Integer types are matched by name.** `int4range` and `point` contain `INT` and are opaque.
  So is `oid`, which is a number but not an integer: it is unsigned, and Postgres reads an integer
  beside one as an `oid`, so a negative integer wraps (`(-1)::oid` is `4294967295`, and `o > -1`
  holds for no `o`). An `oid` is opaque with an identity `=`; a cast to or from it is the named
  conversion `q_cast_oid`, never the identity, and its order is uninterpreted.
  A column's type is read one way, whether a pair file or raw DDL declares it, and a cast's target
  from the same table of names, so `uuid` and `money` are opaque in both.
- **An opaque column says whether its `=` is identity.** VARBINARY stands for `bytea` and `uuid`,
  where two values `=` calls equal are the same value, and for `double precision`, `jsonb` and
  `numeric[]`, where they need not be (`0 = -0`, `2.0 = 2.00`). The schema lists the columns of the
  first kind in `opaque_identity`, from an allowlist checked on Postgres 17 (`src/types.rs`,
  `opaque_identity`); a type not on it, an enum or an extension's type included, is of the second
  kind. A parameter is listed too, in the input's `identity_params`, when every column the pair
  compares it with (`=`, `<>`, `IS [NOT] DISTINCT FROM`) is a listed column of one declared type.
  Postgres types an untyped parameter at the column it is compared with, and one compared with a
  column of a type that has no `=` against it is an error, so such a parameter holds a value of
  that type (`src/param_types.rs`, `identity_params`). `sqleq-solver` reads `=` on a listed column
  or parameter as identity and on any other opaque value through a key, and deduplicates (`DISTINCT`, `GROUP BY`, `UNION`, `INTERSECT`, `EXCEPT`) and
  takes a `MAX` or `MIN` only over columns whose `=` is identity, refusing the rest. A reader of
  the plan that has no such list, as the QED prover has none, reads `=` and deduplication as
  identity on every type, so the frontend reads the same list for it ([below](#values-that--calls-equal-and-that-are-still-two-values)).
- **A domain is its base type.** Postgres resolves an operator, a cast and `=` over a domain value
  as over the type the domain is over, so both readers of a `CREATE TABLE` type a column of a
  domain the DDL creates (`CREATE DOMAIN d AS numeric`) as that type, through a domain over a
  domain too. What a domain adds, a `CHECK` or a `NOT NULL`, only narrows the values the column
  holds, and reading the base type quantifies over more of them. A domain with a `COLLATE`, a name
  created twice and one Postgres predefines a type under are not read, and their columns are of a
  type the frontend does not know. Neither is a name that something else of the DDL makes a type
  under, in any schema: the reader goes by the last part of a name, and beside `CREATE DOMAIN
  s1.d AS integer` a column of the range `s2.d` is no integer (#550). A domain's `DEFAULT` is
  not read.
- **An untyped literal takes the type of what it meets.** Postgres reads `'01'` in `a = '01'`
  over an INTEGER `a` as the integer 1, and `'yes'` against a BOOLEAN as `true`. The frontend does
  the same, in comparisons, in `CASE` branches and in arithmetic, rather than comparing `a::text`
  with `'01'` as strings. Text it cannot read the way Postgres does stays an uninterpreted cast of
  the literal.
- **A value coerced into an opaque type is read at that type.** Every opaque type is one sort to
  the provers, so a coercion named after VARBINARY would be one function for all of them.
  - **The hazard.** `u = 'x' AND n = 'x'` over a `uuid` `u` and a `name` `n` would make `u` and `n`
    one value, though `'x'::uuid` and `'x'::name` print differently and have no `=` between them.
  - **Into an opaque column.** A literal or other value coerced into one becomes a cast named after
    the column's declared type. That holds in a comparison, an `IN`, a `CASE` branch, arithmetic, an
    array, and an argument of `coalesce`, `nullif`, `greatest` or `least`.
  - **Into any other opaque value.** It becomes a cast named after that value, with each column in it
    replaced by its type, which together decide the value's type.
  - **What it costs.** Two columns of one declared type share the cast, so a proof resting on
    `a = 'x' AND b = 'x'` over two `uuid` columns stays. A type spelled two ways (`float8` and
    `double precision`) costs such a proof and never makes one.

### Strings are ordered by a collation no input states

Postgres orders two strings by the collation of their comparison: the one an operand names with
`COLLATE`, else the one a column declares, else the database's default. Collations disagree: under
`en_US.utf8`, `'a' < 'b' < 'B'`; under `C`, `'B' < 'a'`. No input states the database's default,
so the provers are not told one, and assume none. Their own string order is by code point, which is
the order of `C` and `POSIX` and of no other collation Postgres guarantees.

- **An order comparison of two strings is native only under `C` or `POSIX`**, named by a column's
  `COLLATE` or by an operand's (`s < 'a' COLLATE "C"`). Under the database's default collation
  `a < b` is the uninterpreted predicate `q_str_lt(a, b)` and `a <= b` is `q_str_le(a, b)`, with
  `a > b` read as `b < a`; under another named collation, the same with the collation's name as a
  third operand, since two collations order one pair of strings differently. `BETWEEN` is its two
  comparisons. The same comparison on both sides still meets; what is lost is ordering two
  constants or chaining two comparisons, which is what proving `s > 'a' AND s < 'B'` equal to
  `FALSE` takes. As in Postgres, a column's collation outranks the default of a constant or of a
  column that declares none, so `c < 'x'` over a `COLLATE "C"` column is native. Two columns of two
  collations in one comparison, an error in Postgres, are refused, and so is a `COLLATE` naming any
  other collation, or one that is not an operand of a comparison, where it changes what `upper` or
  `ILIKE` above it compute.
- **`=` is identity only under a deterministic collation.** Every predefined collation is
  deterministic, and so is every database's default; one made with `CREATE COLLATION … (deterministic
  = false)` is not, and under it `'a' = 'A'` can hold. A column under such a collation is refused
  wherever a query reads it, as `citext` is, and so is a column under a collation the DDL does not
  create and that is not named the way Postgres names its predefined ones: `default`, `C`, `POSIX`,
  `ucs_basic`, `unicode`, `pg_c_utf8`, a libc locale such as `en_US.utf8`, or an ICU one such as
  `en-US-x-icu`. That reading is taken from the name, not checked against a database: a user can
  create a non-deterministic collation named `en_US.utf8` in a schema of their own, and Postgres
  reaches it where it predefines none of that name. A DDL that creates a collation under a
  predefined name, or creates one name twice, makes that name refused. A column of a type the IR
  keeps opaque, an array of text say, under a collation other than the default is refused as well:
  its order would need a predicate of its own.
- **Other operations read a collation too.** `min`, `max`, `greatest`, `least` and a row slice under
  `ORDER BY` read its order; `upper`, `lower`, `ILIKE` and the regular expressions its character
  classes. They are lowered with no collation in their names, which is sound while every string in
  the pair has one collation, as it does when no column the pair reads declares one. Where one does,
  an operation over strings is refused unless it is one of the comparisons above or never reads a
  collation (`=`, `||`, `LIKE`, a cast, `COALESCE`, `NULLIF`, `COUNT`, the null tests, the JSON
  lookups); so is a row slice ordered by a string, and an `ORDER BY … LIMIT` the two sides share is
  not stripped: over `SELECT c AS x` and `SELECT d AS x`, with `c = d` on every row, `ORDER BY x
  LIMIT 1` takes two different rows when `c` is `COLLATE "C"` and `d` is not. A comparison whose
  operand is neither a column nor a constant (`(c || 'x') < 'y'`) takes its collation from the
  columns it reads, which the frontend does not trace, so in such a pair it is refused too.
- **What `sqleq-solver` assumes about a native string order** is only that it is a total order
  whose `=` is identity. That holds under `C`, `POSIX` and every other deterministic collation. It
  does not order the constants, although under `C` it could. It does not take `min` and `max` over
  strings to share that order: they read the database's default collation, which an operand's
  `COLLATE "C"` does not change. A pair that compares an extremum with an anti-join ordered under
  `C` is therefore not proved (`tests/pairs/comparisons/max_default_vs_c_collation.sql`, which
  `sqleq-solver` proved before; `sqleq-fuzz` cannot refute it, since its cluster runs `C`).

`sqleq-fuzz` compares strings by code point — its cluster has the `C` collation, and DuckDB
compares so too — so it cannot refute a pair whose two sides differ only under another collation;
the `witness:` of such a pinned pair names the collation it needs.

### Values that `=` calls equal and that are still two values

For `numeric`, the floats, `interval` and `jsonb`, `=` is coarser than identity: `2.0 = 2.00`,
`-0 = 0`, `'1 day' = '24 hours'` (and `'1 mon' = '30 days'`), `'{"a": 1.0}' = '{"a": 1.00}'`, and an
array of one of them compares its elements the same way. So it may be for any type the frontend
does not know: `numrange` compares its bounds as numerics, so `'[1.0,2.0)' = '[1.00,2.00)'`, and
the result of a function nobody declared is VARBINARY, though `round(i, 1)` is a `numeric` and
`sqrt(i)` a float. Identity is therefore what has to be established: a value is read as one whose
`=` is identity only if it is an integer, a string, a boolean, a date, a time or a timestamp, a
value of an opaque type on the `opaque_identity` list (`bytea`, `uuid`, an array of the others), a
value of a core type with no `=` at all (`json`, `xml`, `point`, `polygon`, whose values no query
can put in one class), or the result of `coalesce`, `nullif`, `greatest`, `least`, `->` or `#>` over
such values, of `->>` or `#>>`, which are text. The IR's values of every other type stand for
classes of Postgres values under `=`, which is faithful for an operation that gives equal results on
equal arguments and not for one that does not. From `t.x = u.x`, or from a `GROUP BY`, a `DISTINCT`
or a `UNION`, which put equal values in one class, a prover concludes `f(t.x) = f(u.x)` for every
`f`. Postgres does not honour that where `f` is a cast to text, `||`, `concat`, `format`, `scale`,
`->>`, a `numeric` division (the scale of a quotient follows its operands', so `1.0 / 3` and
`1.000000000000000000000 / 3` differ), `avg` or the `stddev` and `var` family over `numeric` (which
divide), or `date + interval` (`'2024-01-31'` plus `'1 mon'` is February 29th, plus `'30 days'`
March 1st).

So the frontend sorts every read of such a value in the lowered plans (`src/equality.rs`):

- By an operation known to give equal results on equal arguments: a comparison, a null test, `IN`,
  `count`, `min`, `max`, `sum` (exact over `numeric` and intervals), `+`, `-`, `*` and `%` over
  `numeric`, float arithmetic, a cast to a number or a boolean, `coalesce`, `nullif`, `greatest`,
  `least`, `abs`, `ceil`, `floor`, `round`, `trunc`, `sign`, `->`, `#>`, `@>`, `&&` or a subscript.
  Nothing to do. A result of the same kind, such as `coalesce(x, 0)`, carries a type that says so,
  across a query block too, so a read of it further up is sorted the same way. Over a value of a
  type the frontend does not know, only the operations that compare, count, return or convert it
  are: a comparison, a null test, `IN`, `count`, `min`, `max`, `coalesce`, `nullif`, `greatest`,
  `least`, a `CASE`, a subscript, an array built of it, and a cast to a number or a boolean, which
  every type Postgres casts to one converts by value. `+`, `round` or `@>` over a `numeric` reads
  its value by what it is over a `numeric`, which says nothing of another type.
- By any other operation. If the value is fixed by its spelling, computed by one expression from
  literals, parameters, clocks and values of types whose `=` is identity (`INTERVAL '1 day'` in
  `ts + INTERVAL '1 day'`, or `n::numeric` over an integer `n` in `n / 2.0`), the operation reads it
  through `q_exact_<type>(<the expression's spelling>, <those values>)`. Postgres evaluates one
  expression on equal inputs to one value, printed one way, and a prover can equate two such terms
  only where the spellings and the inputs are equal, so a filter `x = INTERVAL '1 mon' AND
  x = INTERVAL '30 days'` does not make `d + INTERVAL '1 mon'` and `d + INTERVAL '30 days'` one
  term. Otherwise the pair is refused.

A pair whose two queries lower to one plan is lowered regardless, as for `citext`, unless the lowering
dropped a subquery's `ORDER BY` on either side. A `DISTINCT`, a `GROUP BY`, a set operation, `min` or
`max` keeps one member of a class, and which one can be decided by that order:
`SELECT CAST(x.n AS TEXT) FROM (SELECT DISTINCT n FROM (SELECT n FROM u ORDER BY k) s) x` returns
`'2.0'` over `u = {(1, 2.0), (2, 2.00)}`, and with `ORDER BY k DESC` `'2.00'`, though both lower to
one plan ([below](#a-subquerys-order-by-is-observable)). Two queries that are one tree when they are
lowered are still one plan, since they drop the same orderings. A set operation or
a `VALUES` list whose column takes an integer's type from its first branch or row and holds a
`numeric` from a later one is refused, since a read of the column would take the value for one whose
`=` is identity; so is one that holds a value of a type the frontend does not know under such a
column, unless the column is a date, a time, a timestamp or a boolean, which Postgres keeps whatever
the other branches hold (or fails the query).

All the frontend assumes of a type it does not know is that its `=` is an equivalence relation, that
its order, where it has one, agrees with it, as a btree operator class makes them, and that a cast
from it to a number or a boolean converts by value, as every such cast in Postgres's core does. Postgres's
own types without one are either refused (the geometric types above) or have an `=` that is one
(`path`'s counts points). A type a user or an extension defines is taken to be such a type too.

An `UPDATE` or an `INSERT` that stores such a value in a column of another type applies Postgres's
assignment cast, which the plan does not spell out, so each stored value is read as that cast
(`dml::refuse_observed_stores`). A column of a number type, a boolean or another of these four types
converts it by value — a `numeric(10,2)` column rounds `2.0` and `2.00` alike — and a `text`,
`varchar`, `char(n)` or `json` column, or one of any other type, is not known to. There the value is
stored through `q_exact_<type>` where its spelling fixes it, so `SET s = 2.0` and `SET s = 2.00` store
two terms, and the pair is refused otherwise, as `SET s = n WHERE n = m` against `SET s = m WHERE
n = m` is. An interval column with a modifier counts as one that is not known to: `interval day`
keeps only the days of a value, so `'1 day'` is stored as it is and `'24 hours'` as `0`, and
`interval(0)` rounds the seconds away from zero. Unlike the reads above, this refusal holds wherever
the two sides lower to one plan. One plan stores values of one class, not always the same member of
it: a `DISTINCT` keeps whichever of two equal values reaches it first, and a subquery's `ORDER BY` the
lowering drops can decide which. The reads decline the exception only where one was dropped; the
stores decline it everywhere, which refuses more.

A stored value is compared by `=`, and that is the claim only while nothing reads it again by more.
Two things do: a `RETURNING` expression, which is dropped where the two sides share the list, and a
generated column, which Postgres computes anew from the row. `UPDATE t SET n = 2.0 RETURNING
n::text` returns `'2.0'` and the same with `2.00` returns `'2.00'`; with `s text GENERATED ALWAYS AS
(n::text) STORED` the two leave two tables without a `RETURNING`. So a column that a `RETURNING`
expression names, or that a generated column's expression names, is held to the rule above: the
value stored in it is read through `q_exact_<type>` where its spelling fixes it, and the pair is
refused where the value is read from a row. Which columns are read is taken from the syntax, towards
reading: an item that is a column or a `*` hands values back and reads nothing; any other item reads
the columns it names, and every column where it names the target itself (its whole row), holds a
subquery, or names what the DDL does not declare. A table another inherits from, and a partitioned
table with a generated column, are taken to have a generated column over every column: the child
may add one, and a partition may compute it by an expression of its own. A `numeric(p, s)` column is
exempt, since it holds one spelling of each value. The cost: two statements that store `2.0` and
`2.00` and return `n + 1`, which are equivalent, are compared by the spellings and not proved.

Two more readers are outside the statement and the row. **A foreign key that acts on update**
(#536): PostgreSQL takes a referenced key to have changed when its bytes have, so an `UPDATE` that
stores `3.00` over `3.0` runs the action and one that stores `3.0` does not. `ON UPDATE SET NULL` and
`SET DEFAULT` then leave the rows that referred to the key with another one: with `c (n numeric
REFERENCES p (n) ON UPDATE SET NULL)` over `p = {(3.0)}`, `c = {(3.0)}`, `UPDATE p SET n = 3.0` leaves
`c` as it was and `UPDATE p SET n = 3.00` leaves it a NULL. `ON UPDATE CASCADE` writes the new key
into those rows as it is spelled, where a generated column or a trigger may read it. That table is
not compared, so a column that such a key references is held to the same rule in an `UPDATE`,
whatever the other table holds. `NO ACTION` and `RESTRICT` write nothing, and an `INSERT` changes no
key. The keys are read off the whole DDL, by the referenced table's last name and whatever became of
the key later; one that names the table alone references its primary key, and every column where
the reader has none. A key that references a partition, or a table that inherits, is followed from
the partitioned table or the parent as well, by the columns' names, since an `UPDATE` of either
writes the other's rows. A statement that says such an action where the reader does not look, or
that the parser rejected, counts for every column of every table.

**A partition key that is an expression** (#539): `PARTITION BY LIST ((n::text))` puts `2.0` and
`2.00` in two partitions, and the rows are compared as the partitioned table's. A key of plain columns
goes by their values. Where any partition key in the DDL is more than plain columns, or is in a
statement the parser rejected, every column of a partitioned table is held to the rule, in an
`UPDATE` and in an `INSERT`: the key may be a partition's own, which is not followed from the
partitioned table.

**An `ON CONFLICT` clause** makes an `INSERT` read the rows it is given. Without one a row that
collides is an error, and a database on which a statement errors is outside the claim. With one,
what collides is part of what the statement does, and it is not always a matter of `=`: a unique
index over `(n::text)` takes `2.0` and `2.00` for two keys, so `VALUES (1, 2.0), (2, 2.0) ON
CONFLICT DO NOTHING` stores one row and the same with `(2, 2.00)` stores two, and an index over
`(k) WHERE n::text = '2.0'` holds one of two such rows only. `DO UPDATE` reads the row as
`excluded` by whatever its `SET` and `WHERE` say (`SET s = excluded.n::text`), and where it writes
over a key that a foreign key follows, the action runs or does not by the new key's spelling, as
above. So under a clause every column the `INSERT` writes is held to the rule, whatever the clause
says and whichever indexes the DDL declares (`dml::Store::arbitrated`): the two statements then
offer one clause the same values spelled the same way. The cost: `VALUES (1, 2.0) ON CONFLICT DO
NOTHING` against the same with `2.00`, over a plain unique column, is equivalent and not proved
(`tests/pairs/dml/insert_on_conflict_do_nothing_two_spellings_of_one_value.sql`).

The cost is those refusals: a pair whose two queries differ and that casts one of these values to
text, extracts a `jsonb` field as text (`->>`, `#>>`), divides or averages a `numeric` column, adds
an interval column to a date, or passes a column of a type the frontend does not know (a range of
numerics, an enum, `inet`) or the result of a function nobody declared, read from a row, to any
function but the ones above, is refused rather than proved, and so is an `UPDATE` or an `INSERT`
that stores such a value in a column that can tell equal values apart, a text column say. Computed
in place from values whose `=` is identity, the same value is read through its spelling and still
proved: `CAST(round(i, 1) AS TEXT)` over `i = j`.

An integer is such a value in one respect: it has a width, and the IR does not keep it. `smallint`,
`integer` and `bigint` are one INTEGER, `a = b` across two of them makes the two columns one value,
and a cast from one to another is a cast between equal types, the identity to a prover. Nearly
every function gives one result for one number whatever its width. A few read the width, or the type. `to_hex`, `to_bin` and
`to_oct` print a negative number in two's complement at the width of its type, so `to_hex(-1)` is
`ffffffff` for an `integer` and `ffffffffffffffff` for a `bigint`. `pg_typeof`, `pg_collation_for`,
`pg_column_size`, `pg_column_compression` and `pg_column_toast_chunk_id` return the type, its
collation, or how the value is stored. A call of one of these is refused (`lower::TYPE_READERS`),
and here too wherever the two sides lower to one plan: over the merged column of `USING (a)`, an
`integer` on one side of the join and a `bigint` on the other, `to_hex(a)` and `to_hex(t.a)` are one
plan, and Postgres computes the first over a `bigint`.

### Shapes that look like something simpler

A few constructs read like a simpler one and compute something else, and each is either lowered as
what it is or refused:

- **A typmod is a computation.** `$1::varchar(2)` truncates and `$1::timestamp(0)` rounds, so only
  an *unqualified* cast over a parameter is dropped as the parameter's type. A qualified cast, over
  a parameter, a literal or anything else, is a function named after the full spelling of its
  target. A typmod on an array's element counts: `$1::varchar(1)[]` truncates each element.
- **A cast kept as a function is named as Postgres reads its target.** Two casts under one name
  are one function to a prover and one plan to the frontend, so the name keeps what tells two
  targets apart and nothing else. An unquoted `bit` is `bit(1)`: `c::bit` is the function
  `c::bit(1)` is, and not the one `c::"bit"` is, which names the type with no length and changes
  nothing. An unquoted `char`, `character` or `nchar` is `character(1)` in the same way: `s::char`
  keeps the first character and is the function `s::char(1)` is, where `s::bpchar`, the type with
  no length, keeps the string. And a cast to `char(n)`, `citext` or one of the geometric types
  whose `=` is no equivalence is always such a function: the IR has one name for the type and for
  an array of it, so `s::bpchar[]`, which parses `s` as an array, would be `s::bpchar` under it.
  A quoted name keeps its case, so `"Mood"` and `mood` are two types, and loses its
  quotes only where the unquoted word names the same type (`"mood"`, `"uuid"`). The same holds of
  an array's element, under either catalog. sqleq-lean reads a bare `bit` the same way: as a
  cast's target it truncates, so `unnest($2::bit[])` is not what `VALUES ($1, $2)` stores.
- **A literal's cast to a type the frontend has no class for is such a function too.** Under an
  inferred catalog every such type is one opaque type, so a `CAST` of the literal to it would be
  the same term whatever the type was, and `'…'::json`, which keeps its text, the same value as
  `'…'::jsonb`, which parses it. The cast is a function named after its target, one for each
  literal, as it is over a column. A cast of `NULL` stays a `CAST`: it is a NULL whatever the
  target.
- **The plan has one type for a parameter, and Postgres one for each statement.** The two
  statements of a pair can meet `$N` first at two different uses, and so type it two ways:
  `n < $1 AND $1 / 2 > a`, over a `numeric` `n`, makes `$1` a `numeric`, and the same two
  conjuncts the other way round an integer, whose `/` truncates. On `t = {(1, 1, 0.5)}` with
  `$1 = 3` the first returns a row and the second none. The plan typed `$1` once for the pair,
  as a `numeric`, and divided numerics in both, so both provers proved the pair (#583). A
  parameter whose type inference gave is therefore asked what numbers it meets, over both
  queries: its own type, which some use gave it, and the type of each operand beside it in a
  comparison, arithmetic, `IN`, `BETWEEN`, `CASE` or `coalesce` and its kin. Any of those uses
  may come first in one statement. One that meets two classes of number is typed by the order
  of its uses, and then (`param_types::refuse_order_read`):
  - *A division is refused* unless one of its operands is of another type than an integer
    whatever the parameter is: a `numeric` column or literal, or arithmetic over one. A value
    is an integer wherever the parameter is one through arithmetic, `CASE`, `coalesce` and its
    kin, `abs`, `sum`, `max` and `min`, so `($1 + 1) / 2` is refused too. `$1 * 2`, `$1 + 1`
    and `$1 % 2` are the same number for an integer and the `numeric` equal to it, and lower.
  - *A function over its value is refused*, unless it gives the same number for an integer and
    the equal `numeric` (`abs`, `mod`, `round`, `ceil`, `floor`, `trunc`, `sign`). Postgres has
    `sqrt` for a `double precision` and for a `numeric`, and `sqrt(2)` is `1.4142135623730951`
    as one and `1.414213562373095` as the other, which `=` tells apart.
  - *A float and another class is refused outright.* `0.2 + 0.1` is `0.30000000000000004` as a
    float and `0.3` as a `numeric`, and a float compares a `numeric` literal as the float
    nearest to it: `f < $1 AND $1 + 0.1 > g` and `f < $1 AND $1 > 0.1000000000000000001`, each
    against its conjuncts the other way round, were proved and are not equivalent. Nothing
    reads the two alike, so there is no operation to single out.

  Whatever its other uses, an inferred integer or `numeric` parameter that is an argument of a
  function as it stands is refused as well: an untyped argument of a function with several
  candidates for numbers is a `double precision` (`sqrt($1)`, `abs($1)`, `round($1)`), so
  where that use comes first the parameter is no integer, and `a < $1` is not `a <= $1 - 1`.
  The exception is a position where Postgres has one candidate and it reads an integer
  (`left(s, $1)`, `substr(s, $1, $2)`, `repeat`, `lpad`, `rpad`, `chr`, `split_part`,
  `array_length` and its kin).

  One thing the plan does not say is needed for this. It spells `a::numeric / $1` and
  `a / $1` alike, a conversion of `a` under a `numeric` division, which is what makes
  `a::numeric / 2.0` and `a / 2.0` one term. Beside a parameter they are two things: the cast
  makes `$1` a `numeric` wherever it comes, and the bare column an integer. So the lowering
  marks a cast the query wrote (`types::WRITTEN`), the check reads a marked cast at the type it
  names and every other conversion as the operand under it, and the mark is taken off before
  the plan is emitted: no plan carries it. It is off as well wherever the lowering reads a term
  as text, the name of a coercion spelled from the value beside it and the two plans a lock
  clause is compared by, and it is set in the Postgres dialect only, the one that reads a
  parameter. A conversion that lost its mark is read as the plan's own, which finds more
  classes and refuses more. Until the mark is off, a marked cast is not equal to the unmarked
  one, so `SELECT a::numeric / 2.0 … GROUP BY a / 2.0`, which Postgres accepts as one
  expression, is refused as ungrouped.

  Not refused: a parameter that every use types alike (`a::numeric / $1` beside `n < $1`), and
  one typed two ways that nothing but comparisons, sums and products read. The pairs are
  `tests/pairs/params/parameter_divided_*`, `parameter_*_function*`, `float_parameter_*` and
  `parameter_multiplied_in_two_orders`.

  **Two Postgres types can be one type to the plan, or none** (#584). The classes above are the
  plan's. A `real` and a `double precision` are one opaque class of float; a parameter is a
  `date` or a `timestamp` for the whole pair and converted where it meets the other; and under
  an inferring catalog a cast to a float is a function whose result has no class. Postgres
  converts between the two types of each such pair by itself, so both statements run, and each
  reads the parameter as the type it met first: `r < $1 AND f < $1` over a `real` and a
  `double precision` column makes `$1` a `real`, to which `0.1` is above the `0.1` the other
  order compares `f` with; `d < $1 AND ts < $1` makes it a `date`, which drops the time of day
  of `'2024-01-02 12:00'`; `ts < $1 AND tz < $1` a `timestamp`, which drops the offset of
  `'12:00+05'`. Each was proved against its conjuncts the other way round. So the same check
  asks each inferred parameter what types it meets as finely as the frontend can tell what
  Postgres has there: the declared type of a column, the target of a cast (the cast rewrite
  hands over the targets of the casts it made functions, and `date(x)` is one), and for
  arithmetic over floats what Postgres computes with, a `real` over two of them and a
  `double precision` over anything else. A parameter that meets two floats of two widths or a
  float and another number, two of `date`, `timestamp` and `timestamptz`, or a value whose type
  nothing names beside any of these or beside another such value, is refused. `x = ANY($1)` is
  read as a comparison with `x`: the array is of its type.

  Not refused: two types of two families, a `timestamp` and an `interval` in
  `ts >= $1 AND ts < $1 + interval '1 day'`, or a `date` and an integer. Postgres converts
  between none of them, so the statement that typed `$1` as the one fails where it meets the
  other, and in the statements that run the order of the uses is one. Nor a parameter the query
  casts: `casts::rewrite_casts` refuses a cast over a parameter unless every use of it states
  the cast's type, so in `ts >= $1::date AND ts < $1::date + 1` against `ts::date = $1` the
  parameter is a `date` in both. A parameter stored in two columns of two types, in a `VALUES`
  row or a `SET` list, is no such pair either, whatever the frontend makes of it: Postgres
  refuses to prepare the statement ("inconsistent types deduced for parameter"). The cost is an
  `UPDATE` that stores a parameter in a column of one of these types and compares it with a
  column of another: Postgres reads the `WHERE` first in both statements, and the check does
  not follow the order. The pairs are
  `tests/pairs/params/parameter_beside_*`, `parameter_divided_beside_a_cast_to_a_float`,
  `array_parameter_beside_*`, `date_of_a_timestamp_against_its_day`,
  `cast_parameter_beside_a_timestamp_and_a_date` and `cast_to_a_date_beside_a_date`.
- **A parameter is typed where Postgres first meets it, whether or not anything reads that
  use.** Two kinds of text are analysed by Postgres and not lowered, and each can hold a
  parameter's first use (#582):
  - *A part that changes no row.* A `WITH` binding nothing reads and the `ORDER BY` of a
    subquery that takes no row slice are dropped before the pair is typed. In
    `WITH c AS (SELECT id FROM t WHERE n < $1) SELECT a FROM t WHERE a < $1` the binding comes
    first and `$1` is a `numeric`; the plan typed it from `a < $1`, as an integer, to which
    `a < $1` is `a <= $1 - 1`, and `t = {(1, 2, 0)}` with `$1 = 2.5` tells those apart. A
    parameter named in such a part of a statement and in another part of the same statement
    is refused (`params::check_dropped`), by the place of each `$N` in the text, so a part the
    normalizations moved or copied is still the part it was. The statement's own `ORDER BY`,
    `LIMIT` and `OFFSET` are not such a part: Postgres reads them after everything else. The
    same test stands in front of the pair that is settled as one query written twice: with the
    binding gone, `WITH c AS (…n < $1…) SELECT $1 / 2 FROM t` and `SELECT $1 / 2 FROM t` are
    one tree, and return `1.5` and `1`. A statement against itself is typed one way and is
    still settled.
  - *A part the two statements share.* A `RETURNING` list or an `ON CONFLICT` clause that is
    the same text on both sides is not compared as values, on the argument that it is one
    function of the rows the statement writes. It is one function only if its parameters have
    one type: in `RETURNING n < $1, $1 / 2` the comparison makes `$1` a `numeric`, unless
    something before the list made it an integer, and then the list returns `1` where it
    returned `1.5`. So a parameter such a part names is named nowhere else in either statement
    (`dml::shared_text`). A use that both statements read before the list does not help:
    `WHERE n < $1 AND $1 > 0` and `WHERE $1 > 0 AND n < $1` type `$1` two ways for the list
    after them. Two lists that differ are lowered and compared as values, and typed with the
    rest.

  A parameter named only in a dropped part, or only in a shared one, has whatever type that
  part gives it in both statements, and lowers. The pairs are
  `tests/pairs/params/parameter_typed_by_*`, `binding_nothing_reads_against_no_binding`,
  `*_shared_returning_*` and `*_shared_conflict_*`.
- **A second cast to the type a cast just gave is no cast.** In Postgres, `CAST(CAST(e AS T) AS T)`
  is `CAST(e AS T)`: the outer cast is handed a value of its own type, and a typmod's coercion and a
  domain's checks are idempotent. So it is removed before anything reads the tree
  (`normalize::collapse_repeated_casts`), and `$1::uuid::uuid` and `$1::uuid` are one plan. The two
  targets must be spelled the same, modifiers included. Two spellings of one type that the parser
  keeps apart (`int4` and `integer`) stay as written, which costs only proofs.
- **`NOT` over a comparison is the comparison's negator.** Postgres declares `<>` the negator of
  `=`, `>=` that of `<` and `>` that of `<=`, and each agrees with `NOT` over the other under
  three-valued logic: on a NULL operand both are NULL. So `NOT (a = 1)` is lowered as `a <> 1` and
  `NOT (a < 1)` as `a >= 1` (`types::not_bool`), and the two spellings are one plan. Only over
  operands of a type whose order and `=` the IR reads as its own: the integers, `numeric`, text,
  `boolean`, `date`, `time`, `timestamp`, `timestamptz` and `interval`. Every other negated
  predicate stays a `NOT`: a comparison of values the IR keeps opaque, a float's included, since
  some of the types it stands for declare no negator (`path`'s `=` has none, and `point` has a `<>`
  and no `=`); an order comparison of strings under a collation other than `C` or `POSIX`
  (`q_str_lt`); `IS DISTINCT FROM`, `LIKE`, an `IN` subquery, and `= ANY` over an array value.
- **A parameter has the type Postgres gives it at its first use.** A client that sends `$N` without
  a type leaves it to Postgres, which types it where it first meets it, in the order it analyses
  the statement: in `n + 0 = $1 AND $1 > 0`, over a `numeric` `n`, `$1` is a `numeric`. Type
  inference ranks its evidence by confidence instead, and reads no type off an expression, an
  aggregate or a subquery, so the type it gives a parameter can differ. A wider one (`numeric`
  where Postgres says integer) quantifies over more values, which is harmless where every
  operation reads the parameter as the number it is (the next entry is about those that do
  not). A narrower one is unfaithful: an
  integer `$1` makes `$1 > 0 AND $1 < 1` empty. So a parameter inference typed as an integer and
  that meets a `numeric` or float value in a comparison, arithmetic, `CASE` or `coalesce` and its
  kin is refused, whatever its other uses say, unless the pair casts it wherever it appears.
  `IS DISTINCT FROM` and `IS NOT DISTINCT FROM` are comparisons here, as they are to Postgres,
  which resolves them through `=`: a parameter under one takes its partner's type, a `numeric`
  in `n IS DISTINCT FROM $1`, and an inferred integer one next to a `numeric` there is refused
  (#566). And a
  cast over a parameter is dropped only when it is the parameter's own type, since otherwise it is
  a conversion Postgres runs (`$1::int` rounds a `numeric`). Inference's type is not enough to
  tell which: it reads no type off many uses, and it keeps the temporal classes apart in a
  comparison, so `ts = $1::date` against `ts = $1` over a `timestamp` column passes its test,
  where the parameter is a `date` in one statement and a `timestamp` in the other. So every use
  of the parameter is asked as well, in both queries, what type it states
  (`casts::stated_types`), whatever type the cast names: the cast is dropped only where each of
  them states that one type, and the pair is refused otherwise. A use states a type when it is a
  cast over the parameter; a comparison of it (`=` and its kin, `BETWEEN`, `IN`, `LIKE`,
  `= ANY`) with a column, a cast or a constant; a `LIMIT` or `OFFSET` count; a value stored in a
  column; or a bare item of a select list, which is a `text`, or in a set operation of two
  branches what the other branch's item is. Two rows are compared field by field, `date(x)` is
  read as the cast to `date` it is, and two bare parameters compared with each other are `text`
  and held to one type between them, since one that another use typed first makes the other its
  type. The DDL says what a column is; a column no DDL declares and inference found nothing for
  has the type that fits. A use that states none, a
  function's argument, an operand of arithmetic or a branch of a `CASE`, leaves the type to the
  order Postgres reads the statement in, which the frontend does not follow, so a pair that casts
  such a parameter is refused. Three uses look like the column's and are not. An `IN` list
  resolves one common type over the column and its items, so `r IN ($1, $2::float8)` over a
  `real` `r` makes `$1` a `double precision`, and so does a sibling parameter another use typed
  first: an item states the column's type only where no other item can widen it, and a list's
  parameters are held to one type between them. A value a select item stores after a wildcard is
  stored in a column the frontend does not count to. And the branches of a set operation an
  `INSERT` selects from are resolved against each other before the column is looked at.
  `$N IS [NOT] NULL` types nothing, and agrees with the rest. The types are compared without a
  typmod, which a parameter's type has not got, and by the names Postgres reads as one type
  (`timetz` and `time with time zone`, `public.mood` and `mood`). A cast with a typmod computes
  something even where every use states its type, whatever the type and whether the typmod is on
  it or on an array's element (`$1::bit(3)`, `$1::varchar(1)[]`, and an unquoted `$1::bit`, which
  is `bit(1)`), so it is kept, as a function named after it. So `u = $1::uuid` and `u = $1` over
  a `uuid` column are one plan, and so are `LIMIT $1::bigint` and `LIMIT $1`. And
  `($1)::jsonb` against `($1)::uuid`, `f = $1::float4` against `f = $1` over a `double
  precision`, `SELECT ($1)::bigint` against `SELECT $1`, `abs($1) < 1 AND a = $1::int` against
  `abs($1) < 1 AND a = $1`, and `n = ANY($1::int[]) AND name = ANY($1::text[])` against its two
  conjuncts the other way round are refused: in the last, `$1` is an `int[]` on one side and a
  `text[]` on the other. A pair that numbers its parameters differently is refused for that, as
  before. A parameter in arithmetic takes its
  partner's type when it is known, as Postgres gives it, and an untyped one that is `NULLIF`'s
  second argument takes the first's, where inference could read none off it (`NULLIF(SUM(b), $1)`
  prepares with `$1` a `bigint`; the lowering's type for the sum is `numeric`, the wider reading).
  The results of a `CASE`, or the arguments of `coalesce` and its kin, that are all untyped
  parameters and NULLs are `text`: Postgres resolves inputs that are all of unknown type so (`CASE
  WHEN p THEN $1 ELSE $2 END` prepares with both `text`). That is taken last, so a parameter
  anything else in the pair typed keeps that type, and never for a class that holds a column whose
  type the catalog had to infer. One function reads an untyped parameter as a text instead:
  `substring(s from $1)` is Postgres's regular-expression form, `substring(text, text)`, and only
  `substring(s from $1::integer)` the position form. So a parameter inference typed as an integer
  that is the position or the length of a `substring` is refused as well, and so is any other
  argument there that is not an integer, a string literal included.
- **A failure-tolerant cast is not a cast.** `TRY_CAST(x AS t)` and `SAFE_CAST(x AS t)` yield NULL
  where `CAST` raises an error, and Postgres has neither. sqlparser accepts both and builds the node
  it builds for a `CAST`, so the frontend refuses them before anything else reads the tree.
- **An array is not its element type.** An array column is opaque whatever it holds, and a cast to
  an array type is a function named after it, never the identity (`ys::int[]` parses), except over
  a parameter every use of which states that array type, whose type it then is (above): `n =
  ($1)::bigint[]` is not `n = ($1)::bigint`; `||` over an
  opaque operand is a function, not text concatenation, because array `||` is not strict (`'{a}' ||
  NULL` is `{a}`); and `x = ANY(ARRAY[..])` is expanded into comparisons only when every element is
  a scalar, since over `ARRAY[arr]` it ranges over the leaves.
- **A key is not a path.** `j -> 'k'` looks up one key and `j #> '{k}'` follows a path, so they
  are two uninterpreted functions: over `[5]`, `j #> '{0}'` is `5` and `j -> '0'` is NULL. `#>` is
  `jsonb_extract_path` called with the path as one array (`#>>` is `jsonb_extract_path_text`), and
  the function takes the path one element per argument, so the two spellings are one function only
  once the path is split into its elements: `j #> '{a}'` follows `[a]`, and
  `jsonb_extract_path(j, '{a}')` the key `{a}`. A literal path is split, `j #> '{a,"b c"}'` becoming
  `jsonb_extract_path(j, 'a', 'b c')`, only when every element is unquoted letters, digits, `_` and
  `-`, or double-quoted with no backslash. Every other path keeps `#>`'s own function: an unquoted
  `NULL` is a NULL element and not the key `NULL`, a backslash escapes what follows it (`'{a\,b}'`
  is the one element `a,b`), and `'{}'` has no call to meet. `->` is never read as a path.
- **An `IN` subquery compares values of one type,** since the QED prover asserts that the two have
  one sort.
  - **The operand converted.** Its operand is converted to the type of the subquery's column
    (`i IN (SELECT a / 2.0 ..)` compares `i::numeric`).
  - **The column converted.** Where the type they meet at is the operand's, the subquery's column is
    converted instead, as Postgres converts it (`n IN (SELECT i ..)` over a numeric `n` compares
    `n = i::numeric`). This is done only for the conversions a comparison `x = c` makes there: an
    integer column against a numeric operand, a temporal column against the temporal type they meet
    at, and a column against an opaque operand.
  - **Anything else is refused,** a text operand against an integer column among them, which
    Postgres rejects.
- **A row against a parameter is a record comparison.** In `(a, b) IN ($1, ..)` each parameter
  stands for a composite value, and Postgres compares a row with one under record semantics, where
  two NULL fields are equal. Each such item is one opaque predicate, never per-field comparisons.
- **A subscript chain is not a composition.** `m[1][2]` is one function of `m` and both indices:
  over a two-dimensional array `(m[1])[2]` is NULL, because `m[1]` has too few subscripts. Slices
  are refused, and so is an `INTERVAL` with a field qualifier, which changes how its string is read.
- **A quantified pattern is not a pattern.** `s LIKE ALL($1)` is refused: `NULL LIKE ALL('{}')` is
  TRUE, so it is not a strict `LIKE` against one opaque pattern.
- **A set-returning function is not a scalar** in any position, over aggregates included. Which
  functions those are is read off Postgres's catalog (`SET_RETURNING_FUNCTIONS`): every function
  `pg_catalog` marks as returning a set, 83 names in PostgreSQL 17, the ones of the extensions it
  ships, and Spark's. A call of one in an expression is refused wherever it stands, whether or not
  the lowering reads that expression, but for the shape of the next point. A function the pair's
  DDL creates as returning a set is refused by its declaration ("A function the DDL creates is
  read by its declaration", below); one that no DDL creates is a name like any other, as a
  volatile one is.
- **Where only the set of a function's rows is asked, the rows are read as one array.** `x IN
  (SELECT f(A))`, `x = ANY (SELECT f(A))`, `x NOT IN (SELECT f(A))` and `x <> ALL (SELECT f(A))`
  ask which values `f(A)` returns and not how many times, so there the call is not a scalar's
  understated count. For `f` one of `unnest` of one array, `jsonb_array_elements`,
  `jsonb_array_elements_text` and the two `json_` functions, alone or under one `->` or `->>`, in a
  subquery that is nothing else but a `DISTINCT`, the comparison is lowered as `= ANY` over
  `ARRAY(SELECT f(A))`, under a `NOT` for the two negative spellings: an uninterpreted function of
  `A`, and of the operator's other operand, that is never NULL, since no rows make the empty array. The provers take it for any function of
  its arguments, so two such subqueries are one term exactly where they are one expression. A
  `jsonb` or `json` argument is one a symbol reads, and is refused as any such read is
  ([above](#values-that--calls-equal-and-that-are-still-two-values)): `[1.0]` and `[1.00]` are
  equal and their elements' texts are not.
  Where only whether it is TRUE is read, `x IN (SELECT unnest(A))` and `x = ANY (SELECT
  unnest(A))` are `x = ANY(A)` itself: the two differ only over a NULL `A`, FALSE against NULL.
  Such a position is a filter (`WHERE`, `HAVING`, a join's `ON`), which keeps a row for neither;
  the condition of a `WHEN` in a `CASE` with no operand, whose branch is taken for neither,
  wherever the `CASE` stands; and an aggregate's `FILTER`, which gives the aggregate the row for
  neither; each under `AND` and `OR` only. An `UPDATE`'s `WHERE` is the condition of a `WHEN` by
  the time it is read, so it is one of them, as a `DELETE`'s is a filter. Anywhere else the two
  are two terms, as they are two values.
  Refused as before: a subquery with a `FROM`, where the function runs once for each row; `EXISTS`,
  which asks whether the function returned a row at all (`regexp_matches` returns none where
  nothing matches); a row on the left; any other function, and any other expression over the call.
  And an `A` that holds an aggregate or a window function stays in its subquery, because Postgres
  computes it there: the `count(*)` of `(SELECT unnest(ARRAY[count(*)]))` is 1, the one row of a
  `SELECT` with no `FROM`, and not the count of a group of the query around it.
- **A constant says its value and nothing more.** A prover reads a constant's value off its name,
  so a string spelled `null` in any case, which a prover would read as SQL NULL, is emitted as a
  concatenation (`'n' || 'ull'`). A numeric literal has Postgres's type — `1e-5` and an integer past
  the `bigint` range are `numeric`, not integers — and Postgres's spelling (`.5` is `0.5`). The QED
  prover reads a decimal constant through an `f32`, so one that is not exactly such an `f32`
  (`0.1`, `20000000.5`) is an uninterpreted function of its text, and so is a string constant cast
  to a decimal type that the cast would round the same way. A number run into a name, `0b101` or
  `1x`, is refused: Postgres reads it as one token, an integer in base 2, 8 or 16 or a syntax error,
  where the parser reads a number and an alias.
- **A word after a select item is an alias only where Postgres reads one.** The parser takes a word
  it does not know there for the item's alias. Postgres takes one for a label without `AS` only if
  the word may be a bare label, which 39 of its keywords may not (`ISNULL`, `NOTNULL`, `VARYING`,
  `YEAR`, `FILTER`, `OVER` and the rest its keyword list marks `AS_LABEL`): there each begins or
  continues something else. So `q ISNULL`, Postgres's postfix `q IS NULL`, was read as
  `q AS isnull`, one plan with `q`, and `a::nchar varying`, a cast to `varchar`, as a cast to
  `nchar` that keeps one character. `ISNULL` is handed to the parser as `IS NULL`, which sits at
  the same level of Postgres's grammar, so it is read wherever Postgres reads it. An alias spelled
  as any of the 39 with no `AS` before it is refused: the text is something the parser did not
  read.
- **A reserved word is never a name** (#420). `AND`, `OR`, `LIKE` and `ILIKE` may be bare labels,
  so Postgres reads `SELECT true and FROM t` as `SELECT true AS "and" FROM t`. The parser read the
  word as the operator and `FROM` as its right operand, a column, with `t` for the item's alias
  and no `FROM` clause at all; where an enclosing query has a column `"from"` the subquery
  lowered, over no table, and `EXISTS` of it was true on an empty `t`. Postgres never reads one
  of its reserved words as a column (the 101 its keyword list marks reserved, those that may name
  a function or a type among them), so the text it accepted has the word as something else. An
  unquoted one that the parser hands over as a name, alone or as the first part of a reference,
  is refused, in a query and in a data-changing statement. After a bare label Postgres's grammar
  goes on with punctuation or with a reserved word, so the rule covers the misreading whatever
  the parser takes the label for, and not for those four words alone. Sixteen of the reserved
  words are a value by themselves (`null`, `true`, `false`, `default`, `current_date`, `user` and
  the other values of the session and the clock): the parser does not make a name up there, and
  each is left to the rule it has. In quotes the word is a name, and after a `.` any word is one
  (`x.from`).
- **The text is read to its end** (#420). The parser's own statement loop stops at an unquoted
  `END` that stands where a statement should have ended, and returns the statements before it
  with no error. `end` may be a bare label, so `SELECT 1 end FROM t` is `SELECT 1 AS "end" FROM
  t` to Postgres, a row for each row of `t`; the frontend read `SELECT 1`, one plan with a
  `SELECT 1` on the other side, and dropped every statement after the word. Every text that is
  parsed, by the frontend, by the fuzz and by `sqleq-lean`, in either dialect, now goes through
  one loop (`src/parse.rs`) in which a statement ends at a `;` or at the end of the text and
  anything else there is an error; the two parser methods that have the cut are disallowed by
  the lints (`clippy.toml`).
- **A regular-expression match binds as tightly as `||`.** Postgres gives `~`, `~*`, `!~` and `!~*`
  the precedence of any other operator, above `LIKE` and the comparisons. The parser gives them the
  comparisons', so it read `s ~ r || 'a'` as `s ~ (r || 'a')`, where Postgres reads the text
  `(s ~ r) || 'a'`, and `p = s ~ r` as `(p = s) ~ r`. Each shape where the two groupings part is
  refused (`normalize::fix_precedence`): a match whose right operand is, without parentheses, an
  operator of that level or a `LIKE`, `BETWEEN` or `IN`, or whose left operand is a comparison, a
  `LIKE` or a `BETWEEN`. Written with parentheses, either grouping is lowered. `==` is refused
  too: Postgres has no such operator of its own, and the parser reads `=`.
- **An operator written by name.** `a OPERATOR(pg_catalog.=) b` names the operator a bare `a = b`
  is read as: in `pg_catalog` the name finds the built-in operator of the operands' types and
  nothing else. It is how Postgres itself writes the statements a foreign key runs (`DELETE FROM
  ONLY u WHERE $1 OPERATOR(pg_catalog.=) t_id`). The frontend reads a comparison, an arithmetic
  operator and `||` written so, in `pg_catalog` or in no schema, as the bare operator
  (`normalize::named_builtin`); a name in another schema is an operator of the user's and is
  refused. What differs is the grouping. Postgres gives every `OPERATOR(..)` one precedence, that
  of any other operator, whichever operator it names: `a OPERATOR(pg_catalog.+) b
  OPERATOR(pg_catalog.*) c` is `(a + b) * c`. So the bare operator is written in parentheses,
  with each operand that is not one unit in parentheses of its own, and the tree stays the one
  that was read. The parser gives the form the precedence of `LIKE` and `BETWEEN`, one level
  below Postgres's, and the shapes where the two part are refused (`normalize::fix_precedence`):
  the form with, on its right and without parentheses, an operator other than the arithmetic
  ones (`a OPERATOR(pg_catalog.=) b || c` is `(a = b) || c` to Postgres), or on its left a
  `LIKE` or a `BETWEEN`, whose last operand Postgres gives it. A parameter under it takes its
  partner's type, as under the bare operator. Before `ANY` and `ALL` the parser does not read
  the form, and the pair is refused as text it does not read.
- **Integer division truncates.** Postgres rounds `-7 / 2` toward zero and gives `-7 % 2` the sign
  of the dividend; a prover's integer division is Euclidean. So `/` and `%` on integers are
  functions named after their operand types (`q_arith_div_integer_integer`), never the native
  operators.
- **A volatile function is not a function.** `random()`, `nextval`, `clock_timestamp()` and every
  other function Postgres declares volatile, in its core or in `pgcrypto` and `uuid-ossp`
  (`sqleq::VOLATILE_FUNCTIONS`), can give two calls with equal arguments two values, so a
  call to one is refused rather than read as an uninterpreted function. So is a call of a function
  the pair's own DDL creates volatile (the next point). A volatile function that no DDL creates
  is a name like any other.
- **A function the DDL creates is read by its declaration.** A call of a function the frontend
  does not know is read as a function of its arguments: one value for equal arguments, one row
  for each row. PostgreSQL reads the function by its declaration, and where the pair comes with
  its DDL the declaration is there to read. It was not, and both provers proved each of these
  pairs (#591):

  ```sql
  CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);
  CREATE FUNCTION r() RETURNS double precision LANGUAGE sql AS 'SELECT random()';
  SELECT r() = r() FROM t;                         -- false, of almost every row
  SELECT true FROM t;

  CREATE FUNCTION f() RETURNS bigint LANGUAGE sql AS 'SELECT sum(a) FROM t';
  UPDATE t SET a = (SELECT f());                   -- {(1, 10), (2, 20)}: 30 and 30
  UPDATE t SET a = f();                            -- 30 and 50

  CREATE FUNCTION g() RETURNS SETOF integer LANGUAGE sql IMMUTABLE AS 'SELECT 1 UNION ALL SELECT 2';
  SELECT count(*) FROM (SELECT g() FROM t) AS s;   -- two rows for each row of t
  SELECT count(*) FROM t;
  ```

  A function created without `IMMUTABLE` or `STABLE` is volatile: two calls need not agree, and
  in a statement that writes it sees the rows the statement has written so far, where the
  subquery of the first `UPDATE` is run once, before any. One that `RETURNS SETOF` or `RETURNS
  TABLE` returns a row for each value, in a select list too. An aggregate (`CREATE AGGREGATE`)
  returns one row for many. So a pair is refused when a statement of it calls, anywhere, a
  function that a statement of its DDL

  - creates without saying `IMMUTABLE` or `STABLE`, or as returning a set;
  - creates as an aggregate;
  - alters, other than to change its owner (which every dump does);
  - creates in a statement the frontend's parser does not read, so that nothing says which of
    these it is.

  The call is found by the last part of its name, without the case, the schema or the
  arguments, so one volatile `f` among overloaded ones makes every `f` one; that can only refuse
  more. It is looked for in the whole statement, and not only where an expression is lowered: a
  `RETURNING` list the two statements spell alike is never lowered, and a volatile function there
  returns of each row what the rows written before it make it, which depends on an order no goal
  compares. A function a `ROLLBACK` in the DDL undid counts. A DDL with such a statement whose
  function's name cannot be read is not read at all. The check that two sides are one query
  after normalization takes no DDL; beside a DDL of its own (`--ddl`, a corpus row) it is told
  the DDL's functions, so that a binding read twice is not its inlined form where the binding
  calls one.

  A function created `IMMUTABLE` or `STABLE` that returns one value is read as a function of its
  arguments, as before. That is what PostgreSQL promises of it within one statement: a stable
  function reads the rows as they were when its statement began, like every scan of the
  statement, so `UPDATE t SET a = f()` under the `f` above declared `STABLE` leaves 30 in both
  rows (17.11 and 18.7). Its body is not read, and a function declared so that is not so is the
  schema's error, which PostgreSQL does not catch either. **A function no statement of the DDL
  creates is still a name like any other**, and so is every function where the catalog is
  inferred from the queries alone and the input has no DDL: the assumption stands where there
  is no declaration to read.

  `sqleq-fuzz` runs a pair that calls such a function, and a volatile function that only reads
  tables gives it the same rows on every run. It answers `NONDET-SKIP` where the pair calls a
  function of a DDL one of whose functions calls a truly nondeterministic one (`random()`, a
  sequence, a moving clock), as it does of a pair that calls that function itself; before, it
  reported a counterexample between `SELECT r() FROM t` and the same query under `WHERE true`.

  Pinned by `tests/pairs/refusals/function_the_ddl_creates_volatile_in_a_set.sql`,
  `…_volatile_called_twice.sql`, `…_returning_setof.sql`, `…_returning_table.sql` and
  `tests/pairs/refusals/aggregate_the_ddl_creates.sql`, each not equivalent on PostgreSQL 17 and
  18, and by `tests/pairs/calls/function_the_ddl_creates_stable_in_an_update.sql`, which must
  still prove.
- **An aggregate is not a per-row function.** Every built-in Postgres aggregate is modelled or
  refused: modelled as the prover's own (`count`, `sum`, `avg`, `min`, `max`) or as an uninterpreted
  function of the bag of its inputs (`bool_or`, `bit_or`, `var_pop` over an exact type, `regr_count`,
  `range_agg`, …); refused when the bag does not determine its result (`array_agg`, `string_agg`, the `json*_agg`
  family, `any_value`, and an aggregate that adds in floating point: `sum` over a float, `corr`) or
  when it is an ordered-set or hypothetical-set aggregate
  (`percentile_cont`, `mode`, `rank(…) WITHIN GROUP`). An aggregate in a subquery whose arguments
  read only an enclosing query's columns belongs to that query, and is refused. An aggregate a user
  defines is recognised only through a `declare aggregate function` line.
- **A call is more than a name and positional arguments.** A named argument
  (`make_interval(days => a)`, `json_object('k' VALUE a)`), a `t.*` argument, `WITHIN GROUP`, the
  SQL/JSON `ON NULL` and `RETURNING` clauses, an `ORDER BY` or `WHERE` inside the parentheses and
  `IGNORE NULLS` are refused, and so are `DISTINCT`, `FILTER` and `*` on a call that is not a known
  aggregate. `SELECT … INTO`, which creates a table, is refused too.
- **A system column the statement itself sets is no value of a row (#576).** A returned row is
  read as a function of rows that are compared: the rows an `INSERT` adds, the rows an `UPDATE`
  matched with their new values, the rows a `DELETE` removes. On that argument a list the two
  sides share is not read at all. Five of the six system columns of a Postgres table are no such
  function where the statement sets them. On a row an `INSERT` or an `UPDATE` writes, `ctid` is
  where the new version landed, which follows the order the statement wrote its rows in, and
  `xmin`, `cmin`, `xmax` and `cmax` are the transaction and the command that wrote it.
  `INSERT INTO t VALUES (1, 10), (2, 20) RETURNING id, ctid` and the same over
  `(2, 20), (1, 10)` store one table and return two bags, on PostgreSQL 17 and 18, and
  sqleq-solver and cvc5 proved the pair; they proved an `UPDATE` against the same `UPDATE`
  joined to an ordered subquery of its table, which writes the new versions in another order.
  A `DELETE` returns the row it removes: `ctid` and `xmin` as the table held them, and `xmax`,
  `cmin` and `cmax` as the `DELETE` stamped them on its way. So a `RETURNING` list that names
  one of the five in an `INSERT` or an `UPDATE`, or one of the last three in a `DELETE`, is
  refused, on one side or on both. It is refused at any depth: inside a subquery the name may
  be the subquery's own scan, a row as the table holds it, and telling the two apart is scoping
  the check does not do. `tableoid` stays readable, and so do all six in a `WHERE` and in a
  query, where the row is one the table holds. For the transaction and command ids the refusal
  is the cautious answer: two statements at one place in one transaction would return the same
  ones, and the claim is about a database of rows, which hold neither. `sqleq-fuzz` answers
  `not-comparable` for the same lists. It runs the two sides one after the other in one
  transaction, each as a command of its own behind a savepoint, so these columns differ between
  its two runs of any pair, of one statement against itself too, and it had reported a
  counterexample for each. The pairs are `tests/pairs/refusals/*_returning_ctid_in_two_orders`,
  `refusals/update_returning_xmin`, `refusals/delete_returning_xmax` and
  `dml/delete_returning_ctid_and_xmin`.
- **A join-delete or join-update is a semi-join only when nothing it assigns or returns reads the
  join.** `DELETE FROM t USING u WHERE p` deletes the rows `EXISTS (SELECT 1 FROM u WHERE p)` keeps,
  but when several `u` rows match, a `SET` or `RETURNING` reading `u` takes an unspecified one of
  them. A `RETURNING` that reads `u` is refused, and so is a bare `RETURNING *`, which reaches `u`'s
  columns. Reading `u` includes naming it: `RETURNING u` is its whole row, and so is
  `row_to_json(u)`. A `SET` that reads `u` is not a semi-join and is read as the entry below says.
- **An `UPDATE … FROM` whose `SET` reads the `FROM` list is its join only where no row matches
  twice, and the plan says so.** `UPDATE t SET c = u.x FROM u WHERE p` is read over `t` left-joined
  to `u` on `p`: a row of `t` that matches no row of `u` keeps its values, and one that matches a
  row takes them from it (`src/dml.rs`, "An `UPDATE … FROM` that reads its `FROM` list"). A row
  that matches several rows of `u` is in that join once for each, where Postgres updates it once,
  from one of them that it does not specify. On such a database the join is not the statement,
  and the database is still inside the claim. Five things keep the reading honest.
  - *The assumption is a goal of the pair.* Each side read this way adds a goal,
    `determinacy-a` or `determinacy-b`, whose two queries are that side's own: the target's rows
    once for each match (`FROM t, u WHERE p`) against once for having one (`FROM t WHERE EXISTS
    (…)`). The two are equal on a database exactly where no row of the target matches twice
    there, so a proof of the goal says the join is the statement on every database. The pair is
    proved only where every such goal is, beside its claims.
  - *Its role is written out.* The goal's `role` is `assumption`, where a claim's is `claim`
    (`ir::Role`). A database that tells an assumption's two queries apart is one the other goals'
    plans do not state the pair on, and no database on which the two statements differ. So
    `sqleq-cvc5` never calls a model of such a goal exact, and neither a model of a claim found
    while an assumption stands unproved: it answers the assumptions first. A reader that does
    not know a role refuses the plan.
  - *A matched row is known by a marker, not by the predicate.* The joined side carries a constant
    column of the frontend's own (`q_m.q_match`), which is `NULL` exactly beside a row that
    matched nothing. `p` cannot say that: over an empty `u`, `u.k = t.k OR t.a = 1` matches no
    row and is true of the `NULL`s beside a row whose `a` is 1. A statement that uses one of the
    marker's two names itself is refused, since the marker is one more relation in the scope its
    own names are read in.
  - *One `WITH` for both statements.* An assumption is about one statement, and its two queries
    stand one on each side of the pair, where a statement's `WITH` goes with the query in its
    place. A block about one statement would then read its names under the other's bindings, so
    a pair read this way is refused unless its two `WITH` clauses are the same, or neither
    statement has one.
  - *Strict.* Two statements that would take their values from the same one of several rows, or
    whose values do not depend on which it is, are not proved. Which row Postgres takes is not
    specified, and nothing here says two statements are given the same one.

  A side whose `FROM` only filters is the semi-join it was and adds no goal. A `RETURNING` item
  that may read the `FROM` list is the next entry; on a `DELETE`, one that may read the `USING`
  list is still refused. The pairs are `tests/pairs/dml/update_from_*`.
- **An `UPDATE … FROM` whose `RETURNING` reads the `FROM` list returns a row for every match,
  where no row matches twice.** `UPDATE t SET c = e FROM u WHERE p RETURNING t.id, u.x` returns,
  for each row it updates, the row of `u` it took beside the target's row as the statement
  leaves it. Such a statement is read over its join whatever its `SET` reads, with the
  assumption goal of the entry above, and its list is the pair's second goal, the query
  `SELECT … FROM t CROSS JOIN u WHERE p` (`src/dml.rs`, "A list that reads `F`"). It rests on
  this, the same on 17.11 and 18.7:
  - *One row for each row updated, from one match.* A row of `t` that matches two rows of a
    keyless `w` is returned once, with `w.x = 5` under one order of `w`'s rows and `6` under
    another. So the query, which has a row for every match, is the statement only under the
    assumption, and a `SET` that reads nothing of the list does not lift it.
  - *Always a goal of its own.* A list the two sides share is elsewhere never read, the rows it
    is applied to being compared in its place. Two lists of one text over two joins return two
    things, so a list that reads the `FROM` list is read on both sides whatever its text.
  - *The row as it is left.* A column of the target in the list is the value stored: after
    `SET a = a + 1`, `RETURNING a, u.s` returns the new `a`, and after `SET a = 2.5` over an
    `integer` column, `3`. So each assigned column is written as the cast of its assigned value
    to the column's declared type, and the names inside that value are the row's as it was.
  - *Whose name it is.* A column under the target's qualifier, and a bare name the target
    declares: Postgres refuses a bare name two relations have (`column reference "x" is
    ambiguous`), so in a statement that runs such a name is the target's alone, and a bare name
    is a column before it is a relation's row. Every other name is left for the lowering to
    find in the list or refuse.

  Refused, by name: a wildcard other than the target's own (a bare `*` holds the list's columns
  after the target's, and which columns a relation of the list has is known only for a table
  that no binding of an enclosing `WITH` hides); an item that reads a whole row, the target's or
  a list relation's (#535); a subquery; a system column. The two statements still need one
  `WITH`, and the reading is as strict as the entry above: a list whose value does not depend
  on which row matched (`RETURNING w.k` under `WHERE w.k = t.c`) is not proved without a key.
  The pairs are `tests/pairs/dml/update_from_*returning*` and
  `tests/pairs/refusals/update_from_returning_*`.
- **A row assignment is the assignments of its fields.** `UPDATE t SET (a, b) = (x, y)` is
  `SET a = x, b = y`: each column takes the field at its place, and every field is read off the
  row as it was before the statement, as every value of a list of assignments is, so
  `SET (a, b) = (b, a)` swaps the two. Only a row the statement writes out is read so.
  `SET (a, b) = (SELECT …)` takes the columns of a subquery, which may return no row or, by
  mistake, several, and stays refused; a row of another width than the columns and a column
  assigned twice are errors, as they are in Postgres.
- **A pair that asks two questions is one claim, stated twice.** Two `UPDATE … RETURNING` are
  compared on the table each leaves and on the rows each returns, the second as the rows its
  `WHERE` matched at full width, which is no weaker than any list the two sides share
  (`src/dml.rs`, "Two goals in one query"). The plan's two queries state both in one `UNION ALL`
  whose constant tag keeps the two apart, and the plan's `goals` field states each as a plan of
  its own (`ir::goals`): the union's queries are equivalent exactly where each goal's are, so the
  list is neither a weaker nor a stronger claim than the plan it sits in. `sqleq-solver` and
  `sqleq-cvc5` answer the list, goal by goal, and call the plan proved only where every goal is;
  a reader that knows no goals answers the union. Three things keep the list from saying more than the
  union does. Each goal is lowered from the pair again, through every refusal and rewrite the
  union passes, and a pair with a goal that does not lower has no list. A reader that knows the
  field reads the list in full or refuses the plan (`goals:…`): a goal it skipped would be a
  question nobody asked. And a goal's role is written out (`claim`, or `assumption` for what the
  claims' plans take for granted, as in the entry above), and a role a build does not know is a
  plan it refuses, so that no goal is read as something it is not.
- **Two `RETURNING` lists that differ are two queries.** A list the two sides share is never
  read: the rows it is applied to are compared in its place (the entry above). Where the two lists
  are not one projection, each is read as the query it is over the rows its statement returns
  from, and that pair of queries is the second goal. A `DELETE` returns from the rows it deletes,
  as they were: `SELECT L FROM t WHERE p`. An `UPDATE` returns from the rows it matched, as it
  leaves them: its list is read over a relation under the target's name whose columns hold the
  value assigned or the value the row had, each assigned value read off the row as it was. Three
  things keep that reading to what Postgres returns (`src/dml.rs`, "Two `RETURNING` lists that
  differ").
  - *What is stored, not what is assigned.* `SET i = 2.5` over an `integer` column stores `3`,
    and `RETURNING i` returns `3` where `RETURNING 2.5` returns `2.5`. `SET v = $1` over a
    `varchar(3)` drops the spaces past the third character, which `RETURNING $1::text` still
    has. So an assigned column is the cast of its value to the column's declared type, typmod
    included: what Postgres stores wherever the assignment does not fail. The cast is dropped
    only where it is known to compute nothing. It is an uninterpreted function wherever its
    operand's type is not read off the query (an arithmetic expression, a `CASE`), so
    `RETURNING i` against the expression assigned may go unproved, and is not proved wrongly.
  - *A parameter's type.* Postgres reads an `UPDATE`'s `WHERE`, then its `RETURNING`, then its
    `SET`, and types `$N` at the first use it meets: in `SET a = $1 … RETURNING $1` the
    parameter is a `text`. The cast around the assigned value states the column's type, and a
    parameter under a cast is the parameter only where every use of it states that type
    ("When rule 1 holds", `src/casts.rs`), so such a pair is refused.
  - *Only a function of that row.* Refused in a list that differs: a subquery, which reads the
    tables as they were before the statement beside a row that is the one after it; a system
    column; the target's whole row; an `UPDATE` of a table with a generated column, which
    Postgres computes anew from the row written; and two lists of different widths. `old` and
    `new`, which Postgres 18 reads in a list, name no relation to the frontend and are refused
    in any list; a target under one of those names hides them in Postgres too.

  The goal the rows are is unchanged. In the plan's one `UNION ALL` each block gives the other's
  columns as bare `NULL`s, which take their type from the other block, so the union still states
  exactly the two goals. An `INSERT` whose lists differ stays refused: the rows it returns hold
  the defaults and the generated values of the columns it leaves out. A list on one side only is
  refused as before. The pairs are `tests/pairs/dml/*_returning_*` whose lists differ, with the
  refusals in `tests/pairs/refusals/returning_*`.
- **A `WITH` binding that writes is the rows it returns, and the pair is two goals.**
  `WITH w AS (UPDATE t SET … WHERE p RETURNING L) SELECT … FROM w …` leaves a table and returns
  the rows of its own query. A pair of such statements is compared on both: the goal `rows` is
  what the two bindings leave, as two `UPDATE`s or two `DELETE`s with no list are compared, and
  the goal `result` is the two queries, each with its binding read as the rows it returns
  (`src/dml.rs`, "A binding that writes"). That reading rests on how Postgres runs such a
  statement, the same on 17.11 and 18.7:
  - *Every scan reads the rows as they were.* The binding's subqueries and the query around it
    see no row the binding wrote: `SELECT … FROM t` beside a binding that updates `t` returns the
    rows as they were, and only the binding's `RETURNING` shows them as they are left.
  - *The binding runs once, to the end.* A query that never names it, names it twice, or stops
    after one row leaves the same table, and two mentions of it are the same rows. So the rows
    it leaves are a goal whatever the query reads, and a binding with no `RETURNING` still has
    one.
  - *The rows it returns are a query.* A `DELETE` returns from the rows it deletes, as they
    were, and an `UPDATE` from the rows it matched, as it leaves them, which is the reading of
    the entry above with everything that entry refuses: a subquery or a system column in the
    list, the target's whole row, an `UPDATE` of a table with a generated column. What is stored
    is what is read: after `SET i = 2.5` the query around the binding reads `3`.

  These are refused, the first because the binding's statement is written as a query where it
  was a statement, and the second because the rows are not all a statement can read.
  - *A name that changes hands.* A binding is in scope after its own definition, so inside
    `WITH t AS (DELETE FROM t RETURNING *)` the `t` is the table, and so is the name of a later
    binding. And the target of a statement that writes is a table whatever is bound before it:
    in `WITH t AS (SELECT …), w AS (UPDATE t SET … WHERE id IN (SELECT id FROM t))` the first
    `t` is the table and the second the binding. As a query, each would be read as the binding.
    So a binding is refused whose target is called as any binding of its `WITH`, or whose
    statement names a relation called as it is or as a later binding.
  - *What sees the write.* The rows are as they were; what the write leaves on them and on the
    transaction is not, and when the binding runs is the executor's choice: once the query is
    done, if the query never reads it, and earlier where something does. Over
    `t = {(1, 10, 1), (2, 20, 2)}`, with `(SELECT count(*) FROM w) >= 0` in the `WHERE` to run
    the binding first, on both servers:

    ```sql
    WITH w AS (UPDATE t SET a = a WHERE b = 1 RETURNING id)
    SELECT t.id FROM t WHERE (SELECT count(*) FROM w) >= 0 AND t.xmax <> 0;            -- 1
    WITH w AS (UPDATE t SET a = a WHERE b = 2 RETURNING id)
    SELECT t.id FROM t WHERE (SELECT count(*) FROM w) >= 0 AND t.xmax <> 0;            -- 2
    WITH w AS (UPDATE t SET a = a WHERE b = 1 RETURNING id)
    SELECT txid_current_if_assigned() IS NULL FROM (SELECT count(*) FROM w) AS s;      -- false
    WITH w AS (UPDATE t SET a = a WHERE false RETURNING id)
    SELECT txid_current_if_assigned() IS NULL FROM (SELECT count(*) FROM w) AS s;      -- true
    ```

    Each pair leaves one table and returns, read as stored data, the same rows. So a statement
    with a binding that writes is refused where anything in it, any query and any binding, names
    `xmax`, `cmin` or `cmax` (the write stamps all three on the row version it replaces or
    deletes, which the statement still reads), calls `pg_current_xact_id_if_assigned()` or
    `txid_current_if_assigned()` (NULL until the transaction writes), or carries a row lock: see
    [the section on locks](#a-row-lock-is-part-of-the-query-and-its-place-is-part-of-the-lock).
    `xmin`, `ctid` and `tableoid` of that version are as they were. A function Postgres declares
    volatile is refused in any statement, and a system relation such as `pg_locks` or
    `pg_stat_activity`, which shows the transaction's id once it writes, is no table of a
    pair's. What is left is the assumption made of every name the frontend does not know: a
    function or a view a user defines is a function of its arguments and a table of its rows.
    One that reads a table by itself can see the write, here as in an `UPDATE`, where
    `SET a = (SELECT f())` and `SET a = f()` store two things under a volatile `f` that sums the
    column. `sqleq-fuzz` answers `not-comparable` where such a statement reads one of the three
    columns: they hold the id of the transaction that ran it.
  - *An `INSERT` in a binding*, and an `UPDATE … FROM` whose `SET` reads its `FROM` list, whose
    assumption goals are not carried to this shape.
  - *Two statements that do not write the same tables*, a binding on one side only among them,
    and two statements of two kinds on one table: the two sides have no table goal in common.
    More than one statement that writes is the next entry.

  A parameter is typed by the whole statement, and the binding comes first in it: Postgres reads
  the binding's `WHERE`, then its list, read or not, then its `SET`, and the query around the
  binding after all three. So the list of a binding nothing reads changes no row and can still
  hold a parameter's first use: beside `RETURNING v < $1` over a `numeric` column the `SET`
  divides `$1 / 2` as a `numeric`, beside `RETURNING v` as an integer, and at `$1 = 3` the two
  store two values. No rule is added for it. The tests of the entry on a parameter typed where
  Postgres first meets it (#582) are made on the statement as it is written, binding and query
  together, so a parameter named in a list nothing reads and in a part that is kept is refused
  (`tests/pairs/dml/writing_binding_list_nothing_reads_that_types_a_parameter.sql`), and a
  parameter a list that is read narrows is refused as it is anywhere else.
- **Several statements that write are a goal for each table they write.** A statement may
  write more than one table, by several bindings and by itself under them:

  ```sql
  WITH gone AS (DELETE FROM p WHERE g = $1 RETURNING id),
       kids AS (DELETE FROM c WHERE pid IN (SELECT id FROM gone) RETURNING id)
  DELETE FROM d WHERE cid IN (SELECT id FROM kids);
  ```

  Each of them is read by itself, as the one binding of the entry above is, and a pair of such
  statements is a list of goals: `rows:<table>` for each table the two write, which is the
  goal of the two statements on that table as a pair of their own, and `result` where the two
  return rows (`src/dml.rs`, "Several statements that write"). It rests on this, the same on
  17.11 and 18.7:
  - *Each reads the tables as they were, and the rows the bindings before it return.* Two
    bindings on two tables each read the other's table as it was, whichever is written first,
    and one that nothing names runs all the same.
  - *The statement itself is one more of them.* It stands after every binding and can name
    each. Its `RETURNING` is the rows the statement returns, as a query's rows are: so
    `UPDATE … RETURNING L` and `WITH w AS (UPDATE … RETURNING L) SELECT … FROM w` are compared,
    and return the same rows and leave the same table. The statement's own rows come in no
    order, so a query that sorts them is an `ORDER BY` on one side only, and the pair is
    `-unordered` as two queries would be
    (`tests/pairs/dml/writing_statement_update_against_an_ordered_query_over_its_binding.sql`).
  - *The goals are matched by the table.* The two statements must write the same tables, each
    by statements of one kind, and both return rows or neither does. Which of a side's
    statements is a binding, and in what order they are written, is not compared:
    `WITH w AS (DELETE FROM t …) DELETE FROM u …` and
    `WITH w AS (DELETE FROM u …) DELETE FROM t …` leave the same two tables.

  That each statement's write is all the whole statement does to its table holds where no two
  of them reach one row. So a statement is refused where they may:
  - *One table written twice.* Over `t = {(1, 5, 1)}`,
    `WITH w AS (DELETE FROM t WHERE id = 1) UPDATE t SET a = 9 WHERE id = 1` leaves `(1, 9, 1)`
    and `WITH w AS (UPDATE t SET a = 9 WHERE id = 1) DELETE FROM t WHERE id = 1` leaves no row;
    of two bindings that update one row, the one the executor runs first writes it and the other
    returns nothing. Read each by itself, the two statements of that pair delete the same rows
    and update the same rows.
  - *Two tables that may hold one row.* A partitioned table holds its partitions' rows, a
    table those of the ones that inherit from it, a view a table's. Over a table `u` partitioned
    by list, its partition `u9` and the row `(1, 9)`,
    `WITH w AS (DELETE FROM u9 WHERE k = 1) UPDATE u SET k = 5 WHERE k = 1` leaves `(5, 9)` and
    the same two statements the other way round leave no row. So where a statement writes more
    than one table, each must be one the DDL creates and shows neither partitioned nor
    inherited from: the tables whose `ctid` is a key (see "`ctid` is the place of a row").
  - *A foreign key that acts.* `ON DELETE CASCADE` deletes the rows of another table, `SET NULL`
    and `SET DEFAULT` write them, and the three `ON UPDATE` do the same. Under
    `ON DELETE SET NULL`, a binding that updates a row of the referring table returns it with
    the key the statement then sets to NULL. So a statement is refused where two of the tables
    it writes are each at an end of such a key, whatever tables the keys tie: one write may
    reach the other's rows, or both a third table's. The keys are read off the whole DDL by
    their words (in a statement the parser rejects, the words alone, which then count for every
    table), by last names, and through the tables that hold one another's rows. A key that only
    refuses (`NO ACTION`, `RESTRICT`) writes nothing, and a statement it stops is outside the
    claim.
  - *A trigger or a rule* on a table it writes, as for one statement.
  - *An `INSERT`*, in a binding or as the statement itself, and a `MERGE`.

  One statement that writes is asked none of the first three beyond what a bare statement is:
  what a key's action then does is a function of the one write. `sqleq-fuzz` runs such a pair
  as it runs any that writes, observing the rows returned and every table the pair names, and
  now compares a query one of whose bindings writes with a statement that writes and returns
  rows, where it answered `not-comparable` (two kinds). The pairs are
  `tests/pairs/dml/writing_statement_*` and `tests/pairs/dml/writing_bindings_*` (those that
  must prove, and near misses each with rows that tell the two sides apart on both servers) and
  `tests/pairs/refusals/writing_statement*` and `writing_binding_under_an_insert` (the
  refusals, three of them with such rows).

  The order of the pair's rows is the order of the two queries, read off the `result` goal's
  plan; a sort key no returned column holds is not compared for such a pair, which is then
  `-unordered`. `sqleq-fuzz` observes each side as it does a mutation with a `RETURNING`: by the
  rows it returns and by every table it leaves, so a difference in what the bindings store is a
  counterexample whether or not the queries show it. The pairs are
  `tests/pairs/dml/writing_binding_*`, with the refusals in
  `tests/pairs/refusals/writing_binding_*`.
- **A quoted name keeps its case.** A name is folded as Postgres folds it: an unquoted one to lower
  case (ASCII only, as under a multibyte server encoding), a quoted one not at all. So a column
  declared `"A"` is not read by `A`, a table alias `"X"` is not `x`, a `WITH "T"` binding is not a
  use of `t`, and an `ORDER BY A` key is not the output column `"A"`. A table's name is folded and
  compared part by part, its schema included, by every lookup and by every statement of the DDL
  that names it (#203). So with `s.t` declared, `"S".t` is no declared table, and nor is `"T"` with
  `t` declared, or `t` with `"T"` declared. A key added by `ALTER TABLE "T"`, or a unique index on
  `"T"`, is not `t`'s. A quoted part keeps any `.` it holds, so the one-part `"s.t"` is not the table `t`
  of schema `s`. Type inference folds names the same way, so without a DDL `"createdAt"` and
  `createdat` are two columns, and `"Orders"` and `orders` two tables. It refuses a quoted part that
  holds a `.`. Each table is still named in the IR by its lower-cased name, so a DDL that declares
  two tables, or two columns of one table, whose names differ only in case (`"s"` and `"S"`) is
  refused rather than resolved to one of them. So, under type inference, is a pair that names two
  such tables (`"Orders"` and `orders`, `"S".t` and `s.t`), and so is a derived table with two
  columns of one name up to case, whether the select list, the alias's column list or a `*` named
  them.
- **A name is resolved where Postgres resolves it.** A qualified `s.x` reads the nearest relation
  called `s`, and when that relation has no column `x` it is refused, as Postgres raises an error,
  rather than read from an enclosing relation also called `s`. A bare name reads the query's own
  `FROM` first and an enclosing query's only when no relation of its own has the name. Postgres
  names every unaliased select-list item, and where the frontend cannot tell the name — a `CASE`,
  a cast of an expression, a scalar subquery, a column of `VALUES` — the column is one no name
  reaches. A name that misses a relation holding such a column is refused rather than looked for
  further out, since Postgres may have given the column exactly that name; a `GROUP BY` name is
  refused then too, rather than read as a select-list alias.
- **A query under another is numbered after the rows that enclose it, wherever it stands** (#546,
  #547). A query inside another may read the enclosing rows, so the plan numbers its columns
  after theirs. Two places lowered an expression as if nothing enclosed it, on the grounds that
  the expression cannot name a column of its own query: a cell of a `VALUES` list, and a `LIMIT`
  or `OFFSET` count. Neither can, and both may hold a query, which was then numbered from 0, onto
  the columns of the enclosing row. Under a query over `x`, `(VALUES (COALESCE((SELECT max(a)
  FROM u), 0)))` and the same list over `max(b)` both read `x`'s columns, and sqleq-solver and
  QED proved the two.
  A `VALUES` list with a cell that names a column or holds a query is now lowered as what
  Postgres says it is: each row the `FROM`-less `SELECT` of its cells, the list their `UNION
  ALL`, in the scope the list stands in and in the types the list gives its columns. A cell may
  name a column of an enclosing row, as in Postgres, and not one of a sibling in the same
  `FROM`; an aggregate in such a cell is refused. A list whose cells are all closed is the
  prover's `Values`, as before.
  A count that names a column or holds a query is refused where another query encloses its own,
  and lowered as before where none does. It is not renumbered: the QED prover, asked at the
  time, proved two such counts that read two columns to be one count even when they were
  numbered as it reads them, and sqleq-solver and cvc5 refused every slice probed in that place.
- **An unquoted `current_role`, `current_schema` or `system_user` is refused** (#372). Postgres
  reads each as the session's value (the role's name, the schema a name is created in, the
  authenticated user), whatever columns the tables have; the frontend's parser reads it as a
  name, and name resolution found the column of that name, so `owner = current_role` and `owner
  = "current_role"` were one query. In the pair's own two statements such a word refuses the
  pair; after a `.` it is a column (`t.current_role`), and before a `(` a call
  (`current_schema()`), and both are read. A `CHECK` that names one is not carried; a `DEFAULT`
  that is one is read.
- **A name of more than 63 bytes is refused** (#370). Postgres cuts an identifier to its first 63
  bytes (bytes, not characters), so two names that differ only after them are one name to it and
  two to the reader, which compares whole names: a `DROP TABLE` by another long name dropped
  Postgres's table and none of the reader's, and a long CTE name could stand for a long table name.
  Every identifier of the pair file and of a schema file, quoted or not, is read off the
  statement's tokens, and one longer than 63 bytes refuses the pair as `unsupported`. A long word
  in a string literal or a comment is not an identifier.
- **A schema qualifier is part of a table's name.** A reference the DDL declares as written is that
  table, compared part by part under Postgres's folding: with both `t` and `s.t` declared, `FROM s.t`
  reads `s.t`. Any other qualifier is dropped so that `s.t` meets the DDL's `t`, but only when every
  reference in the pair to one bare name has the same qualifier. `s1.t` against `s2.t`, `t` against
  `s.t`, or `"S".t` against `s.t`, keeps its qualifiers, so the two sides read two tables, and a DDL
  that declares only `s.t` declares neither `"S".t` nor the bare `t` of the first. One `t` against
  `s.t` is one table: where the DDL declares `t` with no schema, declares no other relation of
  that name, itself names that table `s.t`, in an index (`CREATE INDEX … ON s.t`), an `ALTER
  TABLE s.t` or a `REFERENCES s.t`, names it by no second schema, and sets no search path (#91).
  Such a DDL runs only where a bare name lands in `s`, and there a query's bare `t` is `s.t` too.
  That is the reading
  `sqleq-fuzz` already loads such a DDL under ([fuzz.md](fuzz.md)), and the shape of DDL captured
  with the schema dropped from its tables and kept on its indexes. A qualifier only the queries
  write says nothing of where a bare name lands, so there `t` against `s.t` stays refused, and so
  does `t` against a second schema's `s2.t`. An index the parser does not read (`ON ONLY`) names
  its table all the same, and still gives no key. A bare name resolves to
  the table declared bare, else to `public`'s, else to the one table of that name the DDL declares
  under any schema; that last step takes the input's DDL as the tables its queries read, which
  assumes the session's search path finds that table. A bare name two schemas declare, with no bare
  or `public` table of the name, is refused. A view, or a table whose columns the catalog does not
  read, keeps its name in this: `FROM t` with a view `t` and a table `s.t` is refused, not read as
  `s.t`. That order is the default path's, `public` first. Where the DDL sets a search path (`SET
  search_path`, `SET SCHEMA`, `SET ROLE`, `ALTER ROLE … SET search_path`, a `set_config` of it),
  Postgres looks a bare name up along that path, which the reader does not follow. From that
  statement on, a bare name that more than one declared relation answers to is no relation's: a
  query that reads it is refused, and a later DDL statement about it leaves each of them unread
  (#351). With `p` and `s.p` declared, `SET search_path = s, public` makes a bare `p` the second,
  and an `ALTER TABLE p ADD PRIMARY KEY (id)` after it gives the key to the second. A name only
  one relation has is that relation whatever the path, and each is still read by its schema.
  `CREATE TABLE IF NOT EXISTS` meets the same question inside the DDL: Postgres makes nothing
  where a relation stands at the place the table would go, and for a bare name that place is the
  path's. The reader skips the statement where a relation of the same persistence has exactly its
  name and no search path was set between the two, and reads a second table where both names are
  written with a schema. Any other relation of the same last name (`public.p` and `p`, `s.p` and
  `p`, a bare `p` declared before a `SET search_path`) leaves the DDL `unsupported` (#369): read
  either way, the statement could give the table a key Postgres does not have. One
  path is not the input's to state: the default one starts with the schema named after the
  session's user, so a schema of that name is searched before `public`.
  An `INSERT`'s target is replaced by its source, so it is put through the same check beside the
  relations the two sources read.
- **A system relation is not the DDL's table.** Postgres searches `pg_catalog` before the search
  path unless the path names it, so a bare `pg_attribute` reads `pg_catalog.pg_attribute` even
  after `CREATE TABLE pg_attribute` has put a table of that name in `public`. The declared table's
  key would make `SELECT DISTINCT attname` and `SELECT attname` one query, and over the catalog's
  rows they are not (#202). So a bare relation name that starts with `pg_` is refused, whatever the
  DDL declares, as a query's relation and as a DML target. So is a name under a system schema,
  `information_schema` or any schema starting with `pg_` (a prefix Postgres reserves). Postgres
  refuses to create a table in `pg_catalog` or `pg_toast`, and `information_schema.tables` is its
  view whatever a DDL says. Those qualifiers are never stripped: `pg_toast.t` is not the DDL's
  `t`. The rule is the prefix, not a list of one major's catalog relations. Postgres documents
  that its system relations keep the `pg_` prefix, and a list that missed a relation a later major
  adds would lower that relation against the DDL. What it costs is refusals of tables Postgres
  would find: a user's table named `pg_*` read bare (read through its schema, `public.pg_x`, it
  lowers), a temporary table of such a name (the session's temporary schema is searched first), a
  temporary table read as `pg_temp.t` (read by its bare name, it lowers), a new table a superuser
  adds to `information_schema`, and a
  query over the catalog under an inferred catalog, which
  would type the catalog's columns from the query rather than from Postgres. A `WITH` binding named
  like a catalog relation is the binding, as in Postgres. Relations no input creates, a temporary
  table or one an extension installs into `pg_catalog`, stay outside the model, as everywhere: the
  DDL is taken as the tables there are. A `search_path` that names `pg_catalog` after the user's
  schemas would let a bare `pg_*` name reach the DDL's table, and no input states one (#91).
- **A temporary relation is read in place of another of its name.** Postgres keeps a temporary
  table or view beside a relation of that name that is not temporary, and in the session that made
  it a bare name reads the temporary one. A relation is temporary where its statement says `TEMP`,
  where it is made under `pg_temp`, and, for a view, where it reads a temporary relation. Alone, it
  is read by its bare name. Beside another relation declared under that bare name, neither is
  read, and a pair that reads the name is refused: which session a query runs in is not the
  input's to say (#350). Beside a table declared under its schema (`public.p`) the two have two
  names, and each is read.
- **`ONLY` is a keyword.** In `FROM ONLY t`, `UPDATE ONLY t` or `DELETE FROM ONLY t` it leaves `t`'s
  inheritance children out. The parser once read it only in `TRUNCATE`, `ALTER TABLE` and `LOCK`,
  and elsewhere took it as a table named `ONLY` with the alias `t`, which would resolve to a table
  or CTE named `only`. It reads the marker now. Postgres reserves the word, so an unquoted `ONLY`
  as a relation name is still refused, wherever the parser may read one.
- **`ONLY` is read where the pair names the table no other way.** `ONLY t` reads the rows of `t`
  itself, and the bare `t` those of the tables that inherit from it too; an `UPDATE` or a `DELETE`
  of `ONLY t` writes the rows of `t` itself alone. The frontend has one relation for a table, so
  it cannot say how the two differ, and `DELETE FROM ONLY p` against `DELETE FROM p` is refused,
  as it always was. A pair whose every reference to the table says `ONLY`, in both statements, is
  a pair over one relation, the rows of `t` itself, whatever inherits from `t`; it is lowered as
  if the marker were not there. What the catalog says of `t` holds of that relation: a table's
  own rows meet its keys, its `NOT NULL`s and its `CHECK`s, and a `FOREIGN KEY` to `t` is to one
  of them. For a table the DDL shows another inheriting from, the catalog keeps none of these
  (see "A table another inherits from" above), and a proof that needs one is lost, nothing
  else. Refused (`read_inheritance_markers` in `src/lib.rs`):
  - `ONLY t` beside a reference to `t` without it, anywhere in the pair. The target of an `INSERT`
    is such a reference, since it cannot be written with `ONLY`, and so is a `TABLE t`, which no
    lowering reads today. Which references name one table is decided later, with the pair's
    qualifiers, so here two references are taken for one table wherever their names end alike:
    `ONLY t` beside `public.t`, beside `s.t`, beside a CTE named `t`. No resolution changes the
    last part of a name, so two references to one table are never told apart. With no child in
    the DDL the two are the same rows, and the pair is refused all the same: that no table
    inherits from `t` is the DDL's word about the tables it shows.
  - `ONLY` of a partitioned table. It holds no row of its own, so the statement reads nothing and
    writes nothing, which the frontend does not model.
  - `ONLY` of a name the DDL declares no table by: a CTE's, a view's, a table whose columns the
    reader lost.

  `t *` names `t` with the tables that inherit from it, which is what the bare `t` names, and the
  marker is dropped. `sqleq-lean` reads neither marker and refuses both, as before; the comparison
  of the two texts (`reflexive`) says nothing of a pair that holds one. A MySQL or SQLite pair has
  no such marker.
- **`DEFAULT` is a keyword.** In `UPDATE … SET a = DEFAULT`, or a `VALUES` row of an `INSERT`, it
  stands for the column's default, and is never read as a column named `default`. A cell of an
  `INSERT`'s own `VALUES` rows is read as the value the DDL gives its column (see the `INSERT`
  entry below), and refused where the DDL states no one value; a column of nothing but such
  cells is read as a column the statement leaves out. Anywhere else it is refused: an
  `UPDATE`'s `SET`, whose reduction does not model a default, an `ON CONFLICT` clause's `SET`,
  and every place Postgres does not take the keyword in.
- **The target of a `DELETE` or `UPDATE` always names the table.** A `WITH` binding of the same name
  would be inlined over it by the reduction, so `WITH t AS (…) DELETE FROM t`, which empties `t`, is
  refused rather than lowered as a filtered delete.
- **An `INSERT` is compared by the bag it adds, where what it stores is a function of the rows it
  lists, and by its rows in order where it is not.** A pair of `INSERT`s into one table reduces to
  the two bags they add (`dml::insert_pair`): bag addition is cancellative, so the final tables
  agree exactly when the added bags do. The bags are compared over the columns either statement
  writes:
  - *Which columns a statement writes* is its column list, or without one the table's first
    columns in the DDL's order, as many as its source has. That number must be in the statement's
    text (a `VALUES` row, a list of expressions, `SELECT *` from one declared table), or the pair
    is refused. A list that is not as long as its source, and a source wider than the table, are
    statements Postgres rejects, and are refused as such.
  - *Two statements with one list in one order* are compared by their sources as they stand.
    Otherwise each side's columns are put in the DDL's order, so `(id, a) VALUES (1, 2)` and
    `(a, id) VALUES (2, 1)` add the same row.
  - *A column one side writes and the other leaves out* is compared, with the value the DDL gives
    it on the side that leaves it out: NULL where the column has no default and its type is no
    domain, or its own default, written in the row in the default's place
    (`catalog::stated_default`). That is done only where the default written in a row stores what
    the default stores. Postgres reads a string literal when it parses the statement it is in, as
    the type it is coerced to: the `CREATE TABLE` for a default, the `INSERT` for a cell. So
    `DEFAULT 'now'` for a timestamp column is the time the table was made, and a time written
    without a zone is read in the zone of the session that made the table. A default is therefore
    taken where it is a number, a boolean or NULL (under a sign or a cast), a string read as a
    type whose input reads nothing but the string (an integer, a numeric, a float, a string, a
    boolean, `json`, `jsonb`, `uuid`, or an array of one of them), or a clock function. A clock
    function takes one value per statement and is read, as everywhere in the pipeline, as one
    value shared by both sides. Where the DDL states no such value (a string a date or time type
    reads, a sequence, an identity or generated column, a domain's default, a default the reader
    could not parse), the pair is refused. A `VALUES` cell `DEFAULT` is that same value, under the
    same refusal, where its column holds a value in another row. A column whose every cell is
    `DEFAULT` is a column the statement leaves out, whatever its default: Postgres writes the
    default's expression in each such cell.
  - *A column both sides leave out* is not compared. Where what it stores is fixed by the row (no
    default, a literal, a clock function, or a domain's default of those kinds), the bags say
    everything. A `nextval()` default numbers rows by *position*, whether the column has it from
    its `CREATE TABLE`, a later `SET DEFAULT`, a `SERIAL` (quoted or not), an identity column, or
    its domain's `DEFAULT`. The same two rows inserted in two orders have equal source bags and
    leave different tables. So a pair that leaves such a column out is compared by its rows in
    order, as the next entry says.

  Also refused: `DEFAULT VALUES`, and a `RETURNING` that is not the same list on both sides.
- **Where the order of an `INSERT`'s rows is part of what it does, the rows are compared in
  order, and only a source that states an order is read.** Postgres takes the rows of an
  `INSERT`'s source one at a time, and does with each what the statement says: fills the columns
  the row leaves out, checks it against the table as the rows before it left it, stores it or,
  under `ON CONFLICT`, drops it or updates the row it collides with. Two things make the order of
  the rows show in the result:
  - a column both statements leave out whose default is not a function of the row, which is
    drawn once for each row in turn: a sequence, a random value, a function the reader does not
    know;
  - an `ON CONFLICT` clause, under which a row meets the rows the statement stored before it:
    of two rows of one statement that collide, `DO NOTHING` keeps the first.

  Two statements that write the same columns of one table under the same `ON CONFLICT` and
  `RETURNING` clauses do the same with each row, whatever the columns they leave out default to.
  So if their sources yield the same rows in the same order, they leave one table and return
  the same rows. The pair is reduced to that question: each row is given its place among its
  source's rows as a first column, and the two lists are compared as bags
  (`dml::numbered`), which are equal exactly where the lists are. One row at most on both sides
  needs no place.

  The order has to be stated by the source's text. It is for a `VALUES` list an `INSERT` is given
  as it stands, whose rows Postgres takes as written, and for a `SELECT` of a list of expressions
  with no `FROM`, which yields one row at most (one that calls a set-returning function yields a
  row for each of that function's, and is not such a source). Every other source is refused here:
  a query's rows come in the order the database reads them in, and the `ORDER BY` it may end in
  is not part of the bag it is otherwise compared as
  (`tests/pairs/refusals/insert_on_conflict_from_a_sorted_query.sql` is the pair a bag would
  prove). Two `ON CONFLICT` clauses are the same where they name the same things
  (`dml::conflict_clause`): a column, a constraint and an assigned column under Postgres's
  folding of names, the target under the name each statement gives it, and a function's unquoted
  name in any case. Anything else that differs is a refusal, and so is a clause on one side only.

  Three limits. With a column drawn for each row, a column of `DEFAULT` cells is read as left out
  only where the row draws nothing else: Postgres evaluates the cells of a row in the order of
  the list and the defaults of the columns left out after them, in the order of the table's
  columns, so two draws from one sequence could number a row's two columns in two ways. A cell
  that draws for itself is such a second draw, and is not counted here because it is not lowered:
  `(a) VALUES (nextval('t_id_seq')), …` stores `(2, 1)` first where `(id, a) VALUES (DEFAULT,
  nextval('t_id_seq')), …` stores `(1, 2)`, and a call of a function that is not deterministic is
  refused wherever it stands. And under `ON CONFLICT` the question asked is more than the pair's:
  two lists of rows that differ may still leave one table (a second row that always collides with
  the first is dropped), so such a pair is equivalent and not proved, and a database on which the
  two lists differ need not be one on which the statements do. The plan says so (`left_out`), and
  a cvc5 model of it is a candidate ([CVC5.md](CVC5.md#constraints-the-plan-lacks))
  (`tests/pairs/dml/insert_on_conflict_do_nothing_row_that_always_collides.sql`). Under a clause
  the rows are also compared by their spelling, for the reason "A stored value is compared by
  `=`" gives above: the clause reads the rows it is given.
- **A trigger or rule is outside the DML reductions.** All three compare what the two statements
  write, which is what the table stores only if nothing else acts on the statement. A `BEFORE` row
  trigger rewrites or skips the row (`NEW.id := nextval(…)` makes two `INSERT`s of one bag in two
  orders store different tables), an `AFTER` or statement trigger writes other tables, and a rule
  `DO INSTEAD` runs another statement. So a `DELETE`, `UPDATE` or `INSERT` on a table a trigger or rule
  names is refused; a query reading the table is not. A rule `ON SELECT` makes the table a view, and
  the catalog leaves it unread. Raw DDL's `CREATE RULE`, which sqlparser does not parse, is read off
  its head for the table it names. The table a statement names is not the only one whose triggers
  it runs (#540): a statement on a partitioned table writes its partitions' rows and runs their
  triggers, one on a table runs those of the tables that inherit from it, and one on a partition
  runs the partitioned table's, which every partition gets. So a trigger or rule on a table counts
  for every table that `INHERITS`, `PARTITION OF`, `ATTACH PARTITION` or `ALTER TABLE … INHERIT`
  ties to it, in either direction and through any number of them, by the tables' last names; and
  where a statement that ties two tables is one the parser rejected, a trigger on any table counts
  for all of them.
- **`USING` merges columns.** `SELECT *` over `JOIN … USING (k)` has one `k` where the `ON` form has
  two, so it is refused. After a `RIGHT` or `FULL` join has merged `k`, the merged column is a
  coalesce of both sides, so a further `USING (k)` is refused rather than compared with one of them.
  A `USING (k)` whose left or right side has two `k` columns that no earlier `USING` merged is
  refused, as Postgres rejects it, rather than compared with the first. Under an inner join an
  unqualified `k` is read as the left side's column, which is the merged value only when the two
  sides are of one type: Postgres gives the merged column their common type, so over an `integer`
  and a `numeric` `k`, `k / 2` is a numeric division (#385). So an unqualified `k` is refused unless
  the two sides have one frontend type and either one declared type, as the DDL spells it, or a
  type whose `=` holds only between identical values (`INTEGER`, `BOOLEAN`, `DATE`). `c.k` names
  its side, and is read.
- **An alias's column list renames by position.** In `t AS x(b, a)`, `x.b` is `t`'s first column,
  whatever that column is called. A list shorter than the columns, on a table or a derived table,
  renames the first ones and leaves the rest their names. A list that leaves two columns with one name
  is refused.
- **A derived table without an alias has no name.** Postgres 16 and later accept one, and no
  qualifier can name it: it is bound under a name no reference spells, so a bare column resolves into
  it and a qualified one reaches past it to an enclosing table of that name, as in Postgres.
- **Parentheses in a `FROM` clause group.** `a LEFT JOIN (b JOIN c ON p) ON q` is lowered with its
  grouping, since it is not `(a LEFT JOIN b ON q) JOIN c ON p`, and the inner `ON` sees only the
  inner join's own tables. An aliased one, `(b JOIN c) AS x`, is refused.
- **A comma groups too, loosest of all.** `FROM a, b RIGHT JOIN c ON p` is `a` crossed with
  `b RIGHT JOIN c ON p`, not `(a CROSS JOIN b) RIGHT JOIN c ON p`, which keeps `c`'s rows when `a`
  is empty. Each comma item is lowered as its own join tree, and its `ON` and `USING` see only that
  tree's tables.
- **An `ORDER BY` or `DISTINCT ON` key is read as Postgres reads it.** An integer constant is a
  position in the select list, as a `GROUP BY` key is (below), and another constant an error; a
  bare name is the output column of that name, and anything else, a qualified
  name like `t.a` included, is an expression over the `FROM` clause. Output columns are named as
  Postgres names them: a quoted alias keeps its case, and an unaliased column, call, or cast of one
  is named after the column or function. A bare key that two output columns carry is refused, and
  so is one that matches no output name while an output column's name is one the frontend cannot
  tell. Above a `GROUP BY` or `DISTINCT` an input expression cannot be addressed, so such a key is
  refused unless it is the value of a select-list item. As in Postgres, the two are compared as
  lowered over the `FROM` clause, where a column is the relation instance its name resolves to and
  not the name: under `GROUP BY a`, `ORDER BY t.a` is the item `a`, while under `t AS x JOIN t AS y`
  the key `x.a` is not the item `y.a`. A key with an aggregate in it has to be written as the item
  is, and a grouped key that no item selects is refused.
- **A `GROUP BY` key that is an integer constant is a position in the select list**, and the key
  is the item there: its expression, with which a select item, `HAVING` or `ORDER BY` written as
  that expression is matched, as under `GROUP BY` of the expression itself. An integer constant is
  a literal of 32 bits, in decimal or written `0x`, `0o` or `0b`, with `_` between digits, through
  parentheses and under as many `-` as there are, which Postgres's grammar folds into it:
  `GROUP BY (1)`, `GROUP BY -(-1)` and `GROUP BY 0x1` are the first item. Postgres rejects a
  position past the end of the list, 0 or below (`-1`), one of an item with an aggregate in it, and
  every other constant written alone (`1.5`, `2147483648`, `'a'`, `NULL`, `TRUE`: a non-integer
  constant), and so does the frontend; an `ORDER BY` or `DISTINCT ON` key is read by the same rule.
  A position at or after a `*` of the select list is refused, since it counts the columns the `*`
  expands to. `GROUP BY 2 - 1`, `GROUP BY +1` and `GROUP BY 1::int` are expressions, constant
  ones.

### The rows of an array: `unnest` in a `FROM`

A call of `unnest` in a `FROM` returns one row for each position of its longest array: the arrays'
elements at that position, `NULL` where an array is shorter or is itself `NULL`, and with `WITH
ORDINALITY` the position, a `bigint` from 1. Every other table function in a `FROM` is refused.
This one is read where its arguments are *closed*: they name no column, so the call's rows are the
same rows wherever the pair writes the call. `unnest::rows` writes the relation those rows are in
the call's place before anything lowers the tree, in two cases.

- **Every argument is an `ARRAY[..]` of constants and parameters.** The rows are known, and the
  call is the `VALUES` list of them: row `i` holds element `i` of each array, `NULL` past the end
  of a shorter one, and the position as a `bigint` constant where the call is `WITH ORDINALITY`.
  An element is a literal, `$n`, a signed number, or a cast of one of these. A cast around a
  constructor converts each element, as Postgres does: `unnest(ARRAY[1, 2]::text[])` is the rows
  `(CAST(1 AS text))` and `(CAST(2 AS text))`.
- **Every argument is a parameter cast to an array type, `$n::T[]`.** The rows are whatever the
  parameter holds, so the call is a scan of a table the plan declares for it: a column
  `ordinality`, a `bigint` that is the table's key and is never `NULL`, and one column of type
  `T`, which may be `NULL`, for each array. The table is named by the call, its parameters and
  their element types with each type spelled one way, so one call is one table on both sides and
  wherever it is written, and another call is another table: another parameter, another element
  type, another number of arrays. A type modifier is part of the name, since a cast to
  `varchar(3)[]` truncates each element.

`LATERAL` before such a call says nothing, the call naming no column, and is read as its absence.

**Why the table is sound.** A proof holds over every table of the plan's schemas, and the rows
the arrays really have are one such table: their positions are distinct and none is `NULL`, and
their elements are of the stated type, since a cast that cannot make them so raises an error, and
a run that raises one is outside the claim. An array of more dimensions is flattened by Postgres,
and its elements in order are the rows. Nothing more is assumed of the table, and it is tied to
nothing else in the plan:

- not to another call that names one of the same parameters: `unnest($1::int[])` and
  `unnest($1::int[], $2::text[])` are two tables, and so are `unnest($1::int[])` and
  `unnest($1::bigint[])`;
- not to any other expression over the parameter, but for the one tie below: `cardinality($1)`
  and `$1 IS NULL` say nothing of the table's rows;
- and its positions are a key, not the numbers 1, 2, … without a gap.

Each of these ties would only narrow the tables a proof is about, so leaving one out costs proofs
and no soundness. The count of a call over two arrays against the greater of the two arrays'
counts is an equivalent pair the plan cannot decide, and `a = ANY($1::int[]) AND
cardinality($1::int[]) > 0` against `a IN (SELECT * FROM unnest($1::int[]))` is another
(`tests/pairs/unnest/membership_and_the_number_of_elements.sql`).

**The one tie: membership, where only TRUE is read.** A statement keyed by one array is written
both ways, `WHERE id = ANY($1::bigint[])` and `WHERE id IN (SELECT * FROM unnest($1::bigint[]))`.
Where the pair has the table of `unnest($n::T[])`, some `FROM` of it calling `unnest` over that
one array, `x = ANY($n::T[])` is written as `x IN` the elements of that table, in the positions
that read only whether the test is TRUE: a filter (`WHERE`, `HAVING`, a join's `ON`), the
condition of a `WHEN` in a `CASE` with no operand, which is where an `UPDATE`'s `WHERE` is read,
and an aggregate's `FILTER`, each under `AND` and `OR` only. Over the rows the array really has,
the two are one predicate there. Over an array that is not `NULL` they are one value: TRUE where
some element equals `x`, else `NULL` where `x` or an element is `NULL`, else FALSE; an array of
more dimensions included, since `ANY` ranges over every element as `unnest` flattens them. Over
a `NULL` array the first is `NULL` and the second FALSE, the call having no rows, and neither is
TRUE. So a proof of the pair so written, which holds over every table, is a proof of the pair as
it stands.

The tie is to that table and no other. The array's element type must be the call's, a modifier
included: `b = ANY($1::varchar(3)[])` compares with elements cut to three characters, which the
rows of `unnest($1::varchar[])` are not. A call over more arrays is another table, though its
first column would do (`membership_against_the_first_array_of_a_zip.sql`, an equivalent pair
left undecided). A parameter under no cast states no element type, and a row on the left
compares with rows; both are left. And wherever the value of the test is read (under a `NOT`,
as `<> ALL`, under `IS NULL`, as a select item, as the result of a `WHEN` or as an argument of a
call) `= ANY($n)` stays the symbol of the parameter it was, since there a `NULL` array shows
(`any_of_a_null_array_is_null.sql`, `membership_under_a_not_shows_a_null_array.sql`). A pair
that calls `unnest` over the array nowhere has no table, and its `= ANY` is lowered as it was.

**A call that is an item of a select list.** `SELECT a, unnest($1::int[]) FROM t` is the other
spelling of `t` joined with the call's rows, and `INSERT INTO t (a, b) SELECT unnest($1::int[]),
unnest($2::text[])` of an insert of the rows of `unnest($1::int[], $2::text[])`. Postgres
computes a list that holds set-returning calls once for each row its `SELECT` has before the
list, and returns that row once for each row of the longest call: the calls' values side by side,
`NULL` where a call has run out, and the other items again in each. Over closed arrays the calls
return the same rows for every row of the `SELECT`, and side by side those are the rows of one
call of `unnest` over all the arrays. So `unnest::lift` moves the calls of a list into that
`SELECT`'s `FROM` as one such call, each item reading its column of it under the name the item
had (`unnest` where the statement gives none), and the rule above reads the call there. The
list's rows are then the product of the `SELECT`'s rows with the call's, which is what one more
`FROM` item is where the `SELECT` computes its list row by row. Postgres expands the calls after
grouping, aggregates and window functions, and before `DISTINCT`, `ORDER BY` and `LIMIT`. So:

- a `SELECT` with a `GROUP BY` or a `HAVING`, or with an aggregate or a window function anywhere
  in its list, its `WHERE` or its `ORDER BY`, is left as it is: there the calls expand the
  grouped rows, and a product in the `FROM` would be grouped and counted with them
  (`refused_listed_call_beside_an_aggregate.sql`). An aggregate under a subquery can be the
  `SELECT`'s own, so any is taken for one, and the `ORDER BY` written after the parentheses a
  `SELECT` is in is that `SELECT`'s own
  (`refused_listed_call_in_parentheses_under_an_aggregate_key.sql`);
- `DISTINCT`, `ORDER BY` and `LIMIT` read the product as they read the expanded rows. `DISTINCT
  ON`, which picks among them, is left;
- a list with a bare `*` is left, since the `*` would read the call's columns with the `FROM`'s.

Only an item that is the call itself is moved, alone or under an alias, and only where every
such item of the list is over parameters cast to arrays, or every one over constructors. A call
inside an expression of the list, in an `ORDER BY`, over an array that names a column, or beside
a call that is left stays where it is, and a pair with a call left in an expression is refused as
it was. A `RETURNING` list and a `SET` are lists of a statement and no query's: Postgres accepts
no set-returning call in one, and the frontend refuses one there, asking the statement as it is
written, since the reduction writes those lists as a `SELECT`'s. A query within one is a query,
and a call in its list is read.

**A model over the table is a candidate.** A table and a parameter that no database gives
together make a model of the plan that is no database of the pair. The table's schema therefore
says, in `left_out`, that the plan does not hold its rows to the arrays its parameters are given,
with no number of rows that escapes it: a cvc5 model of a plan that reads such a table is not
exact, whatever the table holds ([CVC5.md](CVC5.md#constraints-the-plan-lacks)). A model over a
constructor's `VALUES` rows is a model like any other.

**The parameters are still the statement's.** The plan of a call over parameters names none of
them, and the two sides' parameter lists are compared as the statements wrote them
([below](#the-parameter-assumption-n-on-one-side-is-n-on-the-other)): a call over `$1` and `$2`
against a call over `$1` is refused as any two sides that take two lists are.

**Names.** The rows go by the names Postgres gives them: the alias and the names its column list
states; then, for a column the list does not reach, `unnest`, or the alias itself where the call
has one array; and `ordinality` for the position. Without an alias the rows are `unnest`. A name
Postgres gives two columns of one call (`unnest`, for each array of a call of several that the
alias does not name) is ambiguous there and is no column here, so a statement that writes it is
refused.

**What stays refused.** A call with an argument that names a column (`unnest(t.tags)`), which is
another array for each row; a call that mixes a constructor and a parameter, whose rows are
neither known nor one table's; an array in any other spelling (a string cast to an array type, a
function call, `NULL`), an empty `ARRAY[]` and a nested one; an element type that is not one
Postgres predefines, written bare or through `pg_catalog` (a domain, an enumeration or a row type
of the DDL is typed by the catalog's reading of that DDL, which the table's declaration does not
have), and a type with a modifier written through `pg_catalog`, where a name can be another type
(`pg_catalog.char` is the one-byte `"char"`); an alias that declares a column's type or names
more columns than the call has, both errors in Postgres; a pair lowered against the catalog
inferred from the queries alone (`--infer`), which declares no table, this one included; and a
pair written in MySQL or SQLite. A set-returning call in a select list that is not read as above
is refused as it was, but for [the shape above](#shapes-that-look-like-something-simpler) that
asks only which values the call returns.

An `INSERT` whose rows' order shows, through a column whose default is drawn for each row or an
`ON CONFLICT`, is still refused from a query over a call, in its `FROM` or in its list, as from
any source whose rows come in no stated order: the rule gives the call's rows and not the order
Postgres returns them in. And a
pair lowered under [the gather rule](#the-gather-rule-a-second-binding-for-a-caller-that-asks)
has its `VALUES` rows where the call stood before this rule looks.

The pairs are in `tests/pairs/unnest`: those the provers decide, near-misses none may prove
(each difference replayed on Postgres 17 and 18), equivalent pairs the plan cannot decide for
the ties above, and the refusals. Those of a call in a select list are named `listed_*`.

## A query that raises an error

The provers that read the IR do not model runtime errors: each assumes every operation yields a
value. So a proof from one of them says that the two queries return the same rows on every database
on which both run without an error, and nothing about which databases make one of them fail. A
stronger claim would not be well defined for Postgres, which does not fix the order in which it
evaluates a query's conditions: whether `b <> 0 AND a / b > 1` raises a division by zero depends on
the plan, not on the data. (The Lean axis states a claim of its own, about whole runs of the two
statements; see [LEAN.md](LEAN.md).)

Dates show this at the top of their range. A DATE reaches the year 5874897 and a TIMESTAMP only
294276. Compared with a timestamp, a later date orders above every finite one and below
`infinity`; cast to a timestamp, it raises an error. The frontend lowers both through one
conversion, so `d < ts` and `d::timestamp < ts` lower alike, and they do return the same rows
wherever the cast succeeds.

## A subquery's `ORDER BY` is observable

SQL does not say in what order a subquery hands its rows to the query around it. Postgres hands them
on in the order the subquery's `ORDER BY` sorted them, and documents a sorted subquery as a way to
feed an aggregate its rows in order. The frontend takes that order to be observable, as Postgres
behaves, by everything above the subquery that can see it:

- an aggregate that folds the rows in order: `string_agg`, `array_agg`, the `json*_agg` family and
  the other order-sensitive aggregates, and a sum in floating point;
- a window function, which numbers or frames the rows in the order they arrive, and
  `ARRAY(SELECT …)`, which builds its array in the order of its query's rows;
- an operation that keeps one member of a class of values `=` calls equal: `DISTINCT`, `GROUP BY`,
  a set operation other than `UNION ALL`, `min`, `max`, `range_agg` (it keeps the first or the last
  it reads, `2.0` or `2.00`);
- a row slice or `DISTINCT ON` above the subquery whose own ordering leaves the choice open:
  `SELECT id FROM (SELECT id FROM t ORDER BY id) s LIMIT 1` returns the smallest `id`, and with
  `DESC` the largest.

The lowering drops an `ORDER BY` without a slice at its own level, so it holds each of these to that
order another way. The aggregates of the first item are refused wherever they are lowered (a sum
only over a float), and so are window functions and `ARRAY(SELECT …)`: a window with an empty
`OVER ()` over a sorted subquery is refused also where both sides sort the subquery alike
([below](#an-empty-over--is-not-read-by-the-order-of-its-subquery)). A slice or `DISTINCT ON`
over a subquery whose `ORDER BY` the lowering drops is refused, unless the slice's own ordering keys
every column it returns (`DISTINCT ON` is refused regardless): rows that ordering ties are then
equal in every column it returns, and whichever it keeps, the values are the same. Which subquery
drops its `ORDER BY` is not traced, so one anywhere below the slice counts, an `IN` subquery's
included; and `normalize::strip_identical_pagination` leaves a page shared by both sides in place
over one. Last, a pair in which the lowering drops one is not taken to be one plan, so a read that
tells two members of a class apart is refused even where both sides lower alike
([above](#values-that--calls-equal-and-that-are-still-two-values)). Over the integers or text the
member kept is the only one there is, and those pairs are still proved.

When a refused pair's two sides normalize to one query, the frontend says so without lowering
anything (`reflexive`), and stripping an `ORDER BY` nothing reads is one of those normalizations
(`normalize::strip_dead_order_by`). It has no types, so it cannot tell a `max` over integers from one
over `numeric`, and keeps every subquery's `ORDER BY` wherever any of the constructs above appears.
The outermost query's own `ORDER BY` has nothing above it: it is dead, and dropped on both paths,
unless that query takes a slice or `DISTINCT ON`. Dead to the rows, that is: it still orders the
result, and whether the two sides order it alike is found before either path drops it
([above](#and-the-order-they-come-in)).

Dead means that it only orders, and two kinds of key do more. A set-returning function in a key
returns a row for each value it yields, so `ORDER BY unnest(a)` multiplies the rows. An aggregate in
a key makes a query that has no other an aggregate query: `SELECT 1 FROM t ORDER BY count(*)` is one
row. A pair with such a key is refused, and `reflexive` leaves the `ORDER BY` in place, so two sides
that differ in it are two queries (`lower::order_by_changes_rows`). Where the select list, a
`GROUP BY` or a `HAVING` aggregates already, an aggregate in the `ORDER BY` orders the groups, and
is dropped with it as before.

### An empty `OVER ()` is not read by the order of its subquery

```sql
SELECT name, row_number() OVER () AS pos, lag(name) OVER () AS prev
  FROM (SELECT name FROM ev WHERE grp IN ($1, $2) ORDER BY due) s;
```

Two queries of this shape that differ only in how the filter is spelled are refused, like every
other window call, and that is a decision (#297), not a gap. Reading the window by the subquery's
`ORDER BY` would rest on two things:

1. **That Postgres hands the subquery's order on to the window.** It does in every plan it makes
   today, and the documentation leaves the order an `OVER ()` processes its rows in unspecified.
2. **That two executions break ties alike.** Where the `ORDER BY` is not total, rows that tie on
   it arrive in an order nothing settles, and `row_number` and `lag` give them different values.
   A proof would then say the two queries agree provided two runs break ties the same way,
   which is more than is assumed of a slice [below](#a-row-slice-is-taken-as-deterministic): a
   slice that ties leave open returns rows of the table, and such a window computes values that
   are in no row.

`tests/pairs/subqueries/window_over_sorted_subquery.sql` pins the pair that reading must never
equate, the same window over the subquery sorted the other way.

## A row slice is taken as deterministic

`LIMIT 10` with no `ORDER BY`, or with one that leaves ties, does not say which rows it returns:
Postgres may return any of the candidates, and two runs may differ. The prover's `Sort` node cannot
say that. It is a function of its source — equal sources give equal slices — so two sides that take
the same slice of rows the prover can show equal are proved equal, as if the database made the same
choice both times. `DISTINCT ON` with no `ORDER BY`, or with one that leaves ties within a key,
keeps an arbitrary row per key and is read the same way (`src/lower.rs`, `apply_pagination` and
`distinct_on`). A choice a subquery's `ORDER BY` settles is not arbitrary, and is not read this way
([above](#a-subquerys-order-by-is-observable)).

That is the prover's abstraction and the standard one, and the frontend inherits it rather than
widening it; `normalize::strip_identical_pagination`, which removes a top-level `ORDER BY … LIMIT …`
identical on both sides, rests on the same reading, and is skipped where a column declares a
collation, under which equal outputs need not be ordered alike
([above](#strings-are-ordered-by-a-collation-no-input-states)). What it licenses is narrow. A proof over a slice
that ties leave open says the two sides agree whenever the database settles the ties the same way
for both — not that either returns the rows you meant. A difference in the pagination itself —
another count, offset or ordering — lowers to a different term, and goes unproved unless the two are
equal for a reason the prover can see (`LIMIT 0` is empty, `OFFSET 0` is no offset).

Both provers read a slice so. `sqleq-solver` has no other reading of a slice that keeps some of
its rows and not others. `sqleq-cvc5` computes a slice whose keys hold a key of the rows, where no
two rows tie and nothing is arbitrary, by a constant count or, in PostgreSQL, by an integer no row
changes (`LIMIT $1`); any other slice it takes for the same function where the other side has the
same slice, the same keys and counts, of a source it proves to return the same bag. The two are
then one table that may hold any rows the source's keys and `NOT NULL` columns allow
(`src/opaque.rs`, [CVC5.md](CVC5.md#a-row-slice-with-no-term)). A database `sqleq-cvc5` finds
over that table is a candidate and no counterexample, the table being held to none of the rows a
slice returns.

A pair in SQLite is not read this way. There a slice that ties leave open is refused, because
SQLite settles the ties of two queries over the same rows in two ways on a database of four rows
([below](#a-limit-in-sqlite)).

One difference in the ordering is no difference in the slice, and is not written into the term: a
sort key that cannot order two rows the slice reads (`lower::DeadKeys`). The slice is the same
slice without such a key, whatever the database does with ties, so this asks nothing more of the
reading above. Two cases are recognised, both on the lowered source of a plain select, where every
name is already resolved:

- **A key the filter holds to one value.** The `WHERE` has a conjunct `column = constant` (a
  literal or a parameter, either way round) and the key is that column. Every row the slice reads
  passed the conjunct, so any two are equal in the column under the type's `=`, which is the
  equality of the order `ORDER BY` sorts by: they tie on the key, and the next key decides as if
  this one were not written. `WHERE tenant = $1 … ORDER BY tenant, ready_at LIMIT 10` is
  `ORDER BY ready_at LIMIT 10`. For strings this rests on `=` being identity, which every plan
  already assumes ([above](#strings-are-ordered-by-a-collation-no-input-states)).
- **Every key after a key of the table.** The select reads one table and nothing else, and the keys
  kept so far, with the columns the filter holds to one value, contain a key of that table whose
  columns are all `NOT NULL`. No two rows tie on those, so no later key is ever asked. `ORDER BY
  id, ready_at LIMIT 10` over a table keyed by `id` is `ORDER BY id LIMIT 10`.

Everything else keeps its keys, and its place in the clause: an expression, a column the filter
bounds or equates under an `OR`, to another column or to a call (a function may be volatile), a
tiebreak after a column that is no key (`ORDER BY ready_at` against `ORDER BY ready_at, id`: the
second is one of the answers the first may give, not the same slice), a unique column that may be
NULL, and any key over a join, a grouping, a `DISTINCT` or a derived table. A pair in MySQL or
in SQLite is not read this way.

### The first row of a sorted column is its extremum

One slice is not written as a slice at all (issue #415). A scalar subquery that reads the first
row of its own sorted column, `(SELECT e FROM … ORDER BY e LIMIT 1)`, is the least `e` of the rows
it sorts, and is lowered as `(SELECT min(e) FROM …)`; under `ORDER BY e DESC` it is the greatest,
and is lowered as `max(e)` (`lower::first_row_as_extremum`). No prover reads a `Sort` with a count,
and the aggregate says the same value without one. This asks nothing of how ties are settled, as
the reading above does: the rows that tie on `e` are equal in it under the type's `=`, which is as
far as any plan tells two values apart
([above](#values-that--calls-equal-and-that-are-still-two-values)), so whichever of them the
database keeps, the value is the same. It holds under these conditions, and the slice stays a
slice without them:

- **Only under a scalar subquery.** A slice of no row and an aggregation's one row of NULL are two
  relations and one scalar, NULL. Under `EXISTS` or `IN`, or in a `FROM`, nothing is changed.
- **One row, from the top:** a literal `LIMIT 1` and no `OFFSET`; no `FETCH`, and no count that is
  a parameter.
- **The first key written is the one output column,** by name, alias or position, after the keys
  that order nothing are gone (above): `WHERE tenant = $1 … ORDER BY tenant, e` is `ORDER BY e`.
  Keys after it choose among rows with one `e`. A key before it that does order rows makes another
  query, whose first row need not hold the least `e`.
- **NULLs sort last, or there are none.** `min` and `max` skip NULLs. A slice that sorts them last
  reads one only when there is nothing else to read, where the aggregate is NULL too. Sorted first
  (`NULLS FIRST`, and `DESC` with nothing said) a NULL is the row read, so that order is taken only
  when no row sorted has one: a top-level conjunct of the `WHERE` is `e IS NOT NULL`, or `e` is a
  column declared `NOT NULL` of the one table the select reads (not of a join, whose outer side
  pads it). The aggregate is lowered without that `IS NOT NULL`, which filters nothing it reads.
- **`e` is computed row by row,** at a level with no `DISTINCT`, `GROUP BY`, `HAVING`, aggregate,
  window function or set-returning function.

The order `ORDER BY` sorts by is the type's default one, the one `min` and `max` compare by: a key
with a `COLLATE` or a `USING` is refused before this. The aggregate is not built from parts. It is
lowered from the statement itself with its select item and clauses changed, so it is the plan the
frontend writes for `min(e)`, or the slice is left as it was: a type the frontend takes no `min`
over is not rewritten.

Beside it, a `FROM`-less row of scalar subqueries that each aggregate one and the same source with
no `GROUP BY` is lowered as the one aggregation with the functions side by side
(`lower::row_of_aggregates`): `SELECT (SELECT min(a) FROM t WHERE p), (SELECT max(b) FROM t WHERE
p)` is `SELECT min(a), max(b) FROM t WHERE p`. An aggregation with no keys returns exactly one row
whatever its source holds, so each subquery is that row's value and never the NULL of no row, and
the row around them is one row of those values; the one aggregation computes the same functions
over the same rows. It is taken only where no enclosing row is in scope (the statement itself, a
CTE, a derived table that is not `LATERAL`), and only where the sources are one lowered relation,
node for node: two filters that differ in a parameter are two sources. A pair in MySQL is read
by neither rule. One in SQLite is read by the first, with SQLite's placement of NULLs
([below](#a-limit-in-sqlite)), and not by the second.

## A row lock is part of the query, and its place is part of the lock

The provers evaluate one query on one database state, with no other transaction running. There a
row-locking clause (`FOR UPDATE`, `FOR SHARE`, with `NOWAIT` or `SKIP LOCKED`) does nothing: no
row is locked by anyone else. Under concurrency it does: `SKIP LOCKED` changes which rows come
back, `NOWAIT` turns a wait into an error, and a lock taken is one another session waits on. So
the clauses are compared before lowering and never lowered: `normalize::strip_identical_locks`
drops them when both sides carry exactly the same clauses on the query nodes at the same
positions, and a pair with any other is refused (`row-locking clause … not identical on both
sides`). Identical clauses in identical places are taken to lock the same rows, the assumption a
shared slice is read under [above](#a-row-slice-is-taken-as-deterministic).

**The same locked subquery in another place is the same lock** (#211). A queue statement picks
its rows with a locked subquery, and is written with that subquery under `IN` or as a derived
table it joins:

```sql
DELETE FROM q WHERE id IN (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED);
DELETE FROM q USING (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED) AS v
 WHERE q.id = v.id;
```

The clause is on another query node on each side, so the rule above leaves it. A second rule,
`normalize::strip_locks_on_equal_subqueries`, drops the clauses of a pair whose two sides carry
them on the same subqueries, as many times. A subquery is compared by the plan it lowers to on its
own, with its clause set aside and nothing around it. Two that lower to one plan are one query to
every prover, whatever their aliases are called (the select list of an `EXISTS` is left out of
the comparison: `EXISTS (SELECT $1 …)` is `EXISTS (SELECT 1 …)`). One that lowers with nothing
around it reads nothing of its statement, so it returns the same rows wherever it is written.
What is assumed is that it also locks, and skips, the same rows there, which PostgreSQL 17 bears
out on the pair above: both forms delete `2,4` of five ready rows, and `4,6` while another
session holds a lock on row 2. The same holds with the subquery in a `WITH`, and for an `UPDATE`
that reads it as `id = (…)` against one that joins it. That the subquery's rows are fixed at all
when it has a `LIMIT` and no `ORDER BY` is the assumption a slice is already read under
[above](#a-row-slice-is-taken-as-deterministic), not a new one.

The rule reads only this much, and a pair with anything else stays refused:

- a clause on the statement's own query (`SELECT … FOR UPDATE`) is not on a subquery: it is the
  moved lock below;
- a clause with an `OF` list names an alias, and two subqueries of one plan may give that name to
  two tables;
- `NOWAIT` raises or not by whether the subquery is run at all, which an `IN` over no row and a
  join may answer differently;
- a subquery that reads a column of the statement around it, or holds another locked subquery,
  has no plan of its own to compare;
- a subquery locked on one side only, under another strength or wait, or beside another filter,
  order or count, is not the other side's.

**A lock that moves is not the same lock** (#220). These two return the same rows on a database
no one else writes to, and with both clauses taken out they are proved:

```sql
SELECT t.id, t.s, r.v FROM t JOIN r ON t.k = r.k WHERE t.id = $1 FOR UPDATE OF t;
WITH c AS (SELECT * FROM t WHERE id = $1 FOR UPDATE)
SELECT c.id, c.s, r.v FROM c JOIN r ON c.k = r.k;
```

PostgreSQL 17 tells them apart under its default `READ COMMITTED`:

- **A concurrent update of the join column.** While another transaction moves the row's `k` from
  1 to 2 and commits, each query waits for the row lock and then re-checks the row's new version.
  The first re-evaluates the join with the `r` row it had already joined, and returns nothing. The
  second re-checks only `id = $1` inside the CTE, and the join outside it then finds the `r` row
  for the new `k`: one row.
- **A row the join drops.** The second locks the `t` row whether or not it has a partner in `r`,
  because the CTE is evaluated before the join; the first locks only rows the join keeps. Another
  session's `FOR UPDATE NOWAIT` on that row fails against one and not the other.

So the pair is refused, and `tests/pairs/locking/lock_moved_into_a_cte.sql` pins it. Accepting it
would mean a proof no longer speaks of what a query does beside other transactions, which is what
a lock clause is written for.

**Beside a `WITH` binding that writes, a lock does something on a quiet database too.** A clause
skips a row its own statement has written by the time the clause reaches the row, and when a
binding that writes is run is the executor's choice: once the query around it is done, if the
query never reads it, and earlier if something does. Over `t = {(1, 10, 1)}`, on PostgreSQL 17.11
and 18.7:

```sql
WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id)
SELECT t.id FROM t WHERE t.b = 1 FOR UPDATE;                                   -- 1
WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id)
SELECT t.id FROM t WHERE t.b = 1 AND (SELECT count(*) FROM w) >= 0 FOR UPDATE; -- no row
```

The two carry one clause in one place, and with it set aside they are one query to every prover,
since the added condition is true of every row. So a statement with a binding that writes is
refused with a lock clause anywhere in it, a subquery or another binding included
(`tests/pairs/locking/lock_beside_a_binding_that_writes.sql`).

## The parameter assumption: `$N` on one side is `$N` on the other

Everything else in this document is the frontend declining to lower what it cannot lower faithfully,
or, in the section above, reading a slice the way the prover does. This section is the other place
it **assumes**, and the one where the fact it needs is not in the input at all.

A parameterized pair arrives as two SQL strings with `$1, $2, …` in them, and a schema. The frontend
lowers `$N` to a single shared symbol `qpN` — one value per execution, the same value everywhere it
appears and the same on both sides — so the question the prover is handed is **index binding**: *for
every value of `qp1, qp2, …`, do the two queries agree?* NULL is one of those values: a parameter
may be bound to NULL, no prover assumes it is not, and `sqleq-fuzz` binds one
([`docs/fuzz.md`](fuzz.md#a-parameter-may-be-null)).

What the caller means is **intended binding**: `$1` on the left is whichever placeholder on the
right the application fills from the same value. The two coincide exactly when both sides were
numbered from the same call site. A rewrite that drops, adds, or reorders a placeholder renumbers
every placeholder after it — and then `$2` on the left and `$2` on the right are two *different*
application values that the frontend has collapsed into one symbol. Collapsing them makes the prover
check only the diagonal of the space the real question ranges over, and report that as a general
proof. This is a soundness hole of the frontend's own — neither a lowering bug nor an abstraction it
shares with the prover — and it cannot be closed here: a parameter mapping exists only in the
application, and the frontend never sees the call site.

So the frontend assumes the identity mapping and reports the misalignments it can detect, as
`parameter-misaligned` with a sub-reason (`src/params.rs`):

* **`arity`** — the two sides mention different sets of `$N`, *and* share at least one. Exact, no
  heuristics. The overlap condition is not a weakening: when no index occurs on both sides, index
  binding quantifies the two queries over *independent* values, which is a **stronger** statement
  than any correspondence the caller could have meant, so it can only fail to prove something true.
  That is what `LIMIT $1 OFFSET $2` against a side with no parameters is — the shape the crate's
  `a_parameter_is_a_count` test pins, and the broad rule would refuse it wrongly. Overlap is what
  turns a difference into a hazard, because a shared index is the one thing a renumbering would have
  moved.
* **`order`** — the same set on both sides, but some `$k` is compared against a disjoint set of base
  columns on the two sides. Read off inference's own attribution, not off the SQL text. **Best
  effort.**
* **`shape`** — some `$k` is a cell of an `INSERT`'s `VALUES` row on one side and an array on the
  other: an argument of `unnest`, or a parameter cast to an array type. Syntactic, and raised
  before any other refusal: no value is both, so the pair is two questions under index binding,
  whatever else the frontend could lower.
  [The gather rule](#the-gather-rule-a-second-binding-for-a-caller-that-asks) below is the one
  other reading it has of such a pair.

`arity` is syntactic, so it has a verdict even on a pair type inference cannot get through — and
there the two refusals are not independent. Identifying `$k` across two queries that number their
placeholders differently puts two unrelated application values in one type class, and the `type
conflict` that falls out is one this frontend's own assumption manufactured. So: **a misalignment
outranks any refusal it could have manufactured, and yields to any refusal it could not.**

Which is which is decided by a counterfactual, not a guess: the second query's parameters are
renumbered clear of the first's (`infer::split_params`) and the pair is put through the same stages
again. Renumbering drops exactly one thing — the identification of the two queries' `$N` — and keeps
everything else, including the single union-find spanning the pair for *columns*, so a disagreement
inside one query or between the two queries' column evidence survives it and is still reported as
the conflict it is.

The rule applies at both gates the held verdict creates, because both can be manufactured:

* **inference** (`params::root_cause`) — a `type conflict` at a parameter that is not itself wrong.
* **lowering** (`params::root_cause_lowered`) — a refusal whose message names an inferred *type*.
  The clearest is the `LIMIT`/`OFFSET` count guard: a pair comparing `is_deleted = $4 LIMIT $5`
  against `is_deleted = false LIMIT $4` puts a boolean filter value and a row count in one type
  class under index binding, and the count comes out `BOOLEAN`. Refusals about a *construct* are
  the rest, and they all yield: no renumbering invents or removes a window function. The
  counterfactual is a real re-run rather than a list of type-dependent guards, so it cannot go stale
  when the next one is added.

None of this changes a verdict, since the pair is refused either way; it decides only which fact
the caller is handed first, and so which bucket the row is counted in.

**The detection is not complete. A misalignment it misses can yield a `proved` verdict for a pair
that is not equivalent under the binding the caller intended.** `order` has evidence only where a
parameter meets a column under a comparison, and it fires only when both sides' evidence is
non-empty and disjoint. A permutation between two columns of the *same inferred type*, in positions
the walk cannot tell apart, leaves no trace: the role sets coincide or are empty, the pair lowers,
and it may prove. Inference catches the differently-typed version of this incidentally — one
union-find is shared across the pair, so a parameter unified with an `INTEGER` column on one side
and a `VARCHAR` column on the other is a `type conflict` refusal — which is exactly why what remains
is the same-type case. That still holds with the precedence rule above: a permutation of *equal*
sets never fires `arity`, so nothing is there to outrank the conflict, and the pair is refused by
inference exactly as it was.

Two consequences worth stating plainly:

* A `proved` verdict on a parameterized pair is a claim about **index binding**. It is a claim
  about the caller's pair only insofar as the caller's mapping is the identity.
* This is not hypothetical. The check was added after a real rewrite pair came out proved: one
  side carried more placeholders than the other, the two shared the lowest indices, and the shared
  `$1` stood for a different application value on each side. Such a pair now reports
  `parameter-misaligned: arity` and is never lowered. `tests/pairs/params/arity_misaligned.sql`
  pins that refusal on a small pair of the same kind, with a witness that separates its two sides.

### What the check costs, and what it does not

The check only ever refuses, so it can move a pair out of the emitted set and never into it. Three
properties follow, and they are arguments rather than counts:

* **It is raised last.** A construct the frontend cannot lower still outranks a misalignment, so the
  bucket holds pairs nothing else would have refused: it measures the exposure of this gap rather
  than relabelling refusals that were already there.
* **It needs no `sqleq-fuzz` cross-check.** It changes no lowering, only withholds one, so nothing
  new reaches the prover.
* **`order` firing rarely is not evidence of absence.** It sees only a permutation that leaves role
  evidence on both sides. A permutation between columns of one type, in positions the walk cannot
  tell apart, leaves none, which is the hole above.

There is also an ordering hazard worth naming, because it bit once: the `$N` sets must be
snapshotted **before** the equivalence-preserving normalizations, not read off the trees they leave
behind (`params::mentioned`). `strip_identical_pagination` deletes a `LIMIT` the two sides share and
is pair-level, so on one pair it took query A's only `$4` and left the two inside query B's `UNION
ALL` — firing `arity` on a pair whose two texts both mention `$1..$4`, a misalignment the frontend had
manufactured itself.

### Why it is a refusal and not a refutation

The cost is paid in the same direction as every other refusal here. `arity` is exact, so its cost is
pairs whose extra `$3` occurs solely as `SELECT $3` inside an `EXISTS` where nothing observes it —
genuinely equivalent, refused because *equivalent* is not something the check is in a position to
know. One refinement that would keep those benign rows is tempting and wrong: "the orphan indices
all sit above every shared index, so dropping them cannot have renumbered the shared ones" also
readmits the false proof above, whose orphans all sit above the shared indices. It is exactly wrong
on the one case that matters. `order` can likewise fire on a legitimate rewrite that moves a
comparison onto a join partner (`a.id = $1 AND a.id = b.a_id` against `b.a_id = $1` has genuinely
disjoint role sets). Both lose proofs; neither invents one.

`parameter-misaligned` is deliberately **not** a claim of non-equivalence, even though a renumbered
pair usually is non-equivalent under index binding. The benign rows above are the counterexample to
that shortcut. Misalignment is evidence about the *question*, not about the answer, so it gets its
own reason and its own bucket in every harness that reports refusals.

### The gather rule: a second binding, for a caller that asks

One family of pairs has no meaning under index binding at all:

```sql
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (a, b) SELECT u.a, u.b FROM unnest($1::int[], $2::text[]) AS u (a, b) WHERE u.a > 0;
```

`$1` is one value on the first side and an array on the second, so no value of `qp1` is what both
statements run with, and the pair is refused (`parameter-misaligned`, sub-reason `shape`). The
**gather rule** relates the two sides another way: the `unnest` side's array `$j` is column `j` of
the `VALUES` rows, in row order. It is the binding the Lean axis proves under
([`docs/LEAN.md`](LEAN.md)) and `sqleq-fuzz` tests under, and like index binding it is a fixed
assumption about the caller and never one solved for from the pair: it is read off the `VALUES`
rows and the arguments of the one call of `unnest`, and not off what the `unnest` side does with
the rows.

Asked to (`sqleq-frontend --gather`, `sqleq::gathering` in the library), the frontend lowers such a
pair under the rule (`src/gather.rs`). It writes the `VALUES` rows where the call of `unnest`
stands, each cell cast to the element type of its array, in the `VALUES` side's parameters:

```sql
INSERT INTO t (a, b) SELECT u.a, u.b FROM (VALUES ($1, $2), ($3, $4)) AS u (a, b) WHERE u.a > 0;
```

and lowers the pair that makes as it lowers any two `INSERT`s, under every rule above. The plan
says `"binding": "gather"`. A pair the rule does not bind is refused as it was, with the reason
after its own.

**What a proof of such a plan says** is that the two statements store and return the same *given
the arrays the rule gathers*. That is not the pair with `$N` bound alike, and nothing may read it
as that:

* **Only where asked.** A caller that does not ask gets the refusal it always got. A reader that
  does not know the field would take a proof of the plan for a proof of the pair.
* **Every reader of a plan reads the field or refuses the plan** (`ir::binding`): a name this build
  has not is an error, and so is a field that is no name. `sqleq-solver` and `sqleq-cvc5` echo the
  binding on each row they answer, and `sqleq-check` counts a proof, or a model, only from a row
  that echoes the binding of the plan it handed over.
* **Words of their own.** On such a plan a prover's proof is `proved-gather` or
  `proved-literal-gather`, and the frontend's words are `emit-gather` and `emit-reflexive-gather`.
  None is `proved`, `emit` or `emit-reflexive`, under any policy.
* **A cross-check, and evidence for nothing.** The provers' claim is of every database on which
  both statements run without an error, as everywhere in this document; Lean's theorem is of every
  run, an error included. The two are not one claim, so a prover's word under the rule decides no
  `--portfolio` verdict and stands for no pinned truth: `equivalent-gather` rests on Lean's proof
  alone. It is a claim all the same. Beside a `sqleq-fuzz` counterexample under the rule
  (`counterexample-gather`) or a cvc5 model of the same plan it is an alarm, and on a pair pinned
  not equivalent under a gather binding it fails the run as any false proof does.

**What the rule binds** is `docs/LEAN.md`'s conditions, kept because each is where the two sides
would otherwise treat one value in two ways:

* *Cells.* A `VALUES` cell is `$n`, `$n` cast to its column's base type, or `NULL`. A cell that
  generates or computes its value is not bound: Lean proves such a pair under a weaker claim
  (`proved-gather-generated`, `proved-gather-computed`), in which the arrays carry what the cells
  evaluated to, and that is not a relation between the two statements' parameters.
* *Columns.* The `VALUES` side's column `j` is stored in the `j`-th column of its list, or without
  a list in the table's `j`-th column as the DDL declares them: the reading of *which columns a
  statement writes* that a pair of `INSERT`s gets [above](#shapes-that-look-like-something-simpler).
* *Types.* Each argument of the call is `$j::T[]`, and `T` is the base type of the column the
  `VALUES` side stores its column `j` in, or one that holds every value of it (`int8` for `int4`
  and `int2`, `int4` for `int2`, `text` and `varchar` for each other). The array then holds the
  cells' values exactly, and the element cast back to the column is the value the `VALUES` side
  stores. No modifier on a cast, which truncates where an assignment raises; no column of an
  array type, which `unnest` flattens, or of a row type, which it spreads over columns.
* *Placement.* `$n` sits in column `(n − 1) mod k` of the `VALUES` rows, no number goes unused,
  and neither statement has a parameter anywhere else: a `$N` in a tail is numbered for one side.
  The arguments are `$1..$k` in order, in one call of `unnest` in a `FROM`, with no
  `WITH ORDINALITY`.

It is narrower than Lean's reader in what it asks of the `VALUES` side (no cast through a string
type), and wider in one thing: the `unnest` side may be any query over the call,
which is where a prover has something to prove. Where that side is `SELECT * FROM unnest(…)` and
nothing else, the bound source is the `VALUES` list itself, whose rows come in the order written,
as the rule says the arrays' do. Any other query over the call is a query, whose rows come in no
stated order: under `ON CONFLICT`, or beside a column drawn for each row, such a pair stays refused
by the rule on an `INSERT`'s order above.

The rule is stated of PostgreSQL. A pair in another dialect is never lowered under it.

## A pair written in MySQL

Everything above is about a pair as PostgreSQL 17 reads it. `--dialect mysql`, or a pair file headed
`-- dialect: mysql`, asks the other question: are the two queries equivalent **as MySQL reads
them**. The answer is about one server and one configuration, and about no other:

* MySQL 8.4 under its default `sql_mode`;
* every string in the collation `utf8mb4_0900_bin`, so that `=` on strings is identity and their
  order is that of the code points. Under MySQL's own default collation `'a' = 'A'` holds, and a
  proof made here says nothing about a database that uses it;
* table names matched exactly (`lower_case_table_names = 0`).

That is the server `sqleq-fuzz --engine mysql` runs a pair on ([fuzz.md](fuzz.md#the-mysql-engine)),
and `sqleq-check` picks that engine for a pair written in MySQL, and for no other. It also reads
which engine answered: `sqleq-fuzz` says so on its `engine:` line, and an answer that names another
engine than the pair's, or none for a MySQL pair, is an `error` and no verdict. A `sqleq-fuzz` from
before the MySQL engine took its name for DuckDB's, and its verdict is about DuckDB.

### Sound by refusal, twice

There is no second lowering. A pair written in MySQL goes through the PostgreSQL lowering, and only
where the two dialects give the text one meaning. That is decided by two lists of what is read
(`src/mysql.rs`), not by a list of what is refused, so a construct nobody thought of is refused:

1. **Before the lowering, the text.** It is cut into tokens, and a token is read only if MySQL and
   the parser are known to cut it alike: names and keywords, plain numbers, strings without a
   backslash, the comparison signs and `<=>`, `+`, `-`, `*`, `/`, `%`, parentheses, `.`, `,` and `;`. A number is one
   of no more digits than a `DECIMAL` holds (65, and 30 after the point: a longer one is a value no
   column and no result of MySQL holds, kept to 81 digits while MySQL computes on it and cut past
   that), not a whole number from 2^63 up to 2^64, which MySQL reads as unsigned, and with no name
   right after it (`1e` is one name to MySQL, and a number and its alias to the parser). Then the
   statement is parsed with sqlparser's MySQL grammar and admitted node by node: `CREATE TABLE` over the
   integer types, `VARCHAR(n)`, `TEXT`, `DATE`, `DATETIME` and `DECIMAL`, with `NOT NULL`,
   `PRIMARY KEY`, `UNIQUE`, indexes over columns, `CHECK` ([below](#check-in-mysql)) and
   `FOREIGN KEY` ([below](#foreign-key-in-mysql)); and
   `SELECT` over joins, `WHERE`,
   `GROUP BY`, `HAVING`, `UNION`, `INTERSECT` and `EXCEPT`, `ORDER BY` with `LIMIT`, `WITH`,
   subqueries, the comparisons, `AND`, `OR`, `NOT`, `IS NULL`, `BETWEEN`, `IN`, `EXISTS`, `LIKE`,
   `CASE`, `COALESCE`, `+`, `-`, `*`, `/`, `DIV`, `%`, `MOD` and `ROUND`, the typed literals `DATE '…'`
   and `TIMESTAMP '…'`, the date functions `DATEDIFF`, `DATE`, `DATE_ADD`, `DATE_SUB`, `ADDDATE`
   and `SUBDATE` and `± INTERVAL n DAY`, and the aggregates `COUNT`, `SUM`, `MIN`, `MAX` and
   `AVG`, which it writes as `SUM` over `COUNT`. Seven spellings only
   MySQL has are read as the ones both dialects have: `IFNULL`, `IF`, `ISNULL`, `<=>`, `CONCAT`,
   `JOIN` without `ON` and `LIMIT a, b`; a condition where a value is read, or a value where a
   condition is, is written out as the plan states it; and so is a date written out in a string
   where it is compared with a date, or moved by days (the first table below).
2. **After the lowering, the plan.** The plan the provers are about to read is walked with a type
   for every expression: a value of one of four kinds (a number, a string, a date, a date and
   time), or a condition. It is admitted only if every operation in it is one MySQL computes as the
   plan says: a comparison between two values of one kind in which no conversion MySQL may make
   changes either of them (the paragraphs below), `+` and `-` over numbers whose result a
   `DECIMAL` holds, `*` over two integers, `CONCAT` over strings whose result MySQL holds, a
   condition where a condition is read, and no conversion the query does not spell.

   Five things the plan does not state are followed beside the kind, because MySQL acts on them.
   One is how many digits a decimal may have: of a column, the widest `DECIMAL` the pair declares;
   of a sum or a difference, one more than its operands; of `SUM`, 22 more. One is the scale of a
   number, the digits it is declared with after the point: 0 for an integer, the larger of the two
   for a sum, a `CASE` or a `COALESCE`, and unknown for a decimal column where the pair declares
   `DECIMAL`s of two scales. One is the digits of a second a date and time keeps: those of its
   `DATETIME(n)`, and unknown for a column where the pair declares two. One is whether a date
   may come from a `DATE` or `DATETIME` column, and from one declared `NOT NULL`. The last is how
   many characters a string may have, and how many where MySQL may compute it before it reads a
   row: the length of a string the query spells, the longest string column of the pair for what a
   subquery returns (65,535 characters where one is a `TEXT`, which holds that many bytes), nothing
   for a column of a table. The plan names a column by its position and
   the walk does not follow positions, so it takes every decimal in reach of an expression to be
   the widest one there, every date to be of such a column if one is in reach, and every string
   to be the longest there. That refuses more than it must, and never less.

   The scale is followed because of how MySQL runs a comparison. Where it compares two values it
   compares the numbers they are. Where it joins on `a = b` by hashing, or looks `a` up among the
   rows of a subquery (`IN`, and an `EXISTS` it turns into one), it first brings both to one type,
   a `DECIMAL` of the larger precision and the larger scale of the two, and a value that type
   does not hold is cut to the nearest it does: an `INT` and a `DECIMAL(10,2)` meet at
   `DECIMAL(10,2)`, where 123456789 is 99999999.99, and the two join. Which of the two ways a
   query is run is the optimizer's choice, so the walk does not ask where the comparison stands.
   Two numbers of one scale fit the common type whatever their precisions, so two numbers that
   are not constants are compared where both are of one known scale.

   A constant is converted too, where MySQL reads the column it is compared with off a key: for
   a lookup, for a range, for the least or the greatest value under a bound, for one row of each
   group. Several of those paths keep the converted constant where the conversion changed it.
   Over `n INT, KEY (n)`, `SELECT MAX(n) … WHERE n BETWEEN 1.5 AND 2.5` is NULL where a row has
   2, and with `n >= 1.5 AND n <= 2.5` it is 2. Over `s VARCHAR(5), KEY (g, s)`,
   `SELECT DISTINCT g … WHERE s IN ('abcdefgh', 'b')` returns nothing where rows have `'b'`. Over
   `x DATETIME, KEY (x)`, `x = TIMESTAMP '2020-01-01 00:00:00.5'` finds the row of `00:00:01`.
   So a constant is compared with a column only where every column of that kind in the pair holds
   it as written: a whole number of fewer digits than the narrowest integer type's largest value
   has (9 for an `INT`, 2 for a `TINYINT`), a decimal within the digits of every `DECIMAL`
   before the point and after it, a string no longer than the shortest `VARCHAR`, a date and
   time with no more digits of a second than the column keeps. The same holds of the pattern of
   `LIKE`. A constant is what MySQL computes before it runs the query: a literal, an operation
   over constants, and `(SELECT x)` with no `FROM`, which MySQL replaces by `x`. What it puts in
   the place of any other subquery that reads no table is not followed, and a comparison over
   one is refused. A value the query computes from a column (`n + 0`, `COALESCE(n, 0)`, a
   subquery over a table) is in no key, and MySQL compares it with a constant as the two values.

   A string has more constants than those. MySQL runs a subquery that names no column of the
   queries around it once, and from there on its value is a constant too; and it reads the query
   of a derived table in the table's place, so a column of `(SELECT g, s, 'abcdefgh' AS c FROM k) d`
   is the string that query spells. Over `s VARCHAR(3), KEY (g, s)`, both
   `SELECT DISTINCT g … WHERE s IN ((SELECT w FROM e WHERE id = 3), 'abd')` and
   `SELECT DISTINCT d.g FROM (…) d WHERE d.s IN (d.c, 'abd')` return nothing where a row has
   `'abd'` and the other string is longer than three characters: MySQL cuts it to the key's
   length as it does a literal. The plan has a subquery in the first and two columns in the
   second. So the walk follows, for every string, the characters it may have where MySQL may
   compute it once, through the columns of the queries above it, and compares such a string with
   a column only where no `VARCHAR` of the pair is shorter (a `TEXT` counts as one of the 16,383
   characters it holds whatever they are). Every subquery counts as run once,
   and a `CASE` or a `COALESCE` as the longest of its results. Numbers and dates need no such
   rule: a `DECIMAL` or an integer past the key's type is compared as the number it is on these
   paths, and two decimals or two dates and times of different digits are refused above.

   An index says nothing of the rows, and is read past. One over an expression
   (`KEY ((a + 1))`) is not: MySQL reads that expression in a query off the key, as a stored
   column of the key's type, where the plan has a value the query computes. A table with a key
   over anything but its columns is refused.

   Two dates and times that are not constants are compared where both keep one known number of
   digits of a second: MySQL rounds a `DATETIME(6)` that a subquery returns to the digits of the
   `DATETIME` key it looks it up by.

   The zero date `0000-00-00` is a value of this dialect's databases: `INSERT IGNORE` stores it
   in any `DATE` or `DATETIME` column under the default `sql_mode`, a date moved a little before
   `0001-01-01` is one, and the plan's dates have room for it as the least of them. A date moved
   by days is held to the rules of a column's date below, but one: where it is NULL is the
   function's own (MySQL's `DATE_ADD` is NULL past `9999-12-31`), so `IS NULL` of it is read
   whatever its arguments are declared. The zero date MySQL computes, of a date moved to a day
   before `0001-01-01`, equals the one a column holds and is not it to `DATEDIFF` and `DATE_ADD`:
   of one they return a number and a date, of the other NULL, and where MySQL writes the computed
   one into a table of its own (a `UNION`, a derived table it does not merge) it becomes the
   other. A date moved forward gets there too: a plain `INSERT` stores `'0000-01-01'` under the
   default `sql_mode`, and `ADDDATE` of it by one day is the zero date. So the check follows
   whether a date may have been moved by days, either way, through derived tables and set
   operations, and refuses those two of it. MySQL reads the zero date as a date except in three places, and all
   three are refused. `IS NULL` finds it in a column declared `NOT NULL`. Where a scalar subquery
   returns it into an expression the expression reads NULL: `d = (SELECT MIN(d) FROM t)` finds no
   row where the least `d` is the zero date, though the same subquery joined, or under `IN`,
   finds it. And where `MIN` or `MAX` takes it, a comparison of what a `CASE` or `COALESCE`
   returns of that value reads NULL on some of MySQL's paths: `HAVING CASE WHEN TRUE THEN MIN(d)
   END < DATE '2000-01-01'` holds of no group whose least `d` is the zero date, though the
   aggregate compared as it is, and the `CASE` as a select item, read the date. MySQL moves a
   comparison on a derived table into the query under it, so the same holds through derived
   tables and `WITH` queries, and grouped, the answer differs with the table's keys. The check
   follows whether a date may be such an aggregate's value, through derived tables and set
   operations, and refuses a `CASE` or `COALESCE` that returns one, and so an `IF` or `IFNULL`,
   which the dialect reads as them. A `CASE` over a column is read.

   Two of MySQL's optimizations return other rows than the query says, and what they apply to is
   refused. MySQL merges a derived table or a `WITH` query into the query around it where the
   query neither groups nor removes duplicates, has no `LIMIT`, is no set operation and reads a
   table, and folds what it
   can of a column of it to a constant: `1 + 1`, `-1`, `COALESCE(1, 2)`, `n IS NULL` of a
   `NOT NULL` `n`. On a row an outer join fills with NULL it then reads that constant, not NULL,
   in `WHERE`, in `HAVING`, in the `ON` of a later join, in `IN` and in `EXISTS`:
   `t LEFT JOIN (SELECT k, 1 + 1 AS x FROM u) d ON d.k = t.k WHERE d.x IS NULL` loses every row of
   `t` no row of `u` matches, and keeps them under `derived_merge=off`. A bare literal is read as
   its value too, where a later join compares the column or a subquery reads it. So on the side
   of an outer join that may be NULL, a query MySQL merges selects columns and NULL only. The
   plan writes the select list of a grouped query as a projection over the grouping, as it writes
   that of a query over a grouped derived table, so a grouped query there selects its keys and
   aggregates and nothing computed from them.

   And MySQL removes the duplicates of a `UNION` by a unique key on its columns. Where it reads
   the union off that key with `x IS NULL OR x = 0` (a `WITH` query named twice, which it
   materializes once; a `LIMIT` over the union; the `ON` of an outer join; a join on
   `x = y OR x IS NULL`; a union of no table) it takes the key to give one row at most, and returns
   one of the NULL and the 0. It finds that form in `0 = x OR x IS NULL`, in `x <=> NULL OR x = 0`
   and in `NOT (x IS NOT NULL AND x <> 0)` as well. So where a column of such a union, or of a
   query over one, is in reach, a null test, and `<=>` over such a column, is read only as a
   condition of its own in a `WHERE`, an `ON` or a `HAVING`; the walk does not follow positions here either, and takes every column in reach to
   be the union's. `UNION ALL`, `INTERSECT`, `EXCEPT` and `DISTINCT` were not seen to do this.

The second list is what catches MySQL's implicit conversions. PostgreSQL reads the literal `'1'`
at the type of whatever it meets, and the lowering follows it; to MySQL a string literal is a
string, and a string compared with a number is a number. So in this dialect the lowering reads a
string literal as a string, the conversion PostgreSQL never needed appears in the plan as a node of
its own, and the walk refuses it. One string is read as MySQL reads it: a date written out,
compared with a date (the first table below).

### What MySQL reads otherwise, and the plan states

| in the pair | to MySQL | how the plan says it |
|---|---|---|
| `ORDER BY x` | a `NULL` sorts below every value: first ascending, last descending | the order's `NULLS FIRST` or `NULLS LAST`, written out |
| `"text"` | a string (`ANSI_QUOTES` is off) | the string `'text'` |
| a column name | matched in any case, in backticks or not | folded to lower case wherever it is written |
| a table name, an alias of a table, a `WITH` name | matched exactly | kept as written |
| a column in parentheses as a select item, with no alias (`(a)`) | named `a` | the column, without the parentheses |
| any other select item with no alias that is not a string, `NULL`, `TRUE` or `FALSE` (`a + 1`, `MAX(a)`, `1`, a `CASE`) | named after its text, which is no name the dialect reads | given a name no reference can spell, so that a reference by the name PostgreSQL would give it (`max`) does not resolve |
| `IFNULL(a, b)` | the first of the two that is not NULL | `COALESCE(a, b)` |
| `IF(c, a, b)` | `a` where `c` is true, `b` where it is false or NULL | `CASE WHEN c THEN a ELSE b END` |
| `ISNULL(a)` | 1 where `a` is NULL, 0 elsewhere | `a IS NULL`, and where a value is read the integer of it, as of any other condition |
| `a <=> b` | 1 where the two are one value or both NULL, 0 elsewhere, never NULL | `a IS NOT DISTINCT FROM b`, under every rule of a comparison below |
| `CONCAT(a, b, …)` over two strings or more | the strings in a row, NULL where one of them is | `a \|\| b \|\| …`, which is NULL where one of them is |
| `JOIN` or `INNER JOIN` without `ON`; `CROSS JOIN` with `ON` | one join, with a condition or without, a chain of them read from the left | `CROSS JOIN`; `JOIN … ON` |
| `LIMIT a, b` | `b` rows after the first `a` | `LIMIT b OFFSET a` |
| a condition where a value is read (`SUM(a = 1)`, `(a = 1) + 1`, `x > 10 AS rich`, `NOT x` as a select item) | the integer `1` where it holds, `0` where it fails, `NULL` where it is unknown | `CASE WHEN c THEN 1 WHEN NOT (c) THEN 0 ELSE NULL END` |
| a value where a condition is read (`WHERE x`, `x AND y - 1`, `NOT x`, `ON d.id`, `IF(x, a, b)`) | true where it is not `0` | `x <> 0`, under every rule of a comparison below: of a string or a date, a conversion, and refused |
| `TRUE`, `FALSE` as values | the integers `1` and `0` | `1`, `0` |
| a date written out, `'YYYY-MM-DD'` of a day there is, compared with a `DATE` or a `DATETIME` (`=`, `<`, `<=>`; `IN` and `BETWEEN` with the date on the left, or with dates only beside the string; a simple `CASE` over the date); a date and a time written out, `'YYYY-MM-DD HH:MM:SS'` with no fraction of a second, compared with a `DATETIME` | that date; against a `DATETIME`, its midnight; that date and time | `DATE '…'`, `TIMESTAMP '… 00:00:00'`, `TIMESTAMP '…'` |
| `DATE_ADD(d, INTERVAL n DAY)`, `DATE_SUB`, `ADDDATE`, `SUBDATE`, `d + INTERVAL n DAY`, `d - INTERVAL n DAY`, of a `DATE` or a `DATETIME` `d` and a whole number of days `n` written out | the date `n` days on, of the type of `d`; NULL past `9999-12-31`, and the zero date a little before `0001-01-01` | `q_my_adddays_date` or `q_my_adddays_timestamp` of `d` and `n` (`-n` where it subtracts): a function every prover reads as nothing more, NULL or not whatever its arguments are |
| `DATEDIFF(a, b)` of two dates, dates and times, or dates written out | the days from the day of `b` to the day of `a`; NULL of the zero date | `q_my_datediff` of the two days, an integer function read as nothing more |
| `DATE(x)` of a date, or of a date and a time | the date; the day of the date and time | `x`; `q_my_date_timestamp(x)`, a function read as nothing more |
| `DATE_ADD`, `DATE_SUB`, `ADDDATE`, `SUBDATE` or `± INTERVAL n DAY` of a date written out in a string, to a day from `1000-01-01` to `9999-12-31` | the string of the date it gives, computed before a row is read: `DATE_SUB('2019-07-27', INTERVAL 30 DAY)` is `'2019-06-27'` | that string |
| a column outside the `GROUP BY` keys that MySQL reads as one value in each group (`ONLY_FULL_GROUP_BY`'s functional dependence), where the keys are columns written as such: a column of a table whose `UNIQUE` key of `NOT NULL` columns (its primary key among them) the keys determine; one equal to a determined column in a conjunct of `WHERE` or of the `ON` of an inner join, the two of one kind; one equal in a conjunct of `WHERE` to a number, a string or a date written out of its kind; and what follows from those | the value of the group, and the query runs (PostgreSQL reads a primary key alone) | the column, as one more key of the group, which changes no group |
| a name of `HAVING`, outside its aggregates and its subqueries, that one select item has as its alias | the select item, before a column of the query's tables (`SELECT id AS team … GROUP BY id HAVING team > 2` keeps the ids past 2); the column, with a warning (1052), where a `GROUP BY` key is the column of that name written by its name | the select item's value; the column |
| `a DIV b`, `a % b`, `MOD(a, b)` of two numbers | `DIV`: the quotient cut toward zero to an integer (`-7 DIV 2` is `-3`), an error past a `BIGINT`; `%`: the remainder, of the dividend's sign (`-7 % 2` is `-1`), an integer of two integers and a decimal of the larger scale otherwise (`5.5 % 2` is `1.5`); NULL of a zero divisor | `q_my_intdiv`, `q_my_mod`: functions read as nothing more, wherever a value is read |
| `a / b` of a number of scale 0 (an integer, a sum of integers, a count, a `DECIMAL(p, 0)`) by any number, and `AVG(x)` of an integer column, shown as a select item and passed on as it is to the result | the quotient rounded to four places past the point, whatever the divisor's scale (`1 / 3` and `1 / 3.00` are `0.3333`); `AVG(x)` is `SUM(x) / COUNT(x)`, to the last digit it keeps; NULL of a zero divisor | `q_my_div(a, b)`, `q_my_div(SUM(x), COUNT(x))`: a function read as nothing more, which nothing in the plan reads |
| `ROUND(x)` and `ROUND(x, n)`, `n` a whole number from 0 to 3 written out: of a division written in the call (`ROUND(a / b, 2)`, `ROUND(AVG(x), 2)`) whose dividend and divisor are of scale 0; of an integer; of any other exact number (a `DECIMAL`, a sum of them) | rounded half away from zero. Of a division written in the call, the quotient rounded off the digits MySQL keeps of it, not off the four it shows (`ROUND(2499 / 20000, 2)` is `0.12`, of `0.124950000`, where the quotient is shown as `0.1250`), the same wherever the call stands: a select item, a condition, a key of `GROUP BY` or `ORDER BY`, the argument of an aggregate, a set operation, a subquery, a derived table MySQL writes first; NULL of a zero divisor. Of an integer, the integer, a `BIGINT`. Of a `DECIMAL`, the number rounded exactly, to `n` digits or to its own where it has fewer | `q_my_round_div_<n>(a, b)`, with no quotient in the plan; the integer; `q_my_round_dec_<n>(x)`: functions read as nothing more, exact numbers of that scale, read wherever a value is |
| `ORDER BY` without a `LIMIT` | read: a key written as a select item, and holding no query, is that item, where a column the key names alone is the item's column of that name and one it names by a table is of that table (`ORDER BY COUNT(id)` is the item `COUNT(s.id)`, `ORDER BY t.id` not the item `p.id`); of the rest, an error where a key names nothing (1054) or a column two tables have (1052), holds an aggregate in a select that groups nothing (3029), is, in a grouped select, not one value in each group (1055), or reads, in a `SELECT DISTINCT`, a column its select list does not hold (3065); in a derived table, a `WITH` query and a scalar subquery with a `LIMIT` read so as well, and in a subquery of `IN` or `EXISTS`, a scalar subquery without a `LIMIT` or a branch of a set operation dropped once its names are read | nothing, since it changes no row the query returns: the one a query ends in is compared with the other query's apart from the plan, as in PostgreSQL ([above](#and-the-order-they-come-in)); a key the frontend cannot read, or that MySQL may reject at the top, is refused, in a subquery too |

### What is refused, by name

| in the pair | to MySQL | to PostgreSQL |
|---|---|---|
| a quotient of `/` or `AVG` read on its way to the result: compared, computed with, aggregated, a key of `GROUP BY`, `DISTINCT` or `ORDER BY` (also an `ORDER BY … LIMIT` written alike on both sides), a column of a set operation or of a subquery other than that of `EXISTS` (`a / b = 0.3333`, `HAVING AVG(x) > 2`, `ORDER BY AVG(x) DESC LIMIT 1`, `SUM(q)` over a derived table's quotient `q`, `COALESCE(a / b, 0)`) | the quotient with the nine digits or more it keeps where it computes it in the same expression, or with the four it shows where it wrote it to a table first, which depends on how it runs the query: `1 / 3 = 0.3333` is false, and `SUM(q)` over a derived table of `1 / 3` and `4 / 3` is `1.6667`, and `1.6666` where the derived table is a `SELECT DISTINCT`; a set operation converts it to its other branch's scale. (A sort by one went by the shown digits on every path probed on 8.4.13, and is refused for want of a proof that it always does) | one numeric quotient |
| `a / b` or `AVG(x)` of a `DECIMAL` not known to be of scale 0 (`pay / 2` over a `DECIMAL(10,2)`, a quotient of a quotient, a literal `1.5`) | shown to four places past the dividend's scale: `AVG` of a `DECIMAL(10,2)` to six | a numeric quotient of a scale of its own |
| `/`, `DIV`, `%` or `AVG` of a string or a date | converted to a number by MySQL's rules first | an error, or another operator |
| `ROUND` of a quotient that is not a division written in the call: read through a column (`ROUND(x.q, 2)` over `SELECT a / b AS q`), by a select alias in `HAVING`, or under an operation of its own (`ROUND(-(a / b), 2)`, `ROUND(IFNULL(a / b, 0), 2)`) | rounded off the digits it keeps where it computes the quotient in the same expression, and off the four it shows where it wrote the quotient to a table first: `ROUND(x.q, 2)` over a derived table of `2499 / 20000` is `0.12`, and `0.13` where the derived table is a `SELECT DISTINCT` | one numeric quotient, rounded |
| `ROUND(a / b, n)` whose dividend or divisor is not known to be of scale 0 (`ROUND(pay / 2, 2)` and `ROUND(AVG(pay), 2)` over a `DECIMAL(10,2)`, `ROUND(a / 2.5, 2)`) | rounded off the digits it keeps of the quotient, which follow the scales of both | a numeric quotient of a scale of its own, rounded |
| `ROUND(x, n)` where `n` is not a whole number from 0 to 3 written out (`4`, `-1`, `1 + 1`, `'2'`, `2.5`, a column) | past three digits, a quotient as it is shown (`ROUND(1 / 8, 5)` is `0.1250`); before the point for a negative count; a count that is a decimal rounded first, a string converted, a column read with its row | PostgreSQL's `round`, to an integer count |
| `ROUND` of a string or a date | converted to a number by MySQL's rules first | an error |
| `a \|\| b` | `a OR b` | the two strings joined |
| `a && b`, `! a`, `a XOR b`, `a MOD b` (which the parser does not read; `MOD(a, b)` and `a % b` are read) | MySQL's own operators | other operators, or none |
| a string against a number | compared as numbers; a string that is not one is `0` | an error, or the literal read as a number |
| a string against a date, other than a date written out (`'2019-1-5'`, `'20190105'`, `'2019-01-05 10:00:00'` against a `DATE`, a fraction of a second against a `DATETIME`) | compared as dates where MySQL can read one, by its own rules for the text: against a `DATE`, a date and a time makes the comparison one of dates and times | the literal read as a date, its time of day dropped |
| `DATE_ADD`, `DATE_SUB`, `ADDDATE`, `SUBDATE` or `± INTERVAL` of another unit than `DAY`, or of a day count other than a whole number written out (`INTERVAL 1 MONTH`, `INTERVAL 1.5 DAY`, `INTERVAL k DAY`) | a date moved by months, a date and a time, or a date moved by the count rounded: `INTERVAL 1.5 DAY` is two days | an interval of that length |
| an `INTERVAL` before the date (`INTERVAL 1 DAY + d`) | the rest of the expression is the date: `INTERVAL 1 DAY + d <=> NULL` is `INTERVAL 1 DAY + (d <=> NULL)`, NULL | the sum, then the comparison |
| `DATE_ADD` or `DATE_SUB` of a string other than a date written out, of a string column, or of a number; `DATEDIFF` or `DATE` of a string other than a date written out, or of a number | `DATE_ADD` of a string reads it as a date by MySQL's rules (`'2024-1-5'` is one) and returns a string, compared as one; the others read the value as a date by MySQL's rules | a date |
| a string beside a date in `IN` or `BETWEEN` with an operand that is no date (`'2019-01-05' IN (d, '2019-1-5')`, `'2019-01-05' BETWEEN '2019-1-04' AND d`); a simple `CASE` over a string with a date in a `WHEN` | all of them compared as dates and times, the strings with one another too; each `WHEN` compared with the string as a string, a date as its text | each pair compared as `=` or `<=` compares it |
| `DATEDIFF`, `DATE_ADD`, `DATE_SUB`, `ADDDATE`, `SUBDATE` or `± INTERVAL` of a date that may have been moved by days, either way, in its query or in one under it (`DATEDIFF(d - INTERVAL 1 DAY, e)`, `DATEDIFF(d + INTERVAL 1 DAY, e)`) | of a day before `0001-01-01`, moved back to or moved forward from the year 0 (`'0000-01-01'`, which a plain `INSERT` stores), the zero date MySQL computes: `DATEDIFF` of it is a number, of the one a column holds NULL, and through a `UNION` it becomes the other | one function of one date |
| `DATE` of a `DATE` or a `DATETIME` that may be the value of `MIN` or `MAX` over a column | where the value is the zero date, NULL on some paths (a query without `GROUP BY`) and the date on others | the date |
| `IFNULL` and `COALESCE`, `IF` and `CASE`, a date moved forward (`DATE_ADD`, `ADDDATE`, `+ INTERVAL`) and one moved back (`DATE_SUB`, `SUBDATE`, `- INTERVAL`), a date written out moved by days (or a move of one) and a date written out or another such move, or a `CONCAT` over a `CONCAT` and a `CONCAT` of three values or more: one of a pair in a `GROUP BY` key, or in the select item a key names by its alias, and the other in the select list, `HAVING` or `ORDER BY`, or one in the select list of a `SELECT DISTINCT` and the other in its `ORDER BY`; and two such moves spelled apart that give one date, anywhere among those | an error where the two would be matched (`SELECT IFNULL(a, 0) … GROUP BY COALESCE(a, 0)`): MySQL matches an expression with a key as each is spelled | one expression, matched by what it means |
| a select item or `HAVING` matched with a `GROUP BY` key, or an `ORDER BY` key with a select item of a grouped select or a `SELECT DISTINCT`, where the two lower to one value and are written apart (`d = '2019-01-05'` and `d = DATE '2019-01-05'`, `DATEDIFF(dt, x)` and `DATEDIFF(DATE(dt), x)`, `n BETWEEN 1 AND 2` and `n >= 1 AND n <= 2`, `TRUE` and `1`) | an error (1055, 3065): MySQL matches them as written, but for a column's table, the case of a name, and parentheses that group nothing otherwise: `(a AND b) AND c` is `a AND (b AND c)` to it, and `a - (b - c)` not `a - b - c`, nor `a + (b + c)` `a + b + c` | one expression, matched by its value |
| an expression that holds a query (a scalar subquery, `EXISTS`, `IN (SELECT …)`), written alike as a `GROUP BY` key and as a select item, as two select items, or as an `ORDER BY` key and a key or an item, with a `LIMIT` or without one (`SELECT (SELECT …) AS m … GROUP BY (SELECT …)`) | matched with nothing it is written as: an error (1055, 3065) where a column the query reads is not one value in each group, or not in the select list of a `SELECT DISTINCT`; the item is its own key only where the `GROUP BY` names it by its position or alias. A page both sides take alike (`ORDER BY … LIMIT n`) is not dropped as the same where such a key is matched with an item only by its text | one expression, matched by its value |
| a `GROUP BY` or `ORDER BY` position of 2^32 or more and below 2^64 | the position modulo 2^32: `GROUP BY 4294967297` is `GROUP BY 1`, and `GROUP BY 4294967296` an error (1054) | an error (42601) |
| a simple `CASE` and a searched one of one list of arguments (`CASE a WHEN b THEN c END` and `CASE WHEN b THEN c ELSE a END`, `CASE a WHEN b THEN c ELSE d END` and `CASE WHEN b THEN c WHEN a THEN d END`) in the select list, `GROUP BY`, `HAVING` or `ORDER BY` of one select | the one taken for the other, though they differ where `a` is not `b`: a key read as the item (`GROUP BY x, CASE a WHEN b THEN c END` groups by `x` alone), an `ORDER BY` key sorting by the item, and two such keys of `GROUP BY` or `ORDER BY`, or two items of a `SELECT DISTINCT`, merged into the first | two expressions |
| a `GROUP BY` key, or an `ORDER BY` key with a `LIMIT`, written as a select item of another value: an item that reads a column of a query around or of another table by a name the key gives alone (`(SELECT o.x + u.y FROM u ORDER BY x + y LIMIT 1)`, where `x` is `u.x`) | grouped or sorted by the item, which MySQL compares with the key before it reads the key's names | the key's own value |
| `COALESCE`, `CASE` or a set operation across two kinds | converted to one, usually a string | converted the other way, or an error |
| a string or a date where a condition is read (`WHERE s`) | converted to a number by MySQL's rules, then compared with `0` | an error |
| a condition as the operand of a comparison, `IS`, `BETWEEN`, `IN`, `LIKE`, `+`, `-` or `*` without parentheses (`a = b = c`, `a = 1 IS NULL`) | grouped by MySQL's grammar, which states no table of precedences this reader leans on, though the chains probed group as the parser groups them | an error, or grouped by PostgreSQL's rules |
| `TRUE` or `FALSE` as a whole key of `GROUP BY` or `ORDER BY` | a constant, where the `1` it is elsewhere is a position | a constant |
| `*` over a `DECIMAL` | rounded past thirty digits after the point | exact |
| `+`, `-`, `CASE`, `COALESCE`, `SUM` or a set operation over `DECIMAL`s whose result may need more than 65 digits, or more than 30 after the point | what fits of it: `a + b` over a `DECIMAL(65,0)` and a `DECIMAL(65,30)` drops digits of `b` | exact |
| `=`, `<>`, `<`, `<=`, `>`, `>=` or `IN (SELECT …)` between two numbers that are not known to be of one scale, neither of them a constant (an `INT` against a `DECIMAL(10,2)`) | where it joins on the comparison or looks a value up in a subquery, compared at one `DECIMAL` type that may hold neither: the `INT` 123456789 joins with the `DECIMAL(10,2)` 99999999.99 | exact |
| a comparison, `IN` or `LIKE` between a column and a constant that not every such column of the pair holds as written (`2.5` for an `INT`, `300` for a `TINYINT`, a string longer than a `VARCHAR(5)`, a second's fraction for a `DATETIME`) | where it reads the column off a key, compared with the constant rounded or cut to the column's type: `MAX(n)` under `n BETWEEN 1.5 AND 2.5` is NULL where a row has 2 | exact |
| a comparison or `IN (SELECT …)` between two dates and times that are not known to keep the same digits of a second (a `DATETIME` against a `DATETIME(6)`) | where it looks one up by a key on the other, rounded to the key's digits first | exact |
| a comparison, `IN` or `LIKE` between a column and a string MySQL may compute once (a subquery, a `CASE` over one, a column whose derived table spells it) that may be longer than the shortest `VARCHAR` of the pair | where it reads the column off a key, compared with the string cut to the key's length: `DISTINCT g … WHERE s IN ((SELECT w …), 'abd')` loses the group of `'abd'` | exact |
| a table with a key over an expression, or over the first characters of a column (`KEY ((a + 1))`, `KEY (s(3))`) | the expression, where a query spells it, read off the key at the key's type: a `DATETIME` rounded as a key's is | no such table: the expression is a value the query computes |
| `OFFSET` other than 0 in the subquery of `EXISTS` | under `DISTINCT` or `GROUP BY`, the rows skipped are those of the query without it: `EXISTS (SELECT DISTINCT x FROM t LIMIT 1 OFFSET 1)` holds where two rows have one `x` | the second distinct row |
| a column that says `NULL` and also `NOT NULL` or `PRIMARY KEY` | the last of `NULL` and `NOT NULL` said (`NOT NULL NULL` holds NULL); an error for a primary key | an error |
| `LIMIT` or `OFFSET` of 2^64 or more | a syntax error | a count |
| a comparison over a subquery that reads no table and is more than `(SELECT x)` (`(SELECT 2 LIMIT 1)`, `(SELECT a UNION SELECT a)`) | replaced by a constant or a column before the query is run, and then compared as one | a subquery |
| a scalar subquery that returns a `DATE` or a `DATETIME` off a column | NULL where the value is the zero date and the subquery stands in an expression; the date where it is a select item, or the same rows are joined | the date |
| a `CASE`, `IF`, `COALESCE` or `IFNULL` that returns a `DATE` or a `DATETIME` that may be the value of `MIN` or `MAX` over a column, in its query or in one under it | NULL in a comparison where the value is the zero date, on some paths and not others, and through a derived table whose comparison MySQL moves in; the date as a select item and under `IS NULL` | the date |
| a derived table or `WITH` query that MySQL merges, on the side of an outer join that may be NULL, with a column that is neither a column of the query under it nor `NULL` (`1 + 1 AS x`, `1 AS x`, `n + 1 AS x`, a grouped query's `COUNT(*) + 1`) | on a row the join fills with NULL, the constant MySQL folds the column to: `WHERE d.x IS NULL` holds of none of them | NULL |
| a null test (`<=>` among them), other than as a condition of its own, where a column of a `UNION` that removes duplicates, or of a query over one, is in reach (`x IS NULL OR x = 0`, `x <=> NULL OR x = 0`) | where MySQL reads the union off its key, one row at most: one of the NULL and the 0 | every row the test holds of |
| a whole number from 2^63 up to 2^64 | an unsigned integer, which `IN` over a list that is not all constants, and the `CASE` that names its operand once, compare with a signed value by its bits: `-1` is `IN (18446744073709551615, x)` | a numeric no integer column equals |
| `IS NULL`, `IS NOT NULL` or `ISNULL()` on a date, where a `DATE` or `DATETIME` column declared `NOT NULL` is in reach, or a `COALESCE` that may return the zero date (of a column that may hold it) | `IS NULL` finds the zero date `0000-00-00` there, which `INSERT IGNORE` stores under the default `sql_mode` (`<=> NULL` does not, over a column or an aggregate, and is read); a `COALESCE` with a value that is never NULL (`COALESCE(n, DATE '2020-01-01')`) is NOT NULL to MySQL, and where it writes it to a table first (a derived table under `DISTINCT`, `GROUP BY` or `LIMIT`) `IS NULL` finds its zero date | false on every row of a `NOT NULL` column, and of such a `COALESCE` |
| every function but `COUNT`, `SUM`, `MIN`, `MAX`, `AVG`, `MOD`, `COALESCE`, `IFNULL`, `IF`, `ISNULL`, `CONCAT`, `DATEDIFF`, `DATE`, `DATE_ADD`, `DATE_SUB`, `ADDDATE`, `SUBDATE` and `ROUND` (`ABS`, `YEAR`, `MONTH`, `DATE_FORMAT`, `TIMESTAMPDIFF` among them) | MySQL's own function of that name | PostgreSQL's, or none |
| `CONCAT` over a number or a date; `CONCAT` of one value | the value written out by MySQL's rules; the value as a string, under the call's name | PostgreSQL's function, which skips a NULL |
| `CONCAT` whose result may be longer than four million characters, 16 MB at most (a `TEXT` may have 65,535 of one byte each, so one that doubles it through seven derived tables) | NULL past `max_allowed_packet`, 64 MB on the reference server | the string |
| a backslash in a string | an escape | a character |
| `/*! … */`, `/*+ … */` | SQL that is run, and a hint | a comment |
| `--` before a no-break space, or any blank that is not an ASCII one | two signs and a name: the line is SQL | a comment, as to the parser |
| a string after a name, a number, a string or `)` | an alias, a character set before it, or one string of two | an error |
| `COUNT (`, `SUM (`, `MIN (`, `MAX (`, `DATE_ADD (`, `DATE_SUB (`, `ADDDATE (` or `SUBDATE (` with a blank | a name, not a call: an error for the four dates | a call |
| a select alias named inside an aggregate or a subquery of `HAVING`, or inside a `GROUP BY` or `ORDER BY` key | looked up among the aliases and the columns in MySQL's order: inside an aggregate, the column of the query's tables that has the name, where one has it (`SUM(team)` under `SELECT id AS team` sums `staff.team`) | in PostgreSQL's |
| a name of `HAVING` or a `GROUP BY` key that two select items answer to, as aliases or as columns of that name, that are not one column (`SELECT id AS x, team AS x … HAVING x > 2`) | an error (1052) | the column of the query's tables, or an error |
| a select alias named in `HAVING` where a `GROUP BY` key is the position, or another alias, of a select item that is the column of that name (`SELECT team AS t, COUNT(*) AS team … GROUP BY t HAVING team > 1`) | the column: the teams past 1 | the select item, `COUNT(*)` |
| a `GROUP BY` key that is an expression, written as a part of a select item or of an `ORDER BY` key (`SELECT (team + 1) * 2 … GROUP BY team + 1`) | not the key, which MySQL matches only with a whole item or key: an error (1055) where a column of the part is not one value in each group | the key, as PostgreSQL matches it |
| a column outside the `GROUP BY` keys that MySQL reads as one value in each group by any other rule than the first table above states: off the `ON` of an outer join, the keys of a derived table, an equality of two kinds | the value of the group; for two kinds, one of the values `=` calls equal (`'1'` and `'01'` to the integer 1) | an error unless a primary key determines it |
| a column named without its table where two tables of the query have one of that name | an error in `WHERE`, in `ON` and in the select list; in `GROUP BY`, `HAVING` and `ORDER BY`, the select item of that name | an error everywhere, so the lowering never chose: it takes the first table's |
| a column of the query's own tables named in `HAVING`, outside its aggregates, that is not the one column of that name among the select items and the `GROUP BY` keys | looked up among the select items, then the `GROUP BY` keys, then the queries around, and never among the query's own tables: `… WHERE b IN (SELECT v.id FROM v GROUP BY v.id HAVING a > 0)` reads the `a` of the query around | the column of `v`, which its key determines |
| a `GROUP BY` key that is a select alias, where no table of the query has the name and a query around has | the select item | here, the column of the query around |
| two tables of one name in a `FROM`, two `WITH` queries of one name, `*` after another select item, `LIMIT ALL` | an error (a table and a derived table of one name are taken, and a column read off one of them) | read by the parser |
| a select alias named in a subquery of its own select list | the alias | a column of that name in a query further out: PostgreSQL does not see the alias there |
| a string, `NULL`, `TRUE` or `FALSE` as a select item, with no alias | named after its text: `'x'` is the column `x`, which `ORDER BY x`, `HAVING x > 1` and the query around then mean | given no name a query can say |
| `+` before a value | dropped as the text is read: `ORDER BY +2` is the second select item, and the item `+a` is named `a` | an expression |
| `HAVING` in a query with no `GROUP BY` and no aggregate | a filter on the rows, as `WHERE` is | one group of all the rows |
| `LIMIT` in the subquery of `IN` | an error | run |
| a reserved word of MySQL 8.4 as a name, outside backticks | a syntax error, except right after a `.` | often a name |
| `end` where a statement should have ended (`SELECT 1 end FROM staff`) | a name: here the item's label, and the statement goes on | a label too. The parser's own loop took the word for the end of the text and dropped the rest with no error; read to its end, the text is one the parser does not read, and the pair is refused as a parse error (#420) |
| a name longer than 64 characters | an error | a name, cut at 63 bytes |
| a window, `INTERVAL` other than as above, `CAST` | read by MySQL | not read here yet |

A refusal costs a proof and nothing else. The constructs above are pinned under
[`tests/pairs-mysql`](../tests/pairs-mysql/README.md), where there is one as a pair that is
equivalent as PostgreSQL reads it and is not as MySQL does, with what the MySQL engine found.

### What the provers are told

The plan of such a pair says `"dialect": "mysql"`; a PostgreSQL plan has no such field, and is byte
for byte the plan it was. The field changes the meaning of no operator: the frontend gives a plan
node the name of a PostgreSQL operation only where MySQL means the same by it, which is what the
two lists are for. What the field is for is the answer. `sqleq-solver` and `sqleq-cvc5` refuse a
plan whose dialect they do not know and echo the one they read, and `sqleq-check` counts a proof of
a MySQL pair only from a row that says `mysql`: a build from before the field proves such a plan
without knowing which SQL it is a plan of, and its proof is an `error`, not a proof. The Lean
axis reads the pair file itself, as PostgreSQL, so it is not asked: on a pair written in MySQL it
answers `unsupported`.

What is said above of errors holds here as well. MySQL fails on an integer past 64 bits where the
plan's integers are unbounded, as PostgreSQL does past its own bound; a proof says the two sides
return the same rows wherever both return any. Nor does the frontend check everything MySQL
checks before it runs a query. A derived table with two columns of one
name is read while nothing names them, and MySQL rejects it outright. Nor is every table MySQL
rejects refused: a default the column does not hold, a key over one column twice, a `VARCHAR`
or a key longer than MySQL takes, and a `CHECK` over a function MySQL does not take there
(`CURDATE()`, 3814) are read past. Such a pair can be proved, and returns rows on no
database. The MySQL engine says `error` of it, so a run with the fuzz axis
shows which proofs are of that kind.

### `CHECK` in MySQL

MySQL 8.4 checks a `CHECK` of every row written, and refuses one on which it is false (error 3819);
one on which it is NULL is kept, as in PostgreSQL. On a row, that is the condition a `WHERE` reads
over the table, with two exceptions:

- **Strings.** MySQL stores a `CHECK`'s literals as `_utf8mb4'…'`, with no collation, so they
  take `utf8mb4_0900_ai_ci` whatever the session's collation is; a string column's collation wins
  over theirs. So `CHECK ('a' = 'A' OR a > 0)` takes the row `a = -1`, where a `WHERE` of the
  session `sqleq-fuzz` pins reads `'a' = 'A'` as false.
- **Division by zero.** `CHECK (10 % a = 0)` refuses the row `a = 0` (3819), where a `WHERE`
  reads NULL and keeps it.

So the reader admits a `CHECK`'s condition as it admits a `WHERE` (the first list), and the
lowering writes the rows it refuses as the condition of `SELECT … FROM t WHERE NOT (c)`. That plan
passes the second list, and compares no two strings without a string column among them, or the
`CHECK` is left out. What is carried is what PostgreSQL's reading of the same constraint carries
([above](#check-and-foreign-key-constraints)), and only `sqleq-cvc5` reads it.

| `CHECK` | here |
|---|---|
| `CHECK (a > 0)`, on the table or on a column, named or not, under any table's name for its column (`t.a`) | carried |
| `CHECK (s <> "x" AND s LIKE 'a%')`, `IFNULL`, `ISNULL`, `<=>`, `IN`, `BETWEEN`, `NOT a` (`a <> 0`, as MySQL reads it), a date written out against a date | carried, as the condition a `WHERE` of them is |
| strings compared through `IFNULL`, `COALESCE`, `CASE` or `IF` with a string column among the results: `IFNULL(s, 'x') <> 'X'` | carried: they take the column's collation |
| strings compared, matched or listed with no string column among the operands: `'a' = 'A' OR a > 0`, `'abc' LIKE 'A%'`, `'a' IN ('A', 'B')`, `IF(a > 0, 'pos', 'neg') = 'POS'` | left out: MySQL compares them without case |
| `'a' IN ('A', s)`, which reaches the plan as `'a' = 'A' OR 'a' = s` | left out, though MySQL compares it under `s`'s collation |
| `CHECK (10 % a = 0)` | carried: MySQL refuses `a = 0` and the plan keeps it, which only widens the databases a proof is about |
| `… NOT ENFORCED` | left out: MySQL keeps it and checks no row |
| what a `WHERE` is refused for: `a / 2 = 1`, `s = 1`, `a > 2.5` over an `INT`, a function the dialect does not read | left out |
| a function MySQL does not take in a `CHECK`: `CURDATE()`, `NOW()` (3814) | left out, as a function the dialect does not read: the table is read past, and the fuzz axis says `error` of it |
| `CHECK (u.a > 0)` in `t` (MySQL reads `t.a`) | left out: the lowering reads `u.a` |
| a whole `CHECK` that is a value: `CHECK (a)`, `CHECK (1)`, `CHECK (NULL)`, `IF`, `COALESCE`, `CASE` | refused: MySQL rejects it (3812) |
| a subquery, `COUNT`, `SUM`, `MIN`, `MAX`, `AVG` or a window in it | refused: MySQL rejects it (3815, 1111, 3593) |
| a column the table does not have, or, in a column's `CHECK`, another column | refused: MySQL rejects it (3820, 3813) |
| a column a `FOREIGN KEY` of the table writes (`ON UPDATE CASCADE`, `SET NULL` or `SET DEFAULT` on either); `NO INHERIT` | refused: MySQL rejects it (3823, 1064) |
| a name another `CHECK` of the pair has, in any case, the name MySQL gives one with none included (`t_chk_1`), or longer than 64 characters | refused: MySQL rejects it (3822, 1059) |

MySQL rejects those whether or not they are `NOT ENFORCED`.

### `FOREIGN KEY` in MySQL

InnoDB holds a row whose key columns are all non-NULL to a row of the referenced table with the
same values, and lets a row with a NULL there be, whatever `MATCH` says: `MATCH SIMPLE`, as
PostgreSQL reads the constraint ([above](#check-and-foreign-key-constraints)). It does so for the
rows written while `foreign_key_checks` is on, as the session `sqleq-fuzz --engine mysql` pins
has it; a database loaded with the checks off may break a reference, and is not one this reading
is about. So a `FOREIGN KEY` is carried where InnoDB compares the values the plan compares, and
the plan holds it as a reference, which only `sqleq-cvc5` reads.

InnoDB compares the bytes it stores. For two columns of one type those are the values; for two
`DECIMAL`s that keep other digits they are not, and MySQL still takes the key: `1.230` in a
`DECIMAL(10,3)` then matches no `1.23` of a `DECIMAL(10,2)` (error 1452). Every pair of the
types the dialect reads was tried on MySQL 8.4.13:

| `FOREIGN KEY` | here |
|---|---|
| a table's, to the columns of a `PRIMARY KEY` or `UNIQUE` key of a table created before it, in the key's order, between columns of one type: the same width of integer, two `VARCHAR`s of any lengths, a `DATE`, a `DATETIME` that keeps the same digits; named or not, `MATCH` and actions or not; to its own table | carried |
| two `DECIMAL`s, or two `DATETIME`s, that keep other digits; a `DATE` and a `MEDIUMINT`; a `DATETIME` and a `DECIMAL` | left out: MySQL takes it and compares bytes that are not the values |
| between `DECIMAL`s that keep the same digits | left out, as in PostgreSQL's reading: no reference over `NUMERIC` reaches the plan |
| `REFERENCES` written on a column | left out: MySQL 8.4 ignores it, even to a table that is not there |
| a table not created before it (names match in their case), or named with its database | refused: MySQL rejects it (1824) |
| a column the table does not have, or one named twice; a referenced column its table does not have; another number of columns, or none | refused: MySQL rejects it (1072, 1060, 3734, 1239) |
| referenced columns that are not, in that order, all the columns of a `PRIMARY KEY` or `UNIQUE` key; in a table that references itself, the key's own columns | refused: MySQL rejects it (6125) |
| columns of other types: `INT` and `BIGINT`, a number and a string, a `DATE` and a `DATETIME`, a `TEXT` | refused: MySQL rejects it (3780, 1170) |
| `SET NULL` on a `NOT NULL` column; `DEFERRABLE`, `ENFORCED`, `NOT ENFORCED` | refused: MySQL rejects it (1830, 1064) |
| a name another `FOREIGN KEY` of the pair has, in any case, the name MySQL gives one with none included (`t_ibfk_1`), or longer than 64 characters | refused: MySQL rejects it (1826, 1059) |

The two lists are the frontend's. A plan handed over as a `.json` file is read as it is, in this
dialect as in the other, and one that says `"dialect": "mysql"` without having come through them
is its writer's claim.

## A pair written in SQLite

`--dialect sqlite`, or a pair file headed `-- dialect: sqlite`, asks a third question: are the two
queries equivalent **as SQLite reads them**. The answer is about one build of SQLite, one
configuration and one kind of database, and about no other:

* SQLite 3.55.0;
* with `FOREIGN KEY` constraints enforced (`PRAGMA foreign_keys = ON`), and every other setting as
  SQLite ships it: `LIKE` ignores the case of ASCII letters, strings compare byte by byte
  (`BINARY`), a name in double quotes that names nothing is a string;
* over **typed rows** ([below](#typed-rows)): databases in which every value is of the kind its
  column declares, or NULL.

That is the database `sqleq-fuzz --engine sqlite` builds and runs a pair on
([fuzz.md](fuzz.md#the-sqlite-engine)), and `sqleq-check` picks that engine for a pair written in
SQLite, and for no other. As for MySQL, it reads which engine answered, and an answer that names
another engine than the pair's is an `error` and no verdict.

### Typed rows

SQLite stores a value of any class in any column: the text `'abc'` in a column declared `INTEGER`,
a number in one declared `TEXT`. What a comparison then does depends on the class of each value it
meets, row by row. A proof in this dialect does not speak of such databases. It is about the ones
whose rows hold, in each column, a value of the kind the column's declared type names, or NULL:

| declared type | a row holds | in the plan |
|---|---|---|
| a name with `INT` in it (`INTEGER`, `INT`, `BIGINT`, `SMALLINT`, `TINYINT`, `MEDIUMINT`) | an integer of 64 bits, whatever the name | `INTEGER`, bounded to 64 bits for `sqleq-cvc5` |
| `REAL`, `FLOAT`, `DOUBLE`, `DOUBLE PRECISION` | a float | the opaque type PostgreSQL's `float8` has |
| `TEXT`, `TEXT(n)`, `VARCHAR(n)`, `NVARCHAR(n)`, `CHAR(n)`, `CHARACTER VARYING(n)`, `CLOB` | a string of any length, with no NUL character in it: SQLite enforces no length | `VARCHAR`, of no length |
| `DATE`, `DATETIME`, `TIMESTAMP` | a string that SQLite does not read as a number, with no NUL character in it | `VARCHAR`, marked as declared a date |

The kind is found by SQLite's own rule for a type's name
(<https://sqlite.org/datatype3.html>, 3.1), and a table with a column of any other type (`NUMERIC`,
`DECIMAL`, `BOOLEAN`, `BLOB`, no type at all) is refused. `sqleq-fuzz --engine sqlite` draws its
rows by the same table and reads back what SQLite stored, so a counterexample it finds is a
database a proof is about.

A column declared a date has `NUMERIC` affinity: SQLite stores `'2020'` there as the integer 2020,
and holds a string that reads as a number against the column as the number. A typed row holds no
such string, and the column is of a kind of its own: a string to every function, and to a
comparison what that affinity makes of the other side
([below](#two-kinds-in-one-comparison)).

What the restriction leaves out is real: SQLite accepts the row `('abc')` into an `INTEGER`
column, and two queries proved equivalent here can differ on a database that holds it. The proof
is of the databases a schema's types describe, and says so.

### Sound by refusal, twice

There is no third lowering. As a pair written in MySQL does, one written in SQLite goes through
the PostgreSQL lowering, and only where the two dialects give the text one meaning over typed
rows. Two lists of what is read decide that (`src/sqlite.rs`), so a construct nobody thought of
is refused:

1. **Before the lowering, the text.** It is cut into tokens, and a token is read only if SQLite
   and the parser are known to cut it alike: names and keywords, whole numbers and numbers with
   one point, strings in single quotes, the comparison signs `=`, `==`, `<>`, `!=`, `<`, `<=`,
   `>`, `>=`, the signs of arithmetic `+`, `-`, `*`, `/` and `%`, parentheses, `.`, `,` and `;`.
   A whole number has at most 18 digits, which 64 bits hold, and a number with a point at most
   15, so that it is one float however it is read. A string has no escape but `''`, and stands only where SQLite reads a
   value: after a name, a number, a string or `)` it is an alias to SQLite. A name outside quotes
   is ASCII letters, digits and `_`, and is none of SQLite's keywords, since SQLite may read the
   keyword where the parser read a name (`a ISNULL`); in double quotes, backticks or brackets it
   may also hold blanks and the signs `-()%/`. `rowid`, `_rowid_` and `oid` are no names here.
   Two keywords are names where SQLite's grammar has no place for the keyword, and are read as
   SQLite reads them ([below](#a-keyword-that-is-a-name)).

   Then the statement is parsed with sqlparser's SQLite grammar and admitted node by node:
   `CREATE TABLE` over the types above with `NOT NULL`, `DEFAULT`, `PRIMARY KEY`,
   `AUTOINCREMENT`, `UNIQUE`, `CHECK` and `FOREIGN KEY`
   ([below](#check-and-foreign-key-in-sqlite)); `CREATE INDEX` over columns of a table created
   before it, a `UNIQUE` one being a key of the table; and `SELECT` over one table, a chain of
   `JOIN … ON`, `LEFT JOIN … ON` and `CROSS JOIN`, or tables with a comma between them, derived
   tables with an alias, non-recursive `WITH`, `WHERE`, `GROUP BY`, `HAVING`, `DISTINCT`,
   `UNION`, `UNION ALL`, `INTERSECT` and `EXCEPT`, `ORDER BY`, `LIMIT` with its counts written
   out ([below](#a-limit-in-sqlite)), subqueries under `IN` and `EXISTS` and as a value, the
   comparisons, `AND`, `OR`, `NOT`, `IS NULL`, `IS NOT NULL`, `BETWEEN`, `IN`
   over a list, `CASE` and `IIF`, `COALESCE` and `IFNULL`, `NULLIF`, the aggregates `COUNT`,
   `SUM`, `AVG`, `MIN` and `MAX` of one argument, and arithmetic with `CAST` to a float or an
   integer, `ABS` and `ROUND` ([below](#arithmetic-in-sqlite)). To SQLite a condition is also a
   value, the integer 1 or 0, and a number a condition, true where it is not 0: each is rewritten
   into the `CASE` or the comparison with 0 it is.
2. **After the lowering, the plan.** The plan the provers are about to read is walked with a kind
   for every column and every expression: an integer, a float, a string, a string of a column
   declared a date, or NULL written out, which is of every kind; and two kinds of number that
   SQLite may hold either way, a whole number computed by integer arithmetic and the result of a
   `CASE` over a float and an integer ([below](#arithmetic-in-sqlite)). A column of a table has
   the kind its type declares; a computed one, the kind of its expression. The plan is admitted only if
   every operation in it is on the list and meets values of one kind: the branches of a `CASE`,
   the arguments of `COALESCE`, the two sides of a set operation column by column, `IN` and its
   subquery. Two values of one class SQLite compares as PostgreSQL compares two of one type:
   integers and floats as numbers, strings byte by byte, which is the order of their code points.
   Two of different kinds it compares by the affinity of the columns they came from and the class
   of each (`text_col = 1` compares two strings, `'1' = 1` is false, every number sorts below
   every string). A comparison of two kinds is read where the kinds and the affinities say what
   that comes to, and the walk writes it into the plan in place of the comparison the lowering
   made ([below](#two-kinds-in-one-comparison)); every other is refused. `SUM` is read of integers, `MIN`,
   `MAX` and `COUNT` of any kind, and a subquery used as a value only where it returns one row at
   most whatever the tables hold: an aggregate over all the rows of its source, or a query cut
   to a row by `LIMIT 1`.

   An integer written out and held against a float (`rate = 1`, `rate > -3`) is the float of
   that integer, where it is at most 2^53 and so a float exactly: SQLite compares the two
   numbers, and the two numbers are then the two floats. An integer *column* against a float
   that is not written out is refused, because past 2^53 the float of an integer is another
   number.

The second list reads the plan the lowering made, so it is also what keeps a conversion PostgreSQL
would make out of a SQLite proof. Where the lowering would convert a value for the comparison it
stands in (`pay = '1'` read as the integer 1, an integer beside a float), it writes the conversion
under a name of this dialect's own (`q_lite_conv_…`) or of the type it converts to. The walk takes
the conversion off a comparison and reads the two operands as SQLite does, and refuses one it
finds anywhere else.

### What SQLite reads otherwise, and the plan states

| in the pair | to SQLite | how the plan says it |
|---|---|---|
| `ORDER BY x` | a `NULL` sorts below every value: first ascending, last descending | the order's `NULLS FIRST` or `NULLS LAST`, written out, which the comparison of the two final orderings reads ([above](#and-the-order-they-come-in)) |
| `LIMIT n`, `LIMIT n OFFSET m`, `LIMIT m, n`, where no tie can change the rows kept | `n` rows of the order after its first `m`, the count last where a comma is written | the slice's `Sort` node, each key with its placement of NULLs written out; `LIMIT m, n` as `LIMIT n OFFSET m`, and an offset of 0 left out ([below](#a-limit-in-sqlite)) |
| `GROUP BY team ORDER BY COUNT(*), team LIMIT n`, the aggregate being no select item | the aggregate computed beside the select list, and the groups sorted by it | the query with the aggregate as one more item, sliced, and projected back onto the items written |
| a name of a table, a column, an alias or a `WITH` query | matched without regard to the case of ASCII letters, in `"…"`, `` `…` ``, `[…]` or no quotes | folded to lower case wherever it is written |
| `1.5`, `-0.25` | a float | PostgreSQL's `float8` of the shortest text of that float, so `1.50` and `1.5` are one constant; never a `numeric`, which SQLite does not have |
| an integer written out against a float | the two compared as numbers | the float of the integer, where it is exact (the second list) |
| `name = 1`, `pay = '7'`, `pay > 2.5`, over a column of strings and columns of integers | one side converted by the affinity of the other, then the two compared | the comparison of two values of one kind: `name = '1'`, `pay = 7`, `pay > 2` ([below](#two-kinds-in-one-comparison)) |
| `pay < 'abc'`, `STRFTIME('%Y', joined) > 2010`, `joined >= '2020'` over a column declared a date | a number and a string: the number is below the string | `x = x`, true wherever `x` is not NULL, or `x <> x`, true nowhere |
| `a + b`, `a / b`, `CAST(a AS REAL)`, `AVG(a)`, `ROUND(x, 2)` | computed by SQLite's own rules: a float past 64 bits, NULL of a zero divisor, a float average | functions named as SQLite's own, which the provers read as functions and nothing more ([below](#arithmetic-in-sqlite)) |
| a condition where a value stands (`SELECT a > 1`, `SUM(a > 1)`) | the integer 1 or 0, and NULL where it is unknown | `CASE WHEN a > 1 THEN 1 WHEN NOT a > 1 THEN 0 END` |
| a number where a condition stands (`WHERE a`, `CASE WHEN a THEN …`) | true where it is not 0 | `a <> 0` |
| `VARCHAR(n)`, `CHAR(n)` | no length is enforced, and none is padded to | a string of no length |
| `SMALLINT`, `INT`, `TINYINT` | an integer of 64 bits | `bigint` |
| `PRIMARY KEY` | unique, and `NOT NULL` only where the column says so or is the table's row id, a lone `INTEGER PRIMARY KEY`: any other primary key column holds NULL, any number of them | `PRIMARY KEY` where no column of it holds NULL, and `UNIQUE` elsewhere |
| a column outside the `GROUP BY` keys that the keys make one value in each group (`SELECT t.title … FROM staff s JOIN team t ON s.team = t.id GROUP BY s.team`) | the value of some row of the group, which every row of it has | one more key of the group, which makes no more groups ([below](#a-column-outside-group-by)) |
| such a column of a table in the `FROM` where there is no `GROUP BY` (`SELECT name, COUNT(*) FROM staff WHERE name = 'ann'`) | that value, and NULL where there is no row | `MIN` of the column |
| `JOIN` or `INNER JOIN` without `ON` | a cross join | `CROSS JOIN` |
| a comma between tables (`FROM a, b JOIN c ON …`) | a join with no `ON`, of the rank of `JOIN` and grouped with the joins beside it from the left: the `ON` of a join after it reads the table before it | `CROSS JOIN`, in that grouping; to PostgreSQL a comma groups last, and that table is out of reach |
| `==` | `=` | `=` |
| `IIF(c, a, b)`, `IIF(c, a)`, `IIF(c1, a1, c2, a2, …, e)` | the value after the first condition that holds; the value left over where none does, or NULL where none is left over | the `CASE` of those conditions and values, under the rules a `CASE` is read by |
| `IFNULL(a, b)` | the first of the two that is not NULL | `COALESCE(a, b)` |
| a name in double quotes that names nothing (`name = "ann"`) | the string of its text | that string, where the name is known to name nothing ([below](#a-name-in-double-quotes)) |
| `VIRTUAL`, and `MATCH` where no value stands before it (`SELECT Match.id FROM Match`) | a name: the grammar has no place for the keyword there | the name ([below](#a-keyword-that-is-a-name)) |
| `CREATE UNIQUE INDEX i ON t (a, b)` | no two rows of `t` alike in `a` and `b` where neither is NULL; a `FOREIGN KEY` may point at the two | a unique key of the table, which a `FOREIGN KEY` of a table created after the index is read against |
| a column in parentheses as a select item, with no alias (`(a)`, `((t.a))`) | the column, named `a`: a query around a derived table reads it by that name | the column, without the parentheses |
| any other select item with no alias (`COUNT(*)`, `a + 1`, `1`) | named after its text as written, which a name in quotes spells in either case of its letters (`"count(*)"`, `[a + 1]`, `[1]`) | given a name no reference can spell, so that a reference by the name PostgreSQL would give it (`count`) does not resolve; a name that may be such a text is refused where it could be read off the item (the table of what is refused, below) |
| a chain of `UNION`, `INTERSECT` and `EXCEPT` | grouped from the left, `INTERSECT` like the others, with no parentheses | read only where the parser groups it so too: no set operation to the right of another |
| a final `ORDER BY` | read by SQLite's rules for a name: an alias of the select list first, then a column of the query's tables | compared apart from the plan as in the other dialects; a name that is no alias and that more than one table of the query may have is refused, since SQLite rejects it or, under a set operation, reads another query's column |

### A name in double quotes

SQLite looks a name in double quotes up like any other where a value stands: among the columns of
the query's tables and of the queries around it, a table's row id among them, and among the
aliases of the select list. A derived table's columns are called by an alias, by a column's own
name, or by the text of the select item as it is written (`"COUNT(*)"`), and where two would be
called alike SQLite makes a name up (`a:1`). Only where the name is none of these is it a string.

The frontend does not work out which names are in reach at a place. It reads such a name as a
string where **its text is written nowhere else in the pair**: not in the tables, not in either
query, in any case of its letters. Then no table, column or alias is called so, and no select
item is written so. Three places do not count, because no name begins or ends inside one: the
inside of a string, the inside of a comment, and another name in double quotes that stands where
a value stands, which is the same string. Nor does the middle of a word: `"T"` is not written in
`t1`. So `name = "ann"` against `name = 'ann'` is read, and against `SELECT id AS ann` it is not:
the name is left a name, and the lowering refuses the column it does not find.

Three more are no strings. A row id's name (`"rowid"`) and a name SQLite makes up (`"a:1"`,
`"column1"`) are never read as one. A text with `"`, a backtick, a backslash or a control
character in it is not read: another way of quoting writes the first two twice, and PostgreSQL
may take the third for an escape. And a select item that is such a name and nothing more,
`SELECT "x" FROM t`, is the string while SQLite calls its column `x`, so where the same name
stands once more in the statement the pair is refused: the other may be that column, which under
a `LEFT JOIN` is NULL where the string is not.

A name that the dialect's rule for names does not allow (`"St. Louis"`, `"O'Brien"`) is read
where it is such a string, wherever it is written, and refused otherwise.

### A keyword that is a name

SQLite's parser takes a keyword for a name wherever its grammar has no place for the keyword.
For most keywords that depends on what follows, and the frontend reads none of them as a name
outside quotes. Two it reads, because the place is decided by the token before:

* `VIRTUAL` is a keyword only in `CREATE VIRTUAL TABLE`. Anywhere but after `CREATE` it is a
  name.
* `MATCH` is an operator, which follows a value, and a clause of `REFERENCES`, which follows the
  table referred to and its columns. After `(`, `,`, `.`, a comparison sign, and the keywords
  `SELECT`, `DISTINCT`, `ALL`, `FROM`, `JOIN`, `ON`, `WHERE`, `AND`, `OR`, `BY`, `HAVING`,
  `CASE`, `WHEN`, `THEN`, `ELSE`, `BETWEEN`, `AS`, `TABLE`, `EXISTS` and `REFERENCES` no value
  has ended, and it is a name. After `NOT` it may be either (`a NOT MATCH b`), and it is left
  the keyword, as it is after any other keyword and after a name, a number, a string and `)`.
  Left the keyword, it is refused wherever SQLite would take it for a name.

`tests/fuzz/sqlite_engine.rs` asks SQLite of each of these places.

### A `LIMIT` in SQLite

A `LIMIT` is read wherever a query is: at the end of either query of the pair, in a derived
table, a `WITH` query or a subquery, and after a set operation, which it then slices whole. It
becomes the `Sort` node a slice is in every dialect. What is SQLite's own:

- **No tie is left open.** The other dialects take a slice for a function of its rows, as if the
  database settled ties alike on both sides ([above](#a-row-slice-is-taken-as-deterministic)).
  SQLite does not: of the rows that tie where the `LIMIT` cuts it keeps the ones it reads first,
  and the order it reads rows in follows how the query is written and run. Over
  `team (id, title)` holding `(1, 'bob')` and `(2, 'ann')`, and `staff (id, name, pay)` holding
  `(1, 'ann', 5)` and `(2, 'bob', 5)`,

  ```sql
  SELECT s.name FROM staff AS s JOIN team AS t ON s.name = t.title ORDER BY s.pay DESC LIMIT 1
  SELECT s.name FROM team AS t JOIN staff AS s ON s.name = t.title ORDER BY s.pay DESC LIMIT 1
  ```

  return `ann` and `bob`: the same rows, sliced alike, and two answers. The reading above would
  prove the two equal, and `sqleq-fuzz` would not contradict it, since it takes no difference
  from the rows a tie chose ([fuzz.md](fuzz.md#the-sqlite-engine)). So in this dialect a slice is
  read only where the plan says it keeps the same rows however ties are settled
  (`sqlite::settled`):

  - it keeps no row (`LIMIT 0`); or
  - no two rows it sorts tie: the columns sorted by hold a set of columns no two of those rows
    agree on, two NULLs agreeing as they tie; or
  - two rows that tie are one row twice: every column of the rows sorted is sorted by, or holds
    one value in all of them, being a literal or a column of a query around.

  The columns no two rows agree on are read off the plan and nothing else (`sqlite::row_keys`):
  a key of a table none of whose columns holds NULL, which a primary key that SQLite lets hold
  NULL is not; the keys of a grouping; all the columns of a `DISTINCT`; a key of each side of a
  join, taken together; and a key of the rows a filter, a slice, an `EXCEPT` or an `INTERSECT`
  keeps some of. A projection keeps the keys whose columns it returns as they are. `ORDER BY pay
  DESC, id LIMIT 1` over `staff` is read, and so is the join above sorted by `s.pay DESC, s.id,
  t.id`; `ORDER BY pay DESC LIMIT 1` is refused, and so is a `LIMIT` with no `ORDER BY`, unless
  it keeps no row or reads one row at most, or rows that are all alike (`SELECT 1 FROM staff
  LIMIT 2`). The rule is conservative: a join on a key of one side whose slice is sorted by a
  key of the other is refused, although no two of its rows tie.

  A slice the two queries end in alike is held to the same rule. The frontend drops such a slice
  from both sides before it lowers them (`normalize::strip_identical_pagination`), which is sound
  where the slice is a function of its rows and not otherwise: the two joins above end alike. So
  a pair that writes a `LIMIT` is lowered once with every slice in place, for this check alone
  (`sqlite::keeping_slices`), and a refusal there is the pair's.

  One statement spelled twice is read whatever it leaves to a tie. Two queries that are alike
  token for token, but for the case of a keyword or a name, the quotes around a name (backticks,
  brackets or none), the words `AS` before a name, `INNER` before `JOIN`, `OUTER` in `LEFT OUTER
  JOIN` and `ASC`, `==` for `=`, and the names their tables go by, are one program to SQLite,
  and one program over one database keeps the same rows twice (`sqlite::one_statement`). The
  names the tables go by are compared as the places of their tables, and only where the text
  says which table each stands for: a name given to two tables, or written anywhere but where
  it is given, before a `.` and at the end of a name after one, may be another thing of that
  name somewhere, and the pair is then two statements. So are the same tables joined the other
  way round, the two sides of a comparison exchanged, a join written with a comma, and any
  difference in a string, a number, a name in double quotes or an alias of a select item.
  `SELECT s.name FROM staff AS s ORDER BY s.pay DESC LIMIT 1` beside ``SELECT `staff`.`name`
  FROM `staff` ORDER BY `staff`.`pay` DESC LIMIT 1`` is read.
- **The counts.** `LIMIT n`, `LIMIT n OFFSET m` and `LIMIT m, n`, with whole numbers written out
  in digits. `LIMIT m, n` is `LIMIT n OFFSET m`, the count last, and an offset of 0 is left out,
  so that `LIMIT 0, n` is the plan of `LIMIT n`. To SQLite a negative count is no bound and a
  negative offset skips nothing; a float is the count where it is whole, a string where it reads
  as a number, an expression its value, and anything else an error once the query runs. None of
  those is read. `LIMIT ALL`, an `OFFSET` with no `LIMIT` and `FETCH` are not SQLite's, and are
  refused although the parser reads them.
- **Where a NULL sorts.** Each key of a slice carries the placement SQLite gives its NULLs: first
  where the key ascends and last where it descends, unless the key says otherwise. `ORDER BY pay
  LIMIT 1` and `ORDER BY pay NULLS LAST LIMIT 1` are two slices here, and one to PostgreSQL.
- **The order of the values.** A key is a column of one kind (the second list
  [above](#sound-by-refusal-twice)), and SQLite sorts two values of one kind as the plan's type
  orders them: numbers by their value, strings by their bytes. A key under a `COLLATE` is
  refused.
- **The first row of a sorted column** is lowered as the `MIN` or `MAX` it is, under the
  conditions PostgreSQL's is ([above](#the-first-row-of-a-sorted-column-is-its-extremum)), read
  with SQLite's placement of NULLs. `(SELECT e … ORDER BY e DESC LIMIT 1)` is `MAX(e)` as it
  stands, a NULL being last there. `ORDER BY e LIMIT 1` is `MIN(e)` only where no row sorted
  holds a NULL: a top-level conjunct of the `WHERE` says `e IS NOT NULL`, or `e` is a column
  SQLite holds to `NOT NULL`, which is one declared so or the row id and no other primary key.
  SQLite's `MIN` and `MAX` compare as its `ORDER BY` does over values of one kind. The keys
  that order nothing ([above](#a-row-slice-is-taken-as-deterministic)) are not dropped in this
  dialect, so `ORDER BY id, pay LIMIT 3` and `ORDER BY id LIMIT 3` are two plans.
- **A subquery used as a value** may be a query cut by a literal `LIMIT 1` or `LIMIT 0`,
  whatever it skips: it returns one row at most, and that is the row SQLite takes. Which row
  that is must not hang on a tie, as for any other slice.
- **Groups sorted by an aggregate that is no select item** (`SELECT team FROM staff GROUP BY team
  ORDER BY COUNT(*) DESC, team LIMIT 1`). SQLite computes the aggregate beside the select list and
  sorts the groups by it. The lowering has no column to sort by there, and refuses the key in
  the other dialects; in this one the query is lowered with the aggregate as one more select
  item, sliced, and projected back onto the items written (`lower::grouped_slice_widened`). One
  more item changes no group and no other item. It is not done under `DISTINCT`, where one more
  item is another row, and a position in the `ORDER BY` past the items written is refused, as
  SQLite rejects it: it would count the item added. A key that is a column outside the
  `GROUP BY` stays refused with every such column.

`tests/fuzz/sqlite_engine.rs` asks SQLite of each reading, the two joins above among them, and
of two spellings of a statement by the program `EXPLAIN` lists for each.
`tests/pairs-sqlite/slices/` holds a pair for each reading beside the pair PostgreSQL's reading
of the same text would prove. `tests/pairs-sqlite/refusals/a_limit_over_rows_that_tie.sql` is the pair
of the two joins, with the rows that tell them apart.

### Arithmetic in SQLite

SQLite computes with integers of 64 bits and with floats, and an operation says by its operands
which. None of its operations is the provers' own of the same sign: cvc5's `+` is of unbounded
integers and its `/` is total. So each is in the plan under a name of this dialect's
(`q_lite_…`), which `sqleq-solver` and `sqleq-cvc5` read as a function they know nothing of
but that it is one, and that may be NULL:

| in the pair | to SQLite | in the plan |
|---|---|---|
| `a + b`, `a - b`, `a * b`, `-a`, of integers | the integer where 64 bits hold it; past them the float of the same operation over the floats of the operands | `q_lite_add_int`, `q_lite_sub_int`, `q_lite_mul_int`, `q_lite_neg_int`, the operands of `+` and `*` in one order |
| `a / b`, `a % b`, of integers | the quotient cut towards zero; the remainder, with the sign of the dividend; NULL where `b` is 0 | `q_lite_div_int`, `q_lite_mod_int` |
| the same signs with a float operand | the integer operand made a float, and the operation of two floats; `%` of the integers of the two, as a float | `q_lite_add_float` and its kin, over `q_lite_real` of the integer; an integer written out is the float written out, so `x * 100` and `x * 100.0` are one plan |
| `CAST(a AS REAL)` (`FLOAT`, `DOUBLE`), `a * 1.0`, `a / 1.0` | the float of an integer, and a float itself | `q_lite_real(a)`; a float is left as it is |
| `CAST(x AS INTEGER)` (`INT`, `BIGINT`) | a float cut towards zero and held to 64 bits | `q_lite_int(x)` |
| `AVG(a)`, of integers | a float: their sum over their count | the plan of `CAST(SUM(a) AS REAL) / COUNT(a)` |
| `ROUND(x)`, `ROUND(x, n)` with `n` written out | always a float: of an integer the float of it, of a float the nearest with `n` digits, of which SQLite reads 30 at most | `q_lite_real(a)`; `q_lite_round_n(x)` |
| `ABS(x)` | the distance from zero | `ABS`, the provers' own |

So `CAST(a AS REAL) / b`, `a * 1.0 / b` and `a / CAST(b AS REAL)` are one plan, and `a / b` is
another: the first three divide, and the last cuts.

**Past 64 bits.** The result of integer arithmetic is a whole number that SQLite holds as an
integer or as a float. To a comparison the two are one number: SQLite compares an integer and a
float exactly, and `-9223372036854775807 - 2`, the float -9223372036854775808.0, is equal to the
least integer. To arithmetic they are two: the integer plus 1 is the next integer, and the float
plus 1 is the float again. A prover that knew such a result only by its value could put one for
the other. So the plan is held to this:

* Such a result is read as a value by what treats the two alike: a comparison, a key of a
  grouping or an order, `DISTINCT`, a `CASE`, `MIN` and `MAX`, a cast to a float or to an integer,
  `ABS`.
* Arithmetic over such a result reads the arithmetic that made it. `a + b - 1` is
  `q_lite_sub_int(q_lite_exact(s, a, b), 1)`, where `s` spells `a + b`: a function of the
  spelling and of the integers that went in, which are one value each. Two such terms are equal
  to a prover only where the spellings are one and the integers equal, and SQLite then computes
  one thing. `(a + b) + c` and `a + (b + c)` are two plans, and differ where `a + b` leaves 64
  bits and `b + c` does not.
* Refused: `/` and `%` of such a result (SQLite then divides two floats, and the quotient need
  be no whole number, which the plan's type says it is); `SUM` and `AVG` of one (a sum of floats
  is the order the rows were met in); and arithmetic over one read through a column, a `CASE` or
  a call, where the arithmetic that made it is out of sight. A quotient of two integers leaves 64
  bits by one divisor only, -1, and a quotient by any other number written out is an integer, as
  a remainder always is.

A `CASE` or a `COALESCE` over a float and an integer written out (`COALESCE(rate, 0)`) returns
either as it is. It is read where it is compared or returned, and refused under arithmetic, which
SQLite computes with the one it is.

**What a proof does not use.** The functions have no meaning to a prover, so it proves nothing
from `a + 0 = a`, from the grouping of `+`, or from `a - a = 0`; the second is false of SQLite
past 64 bits, and the others cost proofs. What it does use is that one operation over equal
operands is one result, with the operands of `+` and `*` in either order, and the rewritings of
the table above.

**What a proof does not speak of.** SQLite fails on `ABS` of the least integer and on a `SUM` of
integers that leaves 64 bits, and no proof speaks of a database on which a query fails
([below](#what-the-provers-are-told)). `AVG` does not fail there: past 64 bits it adds the
integers as floats, in the order it meets them. The plan's average is the float of the integers'
sum over their count, which is what SQLite returns wherever that sum is an integer of 64 bits,
and a proof that reads an `AVG` is of those databases.

`tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each line above, as comparisons SQLite makes
itself over generated rows, since the fuzzer compares two floats to a tolerance and cannot tell
the last bit of one. `tests/pairs-sqlite/arithmetic/` holds a pair for each reading, beside pairs
that PostgreSQL's reading of the text would prove and SQLite tells apart.

### Strings in SQLite

A string of a typed row is text: characters, none of them U+0000. SQLite's `=` and its order
compare two strings byte by byte, as the plan's do. Its functions of strings are not PostgreSQL's
of the same names, so each that differs is in the plan under a name of this dialect's
(`q_lite_…`), a function to every prover:

| in the pair | to SQLite | in the plan |
|---|---|---|
| `x LIKE 'pattern'` | the match that ignores the case of the ASCII letters; `%` is any run of characters and `_` any one; nothing is an escape | `LIKE` of `q_lite_lower(x)` and the pattern in lower case |
| `LOWER(x)`, `UPPER(x)` | the ASCII letters mapped, and every other character left | `q_lite_lower`, `q_lite_upper`; of two applied in turn, the last |
| `a \|\| b`, of two strings | the two joined | `\|\|`, the provers' own |
| `SUBSTR(x, start)`, `SUBSTR(x, start, length)`, also spelled `SUBSTRING`, with a start and a length written out, neither negative | the characters from `start`, counted from 1, as many as `length` | `SUBSTRING`, the provers' own: PostgreSQL's takes the same characters |
| `SUBSTR` from or for any other whole number | a negative start counts from the end, and a negative length takes the characters before the start | `q_lite_substr` |
| `LENGTH(x)`, `INSTR(x, y)` | the count of characters; the place of the first `y` in `x`, counted from 1, or 0 | `q_lite_length`, `q_lite_instr` |
| `REPLACE(x, y, z)` | `z` for each `y` in `x`, and `x` where `y` is empty | `q_lite_replace` |
| `TRIM(x)`, `LTRIM(x)`, `RTRIM(x)`, and each of `x, y` | blanks, or the characters of `y`, taken off both ends, the left or the right | `q_lite_trim`, `q_lite_ltrim`, `q_lite_rtrim` |
| `CAST(x AS INTEGER)`, `CAST(x AS REAL)`, of a string | the number the string begins with, past its blanks: an integer held to 64 bits, or a float; 0 where it begins with none | `q_lite_text_int`, `q_lite_text_real` |

**`LIKE`.** To match without the case of the ASCII letters is to match the value and the pattern
in lower case with a match that tells case apart, which PostgreSQL's `LIKE` is, and the plan says
exactly that: SQLite's `LOWER` of the value, and the pattern written in lower case. So `'%al%'`
and `'%Al%'` are one pattern, `name LIKE 'a%'` and `LOWER(name) LIKE 'a%'` one plan, and `=`,
which tells `'ANN'` from `'ann'`, is another operation than a `LIKE` with no wildcard.
`sqleq-cvc5` reads a pattern as the regular expression it is, over a value it knows nothing of
but that it is a function of `x`: it proves `name LIKE 'ann'` equal to `LOWER(name) = 'ann'`, and
has no way to `name = 'ann'`. The pattern is read where it is a string written out, which the
frontend can put in lower case. A backslash in one is itself to SQLite and an escape to
PostgreSQL's `LIKE`, and is refused, as `ESCAPE` is.

**Of a number.** SQLite's functions of strings take a number as the text it writes the number as
(`LENGTH(12)` is 2, and `1.0 || 'x'` is `'1.0x'`). That text is not in the plan, so a number
where one of them reads a string is refused. The other way round, `SUBSTR` cuts a float to an
integer and reads a string as the number it begins with: a start and a length are read where they
are whole numbers. A result of integer arithmetic there (`INSTR(x, ':') - 1`) is read by its
value, [which arithmetic may not do](#arithmetic-in-sqlite): `SUBSTR` takes the integer of the
number, and the float of the least integer is the least integer. Arithmetic over a string stays
refused: there the string is an integer or a float by what it spells (`'7' + 0` is an integer and
`'7.0' + 0` a float), where a `CAST` says which. The one string read there is a `STRFTIME` that
writes digits alone ([below](#dates-in-sqlite)).

**`||` beside arithmetic.** SQLite ranks `||` above `*`, and the parser beside it: `2 * 3 || 4`
is `2 * (3 || 4)` to SQLite, 68, and `(2 * 3) || 4` to the parser. Beside arithmetic, one of the
two is read in parentheses only.

**NULL.** Each of these functions but `REPLACE` is NULL where an argument is and of no other
arguments. `sqleq-solver` and `sqleq-cvc5` are told so by name, as they are of PostgreSQL's casts.
`REPLACE` returns its first argument where the
second is the empty string, whatever the third is (`REPLACE(x, '', NULL)` is `x`), so it is a
function that may be NULL or not of any arguments, to every prover.

`tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each line above over generated rows, and
PostgreSQL of what its `SUBSTRING` and `LIKE` return of the same strings.
`tests/pairs-sqlite/strings/` holds a pair for each reading, beside pairs that PostgreSQL's
reading of the text would prove and SQLite tells apart.

### Dates in SQLite

SQLite has no type of dates. A column declared `DATE` or `DATETIME` holds a string in a typed row,
and the date and time functions read strings: a time value (`'2014-03-05'`, `'2014-03-05
10:11:12'`), the modifiers after it (`'+1 month'`, `'start of year'`) and, of `STRFTIME`, a format
before it. Each is in the plan as a function of its arguments:

| in the pair | to SQLite | in the plan |
|---|---|---|
| `STRFTIME(format, x, …)` | the time value, after its modifiers, written under the format: a string | `q_lite_strftime` |
| `DATE(x)` | `STRFTIME` of `x` under `%Y-%m-%d`, whatever string `x` is | `q_lite_strftime` under that format |
| `DATE(x, …)` with modifiers, `TIME(x, …)`, `DATETIME(x, …)` | the date, the time, or both, of the time value after its modifiers: a string | `q_lite_date`, `q_lite_time`, `q_lite_datetime` |
| `JULIANDAY(x, …)` | the day of the Julian calendar, a float | `q_lite_julianday` |
| `+`, `-`, `*`, `/`, `%` and the negative of `STRFTIME` under `%Y`, `%m`, `%d`, `%H`, `%M`, `%S`, `%j`, `%W` or `%w` | the string is digits, with a sign before them at most, and arithmetic reads the integer they spell | the arithmetic of `q_lite_text_int` of it, which is the cast of the string to an integer |

**`subsec`.** `TIME(x)` and `DATETIME(x)` write what `STRFTIME` writes under `%H:%M:%S` and
`%Y-%m-%d %H:%M:%S` of every time value but one: the string `subsec` (or `subsecond`) in the place
of a time value is the present moment with the fraction of its second, and of it `TIME` writes
`'13:05:36.574'` where `STRFTIME` under `%H:%M:%S` writes `'13:05:36'`. The same word as a
modifier does the same to them. A column may hold that word, so the two are functions of their
own in the plan, and only `DATE`, which has no second to write, is one plan with its format.

**NULL.** Each of these is NULL of a NULL argument. It is NULL of other arguments as well: of a
string that is no time value, no modifier or no format (`STRFTIME('%Y', 'abc')`, `DATE(x,
'bogus')`), and past the year 9999. So the provers are told nothing of where one is NULL, and a
pair that turns on a date function's being NULL of a NULL stays unproved.

**A string, and a number to arithmetic alone.** `STRFTIME('%Y', x)` is the string `'2014'`, equal
to `'2014'` and to no number: against a number SQLite compares a string as a string, which sorts
after every number, so `STRFTIME('%Y', x) > 2010` holds of every year there is, and is read as
that ([below](#two-kinds-in-one-comparison)). Arithmetic converts a string to the
number it begins with, an integer or a float by what the string spells. Under the nine formats of
the table every result spells an integer, the one `CAST(… AS INTEGER)` reads of the string, so
`STRFTIME('%Y', a) - STRFTIME('%Y', b)` is one plan with the difference of the two casts. Two
formats that look alike are not among the nine. `%J` writes `2456721.5` at midnight and `2456722`
at noon, a float and an integer. `%s`, the seconds since 1970, writes them with their fraction
(`'1394014272.345'`) under `subsec`, as a modifier or in the place of the time value, which a
column may hold; the nine write the same digits under it. And only arithmetic reads so: `ABS` and
`ROUND` of a string are floats whatever it spells, and of a string they stay refused.

**The clock.** A function of its arguments is what each of these is at one moment and on one
machine. SQLite reads the clock where a time value is `'now'`, in any case of its letters, or
`'subsec'`, where a date function is given no time value, and for `CURRENT_DATE`, `CURRENT_TIME`
and `CURRENT_TIMESTAMP`; it reads the time zone of the machine for the modifiers `'localtime'` and
`'utc'`. No pair is compared under either. So the frontend refuses a query that calls a date
function and writes one of these words out as a string anywhere in it: among the function's
arguments, or where a `CASE`, a derived table or a `WITH` may hand it on. That is more than SQLite
reads as the clock (`WHERE name = 'now'` beside a `DATE(joined)` is refused too), and it is not
all of it: a query may compute the word (`'no' || 'w'`), and a typed row may hold it in a column a
query hands to `DATE`. There **a proof is of the two queries run at one moment on one machine**,
and says no more: every reading above holds of any string at one moment, which is why `TIME`,
`DATETIME` and `%s` are read as they are. The SQLite engine compares no row on which a date
function reads the clock or the time zone (`docs/fuzz.md`).

**A number as a time value** is a day of the Julian calendar to SQLite, or a count of seconds
under the modifier `'unixepoch'`. The dialect reads the date functions of strings, and refuses a
number there.

`tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each line above over generated rows, and
`tests/pairs-sqlite/dates/` holds a pair for each reading.

### Two kinds in one comparison

SQLite compares a number with a string, and first decides what each side is. It converts by
**affinity** (<https://sqlite.org/datatype3.html>, 4.2): a column has the affinity of its declared
type, a `CAST` that of the type it names, and every other value, computed or written out, has
none.

* Where one side has the affinity of a number (a column of integers, of floats or of dates) and
  the other does not, a string on the other side becomes the number it spells, where the whole of
  it spells one.
* Where one side has the affinity of a string (a column of strings) and the other has none, a
  number on the other side becomes the text SQLite writes it as.
* Otherwise nothing is converted.

Then every number is below every string, two numbers compare as numbers, an integer with a float
exactly, and two strings byte by byte.

In a typed row a column's values are of one kind, so the kinds of the two sides and their
affinities say what the comparison comes to, and the plan holds that in place of the comparison
the lowering wrote:

| in the pair | to SQLite | in the plan |
|---|---|---|
| a column of strings against a number written out: `name = 1`, `name < 2.5` | the number as text, `'1'` and `'2.5'` | the comparison of two strings, `name = '1'` |
| a column of numbers against a string written out that spells a number: `pay = ' 7 '`, `rate < '1.5'` | the number the string spells | the comparison of two numbers, `pay = 7` |
| an integer against a float written out, or a string that spells one: `pay > 2.5`, `pay > '2.5'`, `pay = '2.5'` | the two numbers, compared exactly | the integer against the whole number next to the float, `pay > 2`; an `=` that holds of no row |
| a number and a string that both stay what they are: a column of numbers against a string that spells no number (`pay < 'abc'`), two values of no affinity (`SUBSTR(name, 1, 4) = 2014`, `STRFTIME('%Y', joined) > 2010`, `pay + 0 = '1'`) | the number below the string, in every row | `x = x` of each side that may be NULL, true wherever none is, where the comparison holds of a number and a string; `x <> x`, true nowhere, where it does not |
| a column declared a date against a number, or a string that spells one: `joined > 2020`, `joined >= '2020'`, `joined BETWEEN '2020' AND '2021'` | the date of a typed row spells no number: a string, above the number | the same `x = x` or `x <> x` |
| a date and a string under `=` or `<>`, and under an order where the date is computed or the string is written out and spells no number: `joined = '2020-01-01'`, `joined < '2020-06-01'`, `joined = name` | the two strings, whatever SQLite converts: the date spells no number, and equals no string that does | the comparison of two strings the lowering wrote |

`a BETWEEN x AND y` is `a >= x AND a <= y` to SQLite, `CASE a WHEN x` is `a = x`, and
`a IN (x, y)` is `a = x OR a = y` with no affinity taken from `x` or `y`. Each is read as those
comparisons, an `IN` list where every member is written out.

**What a string spells.** To SQLite a string is a number where the whole of it, between blanks,
is a sign or none, digits with one point among them or none, and an exponent or none. `'0x10'`,
`''`, `'1 2'` and `'1,5'` spell no number and stay strings. The dialect reads the number of a
string as it reads a number written out: an integer in at most 18 digits, a number with a point in
at most 15, which is one float however it is read. A string that spells a number with an exponent
or in more digits is a number to SQLite all the same, so a comparison of it with a column of
numbers is refused, and with a column declared a date it is read, since any number is below a
date.

**What a number is written as.** An integer is its digits (`007` is `'7'`). SQLite 3.55 writes a
float in 17 digits and shortens them to the shortest spelling that reads back as the float only
where the sixteenth digit comes out clean, which it does not for every float: `0.000986` is
written `0.0009859999999999999`. The dialect reads the text of a float written out from 0.001 up
to 10^15 whose shortest spelling has at most 12 digits (`1.5`, `100.0`, `0.25`), where SQLite
writes that spelling, and refuses the comparison of any other float with a column of strings.

**What is refused**, since the rows decide it or the plan does not tell:

* a column of numbers against a string that is read or computed (`pay = name`,
  `rate = SUBSTR(name, 1, 2)`): the number the string spells in one row, a string in the next;
* a column of strings against a number that is computed (`name = pay + 1`), which SQLite compares
  as the text it writes the number as;
* an order of a date column and a string that is read or computed (`joined < name`), which sorts
  below every date in the rows where it spells a number;
* an integer against a float that is not written out (`pay < rate`,
  `pay > (SELECT AVG(pay) FROM staff)`): SQLite compares the two numbers exactly, and the plan
  has no comparison of an integer with a float;
* two values written out (`'1' = 1`);
* a comparison of two kinds over a `CAST`, a column of a set operation, `MIN` or `MAX`. A `CAST`
  has the affinity of its type and a column of a set operation that of either side, which the
  walk does not follow, and the lowering writes the first row of a sorted column, which has the
  affinity of the column, as its `MIN` or `MAX`, which has none;
* every comparison of two kinds in a pair where the reader itself has dropped what tells a column
  from a value: a float times `1.0` or over `1.0` read as the float, a `CAST` of a number written
  out read as the number, a `CAST` of a float to a float read as the float (which may be a column
  of a derived table that computes it, with no affinity where the `CAST` has one), a value read
  as a condition, and an `IN` list with a member that is not written out, which SQLite holds
  against the value before `IN` without the affinity a column would have.

Outside a comparison two kinds do not meet: a `CASE`, a `COALESCE`, a `NULLIF`, an `IN` over a
subquery and a set operation over values of two kinds stay refused.

`tests/fuzz/sqlite_engine.rs` asks SQLite 3.55.0 of each line above over generated rows, and
`tests/pairs-sqlite/kinds/` holds a pair for each reading.

### A column outside `GROUP BY`

SQLite accepts, in the select list and the `HAVING` of a grouped query, a column that is no key
and stands in no aggregate, and returns it from one row of the group: some row, or beside a single
`MIN` or `MAX` a row that holds the extremum. The query has one answer where every row of a group
has the same value there, and there the column is read: the lowering adds it to the keys, which
makes no more groups (`lower::determined`, which the MySQL dialect reads by too). A column is one
value in each group where it is

* a key of the `GROUP BY`, written as the column;
* equal to such a column in every row the query groups: `x = y` between two columns of the query's
  own tables, written as one of the conjuncts of `WHERE` or of the `ON` of an inner join. A row of
  the join has the two equal and not NULL, or, where a later `LEFT JOIN` filled both, both NULL;
* held to a value written out by a conjunct of `WHERE` (`x = 5`, `x = 'ann'`);
* a column of a table one of whose keys is among such columns, each column of that key saying
  `NOT NULL` or standing in one of those equalities.

The last is where SQLite differs. It holds two rows apart by a `PRIMARY KEY` or a `UNIQUE` key only
where neither has a NULL in the key ([above](#what-sqlite-reads-otherwise-and-the-plan-states)),
so the rows with a NULL there may be many, and they are one group: over
`staff(code TEXT UNIQUE, name TEXT)`, `SELECT code, name FROM staff GROUP BY code` returns one
row for all the staff with no code, with the name of one of them. An equality holds of no NULL.
So a key column in one of the equalities is NULL only in a row an outer join filled, and such
rows are a group of their own in which every column of the table is NULL; every other group
agrees on a key with no NULL in it, and is one row of the table.

The two sides of an equality are of one kind as the plan has kinds, two whole numbers or two
strings. Two whole numbers are equal where they are one number, and two strings where they are the
same bytes; a column declared a date is a string here, and equal to a text column where the two
are the same string, since the text that spells a number is no value of a date column in a typed
row. Of two kinds SQLite converts one side, and several values of it are then equal to one of the
other: `'3'`, `'3.0'` and `' 3 '` to the integer 3. So nothing is read off an equality of two
kinds, nor off one with a float column or a side that is computed. And nothing off the `ON` of an
outer join, `IS NOT NULL`, two inequalities, or the keys of a derived table: what follows from
those all the same is refused, as before.

A select that aggregates with no `GROUP BY` has one group, of all its rows, and has it where there
is no row too: SQLite then returns NULL for a column of a table in its `FROM`. Such a column that
`WHERE` makes one value over the rows is read as its `MIN`, which is that value, and NULL over no
row. It is not made a key, which would leave no group where there is no row. To the audit of
comparisons it is a `MIN` and has the affinity of no column, so a comparison of two kinds over it
is refused ([above](#two-kinds-in-one-comparison)), where the same column in a group of a
`GROUP BY` is a key and keeps its affinity.

Only a column of a table is read so. A column of a query in the `FROM`, or of a `WITH` query, is
to SQLite the expression that query computes, and over no row it computes it with every column
NULL: `SELECT x, COUNT(*) FROM (SELECT 7 AS x FROM staff) AS d WHERE x = 7` returns 7 beside the
count 0 where `staff` is empty, and `MIN(x)` is NULL there; `COALESCE(pay, 7) AS x` gives 7 too,
and `pay AS x` gives NULL. A column of a query around keeps its value. Both are refused with no
`GROUP BY`; under a `GROUP BY` there is no group of no row, and they are read as any column is.

A column whose rows differ within a group stays refused: which row SQLite returns is its choice,
and on SQLite 3.55.0 it is the first row of the group it reads. So does SQLite's rule beside one
`MIN` or `MAX`: the plan has no operator for the row that holds an extremum, and where several rows
hold it the choice among them is SQLite's again.

### What is refused, by name

Each of these is something SQLite accepts and means in its own way. The frontend names it in its
refusal, and a later change reads it once the plan can say what SQLite computes
([#484](https://github.com/datadog-labs/sqleq/issues/484)).

| in the pair | to SQLite | to PostgreSQL |
|---|---|---|
| two kinds in one `CASE`, `COALESCE`, `NULLIF`, `IN` over a subquery or set operation (`COALESCE(pay, 'none')`), and in a comparison the rows decide or the plan does not tell ([above](#two-kinds-in-one-comparison): `pay = name`, `name = pay + 1`, `joined < name`, `'1' = 1`, `CAST(pay AS REAL) = '1'`) | converted by the affinity of the columns, then compared by class: a number is below every string | an error, or the literal read as the column's type |
| an integer against a float that is not written out (`pay = rate`, `pay > (SELECT AVG(pay) FROM staff)`) | compared as the two numbers, exactly | the integer as a float, which past 2^53 is another number |
| arithmetic over a string (`name + 0`, `-name`, `SUBSTR(joined, 1, 4) + 1`, `STRFTIME('%J', joined) + 0`, `STRFTIME('%s', joined) + 0`, `ABS(STRFTIME('%Y', joined))`); a cast of one to a number is read ([above](#strings-in-sqlite)), and so is a `STRFTIME` that writes digits alone ([above](#dates-in-sqlite)) | the number the string begins with, an integer or a float by what it spells, and 0 where it begins with none; `ABS` and `ROUND` make a float of any string | an error |
| `/` or `%` of what integer arithmetic computes (`(a + b) / c`), `SUM` or `AVG` of it, arithmetic over it read through a column, a `CASE` or a call ([above](#arithmetic-in-sqlite)) | past 64 bits the result is a float, and the operation one of floats | an error past 64 bits |
| arithmetic over a `CASE` or a `COALESCE` that returns a float or an integer written out (`COALESCE(rate, 0) * 2`) | computed with the one it is | with a float |
| a condition as an operand of a comparison, of arithmetic, of `IS NULL`, `BETWEEN` or `IN`, outside parentheses (`a = b < c`) | `=`, `<>`, `IS` and `IN` rank below `<`: `a = (b < c)` | an error: its comparison signs rank alike and do not chain |
| `+` before a value | the value, of whatever kind | of a number only |
| `\|\|` of a number, and a number where `LIKE` or a function of strings reads a string (`pay \|\| ''`, `pay LIKE '1%'`, `LENGTH(pay)`) | the text SQLite writes the number as | an error, or PostgreSQL's text of it |
| `\|\|` beside arithmetic, outside parentheses (`2 * 3 \|\| 'x'`) | `\|\|` ranks above `*`: `2 * '3x'`, which is 6 | `\|\|` ranks below `+`: `'6x'` |
| `LIKE` with a pattern that is no string written out, with a backslash in it, or with `ESCAPE`; `GLOB`, `REGEXP`, `MATCH` | a backslash is itself; `GLOB` tells case apart, `REGEXP` and `MATCH` are no functions until one is loaded | a backslash is an escape; other operators, or none |
| `SUBSTR` from or for a float or a string (`SUBSTR(name, 2.9)`, `SUBSTR(name, '2')`) | the float cut to an integer; the number the string begins with | an error, or a pattern |
| `SUBSTRING(x FROM 2)`, `SUBSTR(x, 1 FOR 2)`, `TRIM(BOTH y FROM x)` | an error: SQLite has commas there | what the parser reads them as |
| `'now'`, `'localtime'`, `'utc'` or `'subsec'` written anywhere in a query that calls a date function; a date function with no time value (`DATE()`, `STRFTIME('%Y')`); `CURRENT_DATE`, `CURRENT_TIME`, `CURRENT_TIMESTAMP` | the clock, or the time zone of the machine ([above](#dates-in-sqlite)) | the clock too, under other names |
| a number as a time value or a modifier (`DATE(pay)`); `UNIXEPOCH`, `TIMEDIFF` | a day of the Julian calendar, or seconds; functions of SQLite's own | no such functions |
| a `CAST` to a string or to `NUMERIC`; every function but `COALESCE`, `IFNULL`, `NULLIF`, `IIF`, `ABS`, `ROUND`, the functions of strings [above](#strings-in-sqlite) and of dates [above](#dates-in-sqlite); `ROUND` to a number of digits not written out | SQLite's own conversions and functions, `MIN` and `MAX` of several arguments among them | PostgreSQL's |
| `SUM` and `AVG` of floats | the sum in the order the rows were met | the same, which is why PostgreSQL's are refused too |
| `TRUE`, `FALSE` | the integers 1 and 0 | booleans |
| a string where a condition stands (`WHERE name`) | true where the number it begins with is not 0 | an error |
| `a IS b`, `a IS NOT b` other than of `NULL` | an equality that holds of two NULLs | of booleans only |
| a subquery used as a value that may return several rows (one cut to a row by `LIMIT 1` is read) | the first of them | an error |
| a `LIMIT` or `OFFSET` that is no whole number written out in digits (`LIMIT -1`, `LIMIT 2.0`, `LIMIT '2'`, `LIMIT 1 + 1`) | no bound where the count is negative, and no row skipped where the offset is; the number a whole float is, or a string reads as; an error once the query runs otherwise | an error, or another count |
| `LIMIT ALL`, an `OFFSET` with no `LIMIT`, `FETCH` | an error | read |
| a `LIMIT` over rows its `ORDER BY` may leave tied, or with no `ORDER BY` (`ORDER BY pay DESC LIMIT 1`, `LIMIT 3`), also where both queries end in it alike, unless the two are one statement spelled twice ([above](#a-limit-in-sqlite)) | of the rows that tie, the ones it reads first, which two queries of the same rows may read in two orders | any of them; read as one choice made alike on both sides |
| a key of a `SELECT DISTINCT` under a `LIMIT` that the select list does not hold; a key of a grouped query under one that is neither a select item nor an aggregate | sorted by the value of some row | an error, which is how the lowering refuses it |
| `USING`, `NATURAL`, `RIGHT` and `FULL` joins, a join in parentheses, a derived table without an alias | read | read otherwise in part (the columns of `USING`), or not at all |
| an `ON` that names what a table after its join answers to, by a qualifier or by a column (`a JOIN b ON b.k = c.z JOIN c ON …`, and `… ON b.k = z …` where `c` has a `z`), in its subqueries too, though one of them may have a table of its own with that column | of an inner join, read: a name of an `ON` is looked up in the whole `FROM`, the tables after the join among them, before the queries around, and the condition is one over the whole `FROM`; of a `LEFT JOIN` an error, as is a bare name that a table before the join has too | an error, or the column of a query around that answers to the name, which is how the lowering would read it ([#500](https://github.com/datadog-labs/sqleq/issues/500)) |
| `HAVING` in a query with no `GROUP BY` and no aggregate among its select items (`SELECT 1 FROM staff HAVING COUNT(*) > 0`) | an error: an aggregate in the `HAVING` does not make the query an aggregate one | one group of all the rows |
| a bare name that may be the text of a select item (one in quotes that is no plain word, such as `"a - 0"` or `[count(a)]`, one that begins with a digit, `null`) where a derived table or `WITH` query of the same `FROM` computes a column with no alias, or one of a query around does and no table of this `FROM` has the name; in an `ON`, where a table after its join does | the column of that derived table where the name is its text as written, before any column of a query around; else whatever column has the name | the column of a table that has the name, of a query around too, which is how the lowering would read it: the derived table's column has no name there ([#501](https://github.com/datadog-labs/sqleq/issues/501)). Give the column an alias |
| a select alias named in `WHERE`, `ON`, `HAVING`, or inside a key of `GROUP BY` or `ORDER BY` | the select item, where no table of the query has a column of that name | a column of a query around, or an error |
| a keyword of SQLite as a name outside quotes, but `VIRTUAL` and `MATCH` where they are names ([above](#a-keyword-that-is-a-name)); `rowid`, `_rowid_`, `oid` | a keyword where the grammar takes one; the table's row id | a name; a column of its own |
| a name in double quotes that names nothing, and whose text is written elsewhere in the pair, or is a select item and stands once more in its statement ([above](#a-name-in-double-quotes)) | the string | an error, which is how the lowering refuses it |
| an index over part of a table (`WHERE`), over an expression or under a collation; one over a name in double quotes that is no column; one named as a table or another index is; a `UNIQUE` one created after a `FOREIGN KEY` to its columns was read | read; an index over the string, a `UNIQUE` one leaving the table one row at most; an error; a key the `FOREIGN KEY` is then enforced against | read otherwise, or an error |
| a table or an index whose name begins with `sqlite_` | an error: SQLite keeps such names for its own | a table |
| a column outside the `GROUP BY` keys that the keys are not read to make one value in each group ([above](#a-column-outside-group-by)) | the value of some row of the group, of a row that holds the extremum beside one `MIN` or `MAX` | an error, which is how the lowering refuses it |
| a set operation to the right of another, or in parentheses | grouped from the left; no parentheses | `INTERSECT` first |
| a `WITH` query named in itself, or in a query of its `WITH` before it (`WITH t AS (SELECT 1 AS a UNION SELECT a FROM t)`, `WITH a AS (SELECT … FROM b), b AS (…)`) | the `WITH` query: every query of a `WITH` is in reach of every other and of itself, and one that names itself is recursive, with the word `RECURSIVE` or without | the table of that name, or an error |
| an `ORDER BY` name of a set operation that is no alias of its first select list, where that list holds the column of that name twice, under another alias, beside a `*`, or not at all (`SELECT id AS x, id … UNION … ORDER BY id`) | the first select item that is the column, under any alias; failing that, a column of the next query | the item of that name; an error |
| `WITH RECURSIVE`, `VALUES`, windows, `INTERSECT ALL`, `EXCEPT ALL`, a number with an exponent, a blob, a parameter | read, or not SQLite's at all | read otherwise |
| a table `WITHOUT ROWID`, `STRICT`, temporary or `AS SELECT`; a key over a column in an order or under a collation; a column of a type outside the table above | read | not the table the typed rows describe |

### What the provers are told

The plan of such a pair says `"dialect": "sqlite"`. As with MySQL, the field changes the meaning
of no operator: a plan node has the name of a PostgreSQL operation only where SQLite computes the
same over typed rows, which is what the two lists are for. `sqleq-solver` and `sqleq-cvc5` refuse
a plan whose dialect they do not know and echo the one they read, and `sqleq-check` counts a proof
of a SQLite pair only from a row that says `sqlite`. The Lean axis answers `unsupported`.

`sqleq-cvc5` reads three things off the dialect. Every integer column is one of 64 bits, whatever
its declared name. A string column has no length. And a string is over SQLite's alphabet as a
typed row has it: every code point but U+0000 and the surrogates. SQLite can store a NUL in a
string; a typed row does not hold one, and the fuzzer draws none.

`sqleq-solver` and `sqleq-cvc5` are told one thing more, by name: the functions of strings of
this dialect, and its casts of a string to a number, are NULL where an argument is and of no
other arguments ([above](#strings-in-sqlite)). `q_lite_replace` is not among them, and neither
is any name of its arithmetic, which is NULL of a zero divisor, or of its date functions, which
are NULL of a string that is no date.

A comparison of two kinds is in the plan as the comparison of one kind SQLite makes of it, under
the names every plan has: no prover is told of affinity, and none reads a conversion.

An order between two strings (`<`, `MIN`, `MAX`, a key of a slice) is in the plan under the name
it has for PostgreSQL, an order the provers know nothing of but that it is one. SQLite's is the
order of the bytes, which is one such order, so a proof holds of it. A slice is read as it is in
any dialect: `sqleq-solver` takes it for a function of its source, its keys and its
counts, and `sqleq-cvc5` computes it where the keys hold a key of the rows and are integers or
strings and its counts are constants, and takes it for that function elsewhere.

What is said above of errors holds here as well. SQLite fails on a `SUM` of integers that leaves
64 bits and on `ABS` of the least integer, where the plan's integers are unbounded for every
prover but `sqleq-cvc5`; a proof says the two sides return the same rows wherever both return
any. `sqleq-cvc5` holds the cells of a table to 64 bits and nothing else: what a function of this
dialect returns is a number to it, which past 64 bits it is to SQLite too. Nor does the frontend check
everything SQLite checks before it runs a query, and it refuses some of what SQLite takes (an `ON`
that names a table to its right). A pair it reads and SQLite rejects can be proved, and returns
rows on no database. The SQLite engine says `error` of it, so a run with the fuzz axis shows which
proofs are of that kind.

### `CHECK` and `FOREIGN KEY` in SQLite

A `CHECK` is left out of the table the catalog reads, and the plan says so (`left_out`). Leaving a
constraint out widens the databases a proof is about and never narrows them: it costs
`sqleq-cvc5` proofs and nothing more. The fuzzer's rows pass the `CHECK`, since SQLite itself
takes or refuses each row.

A `FOREIGN KEY` is enforced by the reference configuration, and is carried, for `sqleq-cvc5` alone
as in PostgreSQL ([above](#check-and-foreign-key-constraints)), where SQLite holds every row of
the child to it and compares the two columns without a conversion:

| `FOREIGN KEY` | here |
|---|---|
| to a table created before it, or to its own, whose referenced columns are all the columns of its `PRIMARY KEY` or of a `UNIQUE` key, each of the kind of the column that references it; with no columns named, to the primary key | carried |
| to a table created after it | left out: SQLite enforces it, and the reading is of one statement at a time |
| to columns that are no key of their table, to a table with no primary key and no columns named, or to another number of columns | left out: SQLite then refuses every row of the child (a foreign key mismatch) |
| between columns of two kinds | left out: SQLite compares them under the parent column's affinity |
| over a column the table does not have, or one named twice | refused |

A row of the child with a NULL in any of its columns references nothing, in SQLite as in
PostgreSQL. `ON DELETE`, `ON UPDATE` and `DEFERRABLE` say how a statement or a transaction is held
to the key, and nothing of the rows a database holds once it is committed.

A refusal costs a proof and nothing else. The constructs above are pinned under
[`tests/pairs-sqlite`](../tests/pairs-sqlite/README.md), each as a pair on which SQLite and
PostgreSQL part, with what the SQLite engine found of it.

The two lists are the frontend's. A plan handed over as a `.json` file is read as it is, and one
that says `"dialect": "sqlite"` without having come through them is its writer's claim.

## Reading further

* [VALIDATION.md](VALIDATION.md) — how the tool is validated, and the defects it has caught.
* [DESIGN.md](DESIGN.md) — why the frontend is built this way.
