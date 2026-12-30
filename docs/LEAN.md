# The Lean axis (`sqleq-lean`)

`sqleq-lean` proves one class of pair that the other axes cannot even state. It writes the proof in
Lean 4 and has the Lean kernel check it. It proves and never refutes: a pair it cannot prove is left
undecided. The class is an `INSERT … VALUES` against an `INSERT … SELECT * FROM unnest(…)`:

```sql
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (a, b) SELECT * FROM unnest($1::int[], $2::text[]);
```

On the `VALUES` side `$1` is one value; on the `unnest` side it is an array. So the usual rule, that
`$N` means the same value on both sides, gives this pair no meaning.

## What a proof claims

**The gather rule.** The `unnest` side's array `$j` is column `j` of the `VALUES` rows, in row
order. For the pair above, `$1 = [$1, $3]` and `$2 = [$2, $4]`, written in terms of the `VALUES`
side's parameters. A pair is proved *under the gather rule*, so its verdict is never plain `proved`.

The theorem (`EquivGather` in `lean/Sqleq/Check.lean`) says the following. For every value type,
every binding of the `VALUES` side's parameters, and every function `run` from (target, columns,
tail, row sequence) to a result, the `unnest` side run under the gather binding gives the same
result as the `VALUES` side. The *tail* is everything after the source: the table alias, the
conflict clause and `RETURNING`.

`run` is universally quantified, so the proof does not depend on how `ON CONFLICT`, defaults, NOT
NULL, unique, CHECK and foreign-key constraints, sequences, clocks or triggers behave. Sources are
compared as row *sequences*, never as bags, because three things depend on row order: the serial
ids the rows get, which of two duplicates `DO NOTHING` keeps, and the order `RETURNING` reports.

### Generated cells

A `VALUES` cell can be one the database fills in: `DEFAULT`, `nextval('s')`, `nextval($n)`, or a
generator such as `now()` or `gen_random_uuid()`. Often the `unnest` side supplies that column's
array itself:

```sql
INSERT INTO t (id, name) VALUES (DEFAULT, $1), (DEFAULT, $2);
INSERT INTO t (id, name) SELECT * FROM unnest($1::int[], $2::text[]);
```

There is no parameter to gather for such a cell, so the pair is proved under a weaker claim with
its own verdict, `proved-gather-generated`. The theorem (`EquivGatherGen`) adds one more
quantifier: for every value `g i j` that the generated cell in row `i`, column `j` could evaluate
to, the `unnest` side, run under the gather binding with those cells' entries taken from `g`, gives
the same result as the `VALUES` side whose generated cells evaluate to `g`.

So the `unnest` side reproduces the `VALUES` side **when given the values the `VALUES` side's
generated cells produced**. Nothing in the claim says where it would get them. For a serial or an
identity column, it means the caller supplies the ids, which leaves the sequence behind them, so a
later `DEFAULT` can collide with an id the `unnest` side inserted. As a rewrite that is not safe,
though the claim holds. A record whose generated cells draw from a sequence says so
(`generated.sequence`).

### Computed cells

A `VALUES` cell can also compute its value, from parameters, the statement's clock or the
database:

```sql
INSERT INTO t (id, expires_at) VALUES ($1, now() + make_interval(days := $2)), ($3, now() + make_interval(days := $4));
INSERT INTO t (id, expires_at) SELECT * FROM unnest($1::int[], $2::timestamptz[]);
```

Such a pair is proved under the generated cells' theorem, `EquivGatherGen`, with a verdict of its
own, `proved-gather-computed`: the `unnest` side reproduces the `VALUES` side **when given the
values the `VALUES` side's computed cells evaluated to**. The caveat above weighs more here, which
is why the verdict is separate and a caller decides separately whether it counts:

- **A computed cell reads parameters the `unnest` side never receives** (`$2` and `$4` above). As
  a rewrite, the application now computes the cell itself, and a mistake in how it does (the wrong
  number of days) is invisible to the proof.
- **The clock and a scalar subquery are read at statement time.** A value the application computed
  a moment earlier, or read in another snapshot, is not the one the `VALUES` side would have
  computed.

What the cell computes is not read. The proof holds for every value it could evaluate to, so all
that is checked of a computed cell is that it does nothing *but* give a value (the fragment below).
A record says which cells were computed and what they read (`computed`: the `columns` that hold
one, how many `cells` and how many `parameters` inside them, whether any has a `subquery` or reads
the `clock`, and `mixed` where a column holds a computed cell in one row and a parameter or `NULL`
in another). A pair that also has generated cells carries its `generated` record as well.

## What a proof assumes

Only this: an `INSERT`'s effect is determined by its target, its column list, its tail, and the
sequence of typed rows its source yields. For `proved-gather-generated`, one more: a generated cell
contributes only its value. What a generator does besides produce its value (a sequence it
advances) is not compared, and the claim speaks of runs in which every generated cell evaluates
without error. For `proved-gather-computed` the same is assumed of a computed cell, and one thing
more: the cell gives a value its column can hold. The cell's type is not checked against the
column's, so a cell the column always rejects (a text that is no timestamp, a NULL in a NOT NULL
column) makes the `VALUES` side fail on every run, and the proof vacuous, where the witness
[below](#non-vacuity) says it succeeds. [The Postgres replay](#checking-it-against-postgres)
reports such a pair as `witness-disagrees`, where no subquery could be the reason.

The checker enforces the conditions that make "typed rows" the same on both sides, and refuses
everything else:

- **The target.** A table with a rule on it (`CREATE RULE … TO t`) is refused, whatever the cells.
  A rule rewrites the `INSERT`, so what runs is not the statement the pair shows, and where the
  rule says `NEW.column` it has the cell's expression, not the value the row got: a `nextval` cell
  is drawn a second time on the `VALUES` side, where the `unnest` side reads its array's element
  (`tests/pairs/insert_unnest/rule_draws_the_sequence_again.sql`). The model has no rules. A
  `CREATE RULE` the reader cannot parse counts as one on every table it names.
- **Columns.** Both sides target the same table and the same columns, in the same order. A side
  without a column list targets the table's columns in declared order, or the first `n` of them when
  its source supplies `n`, as Postgres reads it; the list is taken from the DDL, and refused where
  the DDL alters the table or was not read in full, since then the order is not certain.
- **Types.** Each `unnest` element type is its column's declared base type, with aliases resolved,
  or one that holds every value of it. A `VALUES` cell is `$n`, `$n` cast to its column's base
  type, or `NULL`. The cast may be written twice (`$n::t::t`), which is the identity, or through a
  string type with no length (`CAST($n::varchar AS t)`, `$n::text::t`): a cast from `text` or
  `varchar` is `t`'s input function, the same parse the `unnest` side's array elements get, for
  every `t` but the string types and those with a cast of their own from text (`char`, `"char"`,
  `name`, `regclass`, `xml`). A pair whose DDL declares a cast (`CREATE CAST`) is refused, since
  that cast could stand in for the input function. A `public.` qualifier on a type is dropped, as
  schema qualifiers are elsewhere.
  - The element types that may differ from the column's are a fixed list, `widens` in
    `lean/Sqleq/Check.lean`: `int8[]` into an `int4` or `int2` column, `int4[]` into `int2`, and
    `text[]` and `varchar[]` into each other. Under the gather binding, B's array holds A's values,
    which have the column's type. Each listed element type holds every such value exactly, and
    assigning it back to the column gives the same value, so the two sides insert the same rows.
    The direction matters: `int4[]` into an `int8` column is not on the list, because an `int8`
    the `VALUES` side inserts can overflow the array. The kernel checks the list itself, against
    B's own element types.
  - A modifier on the *column* (`varchar(10)`, `numeric(10,2)`, `timestamp(3)`) is fine. Both sides
    reach it through the same assignment coercion from the base type: the same length check that
    raises, and the same rounding.
  - A modifier on a *cast* is refused, because an explicit cast to `varchar(10)` truncates where
    assignment raises. An unquoted `char` or `bit` with no length carries one, `char(1)` and
    `bit(1)`, so `unnest($2::bit[])` is refused as well. The quoted `"bit"` is the type with no
    length.
  - Array-typed columns are refused, because `unnest` flattens every dimension. `T ARRAY` counts
    as an array type, as `T[]` does, and an `unnest` argument spelled `$j::T ARRAY` is refused, as
    the frontend refuses that spelling.
  - Columns of a row type are refused: a composite type (`CREATE TYPE … AS (…)`), the row type
    every table and view has under its own name (a table `SELECT … INTO` creates included), a
    domain over one of those, and a system catalog's (`pg_class`). `unnest` in `FROM` returns one column for each field of such an
    element, not one column holding the row, so `SELECT * FROM unnest($1::int[], $2::pair[])` has
    three columns for two targets and Postgres will not prepare it
    (`tests/pairs/insert_unnest/composite_column.sql`). The types are the ones the DDL declares,
    by their last name without regard to case, one in a statement the reader cannot parse
    included; a type the DDL does not declare is taken to be a scalar. A name Postgres predefines
    a type under is that type: beside `CREATE TABLE point (…)` a column written `point` is still
    the geometric type, which Postgres finds first, and one written `public.point` is the row.
  - With a mismatched type the two sides apply different coercions. `text[]` into a `uuid` column
    always errors, and `int4[]` into `bigint` differs on overflow. `sqleq-fuzz` refutes such pairs
    under the gather rule ([its README](fuzz.md#the-gather-rule)).
  - A generated cell is `DEFAULT`, `nextval` of a string literal or of a bare parameter (either
    optionally cast to `regclass`), or one of a short list of generators called with no argument:
    the clocks (`now()`, `current_timestamp`, `localtimestamp`, `clock_timestamp()`, …) and the
    uuid generators. Any other parameter in a generator and a cast over one are refused.
  - A computed cell is any other cell, where it can do nothing but give a value:
    - every function it calls is on a short list of built-ins Postgres does not mark volatile
      (the statement's clock with no argument, `make_interval`, `date_trunc`, `to_char`, `lower`,
      `coalesce`, …), unqualified or in `pg_catalog`, with plain or named arguments. So `nextval`,
      `clock_timestamp()` and `gen_random_uuid()` *inside* a computed cell are refused, with every
      function not on the list: what such a call does besides give a value would happen on the
      `VALUES` side alone;
    - no operator is written by name (`OPERATOR(s.+)`), which could be the user's;
    - a subquery is a plain `SELECT`, or a set operation of them, over tables and derived tables:
      no `WITH`, no `INTO`, no locking clause, no function in `FROM`, no system relation. It may
      call `count`, `sum`, `avg`, `min`, `max`, `bool_and`, `bool_or` and `every`;
    - outside a subquery it names no column, since a `VALUES` row has none.

    A cast over a bare parameter and nothing else is never a computed cell. Where it is not one of
    the parameter cells above (`$1::varchar(8)::uuid`, which truncates), the pair stays refused:
    the `unnest` side is given that parameter, and the two sides do not treat it alike.
- **Parameter placement.** Each `VALUES` parameter is pinned to one column: `$n` sits in column
  `(n − 1) mod k`. A parameter spread over columns of different types fails Postgres's type
  inference, and the model cannot see that failure. Nor may a parameter number go unused, which
  would leave it with no type at all. With generated cells, which take a column but no number,
  the parameters must instead be `$1, $2, …` in reading order, each once. The sequence name in
  `nextval($n)` takes its number like any other parameter, so `(nextval($1), $2), (nextval($3),
  $4)` is in order; it is the `VALUES` side's parameter only, and the claim holds whatever sequence
  it names. The parameters a computed cell writes take their numbers the same way, in the order
  its text has them, so `($1, lower($1))` is refused: a parameter shared between a plain cell and
  a computed one is what the two sides would each need to be given.
- **The tail.** The two tails are identical once their identifiers are resolved as Postgres
  resolves them, and mention no parameter.
  - Resolving folds an unquoted name to lower case (ASCII only) and takes it to be the quoted name,
    so `excluded."id"` and `EXCLUDED.id` are one tail. A keyword is not folded into the quoted
    name where Postgres would not read it as that name: a bare `user` is the current user, not the
    column `"user"`. A quoted function name is not either, so `"coalesce"(…)` and `coalesce(…)`
    differ. Nothing else is normalised, so `t.id` and `id` still differ.
  - No parameter, because a parameter number means different things on the two sides: on one side
    `$k+1` may be a `VALUES` cell, while on the other the same `$k+1` is the `DO UPDATE` value.
- **The `unnest` arguments.** They are `$1..$k` in order, one per column, with no `WITH
  ORDINALITY`, `WHERE`, `ORDER BY`, `LIMIT` or `DISTINCT`.

A pair with generated cells is also refused when its schema says a generated cell is not just its
value:
- a generated cell in a `GENERATED ALWAYS` column, which accepts `DEFAULT` but rejects the `unnest`
  side's explicit value;
- a target table whose DDL was not read in full (a statement naming it could not be read, it is
  `ALTER`ed, or it only parsed after the frontend's simplifying retry), since such a column, or a
  rule that evaluates the generators again, could be missing;
- a generated cell drawing from a sequence while something else in the statement reads that
  sequence's state: the tail (`nextval`, `currval`, `DEFAULT` in `DO UPDATE SET`), an omitted
  column's default, or a trigger. The `VALUES` side advances the sequence row by row and the
  `unnest` side does not. An omitted column's default the checker does not recognise counts as
  reading it, since it could call a function that does; a stored generated column's expression
  cannot, as Postgres requires it to be immutable. So does a function called from the conflict
  clause or `RETURNING`, or from a `CHECK` on the table, one of its columns or a column's domain.
  A sequence a parameter names could be any, so then an omitted column whose default draws from
  any sequence is refused too;
- `DEFAULT` on a column whose default is not a constant, a sequence or a recognised generator.

A pair with computed cells is read only beside a plain DDL: `CREATE TABLE`, `CREATE INDEX`,
`CREATE SCHEMA`, `CREATE SEQUENCE`, `CREATE TYPE … AS ENUM`, and `INSERT`s that fill the tables.
Any other statement refuses the pair, one the reader could not parse included. The list is short on
purpose. A computed cell is read off its text to do nothing but give a value, and the text says
what runs only where the DDL declares nothing that something in it could resolve to instead:
- a function, which `c.f` and `ceil(x)` call with no call written, and which may be named after
  any built-in, an aggregate or an operator likewise;
- a cast, which an assignment to the column or a comparison in a subquery goes through with no
  cast written;
- a domain, whose `CHECK` a cast to it runs;
- a view under the name a subquery reads, a rule or a row-security policy on a table it reads.

A rule on the target evaluates the cell again, in a later snapshot; it refuses any pair, as
[above](#what-a-proof-assumes).

Each of these made a pair differ on PostgreSQL 17 while the cell's own text was unremarkable
(`tests/pairs/insert_unnest/computed_beside_a_*.sql` pin three of them). Beside a plain DDL, the
pair is still refused for:
- a computed cell in a `GENERATED ALWAYS` column, or in a column that also has a generated cell;
- a target table whose DDL was not read in full, as above;
- a subquery that reads anything but a table the DDL creates.
  A column default is read a little more widely than a `VALUES` cell. One of the generators above
  is itself under any schema (`public.uuid_generate_v4()`), since a name the DDL does not declare
  is the extension's or the server's; and an expression over the statement's clock and constants
  (`EXTRACT(epoch FROM CURRENT_TIMESTAMP) * 1000`, `now() + '1 day'::interval`,
  `date_trunc('day', now())`) is a generator of one value per statement, as the clock is. Still
  refused: a default that calls a function the DDL itself declares, whatever generator it is named
  after, since that function may do anything; and an expression over `clock_timestamp()`, which
  differs between rows, or over any other function, a column or a subquery;
- a generator whose value the column's type cannot take, or two generators in one column.

Every condition above that concerns the two statements is checked twice: once in Rust, to give a
refusal its reason, and once by the kernel, from each side's own text. The ones that need the
schema (the list just above), and the unused-parameter check, which is about what Postgres will
prepare, are checked in Rust only, because the kernel never sees the schema.

## Non-vacuity

A pair whose `VALUES` side always errors satisfies `EquivGather` trivially, because both sides fail
the same way every time. Two identical rows under a unique key do this, and so does an omitted NOT
NULL column with no default. So a proof is only credited together with a **witness**, checked by
the kernel (`Sqleq.Witness`). The witness is one run of the `VALUES` side, on an empty table, that
succeeds and inserts at least one row. It is a run that commits on its own, so a key declared
`DEFERRABLE INITIALLY DEFERRED`, which Postgres checks only at `COMMIT`, counts as checked at the
statement, as every other key is.

The run gives every parameter its own non-NULL value. That is the strongest choice: with distinct
parameters, two rows collide only where the statement itself forces equal values (the same
parameter, or the same once-per-statement default). So if this run fails, every run with non-NULL
parameters fails.

The model covers:
- defaults: none (so NULL), one value per statement (a constant, a clock, or anything
  unrecognised), or a fresh value per row (a sequence, an identity, `gen_random_uuid()`),
  including a domain's default for a column of that domain;
- generated cells: `DEFAULT` filled as an omitted column would be, a per-row generator as a fresh
  value, and any other generator as the column's once-per-statement value, which maximises
  collisions. The canonical binding names one new sequence in every sequence-name parameter
  (`nextval($n)`), so those cells are fresh values too;
- computed cells: one non-NULL value per column, the same in every row, which maximises collisions
  as a once-per-statement generator does. So two computed cells in a unique column leave the pair
  `no-witness-computed`, though `lower($1)` and `lower($2)` need not collide: the model does not
  evaluate a cell, and credit withheld is the safe direction;
- NOT NULL;
- unique constraints and unique indexes, including `NULLS NOT DISTINCT`;
- conflict-target inference, `DO NOTHING`, and `DO UPDATE`, which cannot touch a row the same
  statement inserted. A deferrable constraint is never an arbiter: Postgres raises before reading
  a row when a column target matches one (even beside a constraint that is not deferrable), when
  `ON CONSTRAINT` names one, and on a target-less `DO NOTHING` when the table has one;
- a partial unique index as the arbiter of `ON CONFLICT (cols) WHERE pred`. Postgres infers one
  when the target's predicate implies the index's. Both are read where they are nothing but
  `IS [NOT] NULL` tests on columns joined by `AND`, and then the index is the arbiter exactly when
  each of its tests is among the target's, whatever the order and the parentheses (pg_dump writes
  `((x IS NOT NULL) AND (y IS NULL))`). An unquoted word Postgres does not take as a column's name
  (`current_role`) is no column in either predicate. A target predicate of any other form is
  `unsupported`. An index predicate of any other form is not read, and such an index is never the
  witness's arbiter. Postgres may still infer it (`b IS NULL` implies `b IS NULL OR c IS NULL`),
  so where a target with a `WHERE` finds no arbiter the witness can read while such an index is on
  its columns, the pair gets no witness, with that as the reason, and no claim that the statement
  fails. A total unique index on the same columns is an arbiter under any target predicate, as in
  Postgres. The witness does not evaluate the predicate: it reads a partial index as total, which
  only adds collisions. So under `DO UPDATE` a run it finds is one with no collision at all, and
  under `DO NOTHING` with only a partial arbiter it asks for the same, since it could not tell a
  row the arbiter skips from one Postgres inserts or raises on. Where two proposed rows share a
  key that Postgres would keep apart by the predicate, the pair is `no-witness`, and the reason
  says the index was read as total. Under `DO NOTHING` with only a partial arbiter a collision on
  any other key is the witness's as well, and the reason says it does not model the arbiter:
  Postgres asks the arbiter first, and a row it skips never reaches the other key;
- `GENERATED ALWAYS` columns.

CHECK and foreign-key constraints are not modelled; a record carries `unmodelled` when the target
table has either (or a trigger).

A missed constraint is the one direction in which the model would invent a witness, so the
following tables get none:
- a table with an `EXCLUDE` constraint;
- a table the DDL also `ALTER`s, since constraints added that way are not read;
- a table named by any DDL statement that could not be read;
- a table whose DDL only parsed after the frontend's simplifying retry, which can drop a `NOT NULL`;
- a table with a column of a domain whose DDL could not be read (sqlparser has no domain-level
  `NOT NULL`), since such a statement constrains the column but never names the table.

pg_dump's `CREATE UNIQUE INDEX … ON ONLY t` is read as the same index without `ONLY`.

The model is used only for non-vacuity, so an error in it cannot make a proof false. It can only
credit or withhold credit wrongly.

## The rule outside this axis

Two other axes answer under the gather rule. Neither's answer is a Lean proof.

- **`sqleq-fuzz`** runs a pair of this shape with the `unnest` side's arrays built from the values
  it draws for the `VALUES` side ([fuzz.md](fuzz.md#the-gather-rule)). Its `counterexample-gather`
  refutes a pair under this rule, and beside a proof here it is an alarm.
- **The frontend and the provers.** Asked to (`sqleq-frontend --gather`, as `sqleq-check` asks),
  the frontend lowers a pair of this shape with the `VALUES` rows written where the call of
  `unnest` stands, and `sqleq-solver` and cvc5 answer about that plan in words of their own
  (`proved-gather`, `proved-literal-gather`). The conditions are the ones
  [above](#what-a-proof-assumes) on cells, types and placement, read off the two statements
  again by the frontend (`src/gather.rs`); a generated or a computed cell is not lowered. The
  `unnest` side may be any query over the one call
  (a projection, a filter, a join), which this axis does not read.

  That claim is not the theorem above. It is of the databases on which both statements run
  without an error, as every prover's claim is ([SOUNDNESS.md](SOUNDNESS.md#the-gather-rule-a-second-binding-for-a-caller-that-asks)),
  where `EquivGather` is of every run, an error included. So it is a cross-check of the family:
  an alarm beside a `counterexample-gather`, a false proof on a pair pinned not equivalent under
  the rule, and no part of a verdict. `equivalent-gather` rests on a proof from this axis alone.

## Verdicts

| verdict | meaning |
|---|---|
| `proved-gather` | The kernel proved `EquivGather` and checked a witness. The credited verdict. |
| `no-witness` | The kernel proved `EquivGather`, but the `VALUES` side fails every run with non-NULL parameters, or the witness model cannot tell: its table's DDL could not be read reliably enough, or the statement's arbiter is a partial index the model does not evaluate. The proof may be vacuous, so it is not credited as evidence, though it is still a claim. |
| `proved-gather-generated` | The kernel proved `EquivGatherGen`, the weaker claim for generated cells, and checked a witness. Credited under its own name, for a pair whose truth is stated in that weaker form. |
| `no-witness-generated` | The kernel proved `EquivGatherGen`, but no witness shows the `VALUES` side can succeed. A claim, not credited, as `no-witness` is. |
| `proved-gather-computed` | The kernel proved `EquivGatherGen` of a pair whose `VALUES` side has a [computed cell](#computed-cells), and checked a witness. Credited under its own name: the `unnest` side is given what those cells evaluated to, which the application would have to compute as the `VALUES` side did. |
| `no-witness-computed` | The same proof, but no witness shows the `VALUES` side can succeed. A claim, not credited. |
| `unsupported` | Outside the fragment above. Not a claim about the pair. |
| `invalid-sql` | Postgres rejects the pair as written, e.g. a `VALUES` row narrower than the column list. |
| `error`, `timeout` | Lean did not accept the proof, or did not finish. |

How `sqleq-check` reads them follows from what each claims (`src/check/suite.rs`). In the
pinned suite a pair headed `-- binding: gather` is credited by `proved-gather` alone: a generated
proof claims less than that truth. Under `-- binding: gather-generated` either proof counts, since a
plain gather proof claims more, and a computed proof does not: it claims less again. Under
`-- binding: gather-computed` all three count. A proof the binding counts is a claim of equivalence
whether or not a witness was found, so a `no-witness` pinned against a not-equivalent truth fails
the run as a false proof would. Under `--portfolio` a Lean proof gives a verdict of its own rather
than plain `equivalent`: `proved-gather` makes a case `equivalent-gather`, `proved-gather-generated`
makes it `equivalent-gather-generated`, and `proved-gather-computed` makes it
`equivalent-gather-computed`. A Lean proof and a `sqleq-fuzz` `counterexample-gather`, which
`sqleq-fuzz` finds by running the pair under the gather rule, answer under one binding, so together
they make the case an alarm. A Lean proof and a plain `counterexample` answer under different
bindings, so together they make a case `not-equivalent`, not an alarm.

A proof counts only if both of these checks pass:

- **What was proved.** Before any proof in a generated Lean file is believed, the file must pass an
  audit (`run::audit`), a second definition of the file format written apart from the emitter:
  - every line must be one the emitter writes;
  - each proof must state exactly `EquivGather A B`, or `EquivGatherGen A B`, of its own pair's `A`
    and `B`, and say which of the package's three checkers the kernel evaluated for it. The verdict
    follows those two lines, so a pair is `proved-gather-generated` because the kernel checked that
    statement with the checker that requires a generated cell on the `VALUES` side and no computed
    one, and `proved-gather-computed` because it ran the one that requires a computed cell;
  - every definition must be pure data, built only from the package's constructors, numerals and
    booleans;
  - nothing else may appear, so no `axiom`, no `set_option` (such as `debug.skipKernelTC`), and no
    macro or tactic that could change how the file is checked.
- **How it was proved.** `#print axioms` on the proof lists nothing beyond `propext`,
  `Classical.choice` and `Quot.sound`. A proof that fell back to `sorry` shows `sorryAx`, and
  `native_decide` shows an axiom of its own (`<theorem>._native.native_decide.ax_…` on the pinned
  toolchain, `Lean.ofReduceBool` on older ones); all of them are rejected. The list is read to its
  closing `]`, since Lean wraps a long one over several lines, and a list that never closes is not
  a proof.

Lean's own kernel is still trusted. Re-checking the proofs with an independent kernel (for example
`nanoda` through `lean4export`, as Lean's `comparator` does) is a natural next step.

## Checking it against Postgres

`tools/lean_replay.py` is an independent check that uses no Lean. Its input is a replay plan:
`sqleq-check --axes lean --expect report-only --lean-replay-plan plan.json` over pair files or a
`--corpus` has `sqleq-lean` record, for each pair the kernel proved (`proved-gather`, `no-witness`,
or either one's `-generated` or `-computed` form), its DDL, both statements, the `VALUES` rows, and the target's
column types and defaults. `--portfolio` does not pass the option on. The script then replays each
pair on a real Postgres:

- the `VALUES` side under the canonical binding, and the `unnest` side under the gather binding
  built from the same values;
- once on an empty table, and once run twice, so the second run meets existing rows through the
  conflict clause;
- for a pair whose element type differs from its column's (`int8[]` into `int4`), once more with
  the parameters in those columns at the limits of the column's type.

The two sides must agree on outcome, row count, `RETURNING` rows in order, and table contents. The
witness model must agree with Postgres on whether the `VALUES` side succeeds.

Every run is a transaction that applies the DDL and is rolled back. It runs in the time zone
America/New_York, not UTC, where a `timestamp` and a `timestamptz` read the canonical values alike.
Inside it, generators are made
deterministic so that both runs see the *same* stream, which is what the theorem claims. A clock
is fixed, and a random value is drawn from a sequence created within the run: one per default in
the DDL and per generator in a tail, and one shared by the generators in the `VALUES` clause, so a
draw on one side only shifts nothing on the other. After the DDL the run sets
`SET CONSTRAINTS ALL IMMEDIATE`, so a deferred key is checked at the statement, as the witness
model checks it. Schema qualifiers are dropped, which is how sqleq resolves a name, except on the
targets when the two statements qualify them differently:
`a.t` and `b.t` are two tables, so their qualifiers are kept, and the run does not prepare rather
than confirm a pair that writes two tables.

For a pair with generated cells, a probe first runs the `VALUES` clause into a copy of the table
that has the target's defaults and identities but no constraints, and reads back what the generated
cells evaluated to. Postgres does the `DEFAULT` substitution, the coercion and the evaluation order
itself. The `unnest` side is then run with those values gathered into its arrays, a fresh set for
each execution. Every sequence-name parameter (`nextval($n)`) is bound to one sequence the run
creates, as the witness model assumes. A difference between the sides that the probe explains (the `VALUES` side inserted
other generated values than it found) is reported as inconclusive rather than as an alarm.

A pair with computed cells goes through the same probe: Postgres evaluates each computed cell on
the `VALUES` side, and the `unnest` side is given those values, in one transaction. A parameter
written inside a computed cell sits in no column, so its value is one of the type Postgres infers
for it (the `VALUES` side is prepared and `pg_prepared_statements` read). A subquery in a computed
cell reads the DDL's tables, which are empty in the replay, so what it computes there is what an
empty database gives, usually NULL. Where a computed cell raises, or is NULL in a NOT NULL column,
the `VALUES` side fails. A credited pair is then `witness-disagrees`, the gap
[above](#what-a-proof-assumes), unless one of its computed cells has a subquery: the empty tables
may be the whole reason, so that pair is `inconclusive`, with that as the reason. The two sides
are compared either way.

    python3 tools/lean_replay.py --setup --plan plan.json --json replay.json --host <socket dir>

`--setup` prepares the database as `sqleq-fuzz` prepares the one it tests in, so a proof is replayed
where its pair was tested. It installs the same contrib extensions, each where the install has it
(`citext`, `pg_trgm`, `uuid-ossp`, `hstore`, `pgcrypto`, `ltree`, `unaccent`, `btree_gist`,
`btree_gin`), and where `uuid-ossp` does not load it defines the same stand-ins for its functions.
It is the only write outside a rolled-back transaction, so it is opt-in. The replay binds each
parameter a distinct value of its type; a type it has no value for (an array, a type it does not
know) leaves the pair `inconclusive`, with the type named.

`ALARM-sides-differ` is the outcome the axis must never produce. `witness-disagrees` is a gap in
the witness model, and the direction matters: a credited pair that fails in Postgres means credit
was wrong, while a withheld one that succeeds only cost credit.

## Running it

It needs a Lean toolchain (`elan`, which installs the version in `lean/lean-toolchain`), and runs
through `sqleq-check` like every other axis:

```sh
cargo build --release --features lean
./target/release/sqleq-check --axes lean --expect report-only tests/pairs/insert_unnest
./target/release/sqleq-check --axes lean --expect report-only --corpus corpus.csv --json out.json
```

`sqleq-check` finds `sqleq-lean` in this repository's `target/` unless `--lean-bin`, `--bin-dir` or
`$SQLEQ_LEAN` names one, and `--lean` adds the axis to any other run, `--portfolio` included.
`$LAKE` overrides the `lake` found on `PATH`, and `$SQLEQ_LEAN_DIR` the Lean package. The checker's
own positive and negative controls are `lake build SqleqTest` in `lean/`.

`sqleq-lean` can also be run on its own, over pair files, directories of them, or `--csv
<corpus.csv>`, writing its own per-pair record (`sqleq-lean --help` lists the options). A pair
file's record is keyed by its file name, so two files of one name in different directories are
refused unless `--full-names` keys them by path, as `sqleq-check` always does. A pair file is
read as PostgreSQL, the one dialect the translator reads: a file whose `-- dialect:` header names
`mysql` or `sqlite` gets the record `unsupported`, with the reason the Lean axis of `sqleq-check`
gives such a pair, and is not parsed. So does one whose header names a dialect there is no
reading of (`spark`, say), unless `--other-dialects-as postgres` says to read it as PostgreSQL.
A few
options have no `sqleq-check` counterpart, among them `--batch` (pairs per Lean file) and
`--translate-only`, which runs no Lean and reports, for each pair, its refusal or the claim it would
be checked under.

The axis's pinned pairs are in [`tests/pairs/insert_unnest/`](../tests/pairs/insert_unnest/),
headed `-- binding: gather` because their truth is stated under the gather rule, `-- binding:
gather-generated` for a pair with generated cells, or `-- binding: gather-computed` for one with
computed cells; [the pinned-pair README](../tests/pairs/README.md)
describes the format. `cargo test --features lean` checks every `-- expect lean:` pin under
`tests/pairs/` against real Lean, and `sqleq-check --expect pinned --axes lean tests/pairs` does the
same with the suite's other rules.
