// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `DELETE`, `UPDATE` and `INSERT` reduced to the `SELECT` that computes their effect.
//!
//! The prover's IR has relations and no statements: nothing in it mutates a table, so a pair of
//! `DELETE`s, `UPDATE`s or `INSERT`s cannot be handed to it as written. What *can* be handed to it
//! is a query computing the thing the two statements have to agree on, which turns "are these two
//! statements equivalent" into "are these two queries bag-equivalent" — the question the prover
//! already answers. Three shapes occur in practice and all three are handled: both sides a bare
//! `DELETE`/`UPDATE`, one side wrapped in a `WITH`, and the two mixed across the pair.
//!
//! Like the rewrites in [`normalize`][crate::normalize] this is a rewrite whose verdict is reported
//! for the *original* pair, so an unsound reduction does not fail, it lies. Each reduction carries
//! its equivalence argument below and every precondition of that argument is a guard in the code.
//!
//! One precondition is shared by all three: the table stores what the statement writes, and the
//! statement writes nothing else. A trigger breaks it (a `BEFORE` trigger rewrites or skips the row,
//! an `AFTER` one writes other tables), and so does a rule (`DO INSTEAD` is another statement), so a
//! statement on a table either names is refused ([`no_trigger`]).
//!
//! ## `DELETE`
//!
//! ```text
//! DELETE FROM T WHERE P   ~>   SELECT * FROM T WHERE P
//! ```
//!
//! The statement's whole effect is `T := T - D`, where `D` is the bag it deletes and `D`'s
//! multiplicity for a row `r` is `mult_T(r) * [P(r)]` — exactly what the `SELECT` computes. Bag
//! subtraction is cancellative, so `T - D₁ = T - D₂` for every `T` iff `D₁ = D₂`: the reduced pair is
//! equivalent exactly when the original one is. That is an *iff*, so unusually for this frontend the
//! rewrite loses nothing rather than being conservative in one direction.
//!
//! ## `DELETE ... USING` and `UPDATE ... FROM`
//!
//! ```text
//! DELETE FROM T USING U WHERE P       ~>   SELECT * FROM T WHERE EXISTS (SELECT 1 FROM U WHERE P)
//! UPDATE T SET c = e FROM F WHERE P   ~>   the projection below, with P read as that EXISTS
//! ```
//!
//! Postgres deletes or updates a target row once if some row of the join makes `P` TRUE, so the
//! rows affected are exactly the ones the `EXISTS` keeps, and the arguments here go through
//! unchanged. What the join adds is a second source of values: when several rows match, an `UPDATE`
//! takes its new values from an unspecified one of them, and a `RETURNING` item that reads `U` or `F`
//! reports an unspecified one too. So the reduction applies only where nothing the statement assigns
//! or returns may read the joined relations ([`check_using`], [`from_is_a_filter`]). An `UPDATE`
//! whose `SET` may read `F` is read over the join itself, under an assumption of its own: see "An
//! `UPDATE … FROM` that reads its `FROM` list", below. A `RETURNING` item that may read `U` or `F`
//! stays refused.
//!
//! ## `UPDATE`, and the columns that must be projected even though neither side assigns them
//!
//! ```text
//! UPDATE T SET c = e WHERE P   ~>   SELECT CASE WHEN P THEN e ELSE c END AS c, d AS d, … FROM T
//! ```
//!
//! An `UPDATE` adds and removes no rows; it replaces each row with a row over the same columns. So
//! the final table is a projection of the original, one output column per column of `T`: the assigned
//! expression where `P` holds, the old value where it does not. `WHERE P` matches a row only when `P`
//! is TRUE, and `CASE WHEN P THEN e ELSE c END` takes its `ELSE` branch when `P` is FALSE *or* NULL —
//! the same partition of the rows, so the encoding is faithful in the three-valued case too. Every
//! `SET` expression reads the pre-update row, which is what the projection is over, so nothing needs
//! sequencing.
//!
//! **Every column of `T` is projected, not just the ones some side assigns.** The tempting shortcut
//! is to project the union of the two sides' `SET` columns, on the argument that a column touched by
//! neither update is identical on both sides and can be omitted. It is unsound: such a column *is*
//! identical row by row — but the projection is compared as a **bag**, and dropping a column drops
//! the pairing between the columns kept and the ones omitted:
//!
//! ```text
//! T(a, b) = {(1, 2), (2, 1)}
//! A: UPDATE t SET a = 3 - a     leaves T = {(2, 2), (1, 1)}
//! B: UPDATE t SET a = a         leaves T = {(1, 2), (2, 1)}
//! ```
//!
//! Projected on `a` alone, A is the bag `{2, 1}` and B is the bag `{1, 2}` — equal, so the pair is
//! proved, while the two statements leave visibly different tables. Projecting `b` as well separates
//! them. The price is that the reduction needs `T`'s full column list and therefore the catalog, so an
//! `UPDATE` of a table the input does not declare is refused rather than reduced.
//!
//! ## `RETURNING` is droppable on a `DELETE` and not on an `UPDATE`
//!
//! A statement with `RETURNING` has two observable results, the new table and the returned bag, and
//! the reduction has to account for both. For a `DELETE` the deleted bag determines both — the
//! surviving table is `T - D` and the returned rows are a projection of `D` — so two `DELETE`s that
//! delete the same bag and carry the *same* `RETURNING` list agree on both, and the clause can be
//! dropped. See [`compare_returning`].
//!
//! For an `UPDATE` it cannot, even when the two clauses are identical, because what an `UPDATE`
//! returns is a projection of the rows its `WHERE` matched — and final-table equality does not pin
//! that down:
//!
//! ```text
//! A: UPDATE t SET c = c WHERE true  RETURNING c     leaves T unchanged, returns every row
//! B: UPDATE t SET c = c WHERE false RETURNING c     leaves T unchanged, returns nothing
//! ```
//!
//! Both are no-ops on the table, so the reduced projections are equivalent, while the statements
//! return different bags. (The preprocessor ignores the clause on both, and so gets this wrong.)
//! The `UPDATE` reduction therefore emits **two** goals rather than one.
//!
//! All of that is for a list the two statements share. Two lists that differ are each read as
//! the query they are, on a `DELETE` as on an `UPDATE`: see "Two `RETURNING` lists that differ",
//! below.
//!
//! ## `INSERT`
//!
//! ```text
//! INSERT INTO T (c1, …, cm) S   ~>   σ(S), over the columns either statement writes
//! ```
//!
//! The effect is `T := T ⊎ σ(S)`, where `σ` puts each column of the source in the column the list
//! names for it and fills in every column the list omits, and bag addition is cancellative, so two
//! `INSERT`s into one table leave equal tables iff `σ_A(S_A) = σ_B(S_B)`. With one column list on
//! both sides that is `S_A = S_B`, and the two sources are compared as they stand. With two lists
//! each side's query is its source with the columns put in the DDL's order, and with a column for
//! each one that side leaves out and the other writes, holding the value the DDL gives it: NULL,
//! or the column's own default where that default written in a row stores the same value
//! ([`Table::omitted`]: not a string a date or time type reads, which Postgres read when the DDL
//! ran). A statement with no list writes the table's first columns, and a `VALUES` cell `DEFAULT`
//! is the value the DDL gives its column.
//!
//! A column both sides leave out is not compared, which needs `σ` to be a function of the row
//! there, and a `nextval()` default is not: it numbers rows by position. Nor is the effect bag
//! addition under `ON CONFLICT`, where a row meets the rows the statement stored before it. In
//! both cases the statement is still a fold over its source's rows in the order they come, of a
//! step that two statements with one target, one `ON CONFLICT` clause and the same columns left
//! out share. So the two are compared by their rows *in order*: each row is given its place as
//! a first column ([`numbered`]), where the source's text states the order its rows come in,
//! which a `VALUES` list and a `SELECT` with no `FROM` do ([`ordered_rows`]). Any other source
//! is refused there, as is an `INSERT` that leaves out a column the other writes where the DDL
//! states no one value for it, a clause on one side only or two that differ, and the shapes
//! whose effect is another thing again (`DEFAULT VALUES`, `ON DUPLICATE KEY UPDATE`, …). The
//! argument and its guards are on [`insert_pair`]. `RETURNING` drops when both lists are the
//! same, for the reason it drops on a `DELETE`, and two lists that differ are refused: the rows an
//! `INSERT` returns hold the defaults and the generated values of the columns it leaves out,
//! which no query over its source reads.
//!
//! ## The cast an assignment applies
//!
//! Postgres stores a value in a column of another type through the assignment cast to the column's
//! type: `SET s = n`, with `s` text and `n` numeric, stores `n::text`, and so does an
//! `INSERT INTO t (s)` whose source yields `n`. The two reductions above hand the provers `n`
//! itself, which they read as its class under `=` ([`equality`][crate::equality]). That is the
//! stored value only where the cast is a function of the class, and for a type whose `=` is not
//! identity it need not be: `2.0 = 2.00`, while `'2.0'` and `'2.00'` are two strings. So
//!
//! ```text
//! A: UPDATE t SET s = n WHERE n = m      B: UPDATE t SET s = m WHERE n = m
//! ```
//!
//! reduce to two projections a prover proves equal, and on `t = {(NULL, 2.0, 2.00)}` A stores
//! `'2.0'` where B stores `'2.00'`.
//!
//! So a value an `UPDATE` or an `INSERT` stores is read as the cast that stores it, the way
//! [`equality`][crate::equality] reads an explicit cast ([`stores_by_value`][crate::equality::stores_by_value]):
//! a cast to a number type, to a boolean or to another type whose `=` is not identity converts by
//! value -- a `numeric(10,2)` column rounds `2.0` and `2.00` to the same `2.00` -- and a cast to
//! text, `json` or any other type is not known to. Where it is not, [`refuse_observed_stores`]
//! reads the stored value through `q_exact_<type>` if its spelling fixes it, as `SET s = 2.0`'s
//! does, and refuses the pair otherwise. One modifier does not convert by value: an interval
//! column's. `interval day` keeps only the days of a value stored in it, so `'1 day'` stays and
//! `'24 hours'` becomes `0`, and `interval(0)` rounds the seconds away from zero, so
//! `'1 day -00:00:00.5'` and `'23:59:59.5'` are stored as two intervals `=` tells apart. Hence
//! [`declared_types`][crate::catalog::Table::declared_types], which keeps the modifier the prover
//! type drops.
//!
//! The check reads the lowered plans, because only there is the stored value's type known. Unlike
//! [`equality::refuse_observed`][crate::equality::refuse_observed], it is never lifted where the two
//! sides lower to one plan. One plan stores values of one class, but not always the same member of
//! it: a `DISTINCT` keeps whichever of `2.0` and `2.00` reaches it first, and the order they reach
//! it in can be a subquery's `ORDER BY` that the lowering drops. The reads decline their exception
//! for that reason only where a subquery's `ORDER BY` was dropped (`crate::emit`); this check
//! declines it everywhere, which refuses more and does not depend on that test.
//!
//! ## A stored value read again
//!
//! The reductions compare what the two statements store as rows, by `=`, which is the claim: it
//! makes `SET n = 2.0` and `SET n = 2.00` one statement. That holds while nothing reads the
//! stored value again by more than `=`. Two things do (issue #534):
//!
//! * **A `RETURNING` expression.** A list the two sides share is dropped, on the argument that
//!   it is computed from rows that are compared ([`compare_returning`], "Two goals in one query"
//!   below). They are compared by `=`, and `RETURNING n::text` hands back `'2.0'` from one of the
//!   two statements above and `'2.00'` from the other.
//! * **A generated column.** Postgres computes it anew from every row an `UPDATE` or an `INSERT`
//!   writes, and the projection carries it as the value it had. With
//!   `s text GENERATED ALWAYS AS (n::text) STORED` the two statements leave two tables. So does
//!   `SET n = 2.0 WHERE k = 1` against the same under `AND n IS DISTINCT FROM 2.0`, over a row
//!   that held `2.00`.
//!
//! A column that either reads is therefore held to what a cast not known to go by value is held
//! to above ([`Store::reader`]): the value stored in it is read through `q_exact_<type>` where
//! its spelling fixes it, so the two literals are two terms and one parameter is one, and the
//! pair is refused where the value is read from a row, as `n::text` over a column is in a query.
//!
//! Which columns those are is read without lowering anything, and errs towards reading:
//!
//! * of a `RETURNING` list ([`Reread`]), every column an item names, unless the item is the
//!   column itself or a `*`, which hand values back to be compared by `=`. An item that names
//!   the target (its whole row), holds a subquery, or names what the catalog does not declare
//!   reads every column. That an item is a function of the value after all, as `n + 1` is,
//!   is not looked for: the pair is then compared by the spellings and may go unproved.
//! * of a generated column, the columns its expression names
//!   ([`Table::generated_reading`][crate::catalog::Table::generated_reading]), and every column
//!   where one may be hidden: in a table that inherits from the target, which may add columns,
//!   and in a partition, which may compute a generated column of the partitioned table by an
//!   expression of its own.
//!
//! A `numeric(p, s)` column is exempt: Postgres rounds every value to the scale as it stores
//! it, so the column holds one spelling of each value and a reader of it reads a function of
//! what `=` compares. A `DELETE` stores nothing, and its `RETURNING` reads rows that were in the
//! table, the same ones on both sides.
//!
//! Two more readers are not in the statement or in the row at all:
//!
//! * **A foreign key that acts on update (issue #536).** Postgres takes a referenced key to have
//!   changed when its bytes have, so storing `2.00` over `2.0` runs the action and storing `2.0`
//!   does not. `ON UPDATE SET NULL` and `SET DEFAULT` then leave the rows that referred to it
//!   with another key, and `ON UPDATE CASCADE` writes the new key into them as it is spelled,
//!   where a generated column or a trigger may read it. That table is not compared. So a column
//!   such a key references is held to the same rule in an `UPDATE`
//!   ([`Table::followed_on_update`][crate::catalog::Table::followed_on_update]), whatever the
//!   other table holds; an `INSERT` changes no key. `NO ACTION` and `RESTRICT` write nothing.
//! * **A partition key that is an expression (issue #539).** `PARTITION BY LIST ((n::text))` puts
//!   `2.0` and `2.00` in two partitions, and the rows are compared as the partitioned table's.
//!   Every column of a partitioned table is held to the rule, in an `UPDATE` and in an `INSERT`,
//!   where any partition key in the DDL is more than plain columns
//!   ([`Table::routed_reading`][crate::catalog::Table::routed_reading]).
//!
//! And one is a clause that makes an `INSERT` read its own rows:
//!
//! * **`ON CONFLICT`.** Without it a row that collides is an error, and a database on which a
//!   statement errors is outside the claim. With it the collision is part of what the statement
//!   does, and what collides is not always a matter of `=`: a unique index over `(n::text)`
//!   takes `2.0` and `2.00` for two keys, and one over `(k) WHERE n::text = '2.0'` holds one of
//!   the two rows only. `DO UPDATE` reads the row as `excluded`, by whatever its `SET` and
//!   `WHERE` say, and what it writes over a key a foreign key follows is that key's new
//!   spelling. So under a clause every column an `INSERT` writes is held to the rule
//!   ([`Store::arbitrated`]), whatever the clause and the indexes are: the rows the two
//!   statements offer are then the same values spelled the same way, and the clause, which the
//!   two share, does one thing with them.
//!
//! ## A row version's own columns
//!
//! Every reduction reads a returned row as a function of rows that are compared: the rows an
//! `INSERT` adds, the rows an `UPDATE` matched with their new values, the rows a `DELETE`
//! removes. Five of the six system columns of a Postgres table are no such function where the
//! statement itself sets them (issue #576):
//!
//! * **On a row an `INSERT` or an `UPDATE` writes**, all five. `ctid` is where the new version
//!   landed, which follows the order the statement wrote its rows in, and a bag of rows has no
//!   order: `INSERT ... VALUES (1), (2) RETURNING id, ctid` and the same over `(2), (1)` store
//!   one table and return two bags. `xmin`, `cmin` and `cmax` are the transaction and the
//!   command that wrote it, and `xmax` is zero or, on a row `ON CONFLICT DO UPDATE` rewrote,
//!   that transaction again. None of them is a value the row held or a value the statement
//!   computes from one.
//! * **On a row a `DELETE` removes**, `xmax`, `cmin` and `cmax`, which the `DELETE` stamps with
//!   its own transaction and command before `RETURNING` reads the row. `ctid` and `xmin` are
//!   still what the table held, the same on both sides, and stay readable.
//!
//! So a `RETURNING` list that names one of them is refused ([`stamped`]), shared between the two
//! sides or not, and wherever in the list the name stands: inside a subquery it may be the
//! subquery's own scan, which is a row as stored, and telling the two apart is scoping this does
//! not do. `tableoid` stays readable: it is the table the row is in, which is the one it was in
//! or the partition its key sends it to, and so follows from the row. `sqleq-fuzz` refuses the
//! same lists (`version_returned`): it runs the two statements one after the other in one
//! transaction, so it would see two command ids, and two places for the rows, in any pair at
//! all.
//!
//! ## Two goals in one query: the tagged `UNION ALL`
//!
//! [`collect_queries`][crate::catalog::collect_queries] wants exactly two queries and [`reduce`]
//! installs exactly one per side, so a conjunction of two goals has to live inside a single query.
//! It does, as a union tagged with which goal each block is — see [`two_goals`]:
//!
//! (A pair of two goals is also reduced once more for each of them, to the block that states it
//! and nothing else: see "Each goal as a plan of its own", below.)
//!
//! ```text
//!           SELECT 0 AS q_goal, <the new row> FROM t
//! UNION ALL SELECT 1 AS q_goal, <the new row> FROM t WHERE <pred>
//! ```
//!
//! Block 0 is the reduction above, unchanged. Block 1 is the rows the `WHERE` matched, holding the
//! values they end up with — which is what an `UPDATE`'s `RETURNING` hands back, before the list
//! projects it. `q_goal` partitions the union, so bag equality of the whole is bag equality of
//! block 0 *and* of block 1 — **provided the prover can tell `0` from `1`**. If it could not, the
//! two goals could cross-cancel (side A's block 0 against side B's block 1 and back), and that is
//! a false proof rather than a lost one, so it has its own adversarial test.
//!
//! **Block 1 is deliberately stronger than the returned bag.** It is the matched rows at full
//! width, not the `RETURNING` list applied to them. For any list `L` the two sides share,
//! `matched_A = matched_B` implies `L(matched_A) = L(matched_B)`, so proving this goal proves the
//! one that was asked — but not conversely, since `L` may drop the column that separates them.
//! (The rows are equal by `=`, so this needs `L` to read a stored value by no more than that:
//! see "A stored value read again", above.)
//! The reduction is an iff everywhere else in this module; here it holds in one direction only, so
//! a pair can be equivalent and unproved, never inequivalent and proved. What it buys is that
//! nothing has to resolve the list, type it, or expand a `*`: the list is only ever *compared
//! between the two sides*, never evaluated, so `RETURNING $4` costs no more than `RETURNING id`.
//! The alternative is to project `L` into slots of its own beside the row's. That is what two
//! lists that differ get (next section but one), and it is kept to them: it has to resolve the
//! list and type it, and it reads each item as a query does, where this reads none.
//!
//! The two sides' lists have to denote the same projection for this, and [`compare_returning`]
//! decides that on a canonical form rather than on the syntax: `*` and `s.*` are one list when `s`
//! names the target, and so are `id` and `u.id`. Most `RETURNING`-bearing pairs agree under that
//! folding. Of the rest, two lists that differ are read as below, and a clause on one side only is
//! refused, matching the guard `sqleq-fuzz` applies.
//!
//! ## Each goal as a plan of its own
//!
//! The union is one question, and a prover may find its two halves easier apart than together:
//! one that splits a bag by cases has to rediscover that the tag separates the blocks before it
//! can compare either. So where a pair has two goals, [`reduce`] says so ([`Reduced::goals`]), and
//! the caller reduces the pair again for each ([`Select::Goal`]): block 0 alone, then block 1
//! alone, the same projections over the same relation with no tag. Each is lowered as a pair of
//! its own, through every check the union passes, and the plan of the union lists them
//! ([`crate::ir::goals`]).
//!
//! The union's two queries are equivalent exactly where both goals' pairs are: its tag partitions
//! it. So the union stays the plan's two queries, for every reader that knows nothing of the
//! list, and a reader that does know answers the same question either way, block 1's stronger
//! reading of `RETURNING` included. Nothing is weakened: a goal is refused wherever the union
//! would be, and a goal that does not lower leaves the plan with no list at all.
//!
//! ## Two `RETURNING` lists that differ
//!
//! Where the two lists are not one projection ([`Returning::Differs`]) the argument above has
//! nothing to stand on: equal rows under two lists are not equal results, and unequal rows may be.
//! So the second goal is no longer the rows a list is applied to but the list applied to them,
//! each side's as the query it is:
//!
//! ```text
//! DELETE FROM t WHERE p RETURNING L    ~>  SELECT L FROM t WHERE p
//! UPDATE t SET … WHERE p RETURNING L   ~>  SELECT L FROM (SELECT <the row left> FROM t WHERE p) AS t
//! ```
//!
//! A `DELETE` returns from the rows it deletes, as they were, so its list is read over the target
//! under the statement's filter ([`delete_returning`]). An `UPDATE` returns from the rows it
//! matched, as it leaves them: a relation under the target's name whose columns are the declared
//! ones, each holding the value assigned to it or the one it had ([`stored_row`]). The values
//! assigned are read off the row as it was, as Postgres reads them; the list reads the row left.
//!
//! **The row left holds what is stored, not what is assigned.** `SET i = 2.5` over an `integer`
//! column stores `3`, and `RETURNING i` hands back `3` where `RETURNING 2.5` hands back `2.5`. So
//! an assigned column is written as the cast of its value to the column's declared type, typmod
//! included: the value Postgres stores wherever the assignment does not fail, and a statement
//! that fails is outside the claim. [`casts`][crate::casts] then reads that cast as it reads any
//! other, and drops it only where it is known to compute nothing. The rows goal is the one a pair
//! with one list has, and stays as it was.
//!
//! **A parameter.** Postgres reads an `UPDATE`'s `WHERE`, then its `RETURNING`, then its `SET`,
//! and types `$N` at the first use it meets. In `SET a = $1 … RETURNING $1` the parameter is
//! therefore a `text`, and the statement runs only where the column is one. The cast written
//! around the assigned value says what the column is, and a parameter under a cast is the
//! parameter only where every use of it states that type ([`casts`][crate::casts]), so the pair
//! is refused wherever another use might have typed it first.
//!
//! **What a list may hold** ([`returned_list`]). `*` and `t.*` are written out as the declared
//! columns, so `RETURNING *` and the full list are one plan. Refused are the items that are not a
//! function of the row as the relation holds it: a subquery, which reads the tables as they were
//! before the statement beside a row that is the one after it; a system column; and the target's
//! whole row. So are an `UPDATE` of a table with a generated column, which Postgres computes anew
//! from the row written, and two lists of different widths. `old` and `new`, which Postgres 18
//! reads in a list, name no relation here and are refused with every other unknown qualifier
//! ([`resolve_returning`]); a target under one of those names hides them in Postgres too.
//!
//! **In one query.** The two goals no longer share a projection, so the union gives each block
//! the other's columns as bare `NULL`s ([`both_goals`]), which take their column's type from the
//! other block. The tag partitions it as before, and within a block the padding is one constant
//! on both sides, so the union's two queries are still equivalent exactly where both goals' are.
//!
//! An `INSERT` whose lists differ stays refused ([`insert_pair`]).
//!
//! ## An `UPDATE … FROM` that reads its `FROM` list
//!
//! Where a `SET` value may read `F`, the `EXISTS` says which rows are updated and no longer what
//! they are updated to: the value comes from the row of the join that matched. Such a statement is
//! read over the join itself ([`Joined`], [`left_joined`]):
//!
//! ```text
//! UPDATE t SET c = e FROM F WHERE P
//!   ~>  SELECT CASE WHEN q_m.q_match IS NOT NULL THEN e ELSE t.c END AS c, t.d AS d, …
//!       FROM t LEFT JOIN (F CROSS JOIN (SELECT 1 AS q_match) AS q_m) ON P
//! ```
//!
//! A row of the target that `P` matches with no row of `F` is there once, beside `NULL`s, and
//! keeps its values. One that `P` matches with one row of `F` is there once, beside that row, and
//! takes its values from it, which is what Postgres does. `q_m` is a one-row relation of the
//! frontend's own, joined to `F` so that a matched row is known by a column no row of `F` can
//! hold a `NULL` in ([`matched`]); `P` cannot say it, since it may be true of the `NULL`s. All else
//! is as the statement writes it, the names of `F` included, and a statement that uses one of the
//! marker's two names itself is refused ([`names_marker`]).
//!
//! **That is the statement only where no row of the target matches twice.** A row that matches
//! several rows of `F` is in the join once for each of them, where Postgres updates it once, from
//! an unspecified one. Such a database is inside the pair's claim and outside what this plan
//! states. So the pair says what its plans take for granted, in a goal for each side that is read
//! this way ([`GOAL_DETERMINACY_A`], [`GOAL_DETERMINACY_B`]), whose two queries are that side's:
//!
//! ```text
//! SELECT <t's columns> FROM t, F WHERE P
//! SELECT <t's columns> FROM t WHERE EXISTS (SELECT 1 FROM F WHERE P)
//! ```
//!
//! The first holds a row of the target once for each match, the second once for having any. A
//! row with `m` matches is `m` rows of the first and `min(m, 1)` of the second, and
//! `m >= min(m, 1)` with equality only where `m <= 1`: summed over the rows of one value, the two
//! bags hold it equally often exactly where none of them matches twice. So the two queries are
//! equal on a database exactly where the statement is determinate on it, and proved equal, they
//! say so of every database. Such a goal has the role `assumption` ([`role`],
//! [`crate::ir::Role`]). A pair is proved only with each of its assumptions, as with each of its
//! claims. What differs is the other answer: a database that tells an assumption's two queries
//! apart is one the claims' plans do not state the pair on, and says nothing against the pair.
//! Until every assumption is proved, a database that tells a claim's two queries apart may be
//! such a one, and is no more than a candidate either.
//!
//! This is strict. Two statements that would take their values from the same row of several, or
//! whose values do not depend on which row it is, are not proved: which row Postgres takes is
//! the executor's choice, and nothing here says two statements make it alike.
//!
//! The claims are those of every `UPDATE` pair, over the join in place of the target and with the
//! marker's test in place of the predicate: the rows, and under a `RETURNING` the rows the marker
//! says were matched, as the statement leaves them. A column of the target is named through the
//! target there, since `F` may have one of the same name. A side whose `FROM` only filters is the
//! semi-join it was, and assumes nothing.
//!
//! **A list that reads `F`.** A `RETURNING` item may read `F` too, and Postgres then returns,
//! for each row it updates, the row of `F` it took beside the target's row as it leaves it. Such
//! a statement is read over its join whatever its `SET` reads, under the same assumption, and
//! its list is always a goal of its own, the query over the matches of the join
//! ([`joined_list`]):
//!
//! ```text
//! UPDATE t SET c = e FROM F WHERE P RETURNING L
//!   ~>  SELECT L[c := CAST(e AS <the type of c>)] FROM t CROSS JOIN F WHERE P
//! ```
//!
//! A row for every match, which is a row for every row updated where no row matches twice. The
//! names of `L` are read where `P` and `e` are, and a column the statement assigns is written as
//! the value it stores, whose own names are the row's as it was. Two lists of one text are
//! still two queries, each over its own statement's join, so such a list is never compared by
//! its text. Refused are a wildcard that holds `F`'s columns and an item that reads a whole row.
//!
//! **In one query.** Each assumption is one more block of the tagged union
//! ([`with_assumptions`]): the first query holds each side's join and the second each side's
//! semi-join, under a tag of its own and beside `NULL`s for the claims' columns. So the union's
//! two queries are still equal exactly where every goal's are. They are no longer two queries
//! that differ only where the statements do, which is what the role is there to say.
//!
//! **Under a `WITH`.** A query of the pair now holds a block about the other statement, and an
//! assumption's own two queries sit one on each side, while a statement's bindings go with the
//! query installed in its place ([`install`]). A block would then be read under the other
//! statement's bindings, so such a pair is refused unless its two `WITH` clauses are one.
//!
//! ## A binding that writes
//!
//! A `WITH` binding of a Postgres statement may itself be a statement that writes:
//!
//! ```text
//! WITH w AS (UPDATE t SET c = e WHERE P RETURNING L) SELECT … FROM w JOIN u ON …
//! ```
//!
//! Such a statement has two results, the tables it leaves and the rows its own query returns. A
//! pair of them, each with one binding that writes, is two goals ([`writing`]): `rows`, what the
//! two bindings leave, and `result` ([`GOAL_RESULT`]), the two queries. (More than one statement
//! that writes: the next section.) Each is a query over the tables as they were, by how
//! Postgres runs the statement (17.11 and 18.7 agree on each of these):
//!
//! * **Every scan reads the rows as they were before the statement.** The binding's own
//!   subqueries do, and so does the query around it: `SELECT … FROM t` beside a binding that
//!   updates `t` returns the rows as they were. The rows the binding wrote show in one place, its
//!   `RETURNING`.
//! * **The binding runs once and to the end, whatever the query reads of it.** A query that never
//!   names it, names it twice, or stops after a row (a `LIMIT`, an `EXISTS`) leaves the same
//!   table, and two mentions of it are the same rows.
//!
//! So the binding is replaced by the query that computes the rows it returns, a binding like any
//! other, which [`inline_ctes`][crate::normalize::inline_ctes] then puts wherever the statement
//! names it:
//!
//! ```text
//! DELETE FROM t WHERE P RETURNING L    ~>  SELECT L FROM t WHERE P
//! UPDATE t SET … WHERE P RETURNING L   ~>  SELECT L FROM (SELECT <the row left> FROM t WHERE P) AS t
//! ```
//!
//! That is the reading two lists that differ have, above, with all it refuses: a subquery or a
//! system column in the list, the target's whole row, an `UPDATE` of a table with a generated
//! column. The row left holds what is stored, so after `SET i = 2.5` the query around the binding
//! reads a `3`. A binding with no `RETURNING` is no relation, and Postgres refuses a statement
//! that names it: it is left out of the bindings, and a statement that may name it is refused.
//!
//! The `rows` goal is the one the two bindings' statements have as a pair of their own, with no
//! list: the table two `UPDATE`s leave, the rows two `DELETE`s remove. It passes every check such
//! a pair passes (a trigger, the cast an assignment applies, a stored value read again by the
//! binding's list), and stands under the bindings before the one that writes, which are the ones
//! its statement can name. The lists are no goal: each is read by its own statement's query, and
//! the `result` goal is those two queries as they are written. Their final `ORDER BY` is the
//! pair's ([`crate::order`]), read off that goal's plan.
//!
//! **In one query.** The union of [`both_goals`], whose second block is the statement's query as
//! a relation, under the statement's bindings:
//!
//! ```text
//! WITH <the bindings, the one that writes as the rows it returns>
//!           SELECT 0 AS q_goal, <the rows goal's columns>, NULL, …  FROM … WHERE …
//! UNION ALL SELECT 1 AS q_goal, NULL, …,               q_result.* FROM (<the query>) AS q_result
//! ```
//!
//! The first block's padding takes the width of that query, read off its text and the catalog. A
//! query whose text does not say it, as `SELECT *` over a `USING` join does not, is refused.
//!
//! **Names.** The binding's statement is now a query in two places, a binding's body and a block
//! of the statement's own query, and a name is read there by other rules than in the binding:
//!
//! * a binding is in scope after its own definition, so inside the binding its own name, and a
//!   later binding's, is a table's;
//! * the target of a statement that writes is a table whatever is bound, while every other
//!   mention of its name is the binding ([`target_not_shadowed`]).
//!
//! So a binding is refused whose target is called as any binding of its `WITH`, or whose
//! statement names a relation called as it is or as a later binding.
//!
//! **What sees the write.** The rows are as they were; what the write leaves on them and on the
//! transaction is not, and when the binding runs is the executor's choice: after the query, if
//! the query never reads it, and earlier where something does. Three things in a statement tell
//! that it has run, and a statement with one of them anywhere in it is refused (`writing::seen`):
//!
//! * a row lock (`FOR UPDATE` and its kin), which skips each row the statement has itself written
//!   by the time the clause reaches it. In a statement that only reads, on a database nobody else
//!   writes to, the clause does nothing, and two statements that share it are compared without
//!   it ([`strip_identical_locks`][crate::normalize::strip_identical_locks]);
//! * `xmax`, `cmin` and `cmax`, which the write stamps on the row version it replaces or
//!   deletes, the version the rest of the statement still reads;
//! * `pg_current_xact_id_if_assigned()` and `txid_current_if_assigned()`, NULL until the
//!   transaction writes.
//!
//! The functions Postgres declares volatile are refused everywhere, and a system relation
//! (`pg_locks`, `pg_stat_activity`) is no table of the pair's. A function or a view a user
//! defines stays a name like any other: one that reads a table by itself may see the write, in
//! such a statement as in an `UPDATE`.
//!
//! **What is read.** A binding that is an `UPDATE` or a `DELETE` whose `FROM` or `USING` only
//! filters. Refused: an `INSERT`; an `UPDATE … FROM` whose `SET` reads its list, whose
//! assumptions are not carried here; `WITH RECURSIVE`; a binding under a clause of its own.
//! `sqleq-fuzz` observes such a statement as it does a mutation with a `RETURNING`: by its rows
//! and by the tables it leaves.
//!
//! ## Several statements that write
//!
//! A statement may write more than one table: by several bindings, and by itself under them.
//!
//! ```text
//! WITH gone AS (DELETE FROM p WHERE g = 1 RETURNING id),
//!      kids AS (DELETE FROM c WHERE pid IN (SELECT id FROM gone) RETURNING id)
//! DELETE FROM d WHERE cid IN (SELECT id FROM kids)
//! ```
//!
//! Every one of them reads the tables as they were and the rows the bindings before it return
//! (17.11 and 18.7 agree): two bindings on two tables each read the other's table as it was,
//! whichever is written first, and so does the statement itself, which stands after every
//! binding and can name each. So each is read by itself, as the one binding above is, and a pair
//! of such statements is a list of goals ([`writing`]):
//!
//! * for each table the two statements write, the rows the two leave of it: the goal of the two
//!   statements on that table as a pair of their own, under the bindings each can name. Its name
//!   is [`GOAL_ROWS`] where the pair writes one table and `rows:<table>` where it writes several;
//! * [`GOAL_RESULT`], where the two statements return rows: a query's own rows, or the rows the
//!   `RETURNING` of a statement that writes returns, read as a binding's are.
//!
//! The goals are matched by the table. The two statements must write the same tables, each by
//! statements of one kind; which of a side's statements is a binding and which the statement
//! itself, and the order they are written in, is not compared, since each reads the tables as
//! they were. Both return rows or neither does. So a statement that writes and returns rows is
//! compared with the query over a binding that is that statement:
//!
//! ```text
//! UPDATE t SET … WHERE P RETURNING L   against   WITH w AS (UPDATE t SET … WHERE P RETURNING L) SELECT … FROM w
//! ```
//!
//! The rows a statement itself returns come in no order, and a query's in the one it ends in:
//! the order of such a pair is the order of the two queries of its `result` goal, as it is for
//! two queries, so a query that sorts its rows beside a statement that returns them is an
//! `ORDER BY` on one side only ([`order`][crate::order]).
//!
//! **In one query.** A block for each goal, in the union of `tagged_blocks`, under every
//! binding of the statement. A goal by itself stands under the bindings before its statement, or
//! under all of them where it is the statement itself or the rows returned.
//!
//! **Apart.** That each statement's write is all the whole statement does to its table holds
//! where no two of them reach one row, and a statement is refused where they may (`Side::apart`
//! in [`writing`]):
//!
//! * *one table written twice.* Of a `DELETE` in a binding and an `UPDATE` of the same row by
//!   the statement itself, the `UPDATE` stands; the other way round the row is deleted; of two
//!   bindings, the one the executor runs first writes the row and the other writes nothing. None
//!   of that is read here;
//! * *two tables that may hold one row.* A partitioned table holds its partitions' rows, a
//!   table those of the ones that inherit from it, and a view a table's. So where a statement
//!   writes more than one table, each is one the DDL creates and shows to keep its rows in one
//!   heap of its own ([`Ctid::Key`][crate::catalog::Ctid]);
//! * *a foreign key that acts.* `ON DELETE CASCADE` deletes another table's rows, `SET NULL` and
//!   `SET DEFAULT` write them, and so do the three `ON UPDATE`: under `ON DELETE SET NULL` a
//!   binding that updates a row of the referring table returns it with the key the statement
//!   then sets to NULL. Where two of the written tables are at an end of such a key
//!   ([`Stated::acted`][crate::catalog::Stated]), one write may reach the other's rows, or both
//!   a third table's. A key that refuses (`NO ACTION`, `RESTRICT`) writes nothing, and a
//!   statement it stops is outside the claim.
//!
//! A trigger or a rule on a written table is refused as it is for one statement. One statement
//! that writes is asked none of the three: what a key's action then does is a function of the
//! one write, as it is for a bare statement.
//!
//! ## Both sides have to be the same kind of statement
//!
//! A `DELETE` is reduced only against another `DELETE`, an `UPDATE` only against another `UPDATE`,
//! and an `INSERT` only against another `INSERT` into the same table.
//! The preprocessor reduces a `DELETE` on its own and then compares it with whatever the other side
//! is, so a `DELETE` paired with a plain `SELECT` becomes "deleted bag vs. query result" and a
//! statement that mutates a table can be reported equivalent to one that reads it. The `UPDATE`
//! reduction is *jointly* defined anyway (both sides project the same column list), so it needs the
//! pair regardless.
//!
//! ## Where this runs
//!
//! Between [`fix_precedence`][crate::normalize::fix_precedence] and every normalization. After the
//! precedence guard, because the reduction copies the `WHERE` predicate into one `CASE` per column and
//! the tree it copies has to be the one the SQL means; before the normalizations, because then no other pass
//! needs to know that DML exists — everything downstream of here sees two queries.

use std::ops::ControlFlow;

use sqlparser::ast::helpers::attached_token::AttachedToken;
use sqlparser::ast::{
    visit_expressions, visit_relations, AssignmentTarget, CaseWhen, CastKind, ConflictTarget, Delete, Expr, InTarget,
    FromTable, FunctionArg, FunctionArgExpr,
    FunctionArguments, Ident, Insert, Join, JoinConstraint, JoinOperator, ObjectName, ObjectNamePart, OnConflict,
    OnConflictAction, OnInsert, Query, SelectItem,
    SelectItemQualifiedWildcardKind,
    GroupByExpr, SetExpr, Statement, TableAlias, TableAliasColumnDef, TableFactor, TableObject, TableWithJoins, Update,
    UpdateTableFromKind, Visit, VisitMut, Visitor, VisitorMut, WildcardAdditionalOptions,
};

use serde_json::Value;

use crate::catalog::{obj_name, Catalog, Omitted, Table, SYSTEM_COLUMNS};
use crate::dialect::{self, ByDialect};
use crate::error::{schema, unsupported, FrontendError, Result};
use crate::params::{named, Named};
use crate::types::coarse_class;

mod writing;

/// Replace every top-level `DELETE`/`UPDATE`/`INSERT` in `statements` with the query that computes
/// its effect.
///
/// Leaves anything else alone, and is refused downstream for not being a query. For a `MERGE` that
/// is because there is no such reduction: its effect depends on which rows already match.
///
/// The three reductions are one per kind and a pair has to be all of one kind, because two
/// statements of different kinds do not have the same observable to compare.
///
/// How far the `INSERT` arm reaches is decided by what real pairs hold rather than by the theory.
/// Surveying `INSERT`/`INSERT` pairs and bucketing them -- mutually exclusive buckets, ordered the
/// way [`insert_pair`] meets them -- almost all of them land above the reduction rather than in it:
///
/// - `ON CONFLICT` on a side, much the largest bucket -- upsert is not bag addition.
/// - one side spelled `VALUES` and the other `SELECT * FROM unnest(..)`, nearly as large.
/// - `RETURNING` on a side, which is a second observable.
/// - a small remainder, and on that remainder the reduction applies: the two sources compared as
///   they stand under one column list, or over the columns either side writes under two.
///
/// The `unnest` bucket is the one that looks like the prize and is not: the two sides share a `$N`
/// bound to n scalars on one side and to one array on the other, and the index binding contract has
/// exactly one value per `$N` for both sides, so there is no correspondence to quantify over.
/// Fixing `param_cols` there moves the error, not the verdict. And the remainder shrinks again
/// downstream: DuckDB's binder rejects part of it, and of what does bind, some is skipped as
/// nondeterministic and some inserts NULL into a NOT NULL column because we do not model `DEFAULT`.
///
/// Returns, for each of the pair's two queries in order, where a reduced `UPDATE` or `INSERT`
/// stores its outputs, for [`refuse_observed_stores`] to read once they are lowered (empty for any
/// other pair), and the names of the pair's goals where it has more than one ([`Reduced`]).
///
/// `which` says the query each statement is replaced by: the one that states the whole pair, or
/// the one that states a single goal of it ([`Select`]).
pub fn reduce(cat: &Catalog, statements: &mut [Statement], which: Select) -> Result<Reduced> {
    // A query under a binding that writes is a pair of its own kind ([`writing`]).
    if let Some(reduced) = writing::reduce(cat, statements, which)? {
        return Ok(reduced);
    }
    let deletes: Vec<usize> =
        (0..statements.len()).filter(|&i| as_delete(&statements[i]).is_some()).collect();
    let updates: Vec<usize> =
        (0..statements.len()).filter(|&i| as_update(&statements[i]).is_some()).collect();
    let inserts: Vec<usize> =
        (0..statements.len()).filter(|&i| as_insert(&statements[i]).is_some()).collect();
    for &i in deletes.iter().chain(&updates).chain(&inserts) {
        no_default_keyword(&statements[i])?;
    }
    // The parameters each statement names, bindings of its `WITH` included, read before any of
    // them is replaced ([`shared_text`]).
    let params: Vec<Named> = statements.iter().map(named).collect();
    // A `DELETE` stores nothing. Two kinds reduced at once leave four queries, which
    // `collect_queries` refuses.
    let mut stores = [Stores::default(), Stores::default()];
    let mut goals: Vec<String> = Vec::new();
    // What each `RETURNING` reads again of the row its statement stores, read off the statements
    // before they are replaced: of the kind reduced last, whose stores are the ones returned.
    let returned: Vec<Reread> = if inserts.len() == 2 {
        inserts.iter().map(|&i| Reread::of_insert(cat, insert_at(statements, i))).collect()
    } else if updates.len() == 2 {
        updates.iter().map(|&i| Reread::of_update(cat, update_at(statements, i))).collect()
    } else {
        Vec::new()
    };

    match deletes.len() {
        0 => {}
        2 => {
            let (i, j) = (deletes[0], deletes[1]);
            let (a, b) = (delete_at(statements, i), delete_at(statements, j));
            let (da, db) = (delete_target(a)?, delete_target(b)?);
            target_not_shadowed(&statements[i], da)?;
            target_not_shadowed(&statements[j], db)?;
            let (qa, qb) = (target_qual(da)?, target_qual(db)?);
            resolve_returning(a.returning.as_deref(), &delete_scope(cat, a, da)?)?;
            resolve_returning(b.returning.as_deref(), &delete_scope(cat, b, db)?)?;
            stamped(a.returning.as_deref(), "DELETE")?;
            stamped(b.returning.as_deref(), "DELETE")?;
            check_using(cat, a, da, &qa)?;
            check_using(cat, b, db, &qb)?;
            let returning = compare_returning(a.returning.as_deref(), b.returning.as_deref(), &qa, &qb, "DELETE")?;
            if returning == Returning::Shared {
                shared_text("RETURNING list", [&params[i], &params[j]], [named(&a.returning), named(&b.returning)])?;
            }
            same_target(da, db)?;
            no_trigger(cat, target_name(da)?)?;
            let (ra, rb) = match returning {
                // Two lists that differ are a second goal: the rows each returns.
                Returning::Differs => {
                    goals = vec![GOAL_ROWS.to_string(), GOAL_RETURNING.to_string()];
                    delete_returning(cat, a, b, which)?
                }
                // A list the two share is a projection of the deleted rows, which are compared.
                Returning::Absent | Returning::Shared => (delete_to_select(a)?, delete_to_select(b)?),
            };
            install(&mut statements[i], ra)?;
            install(&mut statements[j], rb)?;
        }
        // Both sides have to be a `DELETE`; see the module docs. [`unpaired`] tells two kinds of
        // statement, which Postgres runs, from an input that is not a pair at all.
        _ => return Err(unpaired(statements, "DELETE")),
    }

    match updates.len() {
        0 => {}
        2 => {
            let (i, j) = (updates[0], updates[1]);
            target_not_shadowed(&statements[i], &update_at(statements, i).table)?;
            target_not_shadowed(&statements[j], &update_at(statements, j).table)?;
            let (qa, qb, sa, named) =
                update_pair(cat, update_at(statements, i), update_at(statements, j), which, [&params[i], &params[j]])?;
            // An assumption is about one statement and its two queries are installed one a side,
            // so each query of the pair holds a block about the other statement, under bindings
            // that are not that statement's unless the two `WITH`s are one.
            let bindings = |k: usize| match &statements[k] {
                Statement::Query(q) => q.with.as_ref(),
                _ => None,
            };
            if named.iter().any(|goal| role(goal) == "assumption") && bindings(i) != bindings(j) {
                return Err(unsupported(
                    "UPDATE ... FROM whose SET or RETURNING may read the FROM list, under WITH clauses that differ \
                     between the two queries",
                ));
            }
            install(&mut statements[i], qa)?;
            install(&mut statements[j], qb)?;
            stores = sa;
            goals = named.iter().map(|goal| goal.to_string()).collect();
        }
        _ => return Err(unpaired(statements, "UPDATE")),
    }

    match inserts.len() {
        0 => {}
        2 => {
            let (i, j) = (inserts[0], inserts[1]);
            let with = [i, j].map(|k| matches!(&statements[k], Statement::Query(q) if q.with.is_some()));
            let (qa, qb, sa) =
                insert_pair(cat, insert_at(statements, i), insert_at(statements, j), with, [&params[i], &params[j]])?;
            install(&mut statements[i], qa)?;
            install(&mut statements[j], qb)?;
            stores = sa;
        }
        _ => return Err(unpaired(statements, "INSERT")),
    }
    // Only a pair with more than one goal is ever asked for one of them, so a goal asked of any
    // other pair is a caller's mistake, and a plan of the whole pair under a goal's name would be
    // read as that goal's.
    if let (Select::Goal(k), true) = (which, goals.is_empty()) {
        return Err(unsupported(format!("internal: goal {k} of a pair that states one goal")));
    }
    for (stored, reads) in stores.iter_mut().zip(&returned) {
        stored.returned(reads);
    }
    Ok(Reduced { stores, goals })
}

/// Which query [`reduce`] replaces each statement by.
///
/// A pair may ask several questions at once: two `UPDATE … RETURNING` are equivalent where they
/// leave the same table and return the same rows, and an `UPDATE … FROM` read over its join is that
/// statement only where it matches no row twice. [`Select::Joined`] is the one query per side that
/// states them all (see the module docs, "Two goals"), and it is what every pair is first reduced
/// to. [`Select::Goal`] is the query that states one of them alone, by its place in
/// [`Reduced::goals`]: a prover is handed each as a problem of its own beside the joined one,
/// which is the same question and often an easier one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    Joined,
    Goal(usize),
}

/// What [`reduce`] says of the pair it reduced.
#[derive(Clone, Debug, Default)]
pub struct Reduced {
    /// For each of the pair's two queries in order, where a reduced `UPDATE` or `INSERT` stores
    /// its outputs. Empty for any other pair.
    pub stores: [Stores; 2],
    /// The names of the pair's goals in order, where the pair states more than one: the queries
    /// installed under [`Select::Joined`] are equivalent exactly where, for each of them, the
    /// queries installed under its [`Select::Goal`] are. Empty for a pair of one goal, which the
    /// joined queries are. A name is one of the constants below, or, where the pair's statements
    /// write several tables, [`GOAL_ROWS`] with a table's name after a colon ([`writing`]).
    pub goals: Vec<String>,
}

/// The goal of an `UPDATE` that every pair of them has: the table the statement leaves.
pub const GOAL_ROWS: &str = "rows";
/// The second goal of an `UPDATE … RETURNING`: the rows it matched, as it leaves them. Where the
/// two `RETURNING` lists differ, on an `UPDATE` or a `DELETE`, each side's list over the rows its
/// statement returns from.
pub const GOAL_RETURNING: &str = "returning";
/// The second goal of a pair of queries under a binding that writes: the rows each statement
/// returns, which are its own query's ([`writing`]). The order the pair returns them in is this
/// goal's plan's to say.
pub const GOAL_RESULT: &str = "result";
/// The assumption the plans of an `UPDATE … FROM` whose `SET` reads the `FROM` list make about the
/// pair's first statement, and about its second: the statement matches no row of its target twice
/// ([`Joined`]).
pub const GOAL_DETERMINACY_A: &str = "determinacy-a";
pub const GOAL_DETERMINACY_B: &str = "determinacy-b";

/// What the goal `name` is to its pair, as a plan's `goals` writes it ([`crate::ir::Role`]): a
/// part of the claim, or an assumption the claims' plans make.
pub fn role(name: &str) -> &'static str {
    match name {
        GOAL_DETERMINACY_A | GOAL_DETERMINACY_B => "assumption",
        _ => "claim",
    }
}

/// The refusal for a `kind` statement with no partner of its own kind. Two statements of two kinds
/// are a pair Postgres runs and the reduction does not compare; any other number of statements is
/// not a pair at all, which [`crate::catalog::collect_queries`] reports in the same words.
fn unpaired(statements: &[Statement], kind: &str) -> FrontendError {
    let n = statements
        .iter()
        .filter(|s| {
            matches!(s, Statement::Query(_) | Statement::Merge(_))
                || as_delete(s).is_some()
                || as_update(s).is_some()
                || as_insert(s).is_some()
        })
        .count();
    if n == 2 {
        unsupported(format!("{kind} paired with non-{kind}"))
    } else {
        schema(format!("expected 2 queries, got {n}"))
    }
}

/// Refuse a DML statement that uses the keyword `DEFAULT` as a value anywhere but in a cell of an
/// `INSERT`'s `VALUES` rows.
///
/// In `UPDATE t SET a = DEFAULT`, and in an `INSERT`'s `VALUES` row, `DEFAULT` stands for the
/// column's default. sqlparser gives it there as a plain unquoted identifier, and lowering would
/// resolve that as a column like any other: refused when the table has none of that name, but over a
/// table with a column `"default"`, `SET a = DEFAULT` would lower like `SET a = "default"`.
/// `DEFAULT` is reserved in Postgres, so an unquoted one is never a column reference (the quoted
/// `"default"`, and the qualified `t.default`, are), and refusing it costs no statement that reads
/// a column.
///
/// A cell of an `INSERT`'s `VALUES` rows is where the reduction reads the keyword: it is written
/// out as the value the DDL gives the column ([`written_defaults`]). Everywhere else the keyword
/// is refused: an `UPDATE`'s `SET`, whose reduction does not model a default, and any place
/// Postgres does not take it in.
fn no_default_keyword(st: &Statement) -> Result<()> {
    let mut found = 0usize;
    let _ = visit_expressions(st, |e| {
        if is_default_keyword(e) {
            found += 1;
        }
        ControlFlow::<()>::Continue(())
    });
    let cells = as_insert(st).and_then(|i| i.source.as_deref()).map_or(0, default_cells);
    if found > cells {
        return Err(unsupported("DEFAULT as a value (a column default is not modelled)"));
    }
    Ok(())
}

/// Whether `e` is the keyword `DEFAULT`, as sqlparser gives it: an unquoted identifier.
fn is_default_keyword(e: &Expr) -> bool {
    matches!(e, Expr::Identifier(id) if id.quote_style.is_none() && id.value.eq_ignore_ascii_case("default"))
}

/// How many cells of the `VALUES` rows an `INSERT`'s source is are the keyword `DEFAULT`. None
/// where the source is anything else, or carries a clause of its own: Postgres takes the keyword
/// only in the `VALUES` list an `INSERT` is given as it stands, and not under an `ORDER BY`, a
/// `LIMIT` or a `WITH`, where the list is a query like any other.
fn default_cells(source: &Query) -> usize {
    let plain = source.with.is_none() && source.order_by.is_none() && source.limit_clause.is_none() && source.fetch.is_none();
    match &*source.body {
        SetExpr::Values(v) if plain => v.rows.iter().flat_map(|r| r.content.iter()).filter(|e| is_default_keyword(e)).count(),
        _ => 0,
    }
}

/// Whether `st` is a statement [`reduce`] reduces: a `DELETE`, an `UPDATE` or an `INSERT`.
pub fn is_dml(st: &Statement) -> bool {
    as_delete(st).is_some() || as_update(st).is_some() || as_insert(st).is_some()
}

/// The expressions a DML statement returns and assigns, as it is written: its `RETURNING` list,
/// its `SET`, and the `SET` of its `ON CONFLICT DO UPDATE`. Empty for any other statement.
///
/// These are lists of the statement and no query's, and Postgres accepts no set-returning call in
/// one (`set-returning functions are not allowed in RETURNING`). [`reduce`] writes them as the
/// list of a `SELECT`, where Postgres does accept such a call and returns a row for each of its
/// rows. So whether one holds such a call is asked of the statement as written, before the
/// reduction (`lower::set_returning_call_of`): after it, the call is where `unnest::lift` reads
/// one.
pub(crate) fn listed(st: &Statement) -> Vec<&Expr> {
    // Of a statement under bindings that write, their lists, then its own.
    writing::written(st).into_iter().chain([st]).flat_map(lists).collect()
}

/// [`listed`], of one statement that writes.
fn lists(st: &Statement) -> Vec<&Expr> {
    let (returning, assignments, on) = if let Some(d) = as_delete(st) {
        (d.returning.as_deref(), &[][..], None)
    } else if let Some(u) = as_update(st) {
        (u.returning.as_deref(), u.assignments.as_slice(), None)
    } else if let Some(i) = as_insert(st) {
        (i.returning.as_deref(), i.assignments.as_slice(), i.on.as_ref())
    } else {
        return Vec::new();
    };
    let returned = returning.unwrap_or_default().iter().filter_map(|item| match item {
        SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => Some(e),
        _ => None,
    });
    let arbitrated = match on {
        Some(OnInsert::OnConflict(OnConflict { action: OnConflictAction::DoUpdate(update), .. })) => {
            update.assignments.as_slice()
        }
        _ => &[][..],
    };
    returned.chain(assignments.iter().chain(arbitrated).map(|a| &a.value)).collect()
}

/// The `DELETE` a statement is, if it is one.
///
/// Two shapes reach here. A bare `DELETE` is a [`Statement::Delete`]; one under a `WITH` is a
/// [`Statement::Query`] whose body is a [`SetExpr::Delete`], because the bindings attach to a query
/// wrapper rather than to the statement. Both are the same reduction, so both are found here and
/// [`install`] puts the wrapper's bindings back.
fn as_delete(st: &Statement) -> Option<&Delete> {
    match st {
        Statement::Delete(d) => Some(d),
        Statement::Query(q) => match &*q.body {
            SetExpr::Delete(Statement::Delete(d)) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

/// The `UPDATE` a statement is, if it is one. See [`as_delete`] for the two shapes.
fn as_update(st: &Statement) -> Option<&Update> {
    match st {
        Statement::Update(u) => Some(u),
        Statement::Query(q) => match &*q.body {
            SetExpr::Update(Statement::Update(u)) => Some(u),
            _ => None,
        },
        _ => None,
    }
}

/// The `INSERT` a statement is, if it is one. See [`as_delete`] for the two shapes.
fn as_insert(st: &Statement) -> Option<&Insert> {
    match st {
        Statement::Insert(i) => Some(i),
        Statement::Query(q) => match &*q.body {
            SetExpr::Insert(Statement::Insert(i)) => Some(i),
            _ => None,
        },
        _ => None,
    }
}

fn delete_at(statements: &[Statement], i: usize) -> &Delete {
    as_delete(&statements[i]).expect("index collected from as_delete")
}

fn update_at(statements: &[Statement], i: usize) -> &Update {
    as_update(&statements[i]).expect("index collected from as_update")
}

fn insert_at(statements: &[Statement], i: usize) -> &Insert {
    as_insert(&statements[i]).expect("index collected from as_insert")
}

/// Swap a DML statement for the query that computes its effect, carrying any `WITH` across.
///
/// The bindings have to move rather than be discarded: [`inline_ctes`][crate::normalize::inline_ctes]
/// is what substitutes them into the uses the predicate and the projection now contain, and what
/// refuses a `RECURSIVE` or data-modifying one. Dropping them would leave those uses unresolved,
/// which is a refusal — but a refusal for the wrong reason, and only by luck rather than by design.
fn install(st: &mut Statement, mut reduced: Query) -> Result<()> {
    if let Statement::Query(wrapper) = st {
        if let Some(outer) = wrapper.with.take() {
            // Two sets of bindings and one slot to put them in. Only the `INSERT` reduction can
            // reach this, because it is the only one whose result is a query the input already
            // contained and so the only one that can arrive here carrying a `WITH` of its own;
            // merging the two would have to rename whatever names they share.
            if reduced.with.is_some() {
                return Err(unsupported("WITH on both the INSERT and its source"));
            }
            reduced.with = Some(outer);
        }
    }
    *st = Statement::Query(Box::new(reduced));
    Ok(())
}

/// Refuse a `WITH` binding that has the DML target's name.
///
/// The target of a `DELETE` or `UPDATE` always names the table, never a binding of the statement's
/// own `WITH`, while every other mention of that name in the statement does mean the binding. The
/// reduced query cannot keep the two apart: the target becomes an ordinary `FROM` item, and
/// [`inline_ctes`][crate::normalize::inline_ctes] then replaces it with the binding. So
/// `WITH t AS (SELECT * FROM t WHERE a = 1) DELETE FROM t`, which empties `t`, would lower like
/// `DELETE FROM t WHERE a = 1`. Compared on the bare name, because a schema qualifier on the target
/// is stripped later and would not keep the two apart either.
fn target_not_shadowed(st: &Statement, target: &TableWithJoins) -> Result<()> {
    let Statement::Query(wrapper) = st else { return Ok(()) };
    let Some(with) = &wrapper.with else { return Ok(()) };
    let Some(bare) = target_name(target)?.0.last().and_then(|p| p.as_ident()) else {
        return Ok(());
    };
    let bare = fold_ident(bare);
    if with.cte_tables.iter().any(|cte| fold_ident(&cte.alias.name) == bare) {
        return Err(unsupported("WITH binding named like the DML target"));
    }
    Ok(())
}

/// `DELETE FROM T WHERE P` -> `SELECT * FROM T WHERE P`, and `DELETE FROM T USING U WHERE P` ->
/// `SELECT * FROM T WHERE EXISTS (SELECT 1 FROM U WHERE P)`. See the module docs for the argument,
/// and [`check_using`] for what the second needs besides.
fn delete_to_select(d: &Delete) -> Result<Query> {
    // MySQL's `DELETE t1, t2 FROM …` deletes from several tables at once, so its effect is not one
    // bag and there is nothing for a single `SELECT` to compute.
    if !d.tables.is_empty() {
        return Err(unsupported("multi-table DELETE"));
    }
    // `ORDER BY … LIMIT` makes the deleted bag depend on which rows the ordering happened to put
    // first, and an ordering that does not totally order the table leaves that underdetermined.
    if !d.order_by.is_empty() || d.limit.is_some() {
        return Err(unsupported("DELETE with ORDER BY / LIMIT"));
    }
    // T-SQL's `OUTPUT` is `RETURNING` with more options (it can see both the old and new row and can
    // write them to a table); nothing in the corpus uses it and it is not analysed here.
    // ClickHouse's `ON CLUSTER` and `SETTINGS` are not Postgres's, and neither is analysed here.
    if d.on_cluster.is_some() || d.settings.is_some() {
        return Err(unsupported("DELETE ... ON CLUSTER / SETTINGS"));
    }
    if d.output.is_some() {
        return Err(unsupported("DELETE ... OUTPUT"));
    }
    let target = delete_target(d)?;
    let selection = match &d.using {
        None => d.selection.clone(),
        Some(using) => Some(exists(using.clone(), d.selection.clone())),
    };
    Ok(select(vec![SelectItem::Wildcard(WildcardAdditionalOptions::default())], target.clone(), selection))
}

/// The guards a `DELETE ... USING` needs on top of a plain `DELETE`'s.
///
/// Postgres deletes a target row once if some combination of `USING` rows makes the predicate TRUE,
/// which is exactly the rows the `EXISTS` of [`delete_to_select`] keeps: the deleted bag is still a
/// bag of the target's rows, and the plain argument goes through. Two things it does not settle:
///
/// * A `USING` relation named like the target. Inside the `EXISTS` its name would shadow the
///   target's, and a reference to the deleted row would read the joined one. (Postgres rejects the
///   statement; refusing keeps the reduction from depending on that.)
/// * `RETURNING`. Dropping it is sound only when the deleted bag determines what it returns, and an
///   item that reads a `USING` relation is evaluated against whichever matching row the join
///   produced. So only items that read the target alone are accepted: `q.*` and `q.c` with `q` the
///   target, a closed expression, and a bare name the catalog declares for the target and for no
///   `USING` table. A bare `*` expands to the `USING` relations' columns too.
fn check_using(cat: &Catalog, d: &Delete, target: &TableWithJoins, qual: &str) -> Result<()> {
    let Some(using) = &d.using else { return Ok(()) };
    let mut factors = Vec::new();
    for twj in using {
        using_factors(&twj.relation, &mut factors);
        twj.joins.iter().for_each(|j| using_factors(&j.relation, &mut factors));
    }
    // The columns a bare name in `RETURNING` could reach in the `USING` relations, or `None` when
    // some relation's columns are not known.
    let mut using_cols: Option<Vec<String>> = Some(Vec::new());
    for tf in factors {
        if factor_name(tf).as_deref() == Some(qual) {
            return Err(unsupported("DELETE ... USING a relation named like the target"));
        }
        let cols = match tf {
            TableFactor::Table { name, alias, args: None, .. }
                if alias.as_ref().is_none_or(|a| a.columns.is_empty()) =>
            {
                find_target(cat, name).map(|i| cat.tables[i].cols.iter().map(|(c, _)| c.clone()))
            }
            _ => None,
        };
        match (&mut using_cols, cols) {
            (Some(all), Some(c)) => all.extend(c),
            _ => using_cols = None,
        }
    }
    let Some(items) = &d.returning else { return Ok(()) };
    let target_cols: Vec<String> = find_target(cat, target_name(target)?)
        .map(|i| cat.tables[i].cols.iter().map(|(c, _)| c.clone()).collect())
        .unwrap_or_default();
    let names_target = |q: &Ident| fold_ident(q) == qual;
    for item in items {
        let reads_target_only = match item {
            SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(n), o) => {
                *o == WildcardAdditionalOptions::default()
                    && matches!(n.0.as_slice(), [p] if p.as_ident().is_some_and(names_target))
            }
            SelectItem::UnnamedExpr(Expr::CompoundIdentifier(parts)) => matches!(parts.as_slice(), [q, _] if names_target(q)),
            SelectItem::UnnamedExpr(Expr::Identifier(c)) => {
                let c = fold_ident(c);
                target_cols.contains(&c) && using_cols.as_ref().is_some_and(|u| !u.contains(&c))
            }
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => crate::lower::is_closed(e),
            _ => false,
        };
        if !reads_target_only {
            return Err(unsupported("DELETE ... USING with a RETURNING item that may read a USING relation"));
        }
    }
    Ok(())
}

/// The relations a `DELETE`'s `RETURNING` can name: the target, then the `USING` relations.
fn delete_scope(cat: &Catalog, d: &Delete, target: &TableWithJoins) -> Result<Vec<Scoped>> {
    let mut scope = vec![scoped(cat, &target.relation)];
    let mut factors = Vec::new();
    for twj in d.using.iter().flatten() {
        using_factors(&twj.relation, &mut factors);
        twj.joins.iter().for_each(|j| using_factors(&j.relation, &mut factors));
    }
    scope.extend(factors.into_iter().map(|tf| scoped(cat, tf)));
    Ok(scope)
}

/// The relations an `UPDATE`'s `RETURNING` can name: the target, then the `FROM` relations.
fn update_scope(cat: &Catalog, u: &Update) -> Vec<Scoped> {
    let mut scope = vec![scoped(cat, &u.table.relation)];
    let mut factors = Vec::new();
    if let Some(UpdateTableFromKind::AfterSet(from) | UpdateTableFromKind::BeforeSet(from)) = &u.from {
        for twj in from {
            using_factors(&twj.relation, &mut factors);
            twj.joins.iter().for_each(|j| using_factors(&j.relation, &mut factors));
        }
    }
    scope.extend(factors.into_iter().map(|tf| scoped(cat, tf)));
    scope
}

/// The relations a `USING` item brings into scope, looking through parenthesised joins.
fn using_factors<'a>(tf: &'a TableFactor, out: &mut Vec<&'a TableFactor>) {
    match tf {
        TableFactor::NestedJoin { table_with_joins, alias: None } => {
            using_factors(&table_with_joins.relation, out);
            table_with_joins.joins.iter().for_each(|j| using_factors(&j.relation, out));
        }
        other => out.push(other),
    }
}

/// The name a relation is referred to by: its alias, or a table's own bare name.
fn factor_name(tf: &TableFactor) -> Option<String> {
    let alias = match tf {
        TableFactor::Table { alias, .. }
        | TableFactor::Derived { alias, .. }
        | TableFactor::Function { alias, .. }
        | TableFactor::UNNEST { alias, .. }
        | TableFactor::NestedJoin { alias, .. } => alias.as_ref(),
        _ => None,
    };
    match (alias, tf) {
        (Some(a), _) => Some(fold_ident(&a.name)),
        (None, TableFactor::Table { name, .. }) => name.0.last().and_then(|p| p.as_ident()).map(fold_ident),
        _ => None,
    }
}

/// The single table a `DELETE` deletes from.
fn delete_target(d: &Delete) -> Result<&TableWithJoins> {
    let (FromTable::WithFromKeyword(from) | FromTable::WithoutKeyword(from)) = &d.from;
    let [target] = from.as_slice() else {
        return Err(unsupported("DELETE from more than one relation"));
    };
    target_name(target)?;
    Ok(target)
}

/// Check a DML target is a single plain table and return its name.
///
/// Only the shape the reduction's own argument needs is checked here: one relation, no join, and a
/// table rather than a subquery or a table function. Every *other* property of the factor —
/// `TABLESAMPLE`, `FOR SYSTEM_TIME AS OF`, `PARTITION (…)`, `WITH ORDINALITY` — is carried across
/// unchanged into the reduced query, where [`lower`][crate::lower] already refuses each one. A second
/// copy of that list here would be a second copy to keep in step.
fn target_name(t: &TableWithJoins) -> Result<&ObjectName> {
    if !t.joins.is_empty() {
        return Err(unsupported("DML target with a join"));
    }
    match &t.relation {
        TableFactor::Table { name, .. } => Ok(name),
        _ => Err(unsupported("DML target is not a plain table")),
    }
}

/// Both statements of the pair must name the same table.
///
/// Two statements mutating two different tables are not two spellings of one statement, whatever
/// their reductions come out as. Compared on the qualified name and not on the bare one, which costs
/// nothing — no pair in the corpus spells its target two ways — and keeps this check independent of
/// what [`strip_schema`][crate::normalize::strip_schema] later decides about the qualifier.
fn same_target(a: &TableWithJoins, b: &TableWithJoins) -> Result<()> {
    let (na, nb) = (target_name(a)?, target_name(b)?);
    if !same_relation(na, nb) {
        let (na, nb) = (crate::catalog::display_name(na), crate::catalog::display_name(nb));
        return Err(unsupported(format!("the pair's two statements target {na} and {nb}")));
    }
    Ok(())
}

/// Whether two references name one relation as Postgres compares names: part by part, each folded
/// ([`crate::catalog::rel_path`]). `DELETE FROM "T"` and `DELETE FROM t` write two tables, and a name
/// with a part that is not an identifier is the same as no other.
fn same_relation(a: &ObjectName, b: &ObjectName) -> bool {
    matches!((crate::catalog::rel_path(a), crate::catalog::rel_path(b)), (Some(x), Some(y)) if x == y)
}

/// Postgres's identity for an identifier: an unquoted name folds to lower case, a quoted one does
/// not. The fold is ASCII-only, as Postgres's is under a multibyte server encoding: an unquoted `É`
/// stays `É`.
///
/// This is the language's rule and not a normalisation of convenience, because it decides whether
/// two `RETURNING` lists are the same projection, and which column or relation a name in a query
/// reads — folding too much is a false proof, folding too little is a refusal. The catalog stores a
/// column's name in this form, and name resolution in `lower` looks names up in it.
pub(crate) fn fold_ident(id: &Ident) -> String {
    match id.quote_style {
        Some(_) => id.value.clone(),
        None => id.value.to_ascii_lowercase(),
    }
}

/// An identifier that [`fold_ident`] reads back as `name`: unquoted where that already folds to it,
/// quoted otherwise.
pub(crate) fn spelled(name: &str) -> Ident {
    if name.to_ascii_lowercase() == name {
        Ident::new(name)
    } else {
        Ident::with_quote('"', name)
    }
}

/// The one name a `RETURNING` item may qualify a column of the DML target with.
///
/// An alias hides the table's own name in Postgres, so it is the alias where there is one and the
/// bare table name otherwise — a `schema.t` target is referred to as `t`. A three-part
/// `schema.t.col` reference is left uncanonicalised by [`ret_item`] rather than resolved here; it
/// then compares structurally, which costs a refusal at worst.
fn target_qual(t: &TableWithJoins) -> Result<String> {
    if let TableFactor::Table { alias: Some(a), .. } = &t.relation {
        return Ok(fold_ident(&a.name));
    }
    let name = target_name(t)?;
    // A part that is not an identifier leaves the empty string, which no real qualifier equals.
    Ok(name.0.last().and_then(|p| p.as_ident()).map(fold_ident).unwrap_or_default())
}

/// A `RETURNING` item reduced to *what it projects*, so the two sides compare on meaning rather
/// than on syntax.
///
/// Only the shapes whose meaning is decidable from the item alone are folded; everything else keeps
/// the item and compares structurally, which is what this check did for `DELETE` when structural
/// equality was all it had. So no pair the old comparison accepted is rejected by this one.
/// `AttachedToken`'s `PartialEq` is constant-true, which is what keeps [`Self::Other`] insensitive
/// to spans and formatting and sensitive to everything else.
#[derive(PartialEq, Debug)]
enum RetItem<'a> {
    /// `*`, or `q.*` where `q` names the target. Both expand to the target's declared columns, in
    /// declared order: the target is the only relation in scope, and under a `USING`/`FROM` join,
    /// where it is not, a bare `*` is refused before this runs.
    Star,
    /// A column of the target, written bare or qualified by the target's name or alias.
    Col(String),
    /// Anything else: a parameter, a call, an aliased expression, a wildcard carrying `EXCEPT` or
    /// `REPLACE`. Equal only to a structurally identical item.
    Other(&'a SelectItem),
}

fn ret_item<'a>(item: &'a SelectItem, qual: &str) -> RetItem<'a> {
    let plain = |o: &WildcardAdditionalOptions| *o == WildcardAdditionalOptions::default();
    match item {
        SelectItem::Wildcard(o) if plain(o) => RetItem::Star,
        SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(n), o)
            if plain(o)
                && n.0.len() == 1
                && n.0[0].as_ident().map(fold_ident).as_deref() == Some(qual) =>
        {
            RetItem::Star
        }
        // A bare identifier in a `RETURNING` list can only be a column of the target: the clause
        // has no outer scope to correlate with.
        SelectItem::UnnamedExpr(Expr::Identifier(c)) => RetItem::Col(fold_ident(c)),
        SelectItem::UnnamedExpr(Expr::CompoundIdentifier(parts)) => match parts.as_slice() {
            [q, c] if fold_ident(q) == qual => RetItem::Col(fold_ident(c)),
            _ => RetItem::Other(item),
        },
        _ => RetItem::Other(item),
    }
}

/// One relation a `RETURNING` item may name: the qualifier it answers to, and the columns it has, or
/// `None` where they are not known (a derived table, a table function, an alias that renames columns,
/// a table the catalog does not declare).
type Scoped = (String, Option<Vec<String>>);

/// The relation a plain table factor is, with the columns the catalog declares for it.
fn scoped(cat: &Catalog, tf: &TableFactor) -> Scoped {
    let qual = factor_name(tf).unwrap_or_default();
    let cols = match tf {
        TableFactor::Table { name, alias, args: None, .. } if alias.as_ref().is_none_or(|a| a.columns.is_empty()) => {
            find_target(cat, name).map(|i| {
                let mut cols: Vec<String> = cat.tables[i].cols.iter().map(|(c, _)| c.clone()).collect();
                // Every table also has the system columns, which a `RETURNING` item may read.
                cols.extend(SYSTEM_COLUMNS.iter().map(|c| c.to_string()));
                cols
            })
        }
        _ => None,
    };
    (qual, cols)
}

/// SCHEMA CHECK: a `RETURNING` item names a relation the statement has and a column that relation has.
///
/// [`compare_returning`] compares the two lists and nothing reads their names, so `RETURNING zz`
/// over a table with no such column was lowered as readily as `RETURNING a`. Postgres rejects it on
/// both sides (`42703`), so no proof about such a pair claims anything false; refusing it as a
/// `schema` error says what the input is, as the query path does for an unknown column.
///
/// The scope is the target under the name [`target_qual`] gives it, then the relations a `USING` or
/// `FROM` adds. A bare name must be a column of one of them, or the name of one (a whole-row
/// reference, which lowering refuses). A qualified name needs its qualifier in scope, and its column
/// where the qualifier's columns are known. When any relation's columns are not known a bare name
/// cannot be checked and is let through. A subquery in an item has a scope of its own and is not
/// looked into. Postgres 17 has no `old` or `new` in `RETURNING`, and `excluded` is not in scope
/// there, so those are ordinary unknown qualifiers.
fn resolve_returning(items: Option<&[SelectItem]>, scope: &[Scoped]) -> Result<()> {
    let Some(items) = items else { return Ok(()) };
    let known = scope.iter().all(|(_, cols)| cols.is_some());
    let by_qual = |q: &str| scope.iter().find(|(n, _)| n == q);
    let no_entry = |q: &str| schema(format!("missing FROM-clause entry for table {q} in RETURNING"));
    for item in items {
        match item {
            SelectItem::Wildcard(_) => {}
            SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(n), _) => {
                if let [q] = n.0.as_slice() {
                    let q = q.as_ident().map(fold_ident).unwrap_or_default();
                    if by_qual(&q).is_none() {
                        return Err(no_entry(&q));
                    }
                }
            }
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => {
                let mut v = Names { scope, known, depth: 0, arg_names: Vec::new() };
                if let ControlFlow::Break(err) = Visit::visit(e, &mut v) {
                    return Err(err);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// The system columns a statement of `kind` sets on the row version its `RETURNING` reads: all but
/// `tableoid` on a version it writes, and the three a `DELETE` stamps on the row it removes. See the
/// module docs, "A row version's own columns".
fn stamps(kind: &str) -> &'static [&'static str] {
    match kind {
        "DELETE" => &["xmax", "cmin", "cmax"],
        _ => &["ctid", "xmin", "cmin", "xmax", "cmax"],
    }
}

/// The first of [`stamps`] that `items` names, at any depth: a name inside a subquery may be the
/// subquery's own, and is taken for the statement's all the same.
fn stamp_named(items: &[SelectItem], kind: &str) -> Option<&'static str> {
    let stamps = stamps(kind);
    // The names of named function arguments, as in [`Names`]: identifiers that name no column.
    let mut arg_names: Vec<*const Expr> = Vec::new();
    for item in items {
        let (SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. }) = item else { continue };
        let found = visit_expressions(e, |x| {
            let name = match x {
                Expr::Function(f) => {
                    if let FunctionArguments::List(list) = &f.args {
                        for a in &list.args {
                            if let FunctionArg::ExprNamed { name, .. } = a {
                                arg_names.push(name as *const Expr);
                            }
                        }
                    }
                    None
                }
                Expr::Identifier(_) if arg_names.contains(&(x as *const Expr)) => None,
                Expr::Identifier(c) => Some(fold_ident(c)),
                Expr::CompoundIdentifier(parts) => parts.last().map(fold_ident),
                _ => None,
            };
            match name.and_then(|n| stamps.iter().find(|s| **s == n)) {
                Some(s) => ControlFlow::Break(*s),
                None => ControlFlow::Continue(()),
            }
        });
        if let ControlFlow::Break(s) = found {
            return Some(s);
        }
    }
    None
}

/// SOUNDNESS: refuse a `RETURNING` list that reads a system column its own statement sets (issue
/// #576). See the module docs, "A row version's own columns".
///
/// They are Postgres's: to MySQL and to SQLite a column of one of these names is a column the
/// table declares.
fn stamped(items: Option<&[SelectItem]>, kind: &str) -> Result<()> {
    if !dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false }) {
        return Ok(());
    }
    match items.and_then(|items| stamp_named(items, kind)) {
        Some(column) => Err(unsupported(version_refusal(kind, column))),
        None => Ok(()),
    }
}

/// What [`stamped`] and `sqleq-fuzz` say of a list they refuse.
fn version_refusal(kind: &str, column: &str) -> String {
    let row = if kind == "DELETE" { "the row it deletes" } else { "the row version it writes" };
    format!("{kind} ... RETURNING that reads {column}, which the statement sets on {row}")
}

/// What [`stamped`] refuses, asked of a statement as Postgres reads it and of every statement under
/// its `WITH`s: the refusal, or `None`. For `sqleq-fuzz`, whose two runs differ in these columns
/// whatever the pair is.
#[cfg(any(feature = "fuzz", test))]
pub(crate) fn version_returned(st: &Statement) -> Option<String> {
    struct Walk(Option<String>);
    impl Visitor for Walk {
        type Break = ();

        fn pre_visit_statement(&mut self, st: &Statement) -> ControlFlow<()> {
            let (kind, items) = match st {
                Statement::Delete(d) => ("DELETE", d.returning.as_deref()),
                Statement::Update(u) => ("UPDATE", u.returning.as_deref()),
                Statement::Insert(i) => ("INSERT", i.returning.as_deref()),
                Statement::Merge(m) => match &m.output {
                    Some(sqlparser::ast::OutputClause::Returning { select_items, .. }) => {
                        ("MERGE", Some(select_items.as_slice()))
                    }
                    _ => return ControlFlow::Continue(()),
                },
                _ => return ControlFlow::Continue(()),
            };
            match items.and_then(|items| stamp_named(items, kind)) {
                Some(column) => {
                    self.0 = Some(version_refusal(kind, column));
                    ControlFlow::Break(())
                }
                None => ControlFlow::Continue(()),
            }
        }
    }
    let mut walk = Walk(None);
    let _ = Visit::visit(st, &mut walk);
    // And a query under a binding that writes, which reads what the write leaves on a row: see
    // [`writing::mark_read`].
    walk.0.or_else(|| match st {
        Statement::Query(q) => writing::mark_read(q),
        _ => None,
    })
}

/// [`resolve_returning`]'s walk over one item's expression.
struct Names<'a> {
    scope: &'a [Scoped],
    known: bool,
    /// How many subqueries deep the walk is; a name inside one is not this clause's to resolve.
    depth: usize,
    /// The names of named function arguments met so far (`secs` in `make_interval(secs => x)`),
    /// which the tree spells as identifiers but which name a parameter, not a column.
    arg_names: Vec<*const Expr>,
}

impl Visitor for Names<'_> {
    type Break = FrontendError;

    fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<Self::Break> {
        self.depth += 1;
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _: &Query) -> ControlFlow<Self::Break> {
        self.depth -= 1;
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<Self::Break> {
        if self.depth > 0 {
            return ControlFlow::Continue(());
        }
        match e {
            Expr::Function(f) => {
                if let FunctionArguments::List(list) = &f.args {
                    for a in &list.args {
                        if let FunctionArg::ExprNamed { name, .. } = a {
                            self.arg_names.push(name as *const Expr);
                        }
                    }
                }
            }
            Expr::Identifier(_) if self.arg_names.contains(&(e as *const Expr)) => {}
            Expr::Identifier(c) => {
                let c = fold_ident(c);
                let is_relation = self.scope.iter().any(|(n, _)| *n == c);
                let is_column = self.scope.iter().any(|(_, cols)| cols.as_ref().is_some_and(|cs| cs.contains(&c)));
                if self.known && !is_relation && !is_column {
                    return ControlFlow::Break(schema(format!("column {c} does not exist in RETURNING")));
                }
            }
            Expr::CompoundIdentifier(parts) => {
                if let [q, c] = parts.as_slice() {
                    let (q, c) = (fold_ident(q), fold_ident(c));
                    match self.scope.iter().find(|(n, _)| *n == q) {
                        None => {
                            return ControlFlow::Break(schema(format!(
                                "missing FROM-clause entry for table {q} in RETURNING"
                            )))
                        }
                        Some((_, Some(cols))) if !cols.contains(&c) => {
                            return ControlFlow::Break(schema(format!("column {q}.{c} does not exist in RETURNING")))
                        }
                        Some(_) => {}
                    }
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

/// How the `RETURNING` lists of a pair's two statements stand to each other
/// ([`compare_returning`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Returning {
    /// Neither statement has one.
    Absent,
    /// Both have one, and the two spell one projection of the target's row ([`RetItem`]). The
    /// list is then never lowered: the rows it is applied to are compared in its place.
    Shared,
    /// Both have one, and the two are not known to be one projection. Each is then lowered as the
    /// query it is, over the rows its statement returns from ([`returned_list`]), where the
    /// reduction reads that; elsewhere the pair is refused ([`differing`]).
    Differs,
}

/// SOUNDNESS GUARD (#582): a part of the pair's two statements that is compared by its text and
/// never lowered names no parameter that another part of either statement names. `what` is the
/// part, `part` counts the parameters of each statement's, and `params` those of each whole
/// statement.
///
/// A `RETURNING` list the two statements share is not lowered: the rows it is applied to are
/// compared in its place, on the ground that one list over the same rows returns the same values.
/// So is an `INSERT`'s `ON CONFLICT` clause. That ground needs each parameter in the part to have
/// one type in both statements, and Postgres types an untyped `$N` per statement, at the first
/// use it meets: an `UPDATE`'s `WITH`, `FROM` and `WHERE`, then its `RETURNING`, then its `SET`; a
/// `DELETE`'s `USING` and `WHERE`, then its `RETURNING`; an `INSERT`'s source, then its
/// `ON CONFLICT`, then its `RETURNING`. Over `t (id bigint, a integer, v numeric)`,
///
/// ```sql
/// UPDATE t SET a = 1 WHERE id > COALESCE($1, 0) * 0 RETURNING v < $1, $1 / 2
/// UPDATE t SET a = 1 WHERE id > 0                   RETURNING v < $1, $1 / 2
/// ```
///
/// update the same rows and share a list, in which `$1` is an integer for the first, whose `WHERE`
/// typed it, and a `numeric` for the second: at `3` they return `1` and `1.5`. And the list types
/// what Postgres reads after it: in `SET a = CASE WHEN $1 < 3 THEN 0 ELSE 1 END RETURNING v < $1`
/// the list makes `$1` a `numeric`, where the `SET` alone, which is all that is lowered, makes it
/// an integer.
///
/// A use in a part Postgres reads first does not settle it, even one on both sides: the plan has
/// one type for the pair, and two statements that name the same uses in two orders have two
/// (#583), which nothing that reads the plan can see in a part the plan does not hold. So the
/// parameter is one the rest of both statements leaves alone, and the part then types it alike
/// in both, being one text over one target.
fn shared_text(what: &str, params: [&Named; 2], part: [Named; 2]) -> Result<()> {
    for n in part.iter().flat_map(|p| p.keys()) {
        let count = |w: &Named| w.get(n).copied().unwrap_or(0);
        if (0..2).any(|k| count(params[k]) > count(&part[k])) {
            return Err(unsupported(format!(
                "the {what} the two statements share names ${n}, which another part of one of them names too: \
                 Postgres types an untyped parameter at its first use, so the two may not read it at one type"
            )));
        }
    }
    Ok(())
}

/// How the pair's two `RETURNING` lists compare ([`Returning`]), refusing a list that is on one
/// side only.
///
/// One-sided is refused because the two statements then do not have the same observable to begin
/// with; `sqleq-fuzz` applies the same guard, so the two axes agree by construction. A list the
/// two sides share licenses a goal that compares the affected rows and not the list (on a
/// `DELETE`, dropping the clause; on an `UPDATE`, [`two_goals`]), which pins the returned bags
/// down only when the list is the same on both sides. Two lists that differ are each a goal's
/// query of their own.
fn compare_returning(
    a: Option<&[SelectItem]>,
    b: Option<&[SelectItem]>,
    qa: &str,
    qb: &str,
    kind: &str,
) -> Result<Returning> {
    let (a, b) = match (a, b) {
        (None, None) => return Ok(Returning::Absent),
        (Some(a), Some(b)) => (a, b),
        _ => return Err(unsupported(format!("{kind} ... RETURNING on one side only"))),
    };
    let ia: Vec<RetItem<'_>> = a.iter().map(|i| ret_item(i, qa)).collect();
    let ib: Vec<RetItem<'_>> = b.iter().map(|i| ret_item(i, qb)).collect();
    Ok(if ia == ib { Returning::Shared } else { Returning::Differs })
}

/// The refusal of two `RETURNING` lists that differ, where the reduction does not read each as a
/// query: `why` says what keeps it from that.
fn differing(kind: &str, why: &str) -> FrontendError {
    unsupported(format!("{kind} ... RETURNING that differs between the two queries{why}"))
}

/// The parts of an `UPDATE` the reduction reads: its target, its assignments as
/// `(column, value)` with the column folded by [`fold_ident`], its predicate, and its `FROM` list
/// where something reads it ([`Joined`]). The first two are borrowed from the statement, because
/// the value expressions are spliced into the projection unchanged; the predicate is owned,
/// because under `FROM` it is the `EXISTS` [`set_map`] builds around the statement's own, or the
/// test of the match marker ([`matched`]).
type Parts<'a> = (&'a TableWithJoins, Vec<(String, &'a Expr)>, Option<Expr>, Option<Joined>);

/// The `FROM` list of an `UPDATE` whose `SET` reads it: see the module docs, "An `UPDATE … FROM`
/// that reads its `FROM` list".
struct Joined {
    /// The relation the statement's projection is over: its target left-joined to the `FROM` list
    /// and the match marker, on the statement's `WHERE` ([`left_joined`]).
    over: TableWithJoins,
    /// The `FROM` list and the `WHERE`, as the statement writes them.
    from: Vec<TableWithJoins>,
    selection: Option<Expr>,
    /// Whether an item of the statement's `RETURNING` may read the list ([`joined_list`]).
    listed: bool,
}

impl Joined {
    /// `SELECT <items> FROM <target>, <FROM list> WHERE <P>`: a row for every row of the join that
    /// the statement's `WHERE` keeps.
    fn matches(&self, items: Vec<SelectItem>, target: &TableWithJoins) -> Query {
        let mut q = select(items, target.clone(), self.selection.clone());
        let SetExpr::Select(s) = &mut *q.body else { unreachable!("select writes a SELECT") };
        s.from.extend(self.from.iter().cloned());
        q
    }

    /// `SELECT <items> FROM <target> WHERE EXISTS (SELECT 1 FROM <FROM list> WHERE <P>)`: a row for
    /// every row of the target that some row of the join matches.
    fn matched(&self, items: Vec<SelectItem>, target: &TableWithJoins) -> Query {
        select(items, target.clone(), Some(exists(self.from.clone(), self.selection.clone())))
    }
}

/// The alias of the match marker [`left_joined`] joins to a `FROM` list, and its one column: names
/// a statement read over its join may not use itself ([`names_marker`]).
const MARKER: &str = "q_m";
const MARKER_COLUMN: &str = "q_match";

/// Whether an `UPDATE … FROM` names the match marker or its column: as its target or a relation of
/// its `FROM` list, or anywhere in an expression, a subquery's included.
///
/// The marker is one more relation in the scope the statement's own expressions are read in, so a
/// name of theirs that Postgres resolves to a column called `q_match`, or refuses as unknown, could
/// resolve to the marker's instead.
fn names_marker(u: &Update, relations: &[String]) -> bool {
    let is = |i: &Ident| matches!(fold_ident(i).as_str(), MARKER | MARKER_COLUMN);
    relations.iter().any(|n| n == MARKER)
        || visit_expressions(u, |e| match e {
            Expr::Identifier(i) if is(i) => ControlFlow::Break(()),
            Expr::CompoundIdentifier(parts) if parts.iter().any(is) => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        })
        .is_break()
}

/// `<target> LEFT JOIN (<FROM list> CROSS JOIN (SELECT 1 AS q_match) AS q_m) ON <P>`: every row of
/// the target, beside each row of the `FROM` list the statement's `WHERE` matches it with, or
/// beside `NULL`s where it matches none.
///
/// The marker is a constant column of the joined side, so it is `NULL` exactly on a row that
/// matched nothing ([`matched`]). The `WHERE` itself does not say that: over an empty `FROM` list
/// `u.k = t.k OR t.a = 1` matches no row, and is true of the `NULL`s beside a row whose `a` is 1.
///
/// Each item of the list is one factor of the join, in parentheses where it is a join of its own,
/// so that a `RIGHT` or `FULL` join inside one keeps the operands it has. The list's names stay as
/// they are, and the `WHERE`, the `SET` values and the `RETURNING` items read them as written.
fn left_joined(target: &TableWithJoins, from: &[TableWithJoins], selection: Option<&Expr>) -> TableWithJoins {
    let skeleton =
        format!("SELECT 1 FROM t LEFT JOIN (f CROSS JOIN (SELECT 1 AS {MARKER_COLUMN}) AS {MARKER}) ON TRUE");
    let mut parsed = crate::parse::sql(&crate::DIALECT, &skeleton).expect("the skeleton is a constant");
    let Some(Statement::Query(q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
    let SetExpr::Select(mut outer) = *q.body else { unreachable!("the skeleton is a SELECT") };
    let mut over = outer.from.pop().expect("the skeleton has one FROM item");
    over.relation = target.relation.clone();
    let [join] = over.joins.as_mut_slice() else { unreachable!("the skeleton has one join") };
    if let Some(p) = selection {
        let (JoinOperator::Left(JoinConstraint::On(on)) | JoinOperator::LeftOuter(JoinConstraint::On(on))) =
            &mut join.join_operator
        else {
            unreachable!("the skeleton's join is a LEFT JOIN … ON")
        };
        *on = p.clone();
    }
    let TableFactor::NestedJoin { table_with_joins: list, .. } = &mut join.relation else {
        unreachable!("the skeleton's joined side is in parentheses")
    };
    let marker = list.joins.pop().expect("the skeleton's marker");
    let factor = |item: &TableWithJoins| match item.joins.is_empty() {
        true => item.relation.clone(),
        false => TableFactor::NestedJoin { table_with_joins: Box::new(item.clone()), alias: None },
    };
    let mut items = from.iter();
    if let Some(first) = items.next() {
        list.relation = factor(first);
    }
    list.joins = items.map(|item| Join { relation: factor(item), ..marker.clone() }).collect();
    list.joins.push(marker);
    over
}

/// `q_m.q_match IS NOT NULL`: whether a row of [`left_joined`] is a row of the target beside a row
/// of the `FROM` list that the statement's `WHERE` matched it with.
fn matched() -> Expr {
    let skeleton = format!("SELECT 1 FROM t WHERE {MARKER}.{MARKER_COLUMN} IS NOT NULL");
    let mut parsed = crate::parse::sql(&crate::DIALECT, &skeleton).expect("the skeleton is a constant");
    let Some(Statement::Query(q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
    let SetExpr::Select(s) = *q.body else { unreachable!("the skeleton is a SELECT") };
    s.selection.expect("the skeleton has a WHERE")
}

/// Read an `UPDATE` into its [`Parts`], refusing every shape the projection does not model.
fn set_map<'a>(cat: &Catalog, u: &'a Update) -> Result<Parts<'a>> {
    if !u.order_by.is_empty() || u.limit.is_some() {
        return Err(unsupported("UPDATE with ORDER BY / LIMIT"));
    }
    if u.output.is_some() {
        return Err(unsupported("UPDATE ... OUTPUT"));
    }
    if u.on_cluster.is_some() || u.settings.is_some() {
        return Err(unsupported("UPDATE ... ON CLUSTER / SETTINGS"));
    }
    // SQLite's `UPDATE OR IGNORE|REPLACE|…` changes what happens when the new row violates a
    // constraint, which is an effect on the final table that the projection does not model.
    if u.or.is_some() {
        return Err(unsupported("UPDATE OR <conflict clause>"));
    }
    target_name(&u.table)?;
    resolve_returning(u.returning.as_deref(), &update_scope(cat, u))?;
    stamped(u.returning.as_deref(), "UPDATE")?;

    let mut sets: Vec<(String, &Expr)> = Vec::new();
    for a in &u.assignments {
        // `SET (a, b) = (x, y)` assigns each column the field written at its place: it is
        // `SET a = x, b = y`, every value being read off the row as it was before the statement
        // either way. Only a row the statement writes out is split so. `SET (a, b) = (SELECT …)`
        // takes one column each of a subquery whose cardinality SQL constrains but the tree does
        // not, so splitting it into per-column expressions is not a rewrite of that shape.
        let assigned: Vec<(&ObjectName, &Expr)> = match (&a.target, &a.value) {
            (AssignmentTarget::ColumnName(c), value) => vec![(c, value)],
            (AssignmentTarget::Tuple(names), Expr::Tuple(fields)) if names.len() == fields.len() => {
                names.iter().zip(fields).collect()
            }
            (AssignmentTarget::Tuple(names), Expr::Tuple(fields)) => {
                return Err(schema(format!(
                    "SET assigns {} column(s) a row of {} field(s)",
                    names.len(),
                    fields.len()
                )));
            }
            (AssignmentTarget::Tuple(_), _) => {
                return Err(unsupported(
                    "UPDATE SET (a, b) = ... from anything but a row the statement writes out (row assignment)",
                ));
            }
        };
        for (c, value) in assigned {
            // Postgres does not allow the target to be qualified, and a multi-part name here would
            // name a column of something other than the table being projected.
            let [part] = c.0.as_slice() else {
                return Err(unsupported("qualified SET target"));
            };
            let Some(id) = part.as_ident() else {
                return Err(unsupported("SET target is not an identifier"));
            };
            let col = fold_ident(id);
            // Two assignments to one column: Postgres rejects it, and the projection has one slot
            // per column so it could only keep one of them.
            if sets.iter().any(|(seen, _)| *seen == col) {
                return Err(schema(format!("SET assigns {col} twice")));
            }
            sets.push((col, value));
        }
    }
    if sets.is_empty() {
        return Err(unsupported("UPDATE with no SET clause"));
    }
    let (pred, joined) = match &u.from {
        None => (u.selection.clone(), None),
        Some(UpdateTableFromKind::AfterSet(from)) => match from_is_a_filter(cat, u, from)? {
            Reads::Nothing => (Some(exists(from.clone(), u.selection.clone())), None),
            // A `SET` value or a `RETURNING` item reads the list: the statement is read over its
            // join, and a row is one it matched where the marker says so.
            Reads::List { listed } => {
                let over = left_joined(&u.table, from, u.selection.as_ref());
                (Some(matched()), Some(Joined { over, from: from.clone(), selection: u.selection.clone(), listed }))
            }
        },
        Some(UpdateTableFromKind::BeforeSet(_)) => return Err(unsupported("UPDATE FROM ... SET")),
    };
    Ok((&u.table, sets, pred, joined))
}

/// What an `UPDATE ... FROM` reads of its `FROM` list beyond whether a row of it matches
/// ([`from_is_a_filter`]).
enum Reads {
    /// Nothing: the list is a filter.
    Nothing,
    /// A `SET` value, or an item of the `RETURNING`, which is what `listed` says.
    List { listed: bool },
}

/// Whether the `FROM` of an `UPDATE ... FROM` is no more than a filter.
///
/// Postgres updates a target row once if some row of the join makes the predicate TRUE, and when
/// several do, it takes the new values from an unspecified one of them, and returns that one's
/// row. So the statement is the projection of the module docs over the rows
/// `EXISTS (SELECT 1 FROM F WHERE P)` keeps exactly when nothing it computes reads `F`: then
/// every matching row gives the same new values and the same row returned. That is
/// [`Reads::Nothing`]. A `SET` value that may read `F` (see [`may_read`]), or a `RETURNING` item
/// that may, a bare `*` among them, which holds `F`'s columns too: the statement is then read
/// over its join ([`Joined`]), under an assumption of its own. Refused are an `F` relation named
/// like the target, whose name would shadow the target's inside the `EXISTS`, and a statement
/// read over its join that names the match marker ([`names_marker`]).
fn from_is_a_filter(cat: &Catalog, u: &Update, from: &[TableWithJoins]) -> Result<Reads> {
    let qual = target_qual(&u.table)?;
    let mut factors = Vec::new();
    for twj in from {
        using_factors(&twj.relation, &mut factors);
        twj.joins.iter().for_each(|j| using_factors(&j.relation, &mut factors));
    }
    let mut names = Vec::new();
    let mut cols: Option<Vec<String>> = Some(Vec::new());
    for tf in factors {
        let name = factor_name(tf);
        if name.as_deref() == Some(qual.as_str()) {
            return Err(unsupported("UPDATE ... FROM a relation named like the target"));
        }
        names.extend(name);
        let known = match tf {
            TableFactor::Table { name, alias, args: None, .. }
                if alias.as_ref().is_none_or(|a| a.columns.is_empty()) =>
            {
                find_target(cat, name).map(|i| cat.tables[i].cols.iter().map(|(c, _)| c.clone()))
            }
            _ => None,
        };
        match (&mut cols, known) {
            (Some(all), Some(c)) => all.extend(c),
            _ => cols = None,
        }
    }
    let reads = |e: &Expr| may_read(e, &names, cols.as_deref());
    let listed = u.returning.iter().flatten().any(|item| match item {
        SelectItem::Wildcard(_) => true,
        SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(n), _) => {
            n.0.last().and_then(|p| p.as_ident()).is_none_or(|q| fold_ident(q) != qual)
        }
        SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => reads(e),
        _ => true,
    });
    if !listed && !u.assignments.iter().any(|a| reads(&a.value)) {
        return Ok(Reads::Nothing);
    }
    names.push(qual);
    if names_marker(u, &names) {
        return Err(unsupported(format!(
            "UPDATE ... FROM whose SET or RETURNING may read the FROM list, in a statement that names {MARKER} or \
             {MARKER_COLUMN}, the frontend's own match marker"
        )));
    }
    Ok(Reads::List { listed })
}

/// Whether `e` may read one of an `UPDATE`'s `FROM` relations, judged conservatively: a name
/// qualified by one of `names`, one of `names` by itself (the relation's whole row), a bare name
/// in `cols` (any bare name when `cols` is unknown), a wildcard qualified by one of `names`, or a
/// subquery, whose own scope this does not follow.
fn may_read(e: &Expr, names: &[String], cols: Option<&[String]>) -> bool {
    let from_name = |n: &ObjectName| n.0.last().and_then(|p| p.as_ident()).is_some_and(|q| names.contains(&fold_ident(q)));
    visit_expressions(e, |x| {
        let hit = match x {
            // A relation's own name is its whole row: `RETURNING x`, `row_to_json(x)`.
            Expr::Identifier(c) => {
                let c = fold_ident(c);
                names.contains(&c) || cols.is_none_or(|cs| cs.contains(&c))
            }
            Expr::CompoundIdentifier(p) => p.len() >= 2 && names.contains(&fold_ident(&p[p.len() - 2])),
            Expr::QualifiedWildcard(n, _) => from_name(n),
            Expr::Subquery(_)
            | Expr::Exists { .. }
            | Expr::In { target: InTarget::Subquery(_) | InTarget::Table { .. }, .. } => true,
            Expr::Function(f) => match &f.args {
                FunctionArguments::List(l) => l.args.iter().any(|a| match a {
                    FunctionArg::Unnamed(FunctionArgExpr::QualifiedWildcard(n))
                    | FunctionArg::Named { arg: FunctionArgExpr::QualifiedWildcard(n), .. } => from_name(n),
                    _ => false,
                }),
                FunctionArguments::Subquery(_) => true,
                FunctionArguments::None => false,
            },
            _ => false,
        };
        if hit {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .is_break()
}

/// One side of [`update_pair`], as the rows its `RETURNING` is read over are made of: its
/// assignments, the relation its projection is over, its filter, and the name its target's
/// columns are read through where other relations stand beside it.
type Side<'a> = (&'a [(String, &'a Expr)], &'a TableWithJoins, Option<&'a Expr>, Option<&'a str>);

/// Reduce a pair of `UPDATE`s to the pair of projections computing their final tables, and say
/// which of their outputs each side's `SET` stores ([`Stores`]).
///
/// With a `RETURNING` on both sides the pair has two goals, [`GOAL_ROWS`] and [`GOAL_RETURNING`],
/// which the last value names. `which` then picks the tagged union of both ([`two_goals`]) or one
/// block of it alone: the same projection over the same relation, under the block's own filter and
/// with no tag, since there is nothing to tell it from.
///
/// A side whose `SET` or `RETURNING` reads its `FROM` list is read over its join ([`Joined`]) and
/// adds a goal of its own after those, [`GOAL_DETERMINACY_A`] or [`GOAL_DETERMINACY_B`]: the
/// assumption that it matches no row twice, whose two queries are both that side's
/// ([`with_assumptions`]). A list that reads the `FROM` list is always the second goal, read over
/// the matches of the join ([`joined_list`]).
///
/// `params` counts the parameters of each whole statement, for [`shared_text`].
fn update_pair(
    cat: &Catalog,
    a: &Update,
    b: &Update,
    which: Select,
    params: [&Named; 2],
) -> Result<(Query, Query, [Stores; 2], Vec<&'static str>)> {
    let (ta, sets_a, pred_a, join_a) = set_map(cat, a)?;
    let (tb, sets_b, pred_b, join_b) = set_map(cat, b)?;
    let (pred_a, pred_b) = (pred_a.as_ref(), pred_b.as_ref());
    same_target(ta, tb)?;
    let (qual_a, qual_b) = (target_qual(ta)?, target_qual(tb)?);
    // A list that reads its `FROM` list is no projection of the target's row, whatever it is
    // written as: two of one text are two queries, each over its own statement's join.
    let listed = |j: &Option<Joined>| j.as_ref().is_some_and(|j| j.listed);
    let returning =
        match compare_returning(a.returning.as_deref(), b.returning.as_deref(), &qual_a, &qual_b, "UPDATE")? {
            Returning::Shared if listed(&join_a) || listed(&join_b) => Returning::Differs,
            compared => compared,
        };
    if returning == Returning::Shared {
        shared_text("RETURNING list", params, [named(&a.returning), named(&b.returning)])?;
    }

    let target = target_name(ta)?;
    let idx = find_target(cat, target)
        .ok_or_else(|| schema(format!("no declared schema for UPDATE target {}", obj_name(target))))?;
    no_trigger(cat, target)?;
    // The declared prefix: an `UPDATE` projects the table's own shape, and a system column
    // `catalog::add_system_columns` appended would change its arity. Independent of the fact that
    // the reduction currently runs before that append, so moving either cannot break this.
    let t = &cat.tables[idx];
    let cols: Vec<String> = t.cols[..t.n_declared].iter().map(|(c, _)| c.clone()).collect();
    let types: Vec<String> = t.cols[..t.n_declared].iter().map(|(_, ty)| ty.clone()).collect();
    // An assignment to a column the catalog does not have would simply not appear in the
    // projection — the update would become invisible. Refuse rather than drop it.
    for (col, _) in sets_a.iter().chain(&sets_b) {
        if !cols.contains(col) {
            return Err(schema(format!("UPDATE sets {col}, which {} does not declare", obj_name(target))));
        }
    }

    // What each side's projection is over: its target, or, where its `SET` reads its `FROM`, the
    // target left-joined to that list ([`Joined`]). There a column of the target is named through
    // the target, since the list may have one of the same name.
    let over = |t: &TableWithJoins, j: &Option<Joined>| j.as_ref().map_or_else(|| t.clone(), |j| j.over.clone());
    let (over_a, over_b) = (over(ta, &join_a), over(tb, &join_b));
    let (old_a, old_b) =
        (join_a.is_some().then_some(qual_a.as_str()), join_b.is_some().then_some(qual_b.as_str()));
    let (pa, pb) =
        (project(&cols, &types, &sets_a, pred_a, old_a), project(&cols, &types, &sets_b, pred_b, old_b));
    // What the plans over a join take for granted, one goal for each side that has one: no row of
    // the target is matched twice. Its two queries are that side's own, the target's rows once for
    // each match and once for having one, and they are equal exactly where that holds.
    let row = |qual: &str| -> Vec<SelectItem> {
        cols.iter().map(|c| SelectItem::UnnamedExpr(kept(c, Some(qual)))).collect()
    };
    let assumed: Vec<(&'static str, Query, Query)> =
        [(GOAL_DETERMINACY_A, &join_a, ta, &qual_a), (GOAL_DETERMINACY_B, &join_b, tb, &qual_b)]
            .into_iter()
            .filter_map(|(name, joined, target, qual)| {
                let j = joined.as_ref()?;
                Some((name, j.matches(row(qual), target), j.matched(row(qual), target)))
            })
            .collect();
    // The claims, then the assumptions; a pair of one goal names none.
    let claims = if returning == Returning::Absent { 1 } else { 2 };
    let mut goals = vec![GOAL_ROWS];
    if returning != Returning::Absent {
        goals.push(GOAL_RETURNING);
    }
    goals.extend(assumed.iter().map(|(name, ..)| *name));
    if goals.len() == 1 {
        goals.clear();
    }
    // The tag is there only in the union of the goals: a goal by itself is one block of it.
    let tagged = !goals.is_empty() && which == Select::Joined;
    // One output per declared column, after the goal tag where there is one, and each column a side
    // assigns is stored there: in both blocks of `two_goals`, which share the projection.
    let stores = |sets: &[(String, &Expr)], pred: Option<&Expr>| Stores {
        columns: tagged
            .then_some(None)
            .into_iter()
            .chain((0..t.n_declared).map(|k| {
                sets.iter().any(|(c, _)| *c == cols[k]).then(|| Store::of(t, k).updated(t, k).guarded(pred.is_some()))
            }))
            .collect(),
        insert: false,
        conflict: false,
    };
    let stored = [stores(&sets_a, pred_a), stores(&sets_b, pred_b)];
    let nothing_stored = || [Stores::default(), Stores::default()];
    // An assumption by itself: the two queries of the side it is about, which store nothing.
    if let Select::Goal(k) = which {
        if let Some((_, matches, matched)) = k.checked_sub(claims).and_then(|k| assumed.get(k)) {
            return Ok((matches.clone(), matched.clone(), nothing_stored(), goals));
        }
    }
    let no_goal = |k: usize| unsupported(format!("internal: goal {k} of an UPDATE, which has {}", goals.len().max(1)));
    let (qa, qb, stored) = match returning {
        // Without a `RETURNING` clause the final table is the whole observable.
        Returning::Absent => match which {
            Select::Goal(k) if k > 0 && !assumed.is_empty() => return Err(no_goal(k)),
            _ => (select(pa, over_a, None), select(pb, over_b, None), stored),
        },
        // Two lists that differ: the second goal is each list over the rows its statement returns
        // from, the ones its `WHERE` matched as the statement leaves them ([`stored_row`]).
        Returning::Differs => {
            // Postgres computes a generated column anew from the row an `UPDATE` writes, and the
            // row read here carries it as it was.
            if !t.stated.generated.is_empty() {
                let why = ", over a table with a generated column, which the row returned holds computed anew";
                return Err(differing("UPDATE", why));
            }
            let differs = |why: &str| differing("UPDATE", why);
            // The rows a side returns: its list over the rows its `WHERE` matched, each as the
            // statement leaves it, or, where the list reads the `FROM` list, over the matches of
            // its join ([`joined_list`]).
            let returned = |u: &Update, joined: &Option<Joined>, qual: &str, side: Side| -> Result<Block> {
                let (sets, over, pred, old) = side;
                match joined {
                    Some(j) if j.listed => {
                        let list = joined_list(t, u, qual, &cols, sets)?;
                        Ok((list, inner_joined(&u.table, &j.from), j.selection.clone()))
                    }
                    _ => {
                        let list = returned_list(u.returning.as_deref().unwrap_or_default(), qual, &cols, &differs)?;
                        let rows = select(stored_row(t, &cols, sets, old, &differs)?, over.clone(), pred.cloned());
                        Ok((list, as_relation(rows, qual), None))
                    }
                }
            };
            let ret_a = returned(a, &join_a, &qual_a, (&sets_a, &over_a, pred_a, old_a))?;
            let ret_b = returned(b, &join_b, &qual_b, (&sets_b, &over_b, pred_b, old_b))?;
            same_width("UPDATE", &ret_a.0, &ret_b.0)?;
            match which {
                Select::Joined => {
                    (both_goals((pa, over_a, None), ret_a), both_goals((pb, over_b, None), ret_b), stored)
                }
                Select::Goal(0) => (select(pa, over_a, None), select(pb, over_b, None), stored),
                // The list is read, and no output of it is stored: each is a value the statement
                // hands back, compared as a query's is.
                Select::Goal(1) => {
                    (select(ret_a.0, ret_a.1, ret_a.2), select(ret_b.0, ret_b.1, ret_b.2), nothing_stored())
                }
                Select::Goal(k) => return Err(no_goal(k)),
            }
        }
        Returning::Shared => {
            let (qa, qb) = match which {
                Select::Joined => (two_goals(pa, &over_a, pred_a), two_goals(pb, &over_b, pred_b)),
                // Block 0 of the union: the final table.
                Select::Goal(0) => (select(pa, over_a, None), select(pb, over_b, None)),
                // Block 1: the rows the `WHERE` matched, holding the values they end up with.
                Select::Goal(1) => (select(pa, over_a, pred_a.cloned()), select(pb, over_b, pred_b.cloned())),
                Select::Goal(k) => return Err(no_goal(k)),
            };
            (qa, qb, stored)
        }
    };
    // The whole pair: the claims, then each assumption as a block of its own. The first query
    // holds each side's rows once for each match and the second once for having one, so the two
    // are equal on those blocks exactly where both assumptions hold.
    if which == Select::Joined && !assumed.is_empty() {
        let side = |first: bool| -> Vec<Query> {
            assumed.iter().map(|(_, matches, matched)| if first { matches.clone() } else { matched.clone() }).collect()
        };
        return Ok((with_assumptions(qa, side(true)), with_assumptions(qb, side(false)), stored, goals));
    }
    Ok((qa, qb, stored, goals))
}

/// The claims of a pair in one query, `claims`, with each assumption's query as a block more of
/// the tagged `UNION ALL` ([`two_goals`], [`both_goals`]).
///
/// ```text
///           SELECT 0 AS q_goal, <the claim's columns>, NULL, …                  FROM …
/// UNION ALL SELECT 1 AS q_goal, <the claim's columns>, NULL, …                  FROM …
/// UNION ALL SELECT 2 AS q_goal, NULL, …,               <an assumption's columns> FROM …
/// ```
///
/// A pair with one claim has no tag yet, and is given one. The assumptions' blocks share their
/// columns, which are the target's row in each, and the claims' blocks give those as bare `NULL`s
/// as the assumptions' give theirs: a bare `NULL` takes its column's type from the other branch
/// ([`both_goals`]). The tag partitions the union, so its two queries are equal exactly where the
/// claims' blocks are and each assumption's are.
fn with_assumptions(mut claims: Query, assumed: Vec<Query>) -> Query {
    let parsed = |sql: &str| -> Query {
        let mut parsed = crate::parse::sql(&crate::DIALECT, sql).expect("the skeleton is a constant");
        let Some(Statement::Query(q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
        *q
    };
    // The tag of block `k`, and a bare `NULL`.
    let pieces = |k: usize| -> (SelectItem, SelectItem) {
        let q = parsed(&format!("SELECT {k} AS q_goal, NULL FROM t"));
        let SetExpr::Select(mut s) = *q.body else { unreachable!("the skeleton is a SELECT") };
        let null = s.projection.pop().expect("the skeleton's NULL");
        (s.projection.pop().expect("the skeleton's tag"), null)
    };
    fn blocks<'a>(body: &'a mut SetExpr, out: &mut Vec<&'a mut sqlparser::ast::Select>) {
        match body {
            SetExpr::Select(s) => out.push(s),
            SetExpr::SetOperation { left, right, .. } => {
                blocks(left, out);
                blocks(right, out);
            }
            _ => unreachable!("the claims are a SELECT or a union of them"),
        }
    }
    let (tag, null) = pieces(0);
    let mut claimed = Vec::new();
    blocks(&mut claims.body, &mut claimed);
    if let [only] = claimed.as_mut_slice() {
        only.projection.insert(0, tag);
    }
    let (count, width) = (claimed.len(), claimed[0].projection.len() - 1);
    let row = assumed.first().map_or(0, |q| match &*q.body {
        SetExpr::Select(s) => s.projection.len(),
        _ => unreachable!("an assumption's query is a SELECT"),
    });
    for block in claimed {
        block.projection.extend(std::iter::repeat_n(null.clone(), row));
    }
    for (k, mut q) in assumed.into_iter().enumerate() {
        let SetExpr::Select(s) = &mut *q.body else { unreachable!("an assumption's query is a SELECT") };
        let items = std::mem::take(&mut s.projection);
        s.projection =
            std::iter::once(pieces(count + k).0).chain(std::iter::repeat_n(null.clone(), width)).chain(items).collect();
        let mut union = parsed("SELECT 0 AS q_goal FROM t UNION ALL SELECT 1 AS q_goal FROM t");
        let SetExpr::SetOperation { left, right, .. } = &mut *union.body else {
            unreachable!("the skeleton is a union")
        };
        // The union so far becomes the left branch of one more, and the block its right.
        std::mem::swap(left, &mut claims.body);
        *right = q.body;
        claims.body = union.body;
    }
    claims
}

/// `<target> CROSS JOIN <FROM item> CROSS JOIN …`: the statement's join as one relation, a row
/// for every row of the target beside every row of its `FROM` list, which the statement's `WHERE`
/// then keeps the matches of. Each item is one factor, in parentheses where it is a join of its
/// own, as in [`left_joined`], and the names stay as they are.
fn inner_joined(target: &TableWithJoins, from: &[TableWithJoins]) -> TableWithJoins {
    let mut parsed =
        crate::parse::sql(&crate::DIALECT, "SELECT 1 FROM t CROSS JOIN f").expect("the skeleton is a constant");
    let Some(Statement::Query(q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
    let SetExpr::Select(mut outer) = *q.body else { unreachable!("the skeleton is a SELECT") };
    let mut over = outer.from.pop().expect("the skeleton has one FROM item");
    over.relation = target.relation.clone();
    let cross = over.joins.pop().expect("the skeleton has one join");
    let factor = |item: &TableWithJoins| match item.joins.is_empty() {
        true => item.relation.clone(),
        false => TableFactor::NestedJoin { table_with_joins: Box::new(item.clone()), alias: None },
    };
    over.joins = from.iter().map(|item| Join { relation: factor(item), ..cross.clone() }).collect();
    over
}

/// A `RETURNING` list that may read the `FROM` list of its `UPDATE`, as the select list of the
/// query that reads it: over the statement's join under its `WHERE` ([`inner_joined`]), a row for
/// every match. Postgres returns one row for each row it updates, read off the target's row as
/// the statement leaves it beside the row of the list it took, so the query's rows are the
/// statement's where no row of the target matches twice: the side's assumption
/// ([`GOAL_DETERMINACY_A`], [`GOAL_DETERMINACY_B`]).
///
/// The names of the list are read where the statement's `WHERE` and `SET` are, so an item is
/// the expression it is but for the columns the statement assigns. Of those the row returned
/// holds the value stored, and the join's row the value the column had: each is written as the
/// cast of its assigned value to the column's declared type ([`stored_row`]), which reads the
/// names of the row as it was.
///
/// Which names are the target's: a column under the target's qualifier, and a bare name the
/// target declares. Postgres refuses a bare name that two relations have, so in a statement that
/// runs such a name is the target's alone, whatever the list's columns are. Any other name is
/// left as it is, for the lowering to find in the list or refuse.
///
/// Refused are the items [`returned_list`] refuses, a subquery, a system column and a whole
/// row, here a list relation's too; and every wildcard but the target's own. A bare `*` holds
/// the columns of each relation of the list, and those are known only for a table of the DDL's
/// that no binding of an enclosing `WITH` hides, which nothing here sees.
fn joined_list(
    t: &Table,
    u: &Update,
    qual: &str,
    cols: &[String],
    sets: &[(String, &Expr)],
) -> Result<Vec<SelectItem>> {
    let refuse =
        |why: &str| unsupported(format!("UPDATE ... FROM with a RETURNING item that may read the FROM list{why}"));
    // The relations in scope, the target first.
    let mut relations = vec![qual.to_string()];
    let mut factors = Vec::new();
    if let Some(UpdateTableFromKind::AfterSet(from)) = &u.from {
        for twj in from {
            using_factors(&twj.relation, &mut factors);
            twj.joins.iter().for_each(|j| using_factors(&j.relation, &mut factors));
        }
    }
    relations.extend(factors.into_iter().filter_map(factor_name));
    // The value each assigned column holds once it is stored.
    let mut stored: Vec<(&str, Expr)> = Vec::new();
    for (c, value) in sets {
        let k = cols.iter().position(|d| d == c).expect("update_pair checked the assigned columns");
        let declared = t.declared_types.get(k).filter(|d| !d.is_empty());
        let data_type = declared
            .and_then(|d| crate::gather::declared(d))
            .ok_or_else(|| refuse(&format!(", which assigns {c}, a column whose type the DDL does not spell")))?;
        let cast = Expr::Cast { kind: CastKind::Cast, expr: Box::new((*value).clone()), data_type, format: None };
        stored.push((c.as_str(), cast));
    }
    /// Writes the stored value of each assigned column of the target where an item names it,
    /// and stops at what is no function of the join's row.
    struct Stored<'a> {
        qual: &'a str,
        cols: &'a [String],
        relations: &'a [String],
        stored: &'a [(&'a str, Expr)],
    }
    impl Stored<'_> {
        fn value(&self, c: &str) -> Option<Expr> {
            self.stored.iter().find(|(set, _)| *set == c).map(|(_, value)| value.clone())
        }
    }
    impl VisitorMut for Stored<'_> {
        type Break = &'static str;
        fn pre_visit_query(&mut self, _: &mut Query) -> ControlFlow<Self::Break> {
            ControlFlow::Break(": one holds a subquery")
        }
        fn pre_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
            // A wildcard inside an expression, `count(f.*)` or `row_to_json(t.*)`, is a whole row.
            let whole = match e {
                Expr::QualifiedWildcard(..) | Expr::Wildcard(_) => true,
                Expr::Function(f) => match &f.args {
                    FunctionArguments::List(l) => l.args.iter().any(|a| {
                        !matches!(
                            a,
                            FunctionArg::Unnamed(FunctionArgExpr::Expr(_))
                                | FunctionArg::Named { arg: FunctionArgExpr::Expr(_), .. }
                                | FunctionArg::ExprNamed { arg: FunctionArgExpr::Expr(_), .. }
                        )
                    }),
                    FunctionArguments::Subquery(_) => return ControlFlow::Break(": one holds a subquery"),
                    FunctionArguments::None => false,
                },
                _ => false,
            };
            if whole {
                return ControlFlow::Break(": one reads a whole row");
            }
            ControlFlow::Continue(())
        }
        // After the node's own parts, so that the value written in is not read again: its names
        // are the row's as it was.
        fn post_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
            let (c, bare) = match e {
                Expr::Identifier(c) => (fold_ident(c), true),
                Expr::CompoundIdentifier(parts) => match parts.as_slice() {
                    [q, c] if fold_ident(q) == self.qual => (fold_ident(c), false),
                    [q, c] if self.relations.contains(&fold_ident(q)) => {
                        return match SYSTEM_COLUMNS.contains(&fold_ident(c).as_str()) {
                            true => ControlFlow::Break(": one reads a system column"),
                            false => ControlFlow::Continue(()),
                        };
                    }
                    _ => return ControlFlow::Break(": one names a column through a qualifier of no relation it has"),
                },
                _ => return ControlFlow::Continue(()),
            };
            let declared = self.cols.contains(&c);
            if SYSTEM_COLUMNS.contains(&c.as_str()) && !declared {
                return ControlFlow::Break(": one reads a system column");
            }
            if bare && !declared && self.relations.contains(&c) {
                return ControlFlow::Break(": one reads a whole row");
            }
            match (declared, self.value(&c)) {
                (true, Some(value)) => *e = value,
                // Through the target, beside a list that may hold a relation the name is also
                // one of.
                (true, None) => *e = kept(&c, Some(self.qual)),
                // A name of the list's, or of nothing: the lowering finds it or refuses it.
                (false, _) => {}
            }
            ControlFlow::Continue(())
        }
    }
    let plain = |o: &WildcardAdditionalOptions| *o == WildcardAdditionalOptions::default();
    let mut read = Stored { qual, cols, relations: &relations, stored: &stored };
    let column = |c: &String| {
        let value = stored.iter().find(|(set, _)| *set == c.as_str()).map(|(_, value)| value.clone());
        SelectItem::ExprWithAlias { expr: value.unwrap_or_else(|| kept(c, Some(qual))), alias: spelled(c) }
    };
    let mut list = Vec::new();
    for item in u.returning.as_deref().unwrap_or_default() {
        match item {
            SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(n), o)
                if plain(o) && n.0.len() == 1 && n.0[0].as_ident().map(fold_ident).as_deref() == Some(qual) =>
            {
                list.extend(cols.iter().map(column))
            }
            SelectItem::UnnamedExpr(_) | SelectItem::ExprWithAlias { .. } => {
                let mut item = item.clone();
                let (SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. }) = &mut item else {
                    unreachable!("matched above")
                };
                if let ControlFlow::Break(why) = VisitMut::visit(e, &mut read) {
                    return Err(refuse(why));
                }
                list.push(item);
            }
            _ => return Err(refuse(": one is a wildcard that is not the target's own")),
        }
    }
    Ok(list)
}

/// A `RETURNING` list as the select list of the query that reads it, for two lists that differ
/// ([`Returning::Differs`]): over a relation that answers to `qual` and has the target's declared
/// columns `cols`, each row of it a row the statement returns from.
///
/// `*` and `qual.*` are written out as the declared columns, which is what Postgres returns for
/// them, so that the list has as many items as it returns columns. Every other item is the
/// expression it is. Refused are the items that are not a function of that row as the relation
/// holds it:
///
/// * a subquery, which reads tables as they were before the statement while the row is the one
///   after it; nothing here says the two are told apart further down;
/// * a system column, which the row written by an `UPDATE` does not keep (`ctid`, `xmin`);
/// * the target's whole row, and a wildcard that is not the target's plain one.
///
/// An aggregate, a window function and a set-returning call are no part of a `RETURNING` list to
/// Postgres, and a statement that holds one runs on no database.
fn returned_list(
    items: &[SelectItem],
    qual: &str,
    cols: &[String],
    refuse: &dyn Fn(&str) -> FrontendError,
) -> Result<Vec<SelectItem>> {
    /// What in an item is no function of the row: by its words for the refusal.
    struct Outside<'a> {
        qual: &'a str,
        cols: &'a [String],
    }
    impl Visitor for Outside<'_> {
        type Break = &'static str;
        fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<Self::Break> {
            ControlFlow::Break(", one of them holding a subquery")
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<Self::Break> {
            let name = match e {
                Expr::Identifier(c) => Some((fold_ident(c), true)),
                Expr::CompoundIdentifier(parts) => parts.last().map(|c| (fold_ident(c), false)),
                _ => None,
            };
            match name {
                Some((c, _)) if SYSTEM_COLUMNS.contains(&c.as_str()) && !self.cols.contains(&c) => {
                    ControlFlow::Break(", one of them reading a system column")
                }
                Some((c, true)) if c == self.qual && !self.cols.contains(&c) => {
                    ControlFlow::Break(", one of them reading the target's whole row")
                }
                _ => ControlFlow::Continue(()),
            }
        }
    }
    let plain = |o: &WildcardAdditionalOptions| *o == WildcardAdditionalOptions::default();
    let column = |c: &String| SelectItem::UnnamedExpr(Expr::CompoundIdentifier(vec![spelled(qual), spelled(c)]));
    let mut list = Vec::new();
    for item in items {
        match item {
            SelectItem::Wildcard(o) if plain(o) => list.extend(cols.iter().map(column)),
            SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(n), o)
                if plain(o) && n.0.len() == 1 && n.0[0].as_ident().map(fold_ident).as_deref() == Some(qual) =>
            {
                list.extend(cols.iter().map(column))
            }
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => {
                if let ControlFlow::Break(why) = e.visit(&mut Outside { qual, cols }) {
                    return Err(refuse(why));
                }
                list.push(item.clone());
            }
            _ => return Err(refuse(", one of them holding a wildcard that is not the target's own")),
        }
    }
    Ok(list)
}

/// Refuse two `RETURNING` lists of different widths: rows of different widths are never the same
/// rows, and the two goals in one query need the lists side by side ([`both_goals`]).
fn same_width(kind: &str, a: &[SelectItem], b: &[SelectItem]) -> Result<()> {
    if a.len() == b.len() {
        return Ok(());
    }
    Err(differing(kind, &format!(": one returns {} column(s) and the other {}", a.len(), b.len())))
}

/// The row an `UPDATE` leaves where it wrote one, as a select list over the target: each declared
/// column under its own name, holding the value assigned to it or the value it had.
///
/// Unlike [`project`], which compares what two statements store in one column, this is read by a
/// `RETURNING` list as a value, so an assigned value is written as the value the column holds once
/// it is stored: the cast to the column's declared type, modifier included. That is the value the
/// assignment stores wherever the assignment does not fail. `SET n = 2.5` over an integer column
/// stores `3`, and `RETURNING n` hands back `3`, not `2.5`. A bare parameter takes the column's
/// type from the same cast, as Postgres gives it.
fn stored_row(
    t: &Table,
    cols: &[String],
    sets: &[(String, &Expr)],
    qual: Option<&str>,
    refuse: &dyn Fn(&str) -> FrontendError,
) -> Result<Vec<SelectItem>> {
    cols.iter()
        .enumerate()
        .map(|(k, c)| {
            let expr = match sets.iter().find(|(set, _)| set == c) {
                None => kept(c, qual),
                Some((_, value)) => {
                    let declared = t.declared_types.get(k).filter(|d| !d.is_empty());
                    let data_type = declared.and_then(|d| crate::gather::declared(d)).ok_or_else(|| {
                        refuse(&format!(", which assigns {c}, a column whose type the DDL does not spell"))
                    })?;
                    Expr::Cast { kind: CastKind::Cast, expr: Box::new((*value).clone()), data_type, format: None }
                }
            };
            Ok(SelectItem::ExprWithAlias { expr, alias: spelled(c) })
        })
        .collect()
}

/// `(<rows>) AS <qual>`: a query as a relation that answers to `qual`, from a constant skeleton
/// as in [`select`].
fn as_relation(rows: Query, qual: &str) -> TableWithJoins {
    let mut parsed =
        crate::parse::sql(&crate::DIALECT, "SELECT 1 FROM (SELECT 1) AS q").expect("the skeleton is a constant");
    let Some(Statement::Query(q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
    let SetExpr::Select(mut outer) = *q.body else { unreachable!("the skeleton is a SELECT") };
    let mut from = outer.from.pop().expect("the skeleton has one FROM item");
    let TableFactor::Derived { subquery, alias: Some(alias), .. } = &mut from.relation else {
        unreachable!("the skeleton's FROM item is a subquery under an alias")
    };
    **subquery = rows;
    alias.name = spelled(qual);
    from
}

/// One block of [`both_goals`]: a select list, the relation it is over and its filter.
type Block = (Vec<SelectItem>, TableWithJoins, Option<Expr>);

/// Two goals in one query where the second is a `RETURNING` list read as a query
/// ([`Returning::Differs`]): the tagged `UNION ALL` of [`two_goals`], with each block's columns
/// beside the other's.
///
/// ```text
///           SELECT 0 AS q_goal, <the rows goal's columns>, NULL, …            FROM … WHERE …
/// UNION ALL SELECT 1 AS q_goal, NULL, …,                   <the list's items> FROM … WHERE …
/// ```
///
/// The two blocks no longer share a projection, so each pads the other's columns with `NULL`. A
/// bare `NULL` in a branch of a set operation takes its column's type from the other branch, in
/// Postgres and in `lower`, so no padding names a type the catalog might not be able to spell. The
/// tag partitions the union, and within a block the padding is one constant on both sides: the
/// two unions are equal exactly where block 0's columns are and block 1's are.
fn both_goals(rows: Block, returned: Block) -> Query {
    let (width, listed) = (rows.0.len(), returned.0.len());
    goal_blocks(rows, returned, width, listed)
}

/// [`both_goals`], of two blocks whose widths their select lists do not say: `width` columns in
/// the first and `listed` in the second, where an item of either may be a wildcard.
fn goal_blocks(rows: Block, returned: Block, width: usize, listed: usize) -> Query {
    tagged_blocks(vec![(rows, width), (returned, listed)])
}

/// [`both_goals`], of any number of blocks, each with the width of its select list: block `k`
/// carries the tag `k`, a `NULL` for each column of the blocks before it, its own items, and a
/// `NULL` for each column of the blocks after it.
///
/// ```text
///           SELECT 0 AS q_goal, <block 0>, NULL, …,   NULL, …   FROM … WHERE …
/// UNION ALL SELECT 1 AS q_goal, NULL, …,   <block 1>, NULL, …   FROM … WHERE …
/// UNION ALL SELECT 2 AS q_goal, NULL, …,   NULL, …,   <block 2> FROM … WHERE …
/// ```
///
/// The tag partitions the union and each padding is one constant on both sides, so two such
/// unions of blocks of the same widths are equal exactly where each block is.
fn tagged_blocks(blocks: Vec<(Block, usize)>) -> Query {
    let parsed = |sql: &str| -> Query {
        let mut parsed = crate::parse::sql(&crate::DIALECT, sql).expect("the skeleton is a constant");
        let Some(Statement::Query(q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
        *q
    };
    let total: usize = blocks.iter().map(|(_, width)| width).sum();
    let mut before = 0;
    let mut union: Option<Query> = None;
    for (k, ((items, from, selection), width)) in blocks.into_iter().enumerate() {
        let mut block = parsed(&format!("SELECT {k} AS q_goal, NULL FROM t"));
        let SetExpr::Select(s) = &mut *block.body else { unreachable!("the skeleton is a SELECT") };
        let null = s.projection.pop().expect("the skeleton's NULL");
        s.projection.extend(std::iter::repeat_n(null.clone(), before));
        s.projection.extend(items);
        s.projection.extend(std::iter::repeat_n(null, total - before - width));
        s.from = vec![from];
        s.selection = selection;
        before += width;
        union = Some(match union {
            None => block,
            // The union so far becomes the left branch of one more, and the block its right.
            Some(mut so_far) => {
                let mut joined = parsed("SELECT 0 AS q_goal FROM t UNION ALL SELECT 1 AS q_goal FROM t");
                let SetExpr::SetOperation { left, right, .. } = &mut *joined.body else {
                    unreachable!("the skeleton is a union")
                };
                std::mem::swap(left, &mut so_far.body);
                *right = block.body;
                joined
            }
        });
    }
    union.expect("a pair states a goal")
}

/// A pair of `DELETE`s whose `RETURNING` lists differ ([`Returning::Differs`]), as the query
/// `which` asks for: the goal the deleted rows are ([`delete_to_select`]), the goal each list is
/// over those rows, or the two in one query ([`both_goals`]).
///
/// A `DELETE` returns from the rows it deletes, as they were: the list is read over the target
/// under the statement's own filter, and `check_using` has kept it to the target's columns.
fn delete_returning(cat: &Catalog, a: &Delete, b: &Delete, which: Select) -> Result<(Query, Query)> {
    let read = |d: &Delete| -> Result<(Query, Block, Block)> {
        let rows = delete_to_select(d)?;
        let target = delete_target(d)?;
        let qual = target_qual(target)?;
        let t = find_target(cat, target_name(target)?)
            .map(|i| &cat.tables[i])
            .ok_or_else(|| differing("DELETE", ", over a table the DDL does not declare"))?;
        let cols: Vec<String> = t.cols[..t.n_declared].iter().map(|(c, _)| c.clone()).collect();
        let differs = |why: &str| differing("DELETE", why);
        let list = returned_list(d.returning.as_deref().unwrap_or_default(), &qual, &cols, &differs)?;
        let column = |c: &String| Expr::CompoundIdentifier(vec![spelled(&qual), spelled(c)]);
        let row = cols.iter().map(|c| SelectItem::UnnamedExpr(column(c)));
        let SetExpr::Select(s) = &*rows.body else { unreachable!("delete_to_select writes a SELECT") };
        let (from, filter) = (s.from[0].clone(), s.selection.clone());
        Ok((rows, (row.collect(), from.clone(), filter.clone()), (list, from, filter)))
    };
    let ((rows_a, row_a, list_a), (rows_b, row_b, list_b)) = (read(a)?, read(b)?);
    same_width("DELETE", &list_a.0, &list_b.0)?;
    let asked = |rows: Query, row: Block, list: Block| match which {
        Select::Joined => Ok(both_goals(row, list)),
        Select::Goal(0) => Ok(rows),
        Select::Goal(1) => Ok(select(list.0, list.1, list.2)),
        Select::Goal(k) => Err(unsupported(format!("internal: goal {k} of a DELETE ... RETURNING, which has two"))),
    };
    Ok((asked(rows_a, row_a, list_a)?, asked(rows_b, row_b, list_b)?))
}

/// The catalog index of a DML target, as [`Catalog::resolve`] finds it: by its name as written, then
/// by its bare name.
///
/// That is how [`resolve_tables`][crate::normalize::resolve_tables] resolves the queries' own
/// references before [`lower`][crate::lower] reads them, so this resolves the target the same way the
/// rest of the pipeline will. Where the pair's guards keep a reference as written (one bare name
/// reached through two qualifiers) `lower` reads the name as written, and a target that is not
/// declared so fails to resolve and the pair is refused, so a mismatch here costs a refusal and never
/// a proof. A relation Postgres reads from a system schema, a bare `pg_*` or one under a system
/// schema ([`crate::normalize::system_relation`]), *is* found here when the DDL names it, and so it is
/// refused by name: by `lower` where the target becomes a scan (`UPDATE`, `DELETE`), and by
/// [`insert_pair`], whose target never does.
fn find_target(cat: &Catalog, name: &ObjectName) -> Option<usize> {
    cat.resolve(name)
}

/// Refuse a DML statement on a table a trigger or rule names ([`Table::has_trigger`]): the
/// reductions compare what the two statements write, and a trigger or rule changes what they store,
/// or writes on its own. Checked once the pair is known to have one target, so either side's name
/// will do.
fn no_trigger(cat: &Catalog, name: &ObjectName) -> Result<()> {
    match find_target(cat, name) {
        Some(i) if cat.tables[i].has_trigger => {
            Err(unsupported(format!("DML on {}, which a trigger or rule names", cat.tables[i].name)))
        }
        _ => Ok(()),
    }
}

/// One side's projection: the value each column of the target ends up with.
///
/// Returned rather than wrapped in a query, because both blocks of [`two_goals`] use the *same*
/// projection — which is what makes their slot types agree without a cast anywhere.
///
/// An assignment to a temporal column is wrapped in a cast to the column's type: Postgres applies
/// that cast on assignment, so `SET d = ts` stores `ts::date`, and `SET ts = $1::timestamptz` stores
/// `($1::timestamptz)::timestamp`. The cast is written, not implied, because the lowering has no
/// assignment context of its own; a value already of the column's type makes it the identity, which
/// the lowering drops.
///
/// Only where the value's type is evident from its shape ([`type_is_evident`]). Elsewhere the cast
/// rewrite of the inferring modes cannot see through the value, and it wraps a cast it cannot type
/// in a symbol keyed on the value's *text*, so two spellings of one `CASE` would stop matching. The
/// assignment is then left as it was, which costs exactness but not soundness: the value keeps its
/// own type, and the conversions it would have needed stay uninterpreted either way.
///
/// `qual` is the target's name where the projection is over more than the target ([`Joined`]): a
/// column the row keeps is then read through it, since a relation of the `FROM` list may have a
/// column of the same name.
fn project(
    cols: &[String],
    types: &[String],
    sets: &[(String, &Expr)],
    pred: Option<&Expr>,
    qual: Option<&str>,
) -> Vec<SelectItem> {
    cols
        .iter()
        .zip(types)
        .map(|(c, ty)| {
            let old = kept(c, qual);
            let assigned = |value: &Expr| match crate::types::temporal_data_type(ty) {
                Some(data_type) if type_is_evident(value) => Expr::Cast {
                    kind: CastKind::Cast,
                    expr: Box::new(value.clone()),
                    data_type,
                    format: None,
                },
                _ => value.clone(),
            };
            let expr = match sets.iter().find(|(set, _)| set == c) {
                None => old,
                // No `WHERE` means every row is updated, so the assigned expression is the value
                // unconditionally and the `CASE` would have an unreachable `ELSE`.
                Some((_, value)) => match pred {
                    None => assigned(value),
                    Some(p) => Expr::Case {
                        case_token: AttachedToken::empty(),
                        end_token: AttachedToken::empty(),
                        operand: None,
                        conditions: vec![CaseWhen {
                            condition: p.clone(),
                            result: assigned(value),
                        }],
                        else_result: Some(Box::new(old)),
                    },
                },
            };
            // Aliased even where the expression is the bare column, so the output names are the
            // catalog's and do not depend on how `lower` names an unaliased projection item.
            SelectItem::ExprWithAlias { expr, alias: spelled(c) }
        })
        .collect()
}

/// The column `c` of the target as a row of it holds it: the bare name, or the name through the
/// target's own `qual` where other relations are in scope beside it.
fn kept(c: &str, qual: Option<&str>) -> Expr {
    match qual {
        None => Expr::Identifier(spelled(c)),
        Some(q) => Expr::CompoundIdentifier(vec![spelled(q), spelled(c)]),
    }
}

/// One side's two goals as a single query: the tagged `UNION ALL` the module docs describe.
///
/// Block 0 is the final table and block 1 the rows the statement matched. They share one
/// projection over one relation, so the blocks agree on arity and on slot types by construction and
/// neither needs a padding literal whose type the catalog might not be able to spell. Inside block
/// 1 every `CASE` takes its `THEN` arm — the block's own `WHERE` is the same predicate — so
/// keeping the `CASE` rather than the bare assigned value costs nothing and is what keeps the two
/// blocks textually identical bar the filter.
///
/// The skeleton is parsed from a constant for the reason [`select`] gives, and already carries the
/// two tag items, so nothing here hand-builds a numeric literal either.
fn two_goals(proj: Vec<SelectItem>, from: &TableWithJoins, pred: Option<&Expr>) -> Query {
    let mut parsed = crate::parse::sql(
        &crate::DIALECT,
        "SELECT 0 AS q_goal FROM t UNION ALL SELECT 1 AS q_goal FROM t",
    )
    .expect("the skeleton is a constant");
    let Some(Statement::Query(mut q)) = parsed.pop() else {
        unreachable!("the skeleton is one query")
    };
    let SetExpr::SetOperation { left, right, .. } = &mut *q.body else {
        unreachable!("the skeleton is a union")
    };
    for (block, selection) in [(left, None), (right, pred.cloned())] {
        let SetExpr::Select(s) = &mut **block else { unreachable!("each block is a SELECT") };
        s.projection.extend(proj.iter().cloned());
        s.from = vec![from.clone()];
        s.selection = selection;
    }
    *q
}

/// The parts of an `INSERT` the reduction reads.
struct InsertParts<'a> {
    /// The target's name.
    name: &'a ObjectName,
    /// The qualifier a `RETURNING` item may name a column of the target with.
    qual: String,
    /// The column list under [`fold_ident`], or `None` where the statement writes none.
    columns: Option<Vec<String>>,
    source: &'a Query,
    /// The `ON CONFLICT` clause, with its names spelled one way ([`conflict_clause`]).
    conflict: Option<OnConflict>,
}

/// Read an `INSERT` into its [`InsertParts`], refusing every shape the reduction does not model.
///
/// Unlike a `DELETE` or an `UPDATE`, whose target factor is carried across into the reduced query
/// where [`lower`][crate::lower] meets whatever else it holds, an `INSERT` is *replaced* by its
/// source and every field not read here is dropped. So this list has to be exhaustive over the
/// struct rather than over what the corpus happens to contain: a field silently ignored is a
/// clause silently deleted. Only `into`, `has_table_keyword` and the tokens are pure spelling.
fn insert_shape(i: &Insert) -> Result<InsertParts<'_>> {
    // Upsert is `T := f_S(T)`: which rows it writes is decided by which rows already match, so the
    // effect is not bag addition and the two sources' bags are not the observable. The clause is
    // kept, for [`insert_pair`] to compare. MySQL's `ON DUPLICATE KEY UPDATE` is the same shape
    // under another name, and names no arbiter: it is not read.
    let on = match &i.on {
        None => None,
        // `DO UPDATE` needs a conflict target to say which row it updates; Postgres rejects one
        // without.
        Some(OnInsert::OnConflict(OnConflict { conflict_target: None, action: OnConflictAction::DoUpdate(_), .. })) => {
            return Err(schema("INSERT ... ON CONFLICT DO UPDATE without a conflict target"));
        }
        Some(OnInsert::OnConflict(on)) => Some(on),
        Some(_) => return Err(unsupported("INSERT ... ON DUPLICATE KEY UPDATE")),
    };
    // Every one of these changes what is stored, or how much of it, in a way the source bag does
    // not say: `OR IGNORE`/`IGNORE`/`REPLACE` turn a constraint violation into a skip or an
    // overwrite, `OVERWRITE` and `PARTITION` replace rather than add, `SET` is a different source
    // syntax, and the Snowflake multi-table forms have several targets.
    if i.or.is_some() || i.ignore || i.replace_into || i.priority.is_some() {
        return Err(unsupported("INSERT OR / IGNORE / REPLACE / <priority>"));
    }
    if i.overwrite || i.partitioned.is_some() || !i.after_columns.is_empty() {
        return Err(unsupported("INSERT OVERWRITE / PARTITION"));
    }
    if !i.assignments.is_empty() {
        return Err(unsupported("INSERT ... SET"));
    }
    // `OVERRIDING { SYSTEM | USER } VALUE` decides whether an identity column stores the value the
    // source supplies or the one its sequence generates, which the source bag does not say.
    if i.overriding.is_some() {
        return Err(unsupported("INSERT ... OVERRIDING { SYSTEM | USER } VALUE"));
    }
    if i.multi_table_insert_type.is_some()
        || !i.multi_table_into_clauses.is_empty()
        || !i.multi_table_when_clauses.is_empty()
    {
        return Err(unsupported("multi-table INSERT"));
    }
    // T-SQL's `OUTPUT` is `RETURNING` with more options; `AS new (…)` is MySQL's row alias for the
    // `ON DUPLICATE KEY` clause, and `SETTINGS`/`FORMAT` are ClickHouse's.
    if i.output.is_some() {
        return Err(unsupported("INSERT ... OUTPUT"));
    }
    if i.insert_alias.is_some() {
        return Err(unsupported("INSERT ... AS <row alias>"));
    }
    if i.settings.is_some() || i.format_clause.is_some() {
        return Err(unsupported("INSERT ... SETTINGS / FORMAT"));
    }
    // Databricks' `BY NAME` matches the source's columns to the target's by name, not by position.
    if i.by_name {
        return Err(unsupported("INSERT ... BY NAME"));
    }
    let TableObject::TableName(name) = &i.table else {
        return Err(unsupported("INSERT target is not a plain table"));
    };
    // `DEFAULT VALUES` stores one row of defaults. There is no source bag, so there is nothing for
    // the reduced query to be.
    let Some(source) = i.source.as_deref() else {
        return Err(unsupported("INSERT ... DEFAULT VALUES"));
    };
    // Without a list the source's columns go to the table's first columns, in the order the DDL
    // declares them and as many as the source has ([`insert_columns`]).
    let columns = match i.columns.is_empty() {
        true => None,
        false => {
            let mut cols: Vec<String> = Vec::new();
            for c in &i.columns {
                // Postgres does not allow a column of the insert list to be qualified, and a
                // multi-part name here would name a column of something other than the target.
                let [part] = c.0.as_slice() else {
                    return Err(unsupported("qualified INSERT column"));
                };
                let Some(id) = part.as_ident() else {
                    return Err(unsupported("INSERT column is not an identifier"));
                };
                let col = fold_ident(id);
                // Postgres rejects a repeated target column, and every reader of the list below
                // takes a column to be in it once.
                if cols.contains(&col) {
                    return Err(schema(format!("INSERT lists {col} twice")));
                }
                cols.push(col);
            }
            Some(cols)
        }
    };
    // An alias hides the table's own name, exactly as in [`target_qual`].
    let qual = match &i.table_alias {
        Some(a) => fold_ident(&a.alias),
        None => name.0.last().and_then(|p| p.as_ident()).map(fold_ident).unwrap_or_default(),
    };
    let conflict = on.map(|on| conflict_clause(on, &qual));
    Ok(InsertParts { name, qual, columns, source, conflict })
}

/// The name [`conflict_clause`] writes for the statement's target, in place of the alias or the
/// table name the statement calls it by. Postgres has no identifier of no characters, so no name
/// the statement writes is this one.
const CONFLICT_TARGET: &str = "";

/// An `ON CONFLICT` clause with each name in it spelled one way, so that two clauses compare
/// equal where they name the same things: a column, an index's column, a constraint and an
/// assigned column under [`fold_ident`]; the qualifier the statement names its target by (`qual`:
/// its alias, or else the table's name) as one fixed name; and a function's unquoted name in
/// lower case.
///
/// Nothing else is rewritten, so two clauses that differ in anything else compare unequal, which
/// costs a refusal: `t.id` is not `id`, and `1` is not `1.0`. A quoted function name is left as
/// written, since `"coalesce"(…)` calls a function of that name where `coalesce(…)` is the
/// built-in form. The target's qualifier is rewritten outside a subquery only: inside one, a
/// `FROM` item may take the same name, and the reference is then not to the target.
fn conflict_clause(on: &OnConflict, qual: &str) -> OnConflict {
    let mut on = on.clone();
    match &mut on.conflict_target {
        Some(ConflictTarget::Columns { columns, .. }) => columns.iter_mut().for_each(|c| *c = folded(c)),
        Some(ConflictTarget::OnConstraint(name)) => fold_name(name),
        None => {}
    }
    if let OnConflictAction::DoUpdate(update) = &mut on.action {
        for a in &mut update.assignments {
            match &mut a.target {
                AssignmentTarget::ColumnName(name) => fold_name(name),
                AssignmentTarget::Tuple(names) => names.iter_mut().for_each(fold_name),
            }
        }
    }
    // The walk never breaks.
    let _ = VisitMut::visit(&mut on, &mut Spelling { qual, depth: 0 });
    on
}

/// `id` as the quoted identifier of the name [`fold_ident`] reads it as. Always quoted: a quoted
/// name is never read as a keyword, which an unquoted `default` or `user` would be.
fn folded(id: &Ident) -> Ident {
    Ident::with_quote('"', fold_ident(id))
}

fn fold_name(name: &mut ObjectName) {
    for part in &mut name.0 {
        if let ObjectNamePart::Identifier(id) = part {
            *id = folded(id);
        }
    }
}

/// [`conflict_clause`]'s walk over the clause's expressions.
struct Spelling<'a> {
    qual: &'a str,
    /// How many subqueries deep the walk is.
    depth: usize,
}

impl VisitorMut for Spelling<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, _: &mut Query) -> ControlFlow<Self::Break> {
        self.depth += 1;
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _: &mut Query) -> ControlFlow<Self::Break> {
        self.depth -= 1;
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        match e {
            Expr::Identifier(id) => *id = folded(id),
            Expr::CompoundIdentifier(parts) => {
                parts.iter_mut().for_each(|p| *p = folded(p));
                if let (0, [q, _]) = (self.depth, parts.as_mut_slice()) {
                    if q.value == self.qual {
                        q.value = CONFLICT_TARGET.to_string();
                    }
                }
            }
            Expr::Function(f) => {
                for part in &mut f.name.0 {
                    if let ObjectNamePart::Identifier(id) = part {
                        if id.quote_style.is_none() {
                            id.value = id.value.to_ascii_lowercase();
                        }
                    }
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

/// How many columns an `INSERT`'s source has, where its text says: the cells of a `VALUES` row,
/// the items of a `SELECT` list, and for `SELECT * FROM u` the columns the DDL declares for `u`.
/// `None` where it does not: a wildcard over anything else, or under a `WITH`, which may bind `u`
/// to another relation (`with` says the statement has one of its own around the `INSERT`).
fn source_width(cat: &Catalog, q: &Query, with: bool) -> Result<Option<usize>> {
    body_width(cat, &q.body, with || q.with.is_some())
}

fn body_width(cat: &Catalog, body: &SetExpr, with: bool) -> Result<Option<usize>> {
    match body {
        SetExpr::Values(v) => {
            let n = v.rows.first().map_or(0, |r| r.content.len());
            // Postgres rejects it (`VALUES lists must all be the same length`).
            if v.rows.iter().any(|r| r.content.len() != n) {
                return Err(schema("VALUES rows of different lengths"));
            }
            Ok(Some(n))
        }
        SetExpr::Query(q) => source_width(cat, q, with),
        // The branches of a set operation have one width, so either says it.
        SetExpr::SetOperation { left, right, .. } => match body_width(cat, left, with)? {
            Some(n) => Ok(Some(n)),
            None => body_width(cat, right, with),
        },
        SetExpr::Select(s) => {
            let mut n = 0;
            for item in &s.projection {
                match item {
                    SelectItem::UnnamedExpr(_) | SelectItem::ExprWithAlias { .. } => n += 1,
                    SelectItem::Wildcard(o) if !with && *o == WildcardAdditionalOptions::default() => {
                        let [TableWithJoins { relation: TableFactor::Table { name, args: None, .. }, joins }] = s.from.as_slice()
                        else {
                            return Ok(None);
                        };
                        let (true, Some(i)) = (joins.is_empty(), find_target(cat, name)) else { return Ok(None) };
                        n += cat.tables[i].n_declared;
                    }
                    _ => return Ok(None),
                }
            }
            Ok(Some(n))
        }
        _ => Ok(None),
    }
}

/// The columns an `INSERT` writes, as places among the columns `declared` for its target `name`:
/// the ones its list names, or without a list the table's first columns, as many as its source has.
///
/// The list is folded as Postgres folds a name by [`insert_shape`], and the catalog by
/// `catalog::scan_ddl`. A listed column the catalog does not declare is refused rather than
/// ignored: it is written by the statement and invisible to the guard in [`insert_pair`], which
/// would then compute the omitted set wrongly. Without a list, which columns are written is the
/// source's width, so a source whose width its text does not give ([`source_width`]) is refused.
fn insert_columns(cat: &Catalog, p: &InsertParts, declared: &[(String, String)], with: bool, name: &str) -> Result<Vec<usize>> {
    let width = source_width(cat, p.source, with)?;
    match &p.columns {
        Some(cols) => {
            let places: Vec<usize> = cols
                .iter()
                .map(|c| {
                    declared
                        .iter()
                        .position(|(d, _)| d == c)
                        .ok_or_else(|| schema(format!("INSERT lists {c}, which {name} does not declare")))
                })
                .collect::<Result<_>>()?;
            // Postgres rejects both (`INSERT has more target columns than expressions`, and the
            // other way round).
            match width {
                Some(w) if w != places.len() => {
                    Err(schema(format!("INSERT lists {} columns and its source has {w}", places.len())))
                }
                _ => Ok(places),
            }
        }
        None => match width {
            Some(w) if w > declared.len() => {
                Err(schema(format!("INSERT has {w} expressions and {name} has {} columns", declared.len())))
            }
            Some(w) => Ok((0..w).collect()),
            None => Err(unsupported("INSERT without a column list, from a source whose width its text does not give")),
        },
    }
}

/// `source` with each `DEFAULT` cell of its `VALUES` rows written out as the value the DDL gives
/// the column the cell is stored in ([`Table::omitted`]); `list` is the column of each cell. A
/// cell whose column has no one such value (a sequence, an identity column, a domain's default) is
/// refused, as an `INSERT` that leaves the column out is where the other writes it.
///
/// [`no_default_keyword`] has refused the keyword anywhere else, so a source that is not a `VALUES`
/// list holds none.
fn written_defaults(mut source: Query, list: &[usize], t: &Table) -> Result<Query> {
    let SetExpr::Values(v) = &mut *source.body else { return Ok(source) };
    for row in &mut v.rows {
        for (cell, k) in row.content.iter_mut().zip(list) {
            if is_default_keyword(cell) {
                *cell = omitted_value(t, *k).ok_or_else(|| {
                    unsupported(format!(
                        "DEFAULT for {}, whose default is not one value the DDL states",
                        t.cols[*k].0
                    ))
                })?;
            }
        }
    }
    Ok(source)
}

/// The expression for what an `INSERT` that leaves column `k` of `t` out stores in it, where the
/// DDL fixes one: `NULL`, or the column's own default as the DDL wrote it.
fn omitted_value(t: &Table, k: usize) -> Option<Expr> {
    match t.omitted.get(k)? {
        Omitted::Null => Some(Expr::Value(sqlparser::ast::Value::Null.into())),
        Omitted::Value(e) => Some((**e).clone()),
        Omitted::Unknown => None,
    }
}

/// What a row an `INSERT` adds holds in one column: the source's own column at a place, or the
/// value the table gives a column the statement leaves out.
enum Written {
    Source(usize),
    Omitted(Box<Expr>),
}

/// The query for the rows an `INSERT` adds over the columns `cells` describes, in their order:
/// `source`, of `width` columns, with its columns put in that order and a column added for each
/// one the statement leaves out.
///
/// A `VALUES` list and a `SELECT` of nothing but a list of expressions, a `FROM` and a `WHERE` are
/// rewritten where they stand, cell by cell and item by item, which keeps each stored value where
/// [`Stores::stored_values`] and [`refuse_observed_stores`] read it. Any other source keeps its
/// own text, which may name its columns by place (`ORDER BY 2`) or have none to reorder (`*`, a
/// set operation), and is read through a projection over it.
fn effective(mut source: Query, cells: &[Written], width: usize) -> Query {
    if cells.len() == width && cells.iter().enumerate().all(|(j, c)| matches!(c, Written::Source(k) if *k == j)) {
        return source;
    }
    let bare = source.order_by.is_none() && source.limit_clause.is_none() && source.fetch.is_none();
    match &mut *source.body {
        SetExpr::Values(v) if bare => {
            for row in &mut v.rows {
                let old = std::mem::take(&mut row.content);
                row.content = cells
                    .iter()
                    .map(|c| match c {
                        Written::Source(j) => old[*j].clone(),
                        Written::Omitted(e) => (**e).clone(),
                    })
                    .collect();
            }
            return source;
        }
        SetExpr::Select(s)
            if bare
                && s.distinct.is_none()
                && s.having.is_none()
                && matches!(&s.group_by, GroupByExpr::Expressions(es, ms) if es.is_empty() && ms.is_empty())
                && s.projection.len() == width
                && s.projection.iter().all(|i| matches!(i, SelectItem::UnnamedExpr(_) | SelectItem::ExprWithAlias { .. })) =>
        {
            let old = std::mem::take(&mut s.projection);
            s.projection = cells
                .iter()
                .map(|c| match c {
                    Written::Source(j) => old[*j].clone(),
                    Written::Omitted(e) => SelectItem::UnnamedExpr((**e).clone()),
                })
                .collect();
            return source;
        }
        _ => {}
    }
    // Names of this module's own: the derived table is the projection's whole scope, and a
    // default reads no column.
    let alias = Ident::new("sqleq_source");
    let names: Vec<Ident> = (0..width).map(|j| Ident::new(format!("sqleq_c{j}"))).collect();
    let projection = cells
        .iter()
        .map(|c| {
            SelectItem::UnnamedExpr(match c {
                Written::Source(j) => Expr::CompoundIdentifier(vec![alias.clone(), names[*j].clone()]),
                Written::Omitted(e) => (**e).clone(),
            })
        })
        .collect();
    let relation = TableFactor::Derived {
        lateral: false,
        subquery: Box::new(source),
        alias: Some(TableAlias {
            explicit: true,
            name: alias,
            columns: names.into_iter().map(|name| TableAliasColumnDef { name, data_type: None }).collect(),
            at: None,
        }),
        sample: None,
    };
    select(projection, TableWithJoins { relation, joins: Vec::new() }, None)
}

/// Reduce a pair of `INSERT`s to the pair of queries computing the bags they add.
///
/// `INSERT INTO T (c1, …, cm) S` has effect `T := T ⊎ σ(S)`, where `σ` extends each row of the
/// source with a value for every column the list omits. Bag addition is cancellative, so the two
/// final tables agree iff `σ_A(S_A) = σ_B(S_B)`, and the reduced queries compute those two bags
/// over the columns either statement writes.
///
/// **A column both leave out** takes what `σ` gives it on both sides, and is left out of the
/// comparison. That is all there is to it where `σ` is a **function of the row** there, which
/// is what [`row_determined`][crate::catalog::Table::row_determined] records. `nextval()` is a
/// function of *position*: `INSERT INTO t (name) VALUES ('x'),('y')` and the same two rows
/// written in the other order have equal source bags and leave different tables, so comparing
/// the bags would prove a pair that is not equivalent.
///
/// **The rows in order.** Postgres takes the source's rows one at a time and does with each
/// what the statement says: fills in the columns the row leaves out, and under `ON CONFLICT`
/// stores it, drops it or updates the row it collides with. Two statements with one target, the
/// same columns left out and one clause ([`conflict_clause`]) do the same with each row, so they
/// leave one table where their sources yield the same rows in the same order. Two things make
/// the order show: a column both leave out that is drawn for each row (`drawn` below), and a
/// clause, under which a row meets the rows the statement stored before it. Each row is then
/// given its place as a first column ([`numbered`]), and the two bags are equal exactly where
/// the two lists of rows are. Only a source whose text states its order has places to give
/// ([`ordered_rows`]); any other is refused. Under a clause every stored value is held to its
/// spelling as well ([`Store::arbitrated`]), and the goal asks more than the pair does: two
/// lists that differ may still leave one table.
///
/// **A column one side writes and the other leaves out** is compared: the side that leaves it
/// out stores the value the DDL fixes for it ([`Table::omitted`]: NULL, or the column's own
/// default where that default written in a row stores the same value), and its query is given
/// that value as a column ([`effective`]).
/// Where the DDL fixes none, the pair is refused. A `VALUES` cell that is the keyword `DEFAULT`
/// is that same value ([`written_defaults`]).
///
/// **The columns written, and their order.** A statement's list says which column each of its
/// source's columns is stored in; without a list they are the table's first columns
/// ([`insert_columns`]). Two statements with one list, in one order, are compared by their sources
/// as they stand. Otherwise each side's columns are put in the DDL's order ([`effective`]), so
/// `(id, a) VALUES (1, 2)` and `(a, id) VALUES (2, 1)` add the same row.
///
/// `RETURNING` needs no second goal here, unlike on an `UPDATE`. The returned bag is `π_L(σ(S))`,
/// which the goal above already pins down when `L` is the same list on both sides — the same
/// argument that lets a `DELETE` drop the clause, and it is `σ`'s row-determinacy that carries it
/// over to an `INSERT`. So an identical list drops and a differing one is refused. The goal pins
/// the rows down by `=`, so a column that an expression of `L` reads is held to its spelling
/// (the module docs, "A stored value read again").
///
/// Each column of the reduced query is stored in the column it stands for ([`Stores`]). `with`
/// says, for each statement, whether it has a `WITH` of its own around the `INSERT`.
fn insert_pair(
    cat: &Catalog,
    a: &Insert,
    b: &Insert,
    with: [bool; 2],
    params: [&Named; 2],
) -> Result<(Query, Query, [Stores; 2])> {
    let (pa, pb) = (insert_shape(a)?, insert_shape(b)?);
    let (na, nb) = (pa.name, pb.name);
    let (name, other) = (crate::catalog::display_name(na), crate::catalog::display_name(nb));
    if !same_relation(na, nb) {
        return Err(unsupported(format!("the pair's two statements target {name} and {other}")));
    }
    // The target is replaced by its source below, so it never reaches the pair-wide check that keeps
    // one bare name from being read through two qualifiers; ask it here, over the targets and the
    // relations both sources read.
    let mut names = vec![na.clone(), nb.clone()];
    for src in [pa.source, pb.source] {
        let _ = visit_relations(src, |n| {
            names.push(n.clone());
            ControlFlow::<()>::Continue(())
        });
    }
    // SOUNDNESS GUARD (#202), before the declared short-circuit below: the target is replaced by its
    // source, so `lower`'s refusal of a system relation never sees it. `INSERT INTO pg_attribute`
    // writes `pg_catalog.pg_attribute`, whose columns, types and keys are not the DDL's.
    for n in [na, nb] {
        if crate::normalize::system_relation(n) {
            return Err(unsupported(format!(
                "the INSERT target {} names a system relation, which Postgres writes in place of any table the DDL declares",
                obj_name(n)
            )));
        }
    }
    // As in `resolve_tables`, a name the DDL declares exactly as written is that table and needs no
    // stripping, so only a target that would be stripped is held to the check.
    let declared = cat.declares(na) && cat.declares(nb);
    if !declared && !crate::normalize::safe_to_strip(&names) {
        return Err(unsupported(format!(
            "the INSERT target {name} and a relation its source reads name one table under two spellings"
        )));
    }
    for (items, q, n) in [(a.returning.as_deref(), &pa.qual, na), (b.returning.as_deref(), &pb.qual, nb)] {
        let target = TableFactor::Table {
            name: n.clone(),
            alias: None,
            args: None,
            with_hints: vec![],
            version: None,
            with_ordinality: false,
            partitions: vec![],
            json_path: None,
            sample: None,
            index_directives: vec![],
            inheritance: None,
        };
        let (_, cols) = scoped(cat, &target);
        resolve_returning(items, &[(q.clone(), cols)])?;
        stamped(items, "INSERT")?;
    }
    // Two lists that differ are not read as queries here: the rows an `INSERT` returns hold the
    // defaults of the columns it leaves out, which the reduction does not write.
    if compare_returning(a.returning.as_deref(), b.returning.as_deref(), &pa.qual, &pb.qual, "INSERT")?
        == Returning::Differs
    {
        return Err(differing("INSERT", ""));
    }
    // What follows the source is compared by its text, where it is compared at all: the clause is
    // one in both statements or the pair is refused below, and the list is one in both.
    let after_source = |i: &Insert| {
        let mut part = named(&i.on);
        for (n, count) in named(&i.returning) {
            *part.entry(n).or_default() += count;
        }
        part
    };
    shared_text("ON CONFLICT clause or RETURNING list", params, [after_source(a), after_source(b)])?;

    let idx = find_target(cat, na)
        .ok_or_else(|| schema(format!("no declared schema for INSERT target {name}")))?;
    // A bare target can resolve to a table the DDL puts under a system schema (`t` to a declared
    // `pg_catalog.t`), as a query's `FROM t` does in `resolve_tables` before `lower` refuses it.
    if crate::normalize::system_key(&cat.tables[idx].name) {
        return Err(unsupported(format!(
            "the INSERT target {name} resolves to {}, a system relation, not a table the DDL declares",
            cat.tables[idx].name
        )));
    }
    no_trigger(cat, na)?;
    let t = &cat.tables[idx];
    // The declared prefix, for the reason [`update_pair`] gives: a system column is not written by
    // an `INSERT` and would look to the guard like an omitted one.
    let declared = &t.cols[..t.n_declared];
    let la = insert_columns(cat, &pa, declared, with[0], &name)?;
    let lb = insert_columns(cat, &pb, declared, with[1], &name)?;
    // A column whose every cell is `DEFAULT` is a column the statement leaves out.
    let (sa, la, da) = default_columns(pa.source, la)?;
    let (sb, lb, db) = default_columns(pb.source, lb)?;
    // A column neither side writes is not compared. Where what it stores is not a function of the
    // row, it is a function of the row's place among the statement's rows: the statement draws a
    // value for each row in turn.
    let drawn: Vec<usize> =
        (0..declared.len()).filter(|k| !la.contains(k) && !lb.contains(k) && !t.row_determined[*k]).collect();
    // Two draws for one row come in an order, and the order is not one thing for a cell and for a
    // column left out: Postgres evaluates the cells of a row of several in the order of the
    // list, and a default it fills in after them, in the order of the table's columns. Two draws
    // from one sequence would then number a row's two columns in two ways.
    if drawn.len() > 1 && da.iter().chain(&db).any(|k| drawn.contains(k)) {
        return Err(unsupported(format!(
            "INSERT draws a value for {} and for {} in each row, one of them by a DEFAULT cell",
            declared[drawn[0]].0, declared[drawn[1]].0
        )));
    }
    // What makes the order of the rows part of the effect: a draw for each, or a conflict clause,
    // under which a row meets the rows the statement added before it.
    let conflict = match (&pa.conflict, &pb.conflict) {
        (None, None) => false,
        (Some(x), Some(y)) if x == y => true,
        (Some(_), Some(_)) => {
            return Err(unsupported("INSERT ... ON CONFLICT that differs between the two statements"));
        }
        _ => return Err(unsupported("INSERT ... ON CONFLICT on one side only")),
    };
    let tagged = match (conflict, drawn.first()) {
        (false, None) => false,
        (_, draw) => match (ordered_rows(&sa), ordered_rows(&sb)) {
            // One row at most on each side comes in one order only.
            (Some(n), Some(m)) => n.max(m) > 1,
            _ => {
                return Err(unsupported(match draw {
                    Some(k) if !conflict => format!(
                        "INSERT omits {}, whose default is not a function of the row, from a source whose rows come in no stated order",
                        declared[*k].0
                    ),
                    _ => "INSERT ... ON CONFLICT from a source whose rows come in no stated order".to_string(),
                }));
            }
        },
    };
    let (sa, sb) = (written_defaults(sa, &la, t)?, written_defaults(sb, &lb, t)?);
    // One list in one order: the two sources are compared as they stand, column for column.
    // Otherwise over the columns either side writes, in the DDL's order.
    let (qa, qb, written) = if la == lb {
        (sa, sb, la)
    } else {
        let written: Vec<usize> = (0..declared.len()).filter(|k| la.contains(k) || lb.contains(k)).collect();
        let cells = |list: &[usize]| -> Result<Vec<Written>> {
            written
                .iter()
                .map(|k| match list.iter().position(|c| c == k) {
                    Some(j) => Ok(Written::Source(j)),
                    None => omitted_value(t, *k).map(|e| Written::Omitted(Box::new(e))).ok_or_else(|| {
                        unsupported(format!(
                            "INSERT omits {}, which the other statement writes, and the DDL does not state one value it stores there",
                            declared[*k].0
                        ))
                    }),
                })
                .collect()
        };
        (effective(sa, &cells(&la)?, la.len()), effective(sb, &cells(&lb)?, lb.len()), written)
    };
    // Under a conflict clause the row is read before it is stored, by more than `=`.
    let store = |k: &usize| match conflict {
        true => Store::of(t, *k).arbitrated(),
        false => Store::of(t, *k),
    };
    let mut columns: Vec<Option<Store>> = written.iter().map(|k| Some(store(k))).collect();
    let (qa, qb) = match tagged {
        false => (qa, qb),
        // The row's place is no column of the table: nothing stores it.
        true => {
            columns.insert(0, None);
            (numbered(qa)?, numbered(qb)?)
        }
    };
    let stored = Stores { columns, insert: true, conflict };
    Ok((qa, qb, [stored.clone(), stored]))
}

/// What a `RETURNING` list reads of the row its statement stores by more than handing a column
/// back as it is. See the module docs, "A stored value read again".
///
/// A list both sides share is never lowered ([`compare_returning`]), so this is read off its syntax
/// and errs towards reading: `*`, `q.*` and a column, under its own name or another, hand values
/// back, and every name inside any other item is a column the item computes from. A name that is
/// no column of the target -- the target's own, which is its whole row; anything the catalog does
/// not declare for it -- a wildcard inside an expression and a subquery, whose scope this does
/// not follow, read every column.
#[derive(Clone, Debug, Default, PartialEq)]
struct Reread {
    all: bool,
    columns: Vec<String>,
}

impl Reread {
    fn of_update(cat: &Catalog, u: &Update) -> Reread {
        let target = target_name(&u.table).ok().and_then(|n| find_target(cat, n));
        Reread::of(u.returning.as_deref(), target_qual(&u.table).ok().as_deref(), target.map(|i| &cat.tables[i]))
    }

    fn of_insert(cat: &Catalog, i: &Insert) -> Reread {
        let shape = insert_shape(i).ok();
        let target = shape.as_ref().and_then(|p| find_target(cat, p.name));
        Reread::of(i.returning.as_deref(), shape.as_ref().map(|p| p.qual.as_str()), target.map(|i| &cat.tables[i]))
    }

    /// `qual` is the name the target answers to and `t` the target, each `None` where the
    /// statement is of a shape the reduction refuses; every name is then one that is not known.
    fn of(items: Option<&[SelectItem]>, qual: Option<&str>, t: Option<&Table>) -> Reread {
        let mut reads = Reread::default();
        let plain = |o: &WildcardAdditionalOptions| *o == WildcardAdditionalOptions::default();
        for item in items.into_iter().flatten() {
            let e = match item {
                SelectItem::Wildcard(o) if plain(o) => continue,
                SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(_), o) if plain(o) => continue,
                SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => e,
                _ => {
                    reads.all = true;
                    continue;
                }
            };
            if matches!(e, Expr::Identifier(_) | Expr::CompoundIdentifier(_)) {
                continue;
            }
            let _ = visit_expressions(e, |x| {
                match x {
                    Expr::Identifier(c) => reads.name(&fold_ident(c), qual, t),
                    Expr::CompoundIdentifier(p) => match p.as_slice() {
                        [_, c] => reads.name(&fold_ident(c), None, t),
                        _ => reads.all = true,
                    },
                    Expr::QualifiedWildcard(..)
                    | Expr::Wildcard(_)
                    | Expr::Subquery(_)
                    | Expr::Exists { .. }
                    | Expr::In { target: InTarget::Subquery(_) | InTarget::Table { .. }, .. } => reads.all = true,
                    Expr::Function(f) => match &f.args {
                        FunctionArguments::List(l) => {
                            reads.all |= l.args.iter().any(|a| {
                                !matches!(
                                    a,
                                    FunctionArg::Unnamed(FunctionArgExpr::Expr(_))
                                        | FunctionArg::Named { arg: FunctionArgExpr::Expr(_), .. }
                                        | FunctionArg::ExprNamed { arg: FunctionArgExpr::Expr(_), .. }
                                )
                            })
                        }
                        FunctionArguments::Subquery(_) => reads.all = true,
                        FunctionArguments::None => {}
                    },
                    _ => {}
                }
                ControlFlow::<()>::Continue(())
            });
        }
        reads
    }

    /// A name an item reads: a column of the target's, or something that is taken to read them
    /// all. A system column holds nothing a statement stores.
    fn name(&mut self, c: &str, qual: Option<&str>, t: Option<&Table>) {
        let declared = t.is_some_and(|t| t.cols[..t.n_declared].iter().any(|(d, _)| d == c));
        if declared && qual != Some(c) {
            self.columns.push(c.to_string());
        } else if declared || !SYSTEM_COLUMNS.contains(&c) {
            self.all = true;
        }
    }
}

/// How many rows `source` yields at most, where its text states the order they come in: the rows
/// of a `VALUES` list as it stands, in the order written, and the one row at most of a `SELECT`
/// of a list of expressions with no `FROM`. `None` for any other source: a query's rows come in
/// the order the database reads them in, and under an `ORDER BY` in an order that still leaves
/// ties open.
///
/// These are the two shapes [`effective`] rewrites where they stand and [`numbered`] numbers.
/// A set-returning function in a `SELECT`'s list yields a row for each of its own, so a source
/// that calls one states no number of rows; the lowering refuses the call as well, where it
/// reads it.
fn ordered_rows(source: &Query) -> Option<usize> {
    if source.with.is_some() || source.order_by.is_some() || source.limit_clause.is_some() || source.fetch.is_some() {
        return None;
    }
    if crate::lower::set_returning_call(source).is_some() {
        return None;
    }
    match &*source.body {
        SetExpr::Values(v) => Some(v.rows.len()),
        SetExpr::Select(s)
            if s.from.is_empty()
                && s.distinct.is_none()
                && s.having.is_none()
                && matches!(&s.group_by, GroupByExpr::Expressions(es, ms) if es.is_empty() && ms.is_empty())
                && s.projection.iter().all(|i| matches!(i, SelectItem::UnnamedExpr(_) | SelectItem::ExprWithAlias { .. })) =>
        {
            Some(1)
        }
        _ => None,
    }
}

/// `source`, of the two shapes [`ordered_rows`] reads, with each row's place among its rows as a
/// first column: `0`, `1`, … down a `VALUES` list, and `0` for a `SELECT` of one row at most.
/// Two such queries return one bag exactly where the two sources yield the same rows in the same
/// order.
///
/// [`ordered_rows`] lets no other source through, and [`effective`] rewrites those two where
/// they stand. A source of another shape has no places to give, and giving every row of it one
/// place would compare it as a bag: it is refused.
fn numbered(mut source: Query) -> Result<Query> {
    match &mut *source.body {
        SetExpr::Values(v) => {
            for (i, row) in v.rows.iter_mut().enumerate() {
                row.content.insert(0, place(i));
            }
        }
        SetExpr::Select(s) if s.from.is_empty() => s.projection.insert(0, SelectItem::UnnamedExpr(place(0))),
        _ => return Err(unsupported("INSERT from a source whose rows come in no stated order")),
    }
    Ok(source)
}

/// The integer literal `i`, parsed from its digits as the skeletons of [`select`] are.
fn place(i: usize) -> Expr {
    let mut parsed = crate::parse::sql(&crate::DIALECT, &format!("SELECT {i}")).expect("a number is an expression");
    let Some(Statement::Query(mut q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
    let SetExpr::Select(s) = &mut *q.body else { unreachable!("the skeleton is a SELECT") };
    match s.projection.pop() {
        Some(SelectItem::UnnamedExpr(e)) => e,
        _ => unreachable!("the skeleton selects one expression"),
    }
}

/// `source` without the columns whose every cell is the keyword `DEFAULT`, the `list` of the
/// columns it writes without them, and the columns taken out.
///
/// `INSERT INTO t (a, b) VALUES (1, DEFAULT), (2, DEFAULT)` stores in `b` what
/// `INSERT INTO t (a) VALUES (1), (2)` does: Postgres writes the column's default expression in
/// each such cell, as it does for a column the list leaves out. So the column is one the
/// statement leaves out, whatever its default is, a sequence included, and is read as one from
/// here on. A column with the keyword in some rows and a value in others stays, and
/// [`written_defaults`] reads each of its cells.
///
/// Only a `VALUES` list an `INSERT` is given as it stands holds the keyword
/// ([`no_default_keyword`]). A list whose every column is taken out stores a row of defaults,
/// which is `DEFAULT VALUES`, and is refused as that is.
fn default_columns(source: &Query, list: Vec<usize>) -> Result<(Query, Vec<usize>, Vec<usize>)> {
    let mut source = source.clone();
    let SetExpr::Values(v) = &mut *source.body else { return Ok((source, list, Vec::new())) };
    let taken: Vec<usize> = (0..list.len())
        .filter(|j| !v.rows.is_empty() && v.rows.iter().all(|r| r.content.get(*j).is_some_and(is_default_keyword)))
        .collect();
    if taken.is_empty() {
        return Ok((source, list, Vec::new()));
    }
    if taken.len() == list.len() {
        return Err(unsupported("INSERT ... VALUES of nothing but DEFAULT"));
    }
    for row in &mut v.rows {
        let mut j = 0;
        row.content.retain(|_| {
            j += 1;
            !taken.contains(&(j - 1))
        });
    }
    let (out, kept): (Vec<_>, Vec<_>) = list.into_iter().enumerate().partition(|(j, _)| taken.contains(j));
    let columns = |part: Vec<(usize, usize)>| part.into_iter().map(|(_, k)| k).collect();
    Ok((source, columns(kept), columns(out)))
}

/// Where a reduced `UPDATE` or `INSERT` stores the outputs of the query it became, which is what
/// [`refuse_observed_stores`] reads once that query is lowered. See the module docs.
#[derive(Clone, Debug, Default)]
pub struct Stores {
    /// Parallel to the query's outputs: the column each one is stored in, or `None` for an output
    /// no assignment stores -- an `UPDATE`'s goal tag, and every column its `SET` does not name.
    columns: Vec<Option<Store>>,
    /// Whether the query is an `INSERT`'s own source, as the statement wrote it, and not the
    /// blocks an `UPDATE` was reduced to.
    insert: bool,
    /// Whether the statement has an `ON CONFLICT` clause, which does more with a row than store it.
    conflict: bool,
}

impl Stores {
    /// Whether the query is a reduced `INSERT` or `UPDATE`: some output of it is stored.
    pub(crate) fn stores_any(&self) -> bool {
        self.columns.iter().any(Option::is_some)
    }

    /// What the statement does with the query's rows that the plan does not carry, in words that
    /// follow "the plan lacks". Two lists of rows that differ may still leave one table where a row
    /// is dropped or updates another ([`insert_pair`]).
    pub(crate) fn left_out(&self) -> Option<&'static str> {
        self.conflict.then_some("what ON CONFLICT does with the rows, so two lists that differ may leave one table")
    }

    /// Note each stored column the statement's `RETURNING` reads again ([`Reread`]), where
    /// nothing was known to already ([`Store::read_by`]).
    fn returned(&mut self, reads: &Reread) {
        for store in self.columns.iter_mut().flatten() {
            if store.read_by.is_none() && (reads.all || reads.columns.contains(&store.name)) {
                store.read_by = Some("a RETURNING expression".to_string());
            }
        }
    }

    /// Each expression of the reduced query `q` whose value the statement stores in a column, with
    /// the type the DDL declares for that column. Postgres gives a bare parameter stored in a
    /// column the column's type, which is what the cast rewrite reads this for
    /// ([`crate::casts`]). The shapes are the ones [`stored_at`] reads off the lowered query: the
    /// branches of a `UNION ALL`, the rows of a `VALUES`, the items of a projection, and under a
    /// guard the `THEN` of the `CASE` an `UPDATE`'s `WHERE` became. A column no DDL spelled a
    /// type for gives nothing.
    ///
    /// Two shapes give nothing because the column is not what types the value there:
    /// * a select item after a wildcard. `u.*` is as many outputs as `u` has columns, so the
    ///   items after it are stored in columns this does not count to;
    /// * a branch of a set operation an `INSERT` selects from. Postgres resolves the branches
    ///   against each other first, so a bare parameter in one takes the type of the other's
    ///   item, and the column converts the result. The blocks an `UPDATE` reduces to are this
    ///   crate's own `UNION ALL`, of one projection, and are read.
    pub(crate) fn stored_values<'q>(&self, q: &'q Query) -> Vec<(&'q Expr, &str)> {
        let mut out = Vec::new();
        self.stored_in(&q.body, &mut out);
        out
    }

    fn stored_in<'q, 's>(&'s self, body: &'q SetExpr, out: &mut Vec<(&'q Expr, &'s str)>) {
        let mut push = |k: usize, e: &'q Expr| {
            if let Some(Some(store)) = self.columns.get(k) {
                if !store.declared.is_empty() {
                    out.push((e, store.declared.as_str()));
                }
            }
        };
        match body {
            SetExpr::Query(q) => self.stored_in(&q.body, out),
            SetExpr::SetOperation { left, right, .. } if !self.insert => {
                self.stored_in(left, out);
                self.stored_in(right, out);
            }
            SetExpr::Values(v) => {
                for row in &v.rows {
                    row.iter().enumerate().for_each(|(k, e)| push(k, e));
                }
            }
            SetExpr::Select(s) => {
                for (k, item) in s.projection.iter().enumerate() {
                    let (SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. }) = item else {
                        break;
                    };
                    let guarded = matches!(self.columns.get(k), Some(Some(store)) if store.guarded);
                    match e {
                        Expr::Case { operand: None, conditions, .. } if guarded && conditions.len() == 1 => {
                            push(k, &conditions[0].result)
                        }
                        _ if guarded => {}
                        _ => push(k, e),
                    }
                }
            }
            _ => {}
        }
    }
}

/// A column a reduction stores a value in.
#[derive(Clone, Debug)]
struct Store {
    name: String,
    /// The column's type as the catalog maps it, and as the DDL spells it.
    ty: String,
    declared: String,
    /// What reads the stored value again by more than `=`, in words for a refusal: a generated
    /// column ([`Table::generated_reading`]), a partition key ([`Table::routed_reading`]), the
    /// statement's `RETURNING` list ([`Stores::returned`]), a foreign key's action on update
    /// ([`Store::updated`]), or an `INSERT`'s `ON CONFLICT` clause ([`Store::arbitrated`]).
    /// `None` where nothing does. See the module docs, "A stored value read again".
    read_by: Option<String>,
    /// Whether the column holds one spelling of each value, so that whatever reads a stored value
    /// again reads a function of what `=` compares: a `numeric(p, s)`, whose scale Postgres rounds
    /// every value to as it stores it ([`crate::types::Limit::Numeric`], read off a type known
    /// exactly). A bare `numeric` keeps the scale it is given, and no other type whose `=` is not
    /// identity is known to store one spelling.
    one_spelling: bool,
    /// Whether the stored value is the `THEN` of the `CASE` an `UPDATE`'s `WHERE` became
    /// ([`project`]): the `ELSE` is the column's old value, which is not stored anew.
    guarded: bool,
}

impl Store {
    fn of(t: &Table, k: usize) -> Store {
        Store {
            name: t.cols[k].0.clone(),
            ty: t.cols[k].1.clone(),
            declared: t.declared_types.get(k).cloned().unwrap_or_default(),
            read_by: t.generated_reading(k).or_else(|| t.routed_reading()),
            one_spelling: matches!(t.limits.get(k), Some(Some(crate::types::Limit::Numeric { .. }))),
            guarded: false,
        }
    }

    /// The store an `UPDATE` makes under a `WHERE`, where `guarded` says it has one
    /// ([`Store::guarded`]).
    fn guarded(mut self, guarded: bool) -> Store {
        self.guarded = guarded;
        self
    }

    /// The store an `UPDATE` makes: one a foreign key may follow into another table
    /// ([`Table::followed_on_update`]), which an `INSERT`'s is not.
    fn updated(mut self, t: &Table, k: usize) -> Store {
        if self.read_by.is_none() && t.followed_on_update(k) {
            self.read_by = Some("a foreign key's action ON UPDATE in another table,".to_string());
        }
        self
    }

    /// The store an `INSERT` makes under an `ON CONFLICT` clause, which reads the row the
    /// statement offers before anything is stored: an index it arbitrates by may be over an
    /// expression or cover the rows a predicate picks, and `DO UPDATE` reads the row as
    /// `excluded` and writes over a row a foreign key may follow. Nothing here reads which of
    /// those the pair has, so every column is taken to be read.
    fn arbitrated(mut self) -> Store {
        if self.read_by.is_none() {
            self.read_by = Some("the ON CONFLICT clause, and whatever index it arbitrates by,".to_string());
        }
        self
    }

    /// Whether the column's declared type coerces an interval stored in it by a modifier, which does
    /// not give equal results on intervals `=` calls equal (see the module docs): `interval day`,
    /// `interval hour to minute`, `interval(0)`, or an array of one. A type no DDL spelled is taken
    /// to.
    fn coerces(&self) -> bool {
        if !matches!(coarse_class(&self.ty), Some("interval" | "interval[]")) {
            return false;
        }
        let up = self.declared.to_uppercase();
        let element = up.split('[').next().unwrap_or(&up).trim();
        let element = element.strip_suffix(" ARRAY").unwrap_or(element).trim();
        self.declared.is_empty()
            || element.strip_prefix("INTERVAL").is_some_and(|rest| rest.starts_with([' ', '(']))
    }

    /// The cast that stores a value in this column, for a refusal's message.
    fn cast(&self) -> String {
        let ty = if self.declared.is_empty() { &self.ty } else { &self.declared };
        format!("the assignment cast to {ty} that stores it in {}", self.name)
    }

    /// What reads a value stored in this column by more than `=`, for a refusal's message: the
    /// cast that stores it, where that is not known to go by value, and otherwise whatever reads
    /// it once it is stored. `None` where the value is stored and compared and nothing else.
    fn reader(&self) -> Option<String> {
        if !crate::equality::stores_by_value(&self.ty, self.coerces()) {
            return Some(self.cast());
        }
        let by = self.read_by.as_ref().filter(|_| !self.one_spelling)?;
        Some(format!("{by} once it is stored in {}", self.name))
    }
}

/// Refuse a pair whose reduced `UPDATE` or `INSERT` stores a value of a type whose `=` is not
/// identity through an assignment cast not known to give equal results on values `=` calls equal,
/// or into a column that something reads again by more than `=` ([`Store::reader`]), or read the
/// value through `q_exact_<type>` where its spelling fixes it. See the module docs.
///
/// `stores` is what [`reduce`] returned, and `types` the output types of each lowered query. Runs
/// on the lowered input, before [`equality::refuse_observed`][crate::equality::refuse_observed],
/// which then finds each stored value already read by its spelling.
///
/// The value stored in an output is found where one expression computes it for every row: a
/// projection's item -- under an `UPDATE`'s `WHERE`, the `THEN` of its `CASE` -- a `VALUES` row's
/// cell, and the same in each branch of a `UNION ALL`, which adds its branches' rows. Below a
/// `DISTINCT`, a slice, or a bare `SELECT *`, an output is a value read from a row, so the pair is
/// refused, as it would be for a projection's item that reads one.
pub fn refuse_observed_stores(input: &mut Value, stores: &[Stores; 2], types: &[Vec<String>; 2]) -> Result<()> {
    let Some(queries) = input.get_mut("queries").and_then(Value::as_array_mut) else { return Ok(()) };
    for ((q, stored), types) in queries.iter_mut().zip(stores).zip(types) {
        for (k, store) in stored.columns.iter().enumerate() {
            let Some(store) = store else { continue };
            // An output whose type's `=` is identity holds no value whose `=` is not: a set
            // operation's and a `VALUES` list's column takes its type from the first branch or row,
            // and one that would hide such a value under another type is refused in `lower`.
            let Some(class) = types.get(k).and_then(|t| coarse_class(t)) else { continue };
            let Some(reader) = store.reader() else { continue };
            stored_at(q, k, store.guarded, &reader, class)?;
        }
    }
    Ok(())
}

/// Apply [`refuse_observed_stores`]'s rule to every value the relation `rel` computes for its
/// output `k`. `class` is the output's, for a refusal where no one expression computes it.
fn stored_at(rel: &mut Value, k: usize, guarded: bool, cast: &str, class: &str) -> Result<()> {
    let read = |v: &mut Value| crate::equality::read_stored(v, cast);
    if let Some(Value::Array(branches)) = rel.get_mut("union") {
        return branches.iter_mut().try_for_each(|b| stored_at(b, k, guarded, cast, class));
    }
    if let Some(Value::Array(rows)) = rel.pointer_mut("/values/content") {
        return rows.iter_mut().filter_map(|row| row.get_mut(k)).try_for_each(read);
    }
    let Some(item) = rel.pointer_mut(&format!("/project/target/{k}")) else {
        return Err(crate::equality::observed(cast, class));
    };
    // The padding of [`both_goals`]: a `NULL` in the block that states the other goal, which
    // stores nothing.
    let null = item.get("operator").and_then(Value::as_str) == Some("NULL")
        && item.get("operand").and_then(Value::as_array).is_some_and(Vec::is_empty);
    if null {
        return Ok(());
    }
    if !guarded {
        return read(item);
    }
    // `CASE WHEN p THEN v ELSE c END`, as `lower` builds it: `[p, v, c]`. Any other shape is not
    // the projection this module wrote, and nothing here says which part of it is stored.
    let case = item.get("operator").and_then(Value::as_str) == Some("CASE")
        && item.get("operand").and_then(Value::as_array).is_some_and(|ops| ops.len() == 3);
    match item.pointer_mut("/operand/1") {
        Some(value) if case => read(value),
        _ => Err(crate::equality::observed(cast, class)),
    }
}

/// Whether the cast rewrite can type `e` from its shape alone: a column, a literal or parameter, or a
/// cast (which states its own result type), under any parentheses. See [`project`].
fn type_is_evident(e: &Expr) -> bool {
    match e {
        Expr::Nested(inner) => type_is_evident(inner),
        Expr::Identifier(_) | Expr::CompoundIdentifier(_) | Expr::Value(_) | Expr::Cast { .. } => true,
        _ => false,
    }
}

/// A `Query` for `SELECT <projection> FROM <from> [WHERE <selection>]`.
///
/// The skeleton is parsed from a constant rather than written as a struct literal. `Query` and
/// `Select` have some forty fields between them, and all but the three set here are dialect
/// extensions this reduction has no opinion about — `PREWHERE`, `QUALIFY`, `CONNECT BY`, `CLUSTER BY`,
/// optimizer hints, `SELECT AS STRUCT`. Naming every one would mean editing this file on a sqlparser
/// bump to restate a value that is already "whatever the parser produces for a query not using it".
///
/// Note what this is *not*: rendering the reduced query as text and re-parsing it. Two of the
/// subtrees spliced in here — the predicate and the assigned expressions — are the reason the
/// reduction can be unsound at all, and a round trip through `Display` would put them back through a
/// parser whose precedence handling [has had to be guarded][crate::normalize] in the first place.
fn select(projection: Vec<SelectItem>, from: TableWithJoins, selection: Option<Expr>) -> Query {
    let mut parsed =
        crate::parse::sql(&crate::DIALECT, "SELECT 1 FROM t").expect("the skeleton is a constant");
    let Some(Statement::Query(mut q)) = parsed.pop() else {
        unreachable!("the skeleton is one query")
    };
    let SetExpr::Select(select) = &mut *q.body else { unreachable!("the skeleton is a SELECT") };
    select.projection = projection;
    select.from = vec![from];
    select.selection = selection;
    *q
}

/// `EXISTS (SELECT 1 FROM <from> [WHERE <selection>])`, from the same kind of constant skeleton as
/// [`select`] and for the same reasons.
fn exists(from: Vec<TableWithJoins>, selection: Option<Expr>) -> Expr {
    let mut parsed =
        crate::parse::sql(&crate::DIALECT, "SELECT 1 FROM t").expect("the skeleton is a constant");
    let Some(Statement::Query(mut q)) = parsed.pop() else {
        unreachable!("the skeleton is one query")
    };
    let SetExpr::Select(select) = &mut *q.body else { unreachable!("the skeleton is a SELECT") };
    select.from = from;
    select.selection = selection;
    Expr::Exists { subquery: q, negated: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Table;

    /// A catalog with one table, every column an `INTEGER`, nullable, and row-determined.
    fn catalog(name: &str, cols: &[&str]) -> Catalog {
        volatile(name, cols, &[])
    }

    /// The same, with the named columns marked *not* row-determined — a `BIGSERIAL` or a
    /// `DEFAULT nextval(…)`, as far as [`insert_pair`]'s guard is concerned.
    fn volatile(name: &str, cols: &[&str], vol: &[&str]) -> Catalog {
        Catalog {
            tables: vec![Table {
                name: name.to_string(),
                path: name.split('.').map(str::to_string).collect(),
                cols: cols.iter().map(|c| (c.to_string(), "INTEGER".to_string())).collect(),
                declared_types: vec!["INTEGER".to_string(); cols.len()],
                limits: vec![None; cols.len()],
                nullable: vec![true; cols.len()],
                opaque_identity: vec![false; cols.len()],
                row_determined: cols.iter().map(|c| !vol.contains(c)).collect(),
                omitted: cols.iter().map(|c| if vol.contains(c) { Omitted::Unknown } else { Omitted::Null }).collect(),
                keys: Vec::new(),
                primary_key: Vec::new(),
                has_trigger: false,
                n_declared: cols.len(),
                collations: vec![crate::collation::Collation::Default; cols.len()],
                checks: Vec::new(),
                references: Vec::new(),
                stated: Default::default(),
                ctid: Default::default(),
            }],
            unread: Vec::new(),
            row_types: Default::default(),
            unsupported: None,
            also: Vec::new(),
            unread_functions: Vec::new(),
        }
    }

    /// `t(a, b)` and `v(<cols>)`.
    fn with_v(cols: &[&str]) -> Catalog {
        let mut cat = catalog("t", &["a", "b"]);
        cat.tables.push(volatile("v", cols, &[]).tables.remove(0));
        cat
    }

    /// Reduce a `;`-separated input and render whatever queries come out.
    fn reduced(cat: &Catalog, sql: &str) -> std::result::Result<Vec<String>, String> {
        reduced_as(cat, sql, Select::Joined).map(|(queries, _)| queries)
    }

    /// [`reduced`], to the queries `which` asks for, with the names of the pair's goals.
    fn reduced_as(
        cat: &Catalog,
        sql: &str,
        which: Select,
    ) -> std::result::Result<(Vec<String>, Vec<String>), String> {
        let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
        let said = reduce(cat, &mut st, which).map_err(|e| e.to_string())?;
        let queries = st
            .iter()
            .filter_map(|s| match s {
                Statement::Query(q) => Some(q.to_string()),
                _ => None,
            })
            .collect();
        Ok((queries, said.goals))
    }

    fn err(cat: &Catalog, sql: &str) -> String {
        reduced(cat, sql).expect_err("should refuse")
    }

    #[test]
    fn a_with_binding_named_like_the_target_is_refused() {
        // `WITH t AS (..) DELETE FROM t` empties the table `t`: the target names the table, and only
        // the statement's other mentions of `t` mean the binding. Reduced, the target would be
        // inlined as the binding and lower like `DELETE FROM t WHERE a = 1`.
        let cat = catalog("t", &["a", "b"]);
        let shadow = "WITH binding named like the DML target";
        let e = err(&cat, "WITH t AS (SELECT * FROM t WHERE a = 1) DELETE FROM t; DELETE FROM t WHERE a = 1;");
        assert!(e.contains(shadow), "{e}");
        let e = err(&cat, "WITH t AS (SELECT a, 0 AS b FROM t) UPDATE t SET b = b; UPDATE t SET b = 0;");
        assert!(e.contains(shadow), "{e}");
        // A qualifier on the target does not keep them apart: it is stripped later.
        let e = err(&cat, "WITH t AS (SELECT * FROM t WHERE a = 1) DELETE FROM s.t; DELETE FROM s.t;");
        assert!(e.contains(shadow), "{e}");
        // A binding under another name is carried across as before.
        assert!(reduced(&cat, "WITH x AS (SELECT a FROM t) DELETE FROM t WHERE a IN (SELECT a FROM x); DELETE FROM t;").is_ok());
    }

    /// The two queries a pair under bindings that write is reduced to, as `which` asks.
    fn written(cat: &Catalog, sql: &str, which: Select) -> [String; 2] {
        let (queries, goals) = reduced_as(cat, sql, which).expect("reduces");
        assert_eq!(goals, [GOAL_ROWS, GOAL_RESULT]);
        queries.try_into().expect("two queries")
    }

    #[test]
    fn a_delete_in_a_binding_is_the_rows_it_deletes_and_the_query_over_the_rows_it_returns() {
        let cat = with_v(&["k", "x"]);
        let pair = "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) SELECT a FROM x; \
                    WITH x AS (DELETE FROM t WHERE 1 = b RETURNING *) SELECT a FROM x";
        // The rows each binding deletes, at the table's width, whatever its list is.
        assert_eq!(
            written(&cat, pair, Select::Goal(0)),
            ["SELECT t.a, t.b FROM t WHERE b = 1", "SELECT t.a, t.b FROM t WHERE 1 = b"]
        );
        // The statement's own query, the binding being its list over the rows it deletes, as they
        // were.
        assert_eq!(
            written(&cat, pair, Select::Goal(1)),
            [
                "WITH x AS (SELECT a FROM t WHERE b = 1) SELECT a FROM x",
                "WITH x AS (SELECT t.a, t.b FROM t WHERE 1 = b) SELECT a FROM x",
            ]
        );
        // Both in one query: each block beside `NULL`s for the other's columns.
        assert_eq!(
            written(&cat, pair, Select::Joined),
            [
                "WITH x AS (SELECT a FROM t WHERE b = 1) SELECT 0 AS q_goal, t.a, t.b, NULL FROM t WHERE b = 1 \
                 UNION ALL SELECT 1 AS q_goal, NULL, NULL, q_result.* FROM (SELECT a FROM x) AS q_result",
                "WITH x AS (SELECT t.a, t.b FROM t WHERE 1 = b) SELECT 0 AS q_goal, t.a, t.b, NULL FROM t WHERE 1 = b \
                 UNION ALL SELECT 1 AS q_goal, NULL, NULL, q_result.* FROM (SELECT a FROM x) AS q_result",
            ]
        );
    }

    #[test]
    fn an_update_in_a_binding_is_the_table_it_leaves_and_the_query_over_the_rows_it_leaves() {
        let cat = with_v(&["k", "x"]);
        let pair = "WITH x AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING *) SELECT x.a, v.x FROM x JOIN v ON v.k = x.b; \
                    WITH x AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING b) SELECT 0, v.x FROM x JOIN v ON v.k = 1";
        // The table, as an `UPDATE` with no list leaves it.
        let rows = "SELECT CASE WHEN b = 1 THEN 0 ELSE a END AS a, b AS b FROM t";
        assert_eq!(written(&cat, pair, Select::Goal(0)), [rows, rows]);
        // The binding is its list over the rows the `WHERE` matched, each holding what is stored in
        // it: the value assigned, cast to the column's type, and the value it had.
        let left = "(SELECT CAST(0 AS INTEGER) AS a, b AS b FROM t WHERE b = 1) AS t";
        assert_eq!(
            written(&cat, pair, Select::Goal(1)),
            [
                format!("WITH x AS (SELECT t.a, t.b FROM {left}) SELECT x.a, v.x FROM x JOIN v ON v.k = x.b"),
                format!("WITH x AS (SELECT b FROM {left}) SELECT 0, v.x FROM x JOIN v ON v.k = 1"),
            ]
        );
        let [a, b] = written(&cat, pair, Select::Joined);
        assert_eq!(
            a,
            format!(
                "WITH x AS (SELECT t.a, t.b FROM {left}) \
                 SELECT 0 AS q_goal, CASE WHEN b = 1 THEN 0 ELSE a END AS a, b AS b, NULL, NULL FROM t \
                 UNION ALL SELECT 1 AS q_goal, NULL, NULL, q_result.* \
                 FROM (SELECT x.a, v.x FROM x JOIN v ON v.k = x.b) AS q_result"
            )
        );
        assert!(b.ends_with("FROM (SELECT 0, v.x FROM x JOIN v ON v.k = 1) AS q_result"), "{b}");
    }

    #[test]
    fn a_binding_that_writes_reads_the_bindings_before_it_and_one_with_no_list_is_no_relation() {
        let cat = with_v(&["k", "x"]);
        let pair = "WITH w AS (SELECT k FROM v), x AS (DELETE FROM t WHERE a IN (SELECT k FROM w)), y AS (SELECT 1 AS one) \
                    SELECT * FROM y, v; \
                    WITH x AS (DELETE FROM t WHERE a IN (SELECT k FROM v)) SELECT 1, v.* FROM v";
        // The rows goal stands under the bindings its statement can name: those before it.
        assert_eq!(
            written(&cat, pair, Select::Goal(0)),
            [
                "WITH w AS (SELECT k FROM v) SELECT t.a, t.b FROM t WHERE a IN (SELECT k FROM w)",
                "SELECT t.a, t.b FROM t WHERE a IN (SELECT k FROM v)",
            ]
        );
        // A binding with no `RETURNING` is left out of the query around it, which cannot name it.
        assert_eq!(
            written(&cat, pair, Select::Goal(1)),
            ["WITH w AS (SELECT k FROM v), y AS (SELECT 1 AS one) SELECT * FROM y, v", "SELECT 1, v.* FROM v"]
        );
        // The width of the statement's own query is read off its text: `*` over a binding and a
        // table, and an expression beside `v.*`, are three columns each.
        let [a, b] = written(&cat, pair, Select::Joined);
        assert!(a.contains("SELECT 0 AS q_goal, t.a, t.b, NULL, NULL, NULL FROM t WHERE"), "{a}");
        assert!(b.contains("SELECT 0 AS q_goal, t.a, t.b, NULL, NULL, NULL FROM t WHERE"), "{b}");
        assert!(a.contains("SELECT 1 AS q_goal, NULL, NULL, q_result.* FROM (SELECT * FROM y, v) AS q_result"), "{a}");
        // One that the statement may name is refused: left out, its name would be a table's.
        let e = err(&cat, "WITH x AS (DELETE FROM t) SELECT * FROM x; WITH x AS (DELETE FROM t WHERE true) SELECT * FROM x");
        assert!(e.contains("with no RETURNING, under a statement that may name it"), "{e}");
    }

    #[test]
    fn a_binding_that_writes_is_refused_in_every_shape_the_reduction_does_not_state() {
        let cat = with_v(&["k", "x"]);
        let del = "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) SELECT a FROM x";
        let refused = |a: &str, b: &str, why: &str| {
            let e = err(&cat, &format!("{a}; {b}"));
            assert!(e.contains("a data-modifying WITH binding") && e.contains(why), "{a}: {e}");
        };
        // On one side only: the other writes nothing.
        let tables = "in a pair whose two statements do not write the same tables";
        refused(del, "SELECT a FROM t WHERE b = 1", tables);
        refused("SELECT a FROM t WHERE b = 1", del, tables);
        refused(del, "WITH x AS (DELETE FROM v WHERE x = 1 RETURNING k) SELECT k FROM x", tables);
        // Two kinds, an `INSERT` in a binding and as the statement itself, a statement of another kind.
        refused(del, "WITH x AS (UPDATE t SET b = 1 RETURNING a) SELECT a FROM x", "an UPDATE in one statement and a DELETE");
        let insert = "WITH x AS (INSERT INTO v VALUES (1, 2) RETURNING k) SELECT k FROM x";
        refused(insert, insert, "that is an INSERT");
        let main = "WITH x AS (DELETE FROM t RETURNING a) INSERT INTO v SELECT a, a FROM x";
        refused(main, main, "under a statement that is itself an INSERT or a MERGE");
        // One statement returns rows and the other none.
        refused(del, "DELETE FROM t WHERE b = 1", "one statement returns rows and the other returns none");
        let recursive = "WITH RECURSIVE x AS (DELETE FROM t RETURNING a) SELECT a FROM x";
        refused(recursive, recursive, "under WITH RECURSIVE");
        // An `UPDATE ... FROM` whose `SET` reads the list takes an assumption this does not state.
        let joined = "WITH x AS (UPDATE t SET a = v.x FROM v WHERE v.k = t.b RETURNING t.a) SELECT a FROM x";
        refused(joined, joined, "UPDATE ... FROM whose SET or RETURNING may read the FROM list");
        // A list that is no function of the row left, and a query whose width the text does not say.
        let sub = "WITH x AS (UPDATE t SET a = 0 RETURNING (SELECT count(*) FROM t)) SELECT * FROM x";
        refused(sub, sub, "whose RETURNING is read, one of them holding a subquery");
        let wide = "WITH x AS (DELETE FROM t RETURNING a) SELECT * FROM x JOIN t USING (a)";
        refused(wide, wide, "does not say how many columns it returns");
        // A list that reads what the statement itself stamps on the row is refused as it is anywhere.
        let stamped = "WITH x AS (UPDATE t SET a = 0 RETURNING ctid) SELECT count(*) FROM x";
        let e = err(&cat, &format!("{stamped}; {stamped}"));
        assert!(e.contains("RETURNING that reads ctid"), "{e}");
    }

    #[test]
    fn a_binding_that_writes_is_refused_where_a_name_of_its_statement_would_be_read_as_a_binding() {
        // SOUNDNESS: the binding's statement is written as a query under the statement's own
        // `WITH`, where a name is read by other rules than Postgres reads it by in the binding.
        let cat = with_v(&["k", "x"]);
        let refused = |a: &str, why: &str| {
            let e = err(&cat, &format!("{a}; {a}"));
            assert!(e.contains(why), "{a}: {e}");
        };
        // A binding is in scope after its own definition: inside it, its name is the table's.
        let own = "whose target is called as a binding of its WITH is";
        refused("WITH t AS (DELETE FROM t WHERE b = 1 RETURNING a) SELECT a FROM t", own);
        // The target is the table, whatever is bound before it; every other mention is the binding.
        refused("WITH v AS (SELECT 1 AS k), x AS (UPDATE v SET x = 0 WHERE k IN (SELECT k FROM v) RETURNING k) SELECT k FROM x", own);
        refused("WITH v AS (SELECT 1 AS k), x AS (DELETE FROM v RETURNING k) SELECT k FROM x", own);
        // A qualifier on the target does not keep them apart: it is stripped later.
        refused("WITH v AS (SELECT 1 AS k), x AS (DELETE FROM s.v RETURNING k) SELECT k FROM x", own);
        // A relation of its statement called as a later binding is the table there.
        let later = "that names a relation called as it is, or as a later binding of its WITH is";
        refused("WITH x AS (DELETE FROM t WHERE a IN (SELECT k FROM v) RETURNING a), v AS (SELECT 1 AS k) SELECT a FROM x", later);
        // One called as an earlier binding is that binding to Postgres too.
        let earlier =
            "WITH w AS (SELECT k FROM v), x AS (DELETE FROM t WHERE a IN (SELECT k FROM w) RETURNING a) SELECT a FROM x";
        assert!(reduced(&cat, &format!("{earlier}; {earlier}")).is_ok());
    }

    #[test]
    fn several_statements_that_write_are_a_goal_for_each_table_and_one_for_the_rows_returned() {
        let cat = heaps(with_v(&["k", "x"]));
        // Two bindings on two tables, in one order and in the other. The second of the first
        // statement names the first; the one of the second that returns nothing is named by none.
        let pair = "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a), \
                    y AS (UPDATE v SET x = 0 WHERE k IN (SELECT a FROM x) RETURNING k) SELECT k FROM y; \
                    WITH y AS (UPDATE v SET x = 0 WHERE k IN (SELECT a FROM t WHERE b = 1) RETURNING k), \
                    x AS (DELETE FROM t WHERE 1 = b) SELECT k FROM y";
        let goal = |k: usize| reduced_as(&cat, pair, Select::Goal(k)).unwrap();
        // A goal for each table, in the order the first statement writes them, then the rows.
        assert_eq!(goal(0).1, ["rows:t", "rows:v", GOAL_RESULT]);
        let returned = "SELECT k FROM (SELECT k AS k, CAST(0 AS INTEGER) AS x FROM v WHERE k IN (SELECT a FROM t WHERE b = 1)) AS v";
        // Each under the bindings its statement can name, one that writes being the rows it
        // returns: none before the first statement's `DELETE`, one before the second's.
        assert_eq!(
            goal(0).0,
            ["SELECT t.a, t.b FROM t WHERE b = 1".to_string(), format!("WITH y AS ({returned}) SELECT t.a, t.b FROM t WHERE 1 = b")]
        );
        assert_eq!(
            goal(1).0,
            [
                "WITH x AS (SELECT a FROM t WHERE b = 1) \
                 SELECT k AS k, CASE WHEN k IN (SELECT a FROM x) THEN 0 ELSE x END AS x FROM v",
                "SELECT k AS k, CASE WHEN k IN (SELECT a FROM t WHERE b = 1) THEN 0 ELSE x END AS x FROM v",
            ]
        );
        // The rows each returns, under every binding; one that returns nothing is left out.
        assert_eq!(
            goal(2).0,
            [
                "WITH x AS (SELECT a FROM t WHERE b = 1), y AS (SELECT k FROM (SELECT k AS k, CAST(0 AS INTEGER) AS x \
                 FROM v WHERE k IN (SELECT a FROM x)) AS v) SELECT k FROM y"
                    .to_string(),
                format!("WITH y AS ({returned}) SELECT k FROM y"),
            ]
        );
        assert!(reduced_as(&cat, pair, Select::Goal(3)).unwrap_err().contains("internal: goal 3"));
        // In one query: a block for each goal, beside the columns of the others.
        let (joined, _) = reduced_as(&cat, pair, Select::Joined).unwrap();
        let blocks = "SELECT 0 AS q_goal, t.a, t.b, NULL, NULL, NULL FROM t WHERE b = 1 \
                      UNION ALL SELECT 1 AS q_goal, NULL, NULL, k AS k, \
                      CASE WHEN k IN (SELECT a FROM x) THEN 0 ELSE x END AS x, NULL FROM v \
                      UNION ALL SELECT 2 AS q_goal, NULL, NULL, NULL, NULL, q_result.* FROM (SELECT k FROM y) AS q_result";
        assert!(joined[0].ends_with(blocks), "{}", joined[0]);
        assert!(joined[1].starts_with(&format!("WITH y AS ({returned}) SELECT 0 AS q_goal, t.a, t.b, NULL")), "{}", joined[1]);
    }

    #[test]
    fn a_statement_that_writes_under_a_binding_that_writes_is_one_more_of_them() {
        let cat = heaps(with_v(&["k", "x"]));
        // It returns nothing: the pair is the two tables.
        let pair = "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) DELETE FROM v WHERE k IN (SELECT a FROM x); \
                    WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) DELETE FROM v WHERE k IN (SELECT a FROM t WHERE b = 1)";
        let goal = |k: usize| reduced_as(&cat, pair, Select::Goal(k)).unwrap();
        assert_eq!(goal(0).1, ["rows:t", "rows:v"]);
        assert_eq!(goal(0).0, ["SELECT t.a, t.b FROM t WHERE b = 1", "SELECT t.a, t.b FROM t WHERE b = 1"]);
        // The statement itself stands after every binding, and names each.
        assert_eq!(
            goal(1).0,
            [
                "WITH x AS (SELECT a FROM t WHERE b = 1) SELECT v.k, v.x FROM v WHERE k IN (SELECT a FROM x)",
                "WITH x AS (SELECT a FROM t WHERE b = 1) SELECT v.k, v.x FROM v WHERE k IN (SELECT a FROM t WHERE b = 1)",
            ]
        );
        assert!(reduced_as(&cat, pair, Select::Goal(2)).unwrap_err().contains("internal: goal 2"));
        // It returns rows: they are the pair's, as a query's are.
        let pair = "WITH w AS (SELECT k FROM v), x AS (DELETE FROM t WHERE a IN (SELECT k FROM w) RETURNING a) \
                    UPDATE v SET x = 1 WHERE k IN (SELECT a FROM x) RETURNING k, x; \
                    WITH x AS (DELETE FROM t WHERE a IN (SELECT k FROM v) RETURNING a) \
                    UPDATE v SET x = 1 WHERE k IN (SELECT a FROM x) RETURNING *";
        let (returned, goals) = reduced_as(&cat, pair, Select::Goal(2)).unwrap();
        assert_eq!(goals, ["rows:t", "rows:v", GOAL_RESULT]);
        let rows = "FROM (SELECT k AS k, CAST(1 AS INTEGER) AS x FROM v WHERE k IN (SELECT a FROM x)) AS v";
        assert_eq!(
            returned,
            [
                format!("WITH w AS (SELECT k FROM v), x AS (SELECT a FROM t WHERE a IN (SELECT k FROM w)) SELECT k, x {rows}"),
                format!("WITH x AS (SELECT a FROM t WHERE a IN (SELECT k FROM v)) SELECT v.k, v.x {rows}"),
            ]
        );
        // One returns rows and the other none.
        let one = "WITH x AS (DELETE FROM t RETURNING a) DELETE FROM v WHERE k IN (SELECT a FROM x)";
        let e = err(&cat, &format!("{one}; {one} RETURNING k"));
        assert!(e.contains("one statement returns rows and the other returns none"), "{e}");
        // The target is the table, whatever is bound.
        let e = err(&cat, "WITH v AS (SELECT a FROM t), x AS (DELETE FROM t RETURNING a) DELETE FROM v; \
                           WITH v AS (SELECT a FROM t), x AS (DELETE FROM t RETURNING a) DELETE FROM v");
        assert!(e.contains("under a statement whose target is called as a binding of its WITH is"), "{e}");
    }

    #[test]
    fn a_statement_that_writes_is_the_query_over_the_rows_it_returns() {
        // One table, so no more is asked of it than of a pair of two bare statements.
        let cat = with_v(&["k", "x"]);
        let pair = "WITH x AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING a, b) SELECT a, b FROM x; \
                    UPDATE t SET a = 0 WHERE b = 1 RETURNING a, b";
        let goal = |k: usize| reduced_as(&cat, pair, Select::Goal(k)).unwrap();
        assert_eq!(goal(0).1, [GOAL_ROWS, GOAL_RESULT]);
        let left = "SELECT CASE WHEN b = 1 THEN 0 ELSE a END AS a, b AS b FROM t";
        assert_eq!(goal(0).0, [left, left]);
        let rows = "SELECT a, b FROM (SELECT CAST(0 AS INTEGER) AS a, b AS b FROM t WHERE b = 1) AS t";
        assert_eq!(goal(1).0, [format!("WITH x AS ({rows}) SELECT a, b FROM x"), rows.to_string()]);
        // Either way round, and with the other side a statement under a `WITH` that only reads.
        let swapped = "UPDATE t SET a = 0 WHERE b = 1 RETURNING a, b; \
                       WITH x AS (UPDATE t SET a = 0 WHERE b = 1 RETURNING a, b) SELECT a, b FROM x";
        assert_eq!(reduced_as(&cat, swapped, Select::Goal(0)).unwrap().1, [GOAL_ROWS, GOAL_RESULT]);
        let under = "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) SELECT a FROM x; \
                     WITH w AS (SELECT k FROM v) DELETE FROM t WHERE b = 1 AND a IN (SELECT k FROM w) RETURNING a";
        assert_eq!(
            reduced_as(&cat, under, Select::Goal(1)).unwrap().0,
            [
                "WITH x AS (SELECT a FROM t WHERE b = 1) SELECT a FROM x",
                "WITH w AS (SELECT k FROM v) SELECT a FROM t WHERE b = 1 AND a IN (SELECT k FROM w)",
            ]
        );
    }

    #[test]
    fn statements_that_may_write_one_anothers_rows_are_refused() {
        // SOUNDNESS: each statement that writes is read by itself over the tables as they were,
        // which is what the whole statement does only where no two of them reach one row.
        let two = "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) DELETE FROM v WHERE k IN (SELECT a FROM x)";
        let refused = |cat: &Catalog, q: &str, why: &str| {
            let e = err(cat, &format!("{q}; {q}"));
            assert!(e.contains("a data-modifying WITH binding") && e.contains(why), "{q}: {e}");
        };
        // One table twice: by two bindings, and by a binding and the statement itself.
        let cat = heaps(with_v(&["k", "x"]));
        let twice = "beside another statement that writes the same table";
        refused(&cat, "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a), y AS (UPDATE t SET b = 2 RETURNING a) SELECT a FROM x", twice);
        refused(&cat, "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) UPDATE t SET b = 2", twice);
        // Under two names that are one table to the catalog.
        refused(&cat, "WITH x AS (DELETE FROM t WHERE b = 1) UPDATE s.t SET b = 2", twice);
        // A table the DDL does not show to keep its rows in one heap of its own: it may be a
        // view over the other, or hold its rows as a partitioned table does.
        let heap = "which the DDL does not show to keep its rows in one heap of its own";
        refused(&with_v(&["k", "x"]), two, heap);
        let mut one = heaps(with_v(&["k", "x"]));
        one.tables[1].ctid = crate::catalog::Ctid::Tid;
        refused(&one, two, heap);
        // Two tables at an end of a foreign key that acts. One alone is at an end of a key into
        // a table the statement does not write.
        let mut tied = heaps(with_v(&["k", "x"]));
        tied.tables[0].stated.acted = true;
        assert!(reduced(&tied, &format!("{two}; {two}")).is_ok());
        tied.tables[1].stated.acted = true;
        refused(&tied, two, "on tables a foreign key with an action may tie");
        // A trigger on either.
        let mut triggered = heaps(with_v(&["k", "x"]));
        triggered.tables[1].has_trigger = true;
        let e = err(&triggered, &format!("{two}; {two}"));
        assert!(e.contains("which a trigger or rule names"), "{e}");
        // One statement that writes is asked none of it.
        let alone = "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) SELECT a FROM x";
        let mut plain = with_v(&["k", "x"]);
        plain.tables[0].stated.acted = true;
        assert!(reduced(&plain, &format!("{alone}; {alone}")).is_ok());
    }

    /// `cat`, each of its tables one the DDL shows to keep its rows in one heap of its own.
    fn heaps(mut cat: Catalog) -> Catalog {
        cat.tables.iter_mut().for_each(|t| t.ctid = crate::catalog::Ctid::Key);
        cat
    }

    #[test]
    fn a_row_lock_beside_a_binding_that_writes_is_refused() {
        // SOUNDNESS: the clause skips a row the statement has itself written, so it is no clause
        // two statements can share and be compared without (`writing::locks`).
        let cat = with_v(&["k", "x"]);
        let why = "beside a row-locking clause";
        for q in [
            "WITH x AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING a) SELECT t.a FROM t WHERE t.b = 1 FOR UPDATE",
            "WITH x AS (DELETE FROM t WHERE b = 1 RETURNING a) SELECT v.k FROM v, x WHERE v.k = x.a FOR SHARE OF v",
            "WITH p AS (SELECT a FROM t WHERE b = 1 FOR UPDATE SKIP LOCKED), \
             x AS (DELETE FROM t WHERE a IN (SELECT a FROM p) RETURNING a) SELECT a FROM x",
            "WITH x AS (DELETE FROM t WHERE a IN (SELECT k FROM v FOR UPDATE) RETURNING a) SELECT a FROM x",
        ] {
            let e = err(&cat, &format!("{q}; {q}"));
            assert!(e.contains(why), "{q}: {e}");
        }
    }

    #[test]
    fn delete_becomes_the_deleted_bag() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(&cat, "DELETE FROM t WHERE a = 1; DELETE FROM t;").unwrap(),
            ["SELECT * FROM t WHERE a = 1", "SELECT * FROM t"]
        );
    }

    /// The alias goes across with the relation, so a predicate qualified by it still resolves.
    #[test]
    fn delete_keeps_the_target_alias() {
        let cat = catalog("t", &["a"]);
        assert_eq!(
            reduced(&cat, "DELETE FROM t AS x WHERE x.a = 1; DELETE FROM t AS y;").unwrap(),
            ["SELECT * FROM t AS x WHERE x.a = 1", "SELECT * FROM t AS y"]
        );
    }

    #[test]
    fn delete_carries_its_with_clause() {
        let cat = catalog("t", &["a"]);
        let out = reduced(
            &cat,
            "WITH c AS (SELECT a FROM u) DELETE FROM t WHERE a IN (SELECT a FROM c);
             DELETE FROM t WHERE a IN (SELECT a FROM u);",
        )
        .unwrap();
        assert!(out[0].starts_with("WITH c AS (SELECT a FROM u) SELECT * FROM t"), "{}", out[0]);
    }

    #[test]
    fn identical_returning_on_a_delete_is_dropped() {
        let cat = catalog("t", &["a"]);
        assert_eq!(
            reduced(&cat, "DELETE FROM t RETURNING a; DELETE FROM t WHERE a = a RETURNING a;")
                .unwrap(),
            ["SELECT * FROM t", "SELECT * FROM t WHERE a = a"]
        );
    }

    /// The two lists are the same projection written two ways, so the clause still drops.
    #[test]
    fn a_qualified_returning_list_folds_to_the_unqualified_one() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(&cat, "DELETE FROM t AS u RETURNING u.a, b; DELETE FROM t RETURNING a, t.b;")
                .unwrap(),
            ["SELECT * FROM t AS u", "SELECT * FROM t"]
        );
        assert_eq!(
            reduced(&cat, "DELETE FROM t AS u RETURNING u.*; DELETE FROM t RETURNING *;").unwrap(),
            ["SELECT * FROM t AS u", "SELECT * FROM t"]
        );
    }

    /// A qualifier that does not name the target is not folded away, so the item stays structural.
    #[test]
    fn a_foreign_qualifier_is_not_folded() {
        let two = with_v(&["a"]);
        // With `v` in scope through `USING`, `v.a` is a real name that is not the target's.
        assert!(err(&two, "DELETE FROM t AS u USING v RETURNING v.a; DELETE FROM t USING v RETURNING a;")
            .contains("RETURNING"));
    }

    /// A `RETURNING` name has to be one the statement can see; Postgres rejects the rest (`42703`,
    /// `42P01`) on both sides.
    #[test]
    fn returning_names_must_resolve() {
        let cat = catalog("t", &["a", "b"]);
        let two = with_v(&["c"]);
        for (sql, want) in [
            ("DELETE FROM t RETURNING zz; DELETE FROM t RETURNING zz;", "column zz does not exist"),
            ("UPDATE t SET a = 1 RETURNING zz; UPDATE t SET a = 1 RETURNING zz;", "column zz does not exist"),
            ("INSERT INTO t (a) SELECT 1 RETURNING zz; INSERT INTO t (a) SELECT 1 RETURNING zz;", "column zz does not exist"),
            ("DELETE FROM t RETURNING t.zz; DELETE FROM t RETURNING t.zz;", "column t.zz does not exist"),
            ("DELETE FROM t RETURNING q.a; DELETE FROM t RETURNING q.a;", "missing FROM-clause entry for table q"),
            ("DELETE FROM t RETURNING q.*; DELETE FROM t RETURNING q.*;", "missing FROM-clause entry for table q"),
            ("DELETE FROM t RETURNING a + zz; DELETE FROM t RETURNING a + zz;", "column zz does not exist"),
            // An alias hides the table's own name.
            ("UPDATE t AS u SET a = 1 RETURNING t.a; UPDATE t AS u SET a = 1 RETURNING t.a;", "missing FROM-clause entry for table t"),
            // `old`, `new` and `excluded` are not in scope in Postgres 17.
            ("DELETE FROM t RETURNING old.a; DELETE FROM t RETURNING old.a;", "missing FROM-clause entry for table old"),
        ] {
            let e = err(&cat, sql);
            assert!(e.contains(want), "{sql}: {e}");
        }
        // `USING` and `FROM` bring their own columns into scope, and only those.
        let e = err(&two, "DELETE FROM t USING v RETURNING zz; DELETE FROM t USING v RETURNING zz;");
        assert!(e.contains("column zz does not exist"), "{e}");
        let e = err(&two, "UPDATE t SET a = 1 FROM v RETURNING v.zz; UPDATE t SET a = 1 FROM v RETURNING v.zz;");
        assert!(e.contains("column v.zz does not exist"), "{e}");
    }

    /// The neighbours that are valid still reduce: system columns, wildcards, expressions, a
    /// subquery's own scope, a relation the columns of which are not known.
    #[test]
    fn valid_returning_names_still_reduce() {
        let cat = catalog("t", &["a", "b"]);
        let two = with_v(&["c"]);
        for sql in [
            "DELETE FROM t RETURNING ctid, tableoid, xmin; DELETE FROM t RETURNING ctid, tableoid, xmin;",
            "DELETE FROM t RETURNING *; DELETE FROM t RETURNING *;",
            "DELETE FROM t RETURNING t.*; DELETE FROM t RETURNING t.*;",
            "DELETE FROM t AS u RETURNING u.*, u.a + 1 AS x; DELETE FROM t AS u RETURNING u.*, u.a + 1 AS x;",
            "DELETE FROM t RETURNING (SELECT max(zz) FROM t), now(), 1, $1; DELETE FROM t RETURNING (SELECT max(zz) FROM t), now(), 1, $1;",
            "UPDATE t SET a = 1 RETURNING a, b; UPDATE t SET a = 1 RETURNING a, b;",
            "INSERT INTO t (a) SELECT 1 RETURNING a, tableoid; INSERT INTO t (a) SELECT 1 RETURNING a, tableoid;",
            "INSERT INTO t AS u (a) SELECT 1 RETURNING u.a; INSERT INTO t AS u (a) SELECT 1 RETURNING u.a;",
            // A named argument's name is a parameter of the function, not a column.
            "UPDATE t SET a = 1 RETURNING make_interval(secs => b); UPDATE t SET a = 1 RETURNING make_interval(secs => b);",
        ] {
            assert!(reduced(&cat, sql).is_ok(), "{sql}: {:?}", reduced(&cat, sql));
        }
        // A `USING` relation's column is a name the statement can see.
        let sql = "DELETE FROM t USING v RETURNING t.a; DELETE FROM t USING v RETURNING t.a;";
        assert!(reduced(&two, sql).is_ok(), "{:?}", reduced(&two, sql));
        // A `USING` relation whose columns the catalog does not give is no reason to refuse.
        let sql = "DELETE FROM t USING (SELECT 1 AS q) AS d RETURNING t.a; DELETE FROM t USING (SELECT 1 AS q) AS d RETURNING t.a;";
        assert!(reduced(&cat, sql).is_ok(), "{:?}", reduced(&cat, sql));
    }

    /// Issue #576. A system column the statement itself sets is no function of the rows that are
    /// compared, so a list that names one is refused, shared or not: all five on a row an `INSERT`
    /// or an `UPDATE` writes, and the three a `DELETE` stamps on the row it removes.
    #[test]
    fn a_returning_list_that_reads_what_its_statement_stamps_is_refused() {
        let cat = catalog("t", &["a", "b"]);
        let both = |one: &str| format!("{one}; {one};");
        for column in ["ctid", "xmin", "cmin", "xmax", "cmax"] {
            for (kind, head) in [
                ("INSERT", "INSERT INTO t (a) SELECT 1"),
                ("INSERT", "INSERT INTO t (a) VALUES (1), (2)"),
                ("UPDATE", "UPDATE t SET a = 1"),
                ("UPDATE", "UPDATE t AS u SET a = 1 WHERE b > 0"),
            ] {
                for item in [
                    column.to_string(),
                    format!("\"{column}\""),
                    column.to_uppercase(),
                    format!("a, {column} AS x"),
                    format!("a, {column} IS NULL"),
                    format!("(SELECT count(*) FROM t AS s WHERE s.{column} IS NOT NULL)"),
                ] {
                    let e = err(&cat, &both(&format!("{head} RETURNING {item}")));
                    let want = format!("{kind} ... RETURNING that reads {column}");
                    assert!(e.contains(&want) && e.contains("the row version it writes"), "{head} / {item}: {e}");
                }
            }
            let e = err(&cat, &both(&format!("UPDATE t AS u SET a = 1 RETURNING u.{column}")));
            assert!(e.contains(&format!("RETURNING that reads {column}")), "{e}");
            // On one side only, which a list that differs would also be refused for.
            let e = err(&cat, &format!("UPDATE t SET a = 1 RETURNING a; UPDATE t SET a = 1 RETURNING a, {column};"));
            assert!(e.contains(&format!("RETURNING that reads {column}")), "{e}");
        }
        // A `DELETE` returns the row as it was stored, but for the three it stamps as it removes it.
        for column in ["xmax", "cmin", "cmax"] {
            let e = err(&cat, &both(&format!("DELETE FROM t WHERE a = 1 RETURNING a, {column}")));
            let want = format!("DELETE ... RETURNING that reads {column}, which the statement sets on the row");
            assert!(e.contains(&want), "{e}");
        }
        for sql in [
            "DELETE FROM t WHERE a = 1 RETURNING a, ctid, xmin, tableoid",
            // The name of the column and no more: a quoted name in another case is a column the
            // table would have to declare, and an alias is no read.
            "UPDATE t SET a = 1 RETURNING a AS ctid",
            "UPDATE t SET a = 1 RETURNING tableoid",
            "INSERT INTO t (a) SELECT 1 RETURNING tableoid, a",
            // A named argument is a parameter of the function.
            "UPDATE t SET a = 1 RETURNING make_interval(xmin => b)",
        ] {
            assert!(reduced(&cat, &both(sql)).is_ok(), "{sql}: {:?}", reduced(&cat, &both(sql)));
        }
        // A name the statement cannot see is the input's error first.
        let e = err(&cat, &both("UPDATE t SET a = 1 RETURNING ctid, zz"));
        assert!(e.contains("column zz does not exist"), "{e}");
    }

    /// What `sqleq-fuzz` asks: the same lists, in the statement and under its `WITH`.
    #[test]
    fn a_stamped_column_is_found_in_a_statement_under_a_with() {
        let said = |sql: &str| {
            let st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
            st.iter().find_map(version_returned)
        };
        for (sql, want) in [
            ("INSERT INTO t (a) VALUES (1) RETURNING ctid", Some("INSERT ... RETURNING that reads ctid")),
            ("UPDATE t SET a = 1 RETURNING a, xmin", Some("UPDATE ... RETURNING that reads xmin")),
            ("DELETE FROM t RETURNING cmax", Some("DELETE ... RETURNING that reads cmax")),
            ("WITH w AS (SELECT 1) UPDATE t SET a = 1 RETURNING ctid", Some("UPDATE ... RETURNING that reads ctid")),
            (
                "WITH w AS (INSERT INTO t (a) VALUES (1) RETURNING a, xmax) SELECT * FROM w",
                Some("INSERT ... RETURNING that reads xmax"),
            ),
            (
                "WITH w AS (DELETE FROM t RETURNING a, ctid) INSERT INTO t (a) SELECT a FROM w RETURNING a, cmin",
                Some("INSERT ... RETURNING that reads cmin"),
            ),
            // What a binding that writes leaves on a row, read by the query around it.
            (
                "WITH w AS (UPDATE t SET a = 1 RETURNING a) SELECT s.xmax FROM t AS s",
                Some("a query under a WITH binding that writes reads xmax"),
            ),
            (
                "WITH w AS (DELETE FROM t), x AS (SELECT a FROM t WHERE cmin = 0) SELECT a FROM x",
                Some("a query under a WITH binding that writes reads cmin"),
            ),
            ("WITH w AS (UPDATE t SET a = 1 RETURNING a) SELECT s.xmin, s.ctid FROM t AS s", None),
            ("WITH w AS (SELECT a FROM t) SELECT s.xmax FROM t AS s", None),
            ("DELETE FROM t RETURNING ctid, xmin", None),
            ("WITH w AS (DELETE FROM t RETURNING a, ctid) SELECT * FROM w", None),
            ("UPDATE t SET a = 1 WHERE ctid = $1 RETURNING a", None),
            ("SELECT ctid, xmin FROM t", None),
        ] {
            let got = said(sql);
            match want {
                Some(want) => assert!(got.as_deref().is_some_and(|g| g.starts_with(want)), "{sql}: {got:?}"),
                None => assert_eq!(got, None, "{sql}"),
            }
        }
    }

    /// An `INSERT`'s target is replaced by its source, so it is asked, with the relations the sources
    /// read, whether one bare name is spelled two ways.
    #[test]
    fn an_insert_target_is_checked_against_what_its_source_reads() {
        let cat = catalog("t", &["a", "b"]);
        let mixed = "INSERT INTO nosuch.t (a) SELECT a FROM t; INSERT INTO nosuch.t (a) SELECT a FROM t;";
        let e = err(&cat, mixed);
        assert!(e.contains("two spellings"), "{e}");
        // With both `t` and `s.t` declared, each name is its own table, as `resolve_tables` reads
        // them: a bare target beside a source reading `s.t` is two tables, not one spelled twice.
        let mut both = catalog("t", &["a", "b"]);
        both.tables.push(catalog("s.t", &["a", "b"]).tables.remove(0));
        let two = "INSERT INTO t (a) SELECT a FROM s.t; INSERT INTO t (a) SELECT a FROM s.t;";
        assert!(reduced(&both, two).is_ok(), "{:?}", reduced(&both, two));
        // One qualifier throughout is the agreed-qualifier rule, as for `UPDATE` and `DELETE`.
        for ok in [
            "INSERT INTO nosuch.t (a) SELECT a FROM nosuch.t; INSERT INTO nosuch.t (a) SELECT a FROM nosuch.t;",
            "INSERT INTO nosuch.t (a) VALUES (1); INSERT INTO nosuch.t (a) VALUES (1);",
            "INSERT INTO t (a) SELECT a FROM t; INSERT INTO t (a) SELECT a FROM t;",
        ] {
            assert!(reduced(&cat, ok).is_ok(), "{ok}: {:?}", reduced(&cat, ok));
        }
    }

    #[test]
    fn a_one_sided_returning_is_refused() {
        let cat = catalog("t", &["a", "b"]);
        for (sql, want) in [
            ("DELETE FROM t RETURNING a; DELETE FROM t;", "DELETE ... RETURNING on one side only"),
            (
                "UPDATE t SET a = 1 RETURNING a; UPDATE t SET a = 1;",
                "UPDATE ... RETURNING on one side only",
            ),
        ] {
            assert!(err(&cat, sql).contains(want), "{sql}");
        }
    }

    /// Two `DELETE`s whose lists differ: the deleted rows are one goal, and each list read over the
    /// rows its statement deletes is the other.
    #[test]
    fn a_differing_returning_of_a_delete_is_a_goal_of_its_own() {
        let cat = catalog("t", &["a", "b"]);
        let sql = "DELETE FROM t WHERE a = 1 RETURNING a; DELETE FROM t WHERE a = 1 RETURNING b + 0;";
        let (joined, goals) = reduced_as(&cat, sql, Select::Joined).unwrap();
        assert_eq!(goals, [GOAL_ROWS, GOAL_RETURNING]);
        assert_eq!(
            joined,
            [
                "SELECT 0 AS q_goal, t.a, t.b, NULL FROM t WHERE a = 1 \
                 UNION ALL SELECT 1 AS q_goal, NULL, NULL, a FROM t WHERE a = 1",
                "SELECT 0 AS q_goal, t.a, t.b, NULL FROM t WHERE a = 1 \
                 UNION ALL SELECT 1 AS q_goal, NULL, NULL, b + 0 FROM t WHERE a = 1",
            ]
        );
        let (rows, _) = reduced_as(&cat, sql, Select::Goal(0)).unwrap();
        assert_eq!(rows, ["SELECT * FROM t WHERE a = 1", "SELECT * FROM t WHERE a = 1"]);
        let (returned, _) = reduced_as(&cat, sql, Select::Goal(1)).unwrap();
        assert_eq!(returned, ["SELECT a FROM t WHERE a = 1", "SELECT b + 0 FROM t WHERE a = 1"]);
        assert!(reduced_as(&cat, sql, Select::Goal(2)).unwrap_err().contains("which has two"));
    }

    /// `*` is the declared columns in their order, under the name the statement gives the target,
    /// so a list that writes them out is the same list.
    #[test]
    fn a_returned_wildcard_is_the_declared_columns() {
        let cat = catalog("t", &["a", "b"]);
        for sql in [
            "DELETE FROM t RETURNING *; DELETE FROM t RETURNING a, b;",
            "DELETE FROM t RETURNING t.*; DELETE FROM t RETURNING t.a, t.b;",
            "DELETE FROM t AS x RETURNING x.*, a; DELETE FROM t AS x RETURNING a, b, x.a;",
        ] {
            let (returned, _) = reduced_as(&cat, sql, Select::Goal(1)).unwrap();
            let bare = |q: &String| q.replace("t.", "").replace("x.", "");
            assert_eq!(bare(&returned[0]), bare(&returned[1]), "{sql}");
        }
        // One wildcard written two ways is one list, and the clause is dropped as it ever was: the
        // pair states the one goal a pair without a list does.
        let one_list = "DELETE FROM t AS x RETURNING x.*, a; DELETE FROM t AS x RETURNING *, x.a;";
        let (shared, goals) = reduced_as(&cat, one_list, Select::Joined).unwrap();
        assert_eq!(shared, ["SELECT * FROM t AS x", "SELECT * FROM t AS x"]);
        assert!(goals.is_empty());
        let (returned, _) =
            reduced_as(&cat, "DELETE FROM t AS x RETURNING *; DELETE FROM t AS x RETURNING b, a;", Select::Goal(1))
                .unwrap();
        assert_eq!(returned, ["SELECT x.a, x.b FROM t AS x", "SELECT b, a FROM t AS x"]);
    }

    /// Two `UPDATE`s whose lists differ: each list is read over the rows its statement leaves, in
    /// which an assigned column is the value assigned, as the column's type holds it.
    #[test]
    fn a_differing_returning_of_an_update_reads_the_rows_it_leaves() {
        let cat = catalog("t", &["a", "b"]);
        let sql = "UPDATE t SET a = 2.5 WHERE b = 7 RETURNING a; UPDATE t SET a = 2.5 WHERE b = 7 RETURNING 2.5;";
        let (returned, goals) = reduced_as(&cat, sql, Select::Goal(1)).unwrap();
        assert_eq!(goals, [GOAL_ROWS, GOAL_RETURNING]);
        assert_eq!(
            returned,
            [
                "SELECT a FROM (SELECT CAST(2.5 AS INTEGER) AS a, b AS b FROM t WHERE b = 7) AS t",
                "SELECT 2.5 FROM (SELECT CAST(2.5 AS INTEGER) AS a, b AS b FROM t WHERE b = 7) AS t",
            ]
        );
        // The rows goal is the one a pair with one list has.
        let (rows, _) = reduced_as(&cat, sql, Select::Goal(0)).unwrap();
        let one_list = "UPDATE t SET a = 2.5 WHERE b = 7 RETURNING a; UPDATE t SET a = 2.5 WHERE b = 7 RETURNING a;";
        assert_eq!(rows, reduced_as(&cat, one_list, Select::Goal(0)).unwrap().0);
        // In one query, each block pads the other's columns.
        let (joined, _) = reduced_as(&cat, sql, Select::Joined).unwrap();
        assert_eq!(
            joined[0],
            "SELECT 0 AS q_goal, CASE WHEN b = 7 THEN 2.5 ELSE a END AS a, b AS b, NULL FROM t \
             UNION ALL SELECT 1 AS q_goal, NULL, NULL, a \
             FROM (SELECT CAST(2.5 AS INTEGER) AS a, b AS b FROM t WHERE b = 7) AS t"
        );
        // The rows answer to the name the statement gives the target, and read the row as it was.
        let (returned, _) = reduced_as(
            &cat,
            "UPDATE t AS x SET a = a + 1 RETURNING x.a, b; UPDATE t AS x SET a = a + 1 RETURNING a + 0, x.b;",
            Select::Goal(1),
        )
        .unwrap();
        assert_eq!(
            returned,
            [
                "SELECT x.a, b FROM (SELECT CAST(a + 1 AS INTEGER) AS a, b AS b FROM t AS x) AS x",
                "SELECT a + 0, x.b FROM (SELECT CAST(a + 1 AS INTEGER) AS a, b AS b FROM t AS x) AS x",
            ]
        );
    }

    /// What a differing list may not hold, and the pairs whose lists are never read as queries.
    #[test]
    fn a_differing_returning_is_refused_where_it_is_no_function_of_the_row() {
        let cat = catalog("t", &["a", "b"]);
        for (sql, want) in [
            ("DELETE FROM t RETURNING a; DELETE FROM t RETURNING a, b;", "one returns 1 column(s) and the other 2"),
            ("DELETE FROM t RETURNING *; DELETE FROM t RETURNING a;", "one returns 2 column(s) and the other 1"),
            ("UPDATE t SET a = 1 RETURNING a, b; UPDATE t SET a = 1 RETURNING a;", "one returns 2 column(s)"),
            (
                "UPDATE t SET a = 1 RETURNING (SELECT max(a) FROM t); UPDATE t SET a = 1 RETURNING a;",
                "one of them holding a subquery",
            ),
            ("DELETE FROM t RETURNING ctid; DELETE FROM t RETURNING a;", "one of them reading a system column"),
            // `tableoid`, the one an `UPDATE` may still return where the two lists are one ([`stamped`]).
            ("UPDATE t SET a = 1 RETURNING tableoid; UPDATE t SET a = 1 RETURNING a;", "reading a system column"),
            ("UPDATE t SET a = 1 RETURNING t; UPDATE t SET a = 1 RETURNING a;", "reading the target's whole row"),
            ("DELETE FROM t AS x RETURNING x; DELETE FROM t AS x RETURNING a;", "reading the target's whole row"),
            (
                "INSERT INTO t (a) VALUES (1) RETURNING a; INSERT INTO t (a) VALUES (1) RETURNING b;",
                "INSERT ... RETURNING that differs between the two queries",
            ),
        ] {
            let said = err(&cat, sql);
            assert!(said.contains("RETURNING that differs between the two queries"), "{sql}: {said}");
            assert!(said.contains(want), "{sql}: {said}");
        }
        // A column whose type the DDL does not spell has no stored form to write.
        let mut untyped = catalog("t", &["a", "b"]);
        untyped.tables[0].declared_types = vec![String::new(); 2];
        assert!(err(&untyped, "UPDATE t SET a = 1 RETURNING a; UPDATE t SET a = 1 RETURNING b;")
            .contains("a column whose type the DDL does not spell"));
    }

    #[test]
    fn a_join_delete_is_a_semi_join() {
        let cat = catalog("t", &["a"]);
        assert_eq!(
            reduced(&cat, "DELETE FROM t USING u WHERE t.a = u.a; DELETE FROM t;").unwrap()[0],
            "SELECT * FROM t WHERE EXISTS (SELECT 1 FROM u WHERE t.a = u.a)"
        );
        // A `RETURNING` item that may read `u` is computed from whichever `u` row matched.
        for (sql, want) in [
            ("DELETE FROM t USING u WHERE t.a = u.a RETURNING *; DELETE FROM t RETURNING *;", "RETURNING item"),
            ("DELETE FROM t USING u WHERE t.a = u.a RETURNING u.a; DELETE FROM t RETURNING a;", "RETURNING item"),
            ("DELETE FROM t USING u AS t WHERE t.a = 1; DELETE FROM t;", "named like the target"),
        ] {
            assert!(err(&cat, sql).contains(want), "{sql}");
        }
    }

    #[test]
    fn a_delete_paired_with_a_select_is_refused() {
        let cat = catalog("t", &["a"]);
        assert_eq!(
            err(&cat, "DELETE FROM t WHERE a = 1; SELECT * FROM t WHERE a = 1;"),
            "unsupported: DELETE paired with non-DELETE"
        );
    }

    #[test]
    fn two_statements_on_two_tables_are_refused() {
        let cat = catalog("t", &["a"]);
        assert!(err(&cat, "DELETE FROM t; DELETE FROM u;").contains("target t and u"));
    }

    /// The whole point of the `UPDATE` correction: `b` is projected although neither side sets it, so
    /// the two projections are the different bags the two statements actually leave behind.
    #[test]
    fn update_projects_every_column_of_the_target() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(&cat, "UPDATE t SET a = 3 - a; UPDATE t SET a = a;").unwrap(),
            ["SELECT 3 - a AS a, b AS b FROM t", "SELECT a AS a, b AS b FROM t"]
        );
    }

    #[test]
    fn the_predicate_becomes_a_case_over_the_old_value() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(&cat, "UPDATE t SET a = 1 WHERE b = 2; UPDATE t SET b = 1;").unwrap(),
            [
                "SELECT CASE WHEN b = 2 THEN 1 ELSE a END AS a, b AS b FROM t",
                "SELECT a AS a, 1 AS b FROM t"
            ]
        );
    }

    #[test]
    fn a_qualified_target_resolves_on_its_bare_name() {
        let cat = catalog("t", &["a"]);
        assert_eq!(
            reduced(&cat, "UPDATE part_7.t SET a = 1; UPDATE part_7.t SET a = 1;").unwrap(),
            ["SELECT 1 AS a FROM part_7.t", "SELECT 1 AS a FROM part_7.t"]
        );
    }

    /// An identical `RETURNING` list is not droppable on an `UPDATE`; it becomes a second block.
    #[test]
    fn update_returning_becomes_a_second_goal() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(
                &cat,
                "UPDATE t SET a = 1 WHERE b = 2 RETURNING a; UPDATE t SET a = 1 RETURNING a;"
            )
            .unwrap(),
            [
                "SELECT 0 AS q_goal, CASE WHEN b = 2 THEN 1 ELSE a END AS a, b AS b FROM t \
                 UNION ALL SELECT 1 AS q_goal, CASE WHEN b = 2 THEN 1 ELSE a END AS a, b AS b \
                 FROM t WHERE b = 2",
                "SELECT 0 AS q_goal, 1 AS a, b AS b FROM t \
                 UNION ALL SELECT 1 AS q_goal, 1 AS a, b AS b FROM t",
            ]
        );
    }

    /// The two goals of an `UPDATE … RETURNING`, each by itself: the two blocks of the union the
    /// test above reads, without the tag.
    #[test]
    fn each_goal_of_an_update_returning_is_one_block_of_the_union() {
        let cat = catalog("t", &["a", "b"]);
        let sql = "UPDATE t SET a = 1 WHERE b = 2 RETURNING a; UPDATE t SET a = 1 RETURNING a;";
        let (_, goals) = reduced_as(&cat, sql, Select::Joined).unwrap();
        assert_eq!(goals, [GOAL_ROWS, GOAL_RETURNING]);
        assert_eq!(
            reduced_as(&cat, sql, Select::Goal(0)).unwrap().0,
            ["SELECT CASE WHEN b = 2 THEN 1 ELSE a END AS a, b AS b FROM t", "SELECT 1 AS a, b AS b FROM t"]
        );
        assert_eq!(
            reduced_as(&cat, sql, Select::Goal(1)).unwrap().0,
            [
                "SELECT CASE WHEN b = 2 THEN 1 ELSE a END AS a, b AS b FROM t WHERE b = 2",
                "SELECT 1 AS a, b AS b FROM t",
            ]
        );
        // There is no third goal, and a plan of anything else under that name would be read as one.
        assert!(reduced_as(&cat, sql, Select::Goal(2)).unwrap_err().contains("internal"));
    }

    /// A pair with one goal names none, and is never reduced to "a goal": a caller that asked
    /// would be handed the whole pair under a goal's name.
    #[test]
    fn a_pair_of_one_goal_names_no_goals() {
        let cat = catalog("t", &["a", "b"]);
        for sql in [
            "UPDATE t SET a = 1 WHERE b = 2; UPDATE t SET a = 1;",
            "DELETE FROM t WHERE a = 1; DELETE FROM t WHERE 1 = a;",
            "INSERT INTO t (a, b) VALUES (1, 2); INSERT INTO t (a, b) VALUES (1, 2);",
        ] {
            assert!(reduced_as(&cat, sql, Select::Joined).unwrap().1.is_empty(), "{sql}");
            assert!(reduced_as(&cat, sql, Select::Goal(0)).unwrap_err().contains("internal"), "{sql}");
        }
    }

    /// The asymmetry the module docs open with, as a test: two `UPDATE`s that leave the table
    /// untouched and return different bags must not reduce to the same query.
    #[test]
    fn a_no_op_update_is_separated_by_its_second_goal() {
        let cat = catalog("t", &["a"]);
        let out = reduced(
            &cat,
            "UPDATE t SET a = a WHERE a = 1 RETURNING a; UPDATE t SET a = a WHERE a = 2 RETURNING a;",
        )
        .unwrap();
        assert_ne!(out[0], out[1]);
        assert!(out[0].ends_with("FROM t WHERE a = 1"), "{}", out[0]);
        assert!(out[1].ends_with("FROM t WHERE a = 2"), "{}", out[1]);
        // Without the clause the very same pair collapses to one query twice over -- which is the
        // false proof the second goal exists to stop.
        let bare =
            reduced(&cat, "UPDATE t SET a = a WHERE a = 1; UPDATE t SET a = a WHERE a = 2;")
                .unwrap();
        assert_eq!(bare[0], "SELECT CASE WHEN a = 1 THEN a ELSE a END AS a FROM t");
    }

    /// A `RETURNING` list that both sides write costs nothing, whatever it holds: it is compared,
    /// never evaluated.
    #[test]
    fn an_opaque_returning_item_is_compared_structurally() {
        let cat = catalog("t", &["a"]);
        let (joined, goals) = reduced_as(
            &cat,
            "UPDATE t SET a = 1 RETURNING host(a); UPDATE t SET a = 1 RETURNING host(a);",
            Select::Joined,
        )
        .unwrap();
        assert_eq!(goals, [GOAL_ROWS, GOAL_RETURNING]);
        assert!(joined[0].contains("q_goal") && !joined[0].contains("host"), "{}", joined[0]);
    }

    #[test]
    fn update_of_an_undeclared_table_is_refused() {
        let cat = catalog("t", &["a"]);
        assert!(err(&cat, "UPDATE u SET a = 1; UPDATE u SET a = 1;")
            .contains("no declared schema for UPDATE target u"));
    }

    #[test]
    fn update_of_an_undeclared_column_is_refused() {
        let cat = catalog("t", &["a"]);
        assert!(err(&cat, "UPDATE t SET z = 1; UPDATE t SET a = 1;")
            .contains("UPDATE sets z, which t does not declare"));
    }

    #[test]
    fn a_row_assignment_is_the_assignment_of_its_fields() {
        let cat = catalog("t", &["a", "b", "c"]);
        // Each column takes the field at its place, read off the row as it was before the
        // statement, as it is in the list of assignments it is written as.
        for (row, list) in [
            ("UPDATE t SET (a, b) = (b, a + 1) WHERE c = 1", "UPDATE t SET a = b, b = a + 1 WHERE c = 1"),
            ("UPDATE t SET c = 0, (b, a) = (1, 2)", "UPDATE t SET c = 0, b = 1, a = 2"),
            ("UPDATE t SET (a, b) = (1, 2), c = c + 1 RETURNING a, c", "UPDATE t SET a = 1, b = 2, c = c + 1 RETURNING a, c"),
        ] {
            let r = reduced(&cat, &format!("{row}; {list};")).unwrap();
            assert_eq!(r[0], r[1], "{row}");
        }
        // The fields are not assigned in another order.
        let r = reduced(&cat, "UPDATE t SET (a, b) = (1, 2); UPDATE t SET a = 2, b = 1;").unwrap();
        assert_ne!(r[0], r[1]);
        // A column is assigned once, in a row and across the list.
        for twice in ["UPDATE t SET (a, a) = (1, 2)", "UPDATE t SET a = 1, (b, a) = (1, 2)"] {
            let e = err(&cat, &format!("{twice}; UPDATE t SET a = 1;"));
            assert!(e.contains("SET assigns a twice"), "{e}");
        }
        // A row of another width assigns nothing.
        let e = err(&cat, "UPDATE t SET (a, b) = (1, 2, 3); UPDATE t SET a = 1;");
        assert!(e.contains("SET assigns 2 column(s) a row of 3 field(s)"), "{e}");
        // A column the table does not declare, and the keyword DEFAULT, are refused as in a list.
        let e = err(&cat, "UPDATE t SET (a, z) = (1, 2); UPDATE t SET a = 1;");
        assert!(e.contains("UPDATE sets z, which t does not declare"), "{e}");
        let e = err(&cat, "UPDATE t SET (a, b) = (1, DEFAULT); UPDATE t SET a = 1;");
        assert!(e.contains("DEFAULT as a value"), "{e}");
    }

    #[test]
    fn row_assignment_from_a_subquery_is_refused_and_a_filtering_from_is_a_semi_join() {
        let cat = catalog("t", &["a", "b"]);
        // The columns of a subquery, whose row count the tree does not say, are not split.
        assert!(err(&cat, "UPDATE t SET (a, b) = (SELECT 1, 2); UPDATE t SET a = 1;")
            .contains("row assignment"));
        // A `FROM` that only filters is a semi-join.
        let r = reduced(&cat, "UPDATE t SET a = 1 FROM u WHERE t.b = u.b; UPDATE t SET a = 1;").unwrap();
        assert!(r[0].contains("CASE WHEN EXISTS (SELECT 1 FROM u WHERE t.b = u.b) THEN 1 ELSE a END"), "{}", r[0]);
    }

    /// A `SET` that reads the `FROM` list: the statement over its join, and one assumption for
    /// each side that is read so.
    #[test]
    fn an_update_reading_its_from_list_is_read_over_its_join() {
        let cat = catalog("t", &["a", "b"]);
        let pair = "UPDATE t SET a = u.a FROM u WHERE u.b = t.b; UPDATE t SET a = u.a FROM u WHERE t.b = u.b;";
        let goal = |k: usize| reduced_as(&cat, pair, Select::Goal(k)).unwrap();
        let (rows, goals) = goal(0);
        assert_eq!(goals, [GOAL_ROWS, GOAL_DETERMINACY_A, GOAL_DETERMINACY_B]);
        assert_eq!(goals.iter().map(|g| role(g)).collect::<Vec<_>>(), ["claim", "assumption", "assumption"]);
        // The rows: every row of the target once, with the value of the row it matched.
        let over = |on: &str| format!("FROM t LEFT JOIN (u CROSS JOIN (SELECT 1 AS q_match) AS q_m) ON {on}");
        let value = "CASE WHEN q_m.q_match IS NOT NULL THEN u.a ELSE t.a END AS a, t.b AS b";
        assert_eq!(
            rows,
            [format!("SELECT {value} {}", over("u.b = t.b")), format!("SELECT {value} {}", over("t.b = u.b"))]
        );
        // Each side's assumption is about that side alone: its join against its semi-join.
        assert_eq!(
            goal(1).0,
            [
                "SELECT t.a, t.b FROM t, u WHERE u.b = t.b",
                "SELECT t.a, t.b FROM t WHERE EXISTS (SELECT 1 FROM u WHERE u.b = t.b)"
            ]
        );
        assert_eq!(
            goal(2).0,
            [
                "SELECT t.a, t.b FROM t, u WHERE t.b = u.b",
                "SELECT t.a, t.b FROM t WHERE EXISTS (SELECT 1 FROM u WHERE t.b = u.b)"
            ]
        );
        assert!(reduced_as(&cat, pair, Select::Goal(3)).unwrap_err().contains("internal: goal 3"));
        // The pair in one: the first query holds both joins and the second both semi-joins, so the
        // two are equal exactly where the rows are and neither side matches a row twice.
        let whole = reduced(&cat, pair).unwrap();
        assert_eq!(
            whole[0],
            format!(
                "SELECT 0 AS q_goal, {value}, NULL, NULL {} \
                 UNION ALL SELECT 1 AS q_goal, NULL, NULL, t.a, t.b FROM t, u WHERE u.b = t.b \
                 UNION ALL SELECT 2 AS q_goal, NULL, NULL, t.a, t.b FROM t, u WHERE t.b = u.b",
                over("u.b = t.b")
            )
        );
        assert_eq!(
            whole[1],
            format!(
                "SELECT 0 AS q_goal, {value}, NULL, NULL {} \
                 UNION ALL SELECT 1 AS q_goal, NULL, NULL, t.a, t.b FROM t \
                 WHERE EXISTS (SELECT 1 FROM u WHERE u.b = t.b) \
                 UNION ALL SELECT 2 AS q_goal, NULL, NULL, t.a, t.b FROM t \
                 WHERE EXISTS (SELECT 1 FROM u WHERE t.b = u.b)",
                over("t.b = u.b")
            )
        );
    }

    /// Only the side whose `SET` reads its list is read over a join, and only it assumes anything.
    #[test]
    fn an_update_whose_from_only_filters_assumes_nothing() {
        let cat = catalog("t", &["a", "b"]);
        let joined = "UPDATE t SET a = u.a FROM u WHERE u.b = t.b";
        let filter = "UPDATE t SET a = 1 FROM u WHERE u.b = t.b";
        let semi =
            "SELECT CASE WHEN EXISTS (SELECT 1 FROM u WHERE u.b = t.b) THEN 1 ELSE a END AS a, b AS b FROM t";
        let (rows, goals) = reduced_as(&cat, &format!("{joined}; {filter};"), Select::Goal(0)).unwrap();
        assert_eq!(goals, [GOAL_ROWS, GOAL_DETERMINACY_A]);
        assert!(rows[0].contains("LEFT JOIN (u CROSS JOIN"), "{}", rows[0]);
        assert_eq!(rows[1], semi);
        let (rows, goals) = reduced_as(&cat, &format!("{filter}; {joined};"), Select::Goal(0)).unwrap();
        assert_eq!(goals, [GOAL_ROWS, GOAL_DETERMINACY_B]);
        assert_eq!(rows[0], semi);
        // The one assumption is goal 1 whichever side it is about, and its block of the union is
        // padded with as many `NULL`s as the claim has columns.
        let (assumed, _) = reduced_as(&cat, &format!("{filter}; {joined};"), Select::Goal(1)).unwrap();
        assert_eq!(assumed[0], "SELECT t.a, t.b FROM t, u WHERE u.b = t.b");
        let whole = reduced(&cat, &format!("{filter}; {joined};")).unwrap();
        assert_eq!(
            whole[0],
            format!(
                "SELECT 0 AS q_goal, {}, NULL, NULL FROM t \
                 UNION ALL SELECT 1 AS q_goal, NULL, NULL, t.a, t.b FROM t, u WHERE u.b = t.b",
                semi.trim_start_matches("SELECT ").trim_end_matches(" FROM t")
            )
        );
        // Two filters are one goal, as they were.
        let (_, goals) = reduced_as(&cat, &format!("{filter}; {filter};"), Select::Joined).unwrap();
        assert!(goals.is_empty(), "{goals:?}");
    }

    /// The claims come first and the assumptions after them, whatever the claims are.
    #[test]
    fn a_join_update_with_returning_has_its_claims_and_then_its_assumptions() {
        let cat = catalog("t", &["a", "b"]);
        let from = "FROM t LEFT JOIN (u CROSS JOIN (SELECT 1 AS q_match) AS q_m) ON u.b = t.b";
        let all = [GOAL_ROWS, GOAL_RETURNING, GOAL_DETERMINACY_A, GOAL_DETERMINACY_B];
        // One list on both sides: the rows the statement matched, as it leaves them.
        let same = "UPDATE t SET a = u.a FROM u WHERE u.b = t.b RETURNING t.a; \
                    UPDATE t SET a = u.a FROM u WHERE u.b = t.b RETURNING t.a;";
        let (returned, goals) = reduced_as(&cat, same, Select::Goal(1)).unwrap();
        assert_eq!(goals, all);
        assert_eq!(
            returned[0],
            format!(
                "SELECT CASE WHEN q_m.q_match IS NOT NULL THEN u.a ELSE t.a END AS a, t.b AS b {from} \
                 WHERE q_m.q_match IS NOT NULL"
            )
        );
        let (assumed, _) = reduced_as(&cat, same, Select::Goal(3)).unwrap();
        assert_eq!(assumed[0], "SELECT t.a, t.b FROM t, u WHERE u.b = t.b");
        // Two lists that differ: each over the rows its statement matched, holding what it stored.
        let differ = "UPDATE t SET a = u.a FROM u WHERE u.b = t.b RETURNING t.a; \
                      UPDATE t SET a = u.a FROM u WHERE u.b = t.b RETURNING t.a + 0;";
        let (returned, goals) = reduced_as(&cat, differ, Select::Goal(1)).unwrap();
        assert_eq!(goals, all);
        let stored =
            format!("(SELECT CAST(u.a AS INTEGER) AS a, t.b AS b {from} WHERE q_m.q_match IS NOT NULL) AS t");
        assert_eq!(returned, [format!("SELECT t.a FROM {stored}"), format!("SELECT t.a + 0 FROM {stored}")]);
        // In the union every block has the tag, the rows' columns, the list's, and the assumptions'.
        let whole = reduced(&cat, differ).unwrap();
        let list = format!("UNION ALL SELECT 1 AS q_goal, NULL, NULL, t.a + 0, NULL, NULL FROM {stored}");
        assert!(whole[1].contains(&list), "{}", whole[1]);
        assert!(whole[1].ends_with(
            "UNION ALL SELECT 3 AS q_goal, NULL, NULL, NULL, t.a, t.b FROM t \
             WHERE EXISTS (SELECT 1 FROM u WHERE u.b = t.b)"
        ));
    }

    /// The joined side holds each item of the list as one factor, and the target under its alias.
    #[test]
    fn the_join_keeps_each_from_item_and_the_names_of_the_statement() {
        let cat = catalog("t", &["a", "b"]);
        let pair = "UPDATE t SET a = u.a FROM u, v JOIN w ON v.a = w.a; UPDATE t AS x SET a = u.a FROM u;";
        let (rows, _) = reduced_as(&cat, pair, Select::Goal(0)).unwrap();
        // Without a `WHERE` every row of the list matches.
        assert!(
            rows[0].ends_with(
                "FROM t LEFT JOIN (u CROSS JOIN (v JOIN w ON v.a = w.a) \
                 CROSS JOIN (SELECT 1 AS q_match) AS q_m) ON true"
            ),
            "{}",
            rows[0]
        );
        assert_eq!(
            rows[1],
            "SELECT CASE WHEN q_m.q_match IS NOT NULL THEN u.a ELSE x.a END AS a, x.b AS b \
             FROM t AS x LEFT JOIN (u CROSS JOIN (SELECT 1 AS q_match) AS q_m) ON true"
        );
        let (assumed, _) = reduced_as(&cat, pair, Select::Goal(1)).unwrap();
        assert_eq!(
            assumed,
            [
                "SELECT t.a, t.b FROM t, u, v JOIN w ON v.a = w.a",
                "SELECT t.a, t.b FROM t WHERE EXISTS (SELECT 1 FROM u, v JOIN w ON v.a = w.a)"
            ]
        );
        let (assumed, _) = reduced_as(&cat, pair, Select::Goal(2)).unwrap();
        assert_eq!(
            assumed,
            ["SELECT x.a, x.b FROM t AS x, u", "SELECT x.a, x.b FROM t AS x WHERE EXISTS (SELECT 1 FROM u)"]
        );
    }

    /// The marker's names are the frontend's only in a statement read over its join.
    #[test]
    fn a_join_update_that_names_the_match_marker_is_refused() {
        let cat = catalog("t", &["a", "b", "q_match"]);
        let marker = "the frontend's own match marker";
        for sql in [
            // A relation of the list, the target, and a column anywhere in the statement.
            "UPDATE t SET a = q_m.a FROM u AS q_m WHERE q_m.b = t.b",
            "UPDATE t AS q_m SET a = u.a FROM u WHERE u.b = q_m.b",
            "UPDATE t SET a = u.a + q_match FROM u WHERE u.b = t.b",
            "UPDATE t SET a = u.a FROM u WHERE u.b = t.b AND t.q_match = 1",
            "UPDATE t SET a = u.a FROM u WHERE u.b = t.b AND EXISTS (SELECT 1 FROM v WHERE v.a = q_match)",
        ] {
            let e = err(&cat, &format!("{sql}; {sql};"));
            assert!(e.contains(marker), "{sql}: {e}");
        }
        // A `FROM` that only filters has no marker beside it.
        let filter = "UPDATE t SET a = 1 FROM u AS q_m WHERE q_m.b = t.q_match";
        assert!(reduced(&cat, &format!("{filter}; {filter};")).is_ok());
        // A list that reads the `FROM` list is read over the join too.
        let listed = "UPDATE t SET a = 1 FROM u AS q_m WHERE q_m.b = t.b RETURNING q_m.a";
        let e = err(&cat, &format!("{listed}; {listed};"));
        assert!(e.contains(marker), "{e}");
    }

    /// A list that reads the `FROM` list is the query over the statement's join, a row for every
    /// match, with the value stored in place of each column the statement assigns.
    #[test]
    fn a_list_that_reads_the_from_list_is_read_over_the_matches_of_the_join() {
        let cat = catalog("t", &["a", "b"]);
        let all = [GOAL_ROWS, GOAL_RETURNING, GOAL_DETERMINACY_A, GOAL_DETERMINACY_B];
        // One text on both sides is still two queries, each over its own statement's join.
        let list = "RETURNING t.a, b, u.c, u.a + a AS s";
        let same = format!(
            "UPDATE t SET a = u.a FROM u WHERE u.b = t.b {list}; UPDATE t SET a = u.a FROM u WHERE t.b = u.b {list};"
        );
        let (returned, goals) = reduced_as(&cat, &same, Select::Goal(1)).unwrap();
        assert_eq!(goals, all);
        let read = "SELECT CAST(u.a AS INTEGER), t.b, u.c, u.a + CAST(u.a AS INTEGER) AS s FROM t CROSS JOIN u";
        assert_eq!(returned, [format!("{read} WHERE u.b = t.b"), format!("{read} WHERE t.b = u.b")]);
        // The rows are still the projection over the left join, and the assumptions the same two.
        let (rows, _) = reduced_as(&cat, &same, Select::Goal(0)).unwrap();
        assert!(rows[0].contains("LEFT JOIN (u CROSS JOIN (SELECT 1 AS q_match) AS q_m)"), "{}", rows[0]);
        let (assumed, _) = reduced_as(&cat, &same, Select::Goal(2)).unwrap();
        assert_eq!(assumed[0], "SELECT t.a, t.b FROM t, u WHERE u.b = t.b");
        // A `SET` that reads nothing of the list, under a list that does: the statement is read
        // over its join all the same, since the row returned is the one of an unspecified match.
        let only = "UPDATE t SET a = 1 FROM u WHERE u.b = t.b RETURNING u.c, a";
        let (returned, goals) = reduced_as(&cat, &format!("{only}; {only};"), Select::Goal(1)).unwrap();
        assert_eq!(goals, all);
        assert_eq!(returned[0], "SELECT u.c, CAST(1 AS INTEGER) FROM t CROSS JOIN u WHERE u.b = t.b");
        // One side that reads its list beside one that does not: one assumption, and the other
        // side's list over the rows it matched.
        let other = "UPDATE t SET a = 1 FROM u WHERE u.b = t.b RETURNING t.b, t.a";
        let (returned, goals) = reduced_as(&cat, &format!("{only}; {other};"), Select::Goal(1)).unwrap();
        assert_eq!(goals, [GOAL_ROWS, GOAL_RETURNING, GOAL_DETERMINACY_A]);
        assert!(returned[1].starts_with("SELECT t.b, t.a FROM (SELECT CAST(1 AS INTEGER) AS a, b AS b FROM t"));
        // The target's own wildcard is its row as the statement leaves it; the items of a list
        // of several relations keep each as one factor.
        let wide = "UPDATE t AS x SET a = u.a FROM u, v JOIN w ON v.a = w.a WHERE u.b = x.b RETURNING x.*, w.a";
        let (returned, _) = reduced_as(&cat, &format!("{wide}; {wide};"), Select::Goal(1)).unwrap();
        assert_eq!(
            returned[0],
            "SELECT CAST(u.a AS INTEGER) AS a, x.b AS b, w.a \
             FROM t AS x CROSS JOIN u CROSS JOIN (v JOIN w ON v.a = w.a) WHERE u.b = x.b"
        );
        // In the union the list is the second block, over the join.
        let whole = reduced(&cat, &format!("{only}; {only};")).unwrap();
        let block = "UNION ALL SELECT 1 AS q_goal, NULL, NULL, u.c, CAST(1 AS INTEGER), NULL, NULL \
                     FROM t CROSS JOIN u WHERE u.b = t.b";
        assert!(whole[0].contains(block), "{}", whole[0]);
    }

    /// What a list over the join does not read is refused by name: a wildcard that holds the
    /// list's columns, a whole row, a subquery, a system column.
    #[test]
    fn a_list_over_the_join_is_refused_where_an_item_is_no_function_of_the_names_it_reads() {
        let cat = catalog("t", &["a", "b"]);
        let reads = "UPDATE ... FROM with a RETURNING item that may read the FROM list";
        for (list, why) in [
            ("*", "a wildcard that is not the target's own"),
            ("u.*", "a wildcard that is not the target's own"),
            ("t.a, u", "reads a whole row"),
            ("row_to_json(u)", "reads a whole row"),
            ("u.a, t", "reads a whole row"),
            ("u.a, (SELECT max(a) FROM v)", "holds a subquery"),
        ] {
            let update = format!("UPDATE t SET a = 1 FROM u WHERE u.b = t.b RETURNING {list}");
            let e = err(&cat, &format!("{update}; {update};"));
            assert!(e.contains(reads) && e.contains(why), "{list}: {e}");
        }
    }

    /// Each query of such a pair holds a block about the other statement, so the two statements
    /// have to read their names under the same bindings.
    #[test]
    fn a_join_update_under_bindings_that_differ_is_refused() {
        let cat = catalog("t", &["a", "b"]);
        let update = "UPDATE t SET a = s.a FROM s WHERE s.b = t.b";
        let (one, other) = ("WITH s AS (SELECT a, b FROM u)", "WITH s AS (SELECT a, b FROM v)");
        let differ = "WITH clauses that differ between the two queries";
        for (a, b) in [(one, other), (one, ""), ("", one)] {
            let e = err(&cat, &format!("{a} {update}; {b} {update};"));
            assert!(e.contains(differ), "{a} / {b}: {e}");
        }
        // One `WITH` on both sides reads every block alike.
        let (queries, goals) = reduced_as(&cat, &format!("{one} {update}; {one} {update};"), Select::Joined).unwrap();
        assert_eq!(goals, [GOAL_ROWS, GOAL_DETERMINACY_A, GOAL_DETERMINACY_B]);
        let bound = "WITH s AS (SELECT a, b FROM u) SELECT 0 AS q_goal";
        assert!(queries.iter().all(|q| q.starts_with(bound)), "{queries:?}");
        // A `FROM` that only filters has no block about the other side.
        let filter = "UPDATE t SET a = 1 FROM s WHERE s.b = t.b";
        assert!(reduced(&cat, &format!("{one} {filter}; {other} {filter};")).is_ok());
    }

    #[test]
    fn an_update_paired_with_a_non_update_is_refused() {
        let cat = catalog("t", &["a"]);
        assert_eq!(
            err(&cat, "UPDATE t SET a = 1; SELECT a FROM t;"),
            "unsupported: UPDATE paired with non-UPDATE"
        );
    }

    #[test]
    fn an_insert_becomes_its_source_bag() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (a, b) VALUES (1, 2), (3, 4);
                 INSERT INTO t (a, b) SELECT x, y FROM u;",
            )
            .unwrap(),
            ["VALUES (1, 2), (3, 4)", "SELECT x, y FROM u"]
        );
    }

    /// Every column the list omits takes its default; where that default is a function of the row
    /// the source bag still pins the stored bag, so there is nothing more to compare.
    #[test]
    fn an_insert_may_omit_a_row_determined_column() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(&cat, "INSERT INTO t (a) VALUES (1); INSERT INTO t (a) VALUES (1);").unwrap(),
            ["VALUES (1)", "VALUES (1)"]
        );
    }

    /// The false proof the rows' places exist to stop. Both sides insert the same *bag* of names
    /// and leave different tables, because `nextval()` is a function of position and not of the
    /// row. So each row is compared with its place, and the two queries are two bags.
    #[test]
    fn an_insert_omitting_a_drawn_column_is_compared_row_for_row() {
        let cat = volatile("t", &["id", "name"], &["id"]);
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (name) VALUES ('x'), ('y');
                 INSERT INTO t (name) VALUES ('y'), ('x');",
            )
            .unwrap(),
            ["VALUES (0, 'x'), (1, 'y')", "VALUES (0, 'y'), (1, 'x')"]
        );
        // One row at most on each side comes in one order, and needs no place.
        assert_eq!(
            reduced(&cat, "INSERT INTO t (name) VALUES ('x'); INSERT INTO t (name) SELECT 'x' WHERE 1 = 1;").unwrap(),
            ["VALUES ('x')", "SELECT 'x' WHERE 1 = 1"]
        );
        // One row at most against two: the one row is the first.
        assert_eq!(
            reduced(&cat, "INSERT INTO t (name) SELECT 'x'; INSERT INTO t (name) VALUES ('x'), ('y');").unwrap(),
            ["SELECT 0, 'x'", "VALUES (0, 'x'), (1, 'y')"]
        );
        // A query's rows come in the order the database reads them in.
        for source in ["SELECT n FROM u", "VALUES ('x'), ('y') ORDER BY 1", "SELECT DISTINCT 'x'", "SELECT 'x' UNION ALL SELECT 'y'"] {
            assert_eq!(
                err(&cat, &format!("INSERT INTO t (name) {source}; INSERT INTO t (name) VALUES ('x'), ('y');")),
                "unsupported: INSERT omits id, whose default is not a function of the row, from a source whose rows come in no stated order",
                "{source}"
            );
        }
        // Naming the column puts its value back in the source bag, and the bags are compared.
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (id, name) VALUES (1, 'x'), (2, 'y'); INSERT INTO t (id, name) SELECT i, n FROM u;",
            )
            .unwrap(),
            ["VALUES (1, 'x'), (2, 'y')", "SELECT i, n FROM u"]
        );
    }

    /// The rows' places go with the columns either side writes, in the DDL's order.
    #[test]
    fn rows_are_numbered_under_two_column_lists() {
        let cat = volatile("t", &["id", "a", "b"], &["id"]);
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (a, b) VALUES (1, 2), (3, 4); INSERT INTO t (b, a) VALUES (2, 1), (4, 3);",
            )
            .unwrap(),
            ["VALUES (0, 1, 2), (1, 3, 4)", "VALUES (0, 1, 2), (1, 3, 4)"]
        );
        // A column the other side writes and the DDL states no value for is still refused.
        assert!(err(&cat, "INSERT INTO t (a) VALUES (1), (2); INSERT INTO t (id, a) VALUES (7, 1), (8, 2);")
            .contains("INSERT omits id, which the other statement writes"));
    }

    /// A column whose every cell is `DEFAULT` is a column the statement leaves out, whatever
    /// its default.
    #[test]
    fn a_column_of_default_cells_is_a_column_left_out() {
        let cat = volatile("t", &["id", "name"], &["id"]);
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (id, name) VALUES (DEFAULT, 'x'), (default, 'y');
                 INSERT INTO t (name) VALUES ('x'), ('y');",
            )
            .unwrap(),
            ["VALUES (0, 'x'), (1, 'y')", "VALUES (0, 'x'), (1, 'y')"]
        );
        // In some rows only, each cell is read by itself, and a drawn column has no one value.
        assert_eq!(
            err(
                &cat,
                "INSERT INTO t (id, name) VALUES (DEFAULT, 'x'), (2, 'y');
                 INSERT INTO t (id, name) VALUES (1, 'x'), (2, 'y');",
            ),
            "unsupported: DEFAULT for id, whose default is not one value the DDL states"
        );
        // A row of nothing but defaults is `DEFAULT VALUES`.
        assert_eq!(
            err(&cat, "INSERT INTO t (id) VALUES (DEFAULT); INSERT INTO t (id) VALUES (DEFAULT);"),
            "unsupported: INSERT ... VALUES of nothing but DEFAULT"
        );
        // Two draws for a row come in an order, which a cell and a column left out do not share.
        let two = volatile("t", &["id", "seq", "name"], &["id", "seq"]);
        assert_eq!(
            err(
                &two,
                "INSERT INTO t (seq, name) VALUES (DEFAULT, 'x'), (DEFAULT, 'y');
                 INSERT INTO t (name) VALUES ('x'), ('y');",
            ),
            "unsupported: INSERT draws a value for id and for seq in each row, one of them by a DEFAULT cell"
        );
        // Both left out by both, they are drawn in the order of the table's columns on both sides.
        assert_eq!(
            reduced(&two, "INSERT INTO t (name) VALUES ('x'), ('y'); INSERT INTO t (name) VALUES ('x'), ('y');")
                .unwrap(),
            ["VALUES (0, 'x'), (1, 'y')", "VALUES (0, 'x'), (1, 'y')"]
        );
    }

    /// The source is a bag of *tuples*, and a list says which column each place of a tuple is
    /// stored in. Two lists over the same columns in two orders are put in one order, the DDL's.
    #[test]
    fn insert_column_lists_in_two_orders_are_put_in_the_ddls() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(&cat, "INSERT INTO t (a, b) VALUES (1, 2), (3, 4); INSERT INTO t (b, a) VALUES (2, 1), (4, 3);").unwrap(),
            ["VALUES (1, 2), (3, 4)", "VALUES (1, 2), (3, 4)"]
        );
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (b, a) SELECT x, y AS z FROM u WHERE x > 0;
                 INSERT INTO t (a, b) SELECT y, x FROM u WHERE x > 0;",
            )
            .unwrap(),
            ["SELECT y AS z, x FROM u WHERE x > 0", "SELECT y, x FROM u WHERE x > 0"]
        );
        // A source that may name its columns by place, or has none to move, keeps its text and is
        // read through a projection.
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (b, a) SELECT x, y FROM u ORDER BY 1 LIMIT 3;
                 INSERT INTO t (a, b) SELECT y, x FROM u ORDER BY 2 LIMIT 3;",
            )
            .unwrap(),
            [
                "SELECT sqleq_source.sqleq_c1, sqleq_source.sqleq_c0 FROM (SELECT x, y FROM u ORDER BY 1 LIMIT 3) AS sqleq_source (sqleq_c0, sqleq_c1)",
                "SELECT y, x FROM u ORDER BY 2 LIMIT 3"
            ]
        );
        // Case and quoting fold the way Postgres folds them, so these two are one list, and the
        // sources are compared as they stand.
        assert_eq!(
            reduced(&cat, r#"INSERT INTO t (B, a) VALUES (1, 2); INSERT INTO t ("b", A) VALUES (1, 2);"#).unwrap(),
            ["VALUES (1, 2)", "VALUES (1, 2)"]
        );
    }

    /// A column one statement writes and the other leaves out is compared: the side that leaves
    /// it out stores what the DDL gives the column, where it gives one value.
    #[test]
    fn a_column_one_insert_leaves_out_takes_the_value_the_ddl_gives_it() {
        let cat = crate::pgddl::parse_provided_schema(
            "CREATE TABLE t (a int, b int DEFAULT 7, c timestamptz DEFAULT now(), e int);
             CREATE TABLE s (a int, d serial);
             CREATE DOMAIN seven AS int DEFAULT 7;
             CREATE TABLE w (a int, f seven);",
        );
        for (sql, queries) in [
            ("INSERT INTO t (a, e) VALUES (1, 2); INSERT INTO t (a) VALUES (1);", ["VALUES (1, 2)", "VALUES (1, NULL)"]),
            ("INSERT INTO t (a) VALUES (1); INSERT INTO t (b, a) VALUES (7, 1);", ["VALUES (1, 7)", "VALUES (1, 7)"]),
            ("INSERT INTO t (c, a) VALUES ($1, 1); INSERT INTO t (a) SELECT x FROM u;", ["VALUES (1, $1)", "SELECT x, now() FROM u"]),
            (
                "INSERT INTO t (a, e) SELECT DISTINCT x, y FROM u; INSERT INTO t (a) SELECT DISTINCT x FROM u;",
                [
                    "SELECT DISTINCT x, y FROM u",
                    "SELECT sqleq_source.sqleq_c0, NULL FROM (SELECT DISTINCT x FROM u) AS sqleq_source (sqleq_c0)",
                ],
            ),
        ] {
            assert_eq!(reduced(&cat, sql).unwrap(), queries, "{sql}");
        }
        // A sequence's next value and a domain's default are not one value the DDL states for the
        // column.
        for (sql, col) in [
            ("INSERT INTO s (a, d) VALUES (1, 5); INSERT INTO s (a) VALUES (1);", "d"),
            ("INSERT INTO w (a, f) VALUES (1, 7); INSERT INTO w (a) VALUES (1);", "f"),
        ] {
            assert_eq!(
                err(&cat, sql),
                format!(
                    "unsupported: INSERT omits {col}, which the other statement writes, and the DDL does not state one value it stores there"
                ),
                "{sql}"
            );
        }
        // A column both leave out is not compared. Where a sequence numbers it, the rows are
        // compared in their order, which a source has to state.
        assert_eq!(
            reduced(&cat, "INSERT INTO s (a) VALUES (1), (2); INSERT INTO s (a) VALUES (1), (2);").unwrap(),
            ["VALUES (0, 1), (1, 2)", "VALUES (0, 1), (1, 2)"]
        );
        assert!(err(&cat, "INSERT INTO s (a) SELECT x FROM u; INSERT INTO s (a) SELECT x FROM u WHERE x > 0;")
            .contains("INSERT omits d, whose default is not a function of the row"));
        assert!(reduced(&cat, "INSERT INTO w (a) VALUES (1); INSERT INTO w (a) VALUES (1);").is_ok());
    }

    /// A `VALUES` cell that is the keyword `DEFAULT` is the value the DDL gives its column.
    #[test]
    fn a_default_cell_is_the_value_the_ddl_gives_its_column() {
        let cat = crate::pgddl::parse_provided_schema("CREATE TABLE t (a int, b int DEFAULT 7, d serial);");
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (a, b, d) VALUES (DEFAULT, default, 3), (1, 2, 3);
                 INSERT INTO t (d, b, a) VALUES (3, DEFAULT, NULL), (3, 2, 1);",
            )
            .unwrap(),
            ["VALUES (NULL, 7, 3), (1, 2, 3)", "VALUES (NULL, 7, 3), (1, 2, 3)"]
        );
        // A column of nothing but the keyword is a column left out ([`default_columns`]); in some
        // rows only, each cell needs the one value the DDL states, and a sequence states none.
        assert_eq!(
            reduced(&cat, "INSERT INTO t (a, d) VALUES (1, DEFAULT); INSERT INTO t (a) VALUES (1);").unwrap(),
            ["VALUES (1)", "VALUES (1)"]
        );
        assert_eq!(
            err(&cat, "INSERT INTO t (a, d) VALUES (1, DEFAULT), (2, 5); INSERT INTO t (a, d) VALUES (1, 4), (2, 5);"),
            "unsupported: DEFAULT for d, whose default is not one value the DDL states"
        );
        // Anywhere but a cell of the statement's own `VALUES` rows the keyword is refused: Postgres
        // takes it nowhere else in an `INSERT`.
        for sql in [
            "INSERT INTO t (a, b, d) SELECT 1, DEFAULT, 3; INSERT INTO t (a, b, d) SELECT 1, 7, 3;",
            "INSERT INTO t (a, b, d) VALUES (1, 1 + DEFAULT, 3); INSERT INTO t (a, b, d) VALUES (1, 8, 3);",
            "INSERT INTO t (a, b, d) VALUES (1, DEFAULT, 3) ORDER BY 1; INSERT INTO t (a, b, d) VALUES (1, 7, 3);",
            "INSERT INTO t (a, b, d) SELECT * FROM (VALUES (1, DEFAULT, 3)) v; INSERT INTO t (a, b, d) VALUES (1, 7, 3);",
        ] {
            assert_eq!(err(&cat, sql), "unsupported: DEFAULT as a value (a column default is not modelled)", "{sql}");
        }
    }

    /// Unlike an `UPDATE`, an `INSERT` needs no second goal: the returned bag is a projection of
    /// the stored bag, which the source-bag goal already pins.
    #[test]
    fn identical_returning_on_an_insert_is_dropped() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (a, b) VALUES (1, 2) RETURNING a, t.b;
                 INSERT INTO t AS z (a, b) VALUES (1, 2) RETURNING z.a, b;",
            )
            .unwrap(),
            ["VALUES (1, 2)", "VALUES (1, 2)"]
        );
    }

    #[test]
    fn one_sided_or_differing_returning_on_an_insert_is_refused() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            err(&cat, "INSERT INTO t (a) VALUES (1) RETURNING a; INSERT INTO t (a) VALUES (1);"),
            "unsupported: INSERT ... RETURNING on one side only"
        );
        assert!(err(
            &cat,
            "INSERT INTO t (a) VALUES (1) RETURNING a; INSERT INTO t (a) VALUES (1) RETURNING b;",
        )
        .contains("RETURNING that differs"));
    }

    /// Upsert is `T := f_S(T)`, not bag addition: what a row does depends on the rows before it.
    /// Two statements with one conflict clause do the same to each row, so they are compared by
    /// their rows in order.
    #[test]
    fn one_conflict_clause_compares_the_rows_in_order() {
        let cat = catalog("t", &["a", "b"]);
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (a, b) VALUES (1, 2), (1, 3) ON CONFLICT (a) DO NOTHING;
                 INSERT INTO t (a, b) VALUES (1, 3), (1, 2) ON CONFLICT (a) DO NOTHING;",
            )
            .unwrap(),
            ["VALUES (0, 1, 2), (1, 1, 3)", "VALUES (0, 1, 3), (1, 1, 2)"]
        );
        // One row on each side: nothing to number.
        assert_eq!(
            reduced(
                &cat,
                "INSERT INTO t (a, b) VALUES (1, 2) ON CONFLICT (a) DO UPDATE SET b = excluded.b;
                 INSERT INTO t (b, a) VALUES (2, 1) ON CONFLICT (a) DO UPDATE SET b = excluded.b;",
            )
            .unwrap(),
            ["VALUES (1, 2)", "VALUES (1, 2)"]
        );
        assert_eq!(
            err(&cat, "INSERT INTO t (a) VALUES (1) ON CONFLICT (a) DO NOTHING; INSERT INTO t (a) VALUES (1);"),
            "unsupported: INSERT ... ON CONFLICT on one side only"
        );
        for (x, y) in [
            ("ON CONFLICT (a) DO NOTHING", "ON CONFLICT DO NOTHING"),
            ("ON CONFLICT (a) DO NOTHING", "ON CONFLICT (b) DO NOTHING"),
            ("ON CONFLICT (a) DO NOTHING", "ON CONFLICT (a) DO UPDATE SET b = 1"),
            ("ON CONFLICT (a) DO UPDATE SET b = 1", "ON CONFLICT (a) DO UPDATE SET b = 2"),
            ("ON CONFLICT (a) DO UPDATE SET b = 1", "ON CONFLICT (a) DO UPDATE SET b = 1 WHERE t.b < 1"),
            ("ON CONFLICT (a) DO UPDATE SET b = t.b", "ON CONFLICT (a) DO UPDATE SET b = b"),
            ("ON CONFLICT (a) WHERE b > 0 DO NOTHING", "ON CONFLICT (a) DO NOTHING"),
        ] {
            assert_eq!(
                err(&cat, &format!("INSERT INTO t (a) VALUES (1) {x}; INSERT INTO t (a) VALUES (1) {y};")),
                "unsupported: INSERT ... ON CONFLICT that differs between the two statements",
                "{x} / {y}"
            );
        }
        // A query's rows come in the order the database reads them in, and the first of two that
        // collide is the one kept.
        assert_eq!(
            err(
                &cat,
                "INSERT INTO t (a, b) SELECT x, y FROM u ON CONFLICT (a) DO NOTHING;
                 INSERT INTO t (a, b) SELECT x, y FROM u ON CONFLICT (a) DO NOTHING;",
            ),
            "unsupported: INSERT ... ON CONFLICT from a source whose rows come in no stated order"
        );
        // A set-returning function in the list yields a row for each of its own, in an order of
        // its own.
        assert_eq!(
            err(
                &cat,
                "INSERT INTO t (a, b) SELECT 1, generate_series(1, 2) AS b ON CONFLICT (a) DO NOTHING;
                 INSERT INTO t (a, b) SELECT 1, generate_series(2, 1, -1) AS b ON CONFLICT (a) DO NOTHING;",
            ),
            "unsupported: INSERT ... ON CONFLICT from a source whose rows come in no stated order"
        );
    }

    /// Two conflict clauses are one where they name the same things, however they spell them.
    #[test]
    fn a_conflict_clause_is_compared_by_the_names_it_reads() {
        let cat = catalog("t", &["a", "b"]);
        for (x, y) in [
            (r#"ON CONFLICT ("a") DO NOTHING"#, "on conflict (A) do nothing"),
            (
                r#"ON CONFLICT (a) DO UPDATE SET "b" = EXCLUDED.b + COALESCE(t."b", 0)"#,
                r#"ON CONFLICT (a) DO UPDATE SET B = excluded."b" + coalesce(T.b, 0)"#,
            ),
            ("ON CONFLICT ON CONSTRAINT T_pkey DO NOTHING", "ON CONFLICT ON CONSTRAINT t_pkey DO NOTHING"),
            (
                "ON CONFLICT (a) DO UPDATE SET b = (SELECT max(u.x) FROM u WHERE u.y = t.a)",
                "ON CONFLICT (a) DO UPDATE SET b = (SELECT MAX(u.x) FROM u WHERE u.y = t.a)",
            ),
        ] {
            assert_eq!(
                reduced(&cat, &format!("INSERT INTO t (a, b) VALUES (1, 2) {x}; INSERT INTO t (a, b) VALUES (1, 2) {y};"))
                    .unwrap(),
                ["VALUES (1, 2)", "VALUES (1, 2)"],
                "{x} / {y}"
            );
        }
        // The target under the name each statement gives it.
        assert!(reduced(
            &cat,
            "INSERT INTO t AS z (a, b) VALUES (1, 2) ON CONFLICT (a) DO UPDATE SET b = z.b + 1;
             INSERT INTO t (a, b) VALUES (1, 2) ON CONFLICT (a) DO UPDATE SET b = t.b + 1;",
        )
        .is_ok());
        for (x, y) in [
            // A quoted name is the name as written.
            (r#"ON CONFLICT ("A") DO NOTHING"#, "ON CONFLICT (a) DO NOTHING"),
            // A quoted function name calls a function of that name, not the built-in form.
            (r#"ON CONFLICT (a) DO UPDATE SET b = "coalesce"(t.b, 0)"#, "ON CONFLICT (a) DO UPDATE SET b = coalesce(t.b, 0)"),
            // Inside a subquery a `FROM` item may take the target's name.
            (
                "ON CONFLICT (a) DO UPDATE SET b = (SELECT max(t.x) FROM u AS t)",
                "ON CONFLICT (a) DO UPDATE SET b = (SELECT max(z.x) FROM u AS t)",
            ),
        ] {
            assert_eq!(
                err(&cat, &format!("INSERT INTO t (a) VALUES (1) {x}; INSERT INTO t AS z (a) VALUES (1) {y};")),
                "unsupported: INSERT ... ON CONFLICT that differs between the two statements",
                "{x} / {y}"
            );
        }
    }

    /// Without a list the source's columns are stored in the table's first columns, as many as
    /// the source has, which its text must say.
    #[test]
    fn an_insert_without_a_column_list_writes_the_tables_first_columns() {
        let cat = with_v(&["x", "y"]);
        for (sql, queries) in [
            ("INSERT INTO t VALUES (1, 2); INSERT INTO t (b, a) VALUES (2, 1);", ["VALUES (1, 2)", "VALUES (1, 2)"]),
            ("INSERT INTO t VALUES (1); INSERT INTO t (a) VALUES (1);", ["VALUES (1)", "VALUES (1)"]),
            ("INSERT INTO t SELECT x, y FROM v; INSERT INTO t (a, b) SELECT x, y FROM v;", ["SELECT x, y FROM v", "SELECT x, y FROM v"]),
            ("INSERT INTO t SELECT * FROM v; INSERT INTO t (a, b) SELECT * FROM v;", ["SELECT * FROM v", "SELECT * FROM v"]),
            (
                "INSERT INTO t SELECT * FROM v; INSERT INTO t (b, a) SELECT y, x FROM v;",
                [
                    "SELECT * FROM v",
                    "SELECT x, y FROM v",
                ],
            ),
        ] {
            assert_eq!(reduced(&cat, sql).unwrap(), queries, "{sql}");
        }
        // The width of a wildcard is read off the DDL only for one table, and under no `WITH`,
        // which may give the name to another relation.
        for sql in [
            "INSERT INTO t SELECT * FROM v JOIN v w ON true; INSERT INTO t SELECT * FROM v JOIN v w ON true;",
            "INSERT INTO t SELECT * FROM nowhere; INSERT INTO t SELECT * FROM nowhere;",
            "INSERT INTO t WITH v AS (SELECT 1) SELECT * FROM v; INSERT INTO t (a) SELECT 1;",
            "WITH v AS (SELECT 1) INSERT INTO t SELECT * FROM v; INSERT INTO t (a) SELECT 1;",
        ] {
            assert_eq!(
                err(&cat, sql),
                "unsupported: INSERT without a column list, from a source whose width its text does not give",
                "{sql}"
            );
        }
        // Postgres rejects a source wider than the table, a list that is not as long as its
        // source, and `VALUES` rows of two lengths.
        for (sql, why) in [
            ("INSERT INTO t VALUES (1, 2, 3); INSERT INTO t VALUES (1, 2, 3);", "INSERT has 3 expressions and t has 2 columns"),
            ("INSERT INTO t (a) VALUES (1, 2); INSERT INTO t (a) VALUES (1, 2);", "INSERT lists 1 columns and its source has 2"),
            ("INSERT INTO t (a, b) SELECT x FROM v; INSERT INTO t (a, b) SELECT x FROM v;", "INSERT lists 2 columns and its source has 1"),
            ("INSERT INTO t VALUES (1, 2), (3); INSERT INTO t VALUES (1, 2), (3);", "VALUES rows of different lengths"),
        ] {
            assert!(err(&cat, sql).contains(why), "{sql}: {}", err(&cat, sql));
        }
        assert_eq!(
            err(&cat, "INSERT INTO t DEFAULT VALUES; INSERT INTO t DEFAULT VALUES;"),
            "unsupported: INSERT ... DEFAULT VALUES"
        );
    }

    /// A column the catalog does not have is written by the statement and invisible to the guard,
    /// which would then read the omitted set off a declaration that does not describe this table.
    #[test]
    fn an_insert_of_an_undeclared_column_or_into_an_undeclared_table_is_refused() {
        let cat = catalog("t", &["a"]);
        assert!(err(&cat, "INSERT INTO t (z) VALUES (1); INSERT INTO t (z) VALUES (1);")
            .contains("INSERT lists z, which t does not declare"));
        assert!(err(&cat, "INSERT INTO u (a) VALUES (1); INSERT INTO u (a) VALUES (1);")
            .contains("no declared schema for INSERT target u"));
    }

    #[test]
    fn inserts_into_two_tables_and_an_insert_paired_with_a_non_insert_are_refused() {
        let cat = catalog("t", &["a"]);
        assert!(err(&cat, "INSERT INTO t (a) VALUES (1); INSERT INTO u (a) VALUES (1);")
            .contains("target t and u"));
        assert_eq!(
            err(&cat, "INSERT INTO t (a) VALUES (1); SELECT a FROM t;"),
            "unsupported: INSERT paired with non-INSERT"
        );
    }

    /// The bindings move onto the reduced query, as they do for the other two kinds — but here the
    /// reduced query is one the input already contained, so it may have bindings of its own.
    #[test]
    fn an_insert_carries_its_with_clause_and_refuses_two_of_them() {
        let cat = catalog("t", &["a"]);
        let out = reduced(
            &cat,
            "WITH c AS (SELECT a FROM u) INSERT INTO t (a) SELECT a FROM c;
             INSERT INTO t (a) SELECT a FROM u;",
        )
        .unwrap();
        assert_eq!(out[0], "WITH c AS (SELECT a FROM u) SELECT a FROM c");
        assert_eq!(
            err(
                &cat,
                "WITH c AS (SELECT a FROM u) INSERT INTO t (a) WITH d AS (SELECT a FROM c)
                     SELECT a FROM d;
                 INSERT INTO t (a) SELECT a FROM u;",
            ),
            "unsupported: WITH on both the INSERT and its source"
        );
    }
}
