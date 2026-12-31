// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A query under a `WITH` one of whose bindings writes: see the parent module's docs, "A binding
//! that writes".

use std::ops::ControlFlow;

use sqlparser::ast::{
    visit_relations, Delete, Expr, JoinConstraint, JoinOperator, ObjectName, Query, Select as SelectBody, SelectItem,
    SelectItemQualifiedWildcardKind, SetExpr, Statement, TableFactor, TableWithJoins, Update, Visit, Visitor,
    WildcardAdditionalOptions, With,
};

use super::{
    as_relation, check_using, delete_scope, delete_target, delete_to_select, factor_name, find_target, fold_ident,
    goal_blocks, no_default_keyword, no_trigger, resolve_returning, returned_list, same_target, select, set_map,
    spelled, stamped, stored_row, target_name, target_qual, update_pair, update_scope, using_factors, Block, Reduced,
    Reread, Select, Stores, GOAL_RESULT, GOAL_ROWS,
};
use crate::catalog::{obj_name, Catalog};
use crate::dialect::{self, ByDialect};
use crate::params::named;
use crate::error::{schema, unsupported, FrontendError, Result};

/// The name the statement's own query answers to in the query that states both goals
/// ([`joined`]). It is the alias of a derived table and of nothing inside it, so no name of the
/// statement's can meet it.
const RESULT: &str = "q_result";

/// Whether a body is a statement that writes.
fn writes(body: &SetExpr) -> bool {
    matches!(body, SetExpr::Insert(_) | SetExpr::Update(_) | SetExpr::Delete(_) | SetExpr::Merge(_))
}

/// The places, among the bindings of `with`, of those that write.
fn writers(with: &With) -> Vec<usize> {
    (0..with.cte_tables.len()).filter(|&k| writes(&with.cte_tables[k].query.body)).collect()
}

/// Whether `st` is a query under a `WITH` one of whose bindings writes.
fn holds(st: &Statement) -> bool {
    matches!(st, Statement::Query(q) if q.with.as_ref().is_some_and(|w| !writers(w).is_empty()))
}

/// The system columns a write stamps on the row version it finds: the transaction that replaced
/// or deleted it, and its command (`cmin` and `cmax` are one field of the version, so the stamp
/// shows in both).
const MARKS: [&str; 3] = ["xmax", "cmin", "cmax"];

/// The functions Postgres declares stable that tell whether the transaction has written yet: it
/// has no id until it does.
const WRITTEN_YET: [&str; 2] = ["pg_current_xact_id_if_assigned", "txid_current_if_assigned"];

/// What in a statement tells that its binding has run, other than the rows the binding returns.
enum Seen {
    /// A row-locking clause.
    Lock,
    /// One of [`MARKS`].
    Mark(&'static str),
    /// One of [`WRITTEN_YET`].
    Call(&'static str),
}

/// The first thing in the statement `q`, any query and any binding of it included, that sees the
/// binding's write where the reduction reads the tables as they were.
///
/// Every scan of the statement returns the rows as they were before it: that much the snapshot
/// keeps. It does not keep what the write leaves on those rows and on the transaction, and when
/// the binding runs is the executor's choice: once the query is done, if the query never reads
/// it, and earlier where something does. Over `t = {(1, 10, 1), (2, 20, 2)}`, with
/// `(SELECT count(*) FROM w) >= 0` in the `WHERE`, which is true of every row and runs the binding
/// first (17.11 and 18.7 agree on each):
///
/// * **A row lock** skips a row the statement has itself written by the time the clause reaches
///   it. `WITH w AS (UPDATE t SET a = a + 1 WHERE b = 1 RETURNING id) SELECT t.id FROM t WHERE
///   t.b = 1 FOR UPDATE` returns the row, and with the condition added returns nothing. On a
///   database nobody else writes to the clause does nothing in a statement that only reads, which
///   is why two statements that carry the same clauses in the same places are compared without
///   them ([`strip_identical_locks`][crate::normalize::strip_identical_locks]).
/// * **`xmax`, `cmin` and `cmax`** of a row the binding updated or deleted are the write's, on the
///   version the statement still reads. `… SELECT t.id FROM t WHERE … AND t.xmax <> 0` returns the
///   rows the binding wrote, whatever it stored in them: `1` under `SET a = a WHERE b = 1` and `2`
///   under `WHERE b = 2`, two bindings that leave one table.
/// * **`pg_current_xact_id_if_assigned()` and `txid_current_if_assigned()`** are NULL until the
///   transaction writes: after `SET a = a WHERE b = 1` they are not, and after `WHERE false` they
///   are.
///
/// Matched on the last part of a name, in any query of the statement: more than Postgres reads
/// as the column or the function.
fn seen(q: &Query) -> Option<Seen> {
    struct Look;
    impl Visitor for Look {
        type Break = Seen;
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<Seen> {
            if q.locks.is_empty() {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(Seen::Lock)
            }
        }
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<Seen> {
            let among = |names: &[&'static str], part: Option<&sqlparser::ast::Ident>| {
                part.map(fold_ident).and_then(|n| names.iter().copied().find(|m| *m == n))
            };
            let found = match e {
                Expr::Identifier(c) => among(&MARKS, Some(c)).map(Seen::Mark),
                Expr::CompoundIdentifier(parts) => among(&MARKS, parts.last()).map(Seen::Mark),
                Expr::Function(f) => among(&WRITTEN_YET, f.name.0.last().and_then(|p| p.as_ident())).map(Seen::Call),
                _ => None,
            };
            match found {
                Some(seen) => ControlFlow::Break(seen),
                None => ControlFlow::Continue(()),
            }
        }
    }
    match q.visit(&mut Look) {
        ControlFlow::Break(seen) => Some(seen),
        ControlFlow::Continue(()) => None,
    }
}

/// Why the rows of the query `q` cannot be compared between two runs of it, if they cannot: it is
/// under a binding that writes and reads one of [`MARKS`], which hold the id of the transaction
/// that ran it and the place of its command. For `sqleq-fuzz`, whose two runs are two commands
/// under two subtransactions, as [`super::version_returned`] is.
#[cfg(any(feature = "fuzz", test))]
pub(super) fn mark_read(q: &Query) -> Option<String> {
    let under = q.with.as_ref().is_some_and(|w| !writers(w).is_empty());
    match seen(q) {
        Some(Seen::Mark(column)) if under => Some(format!(
            "a query under a WITH binding that writes reads {column}, which the statement sets on a row it writes"
        )),
        _ => None,
    }
}

/// The statement a binding that writes is.
#[derive(Clone, Copy)]
enum Writes<'a> {
    Update(&'a Update),
    Delete(&'a Delete),
}

/// One side of the pair, read: the query, the place of its binding that writes, and that
/// binding's statement.
struct Side<'a> {
    query: &'a Query,
    at: usize,
    writes: Writes<'a>,
}

impl<'a> Side<'a> {
    fn with(&self) -> &'a With {
        self.query.with.as_ref().expect("a side has a WITH")
    }

    /// The name of the binding that writes, as Postgres folds it.
    fn name(&self) -> String {
        fold_ident(&self.with().cte_tables[self.at].alias.name)
    }
}

/// The refusal for a binding that writes, in one voice.
fn refused(why: &str) -> FrontendError {
    unsupported(format!("a data-modifying WITH binding {why}"))
}

/// Read one side, refusing every shape the reduction does not state.
fn side(st: &Statement) -> Result<Side<'_>> {
    let Statement::Query(query) = st else { unreachable!("a side holds a binding that writes") };
    let with = query.with.as_ref().expect("a side has a WITH");
    // A recursive binding is a fixpoint, and one that writes beside it runs once all the same;
    // nothing here reads the two together.
    if with.recursive {
        return Err(refused("under WITH RECURSIVE"));
    }
    let [at] = writers(with)[..] else {
        return Err(refused("beside another: one statement that writes two tables, or one table twice"));
    };
    if writes(&query.body) {
        return Err(refused("under a statement that writes itself"));
    }
    match seen(query) {
        Some(Seen::Lock) => {
            return Err(refused("beside a row-locking clause, which skips a row the statement itself has written"));
        }
        Some(Seen::Mark(column)) => {
            return Err(refused(&format!(
                "beside a read of {column}, which the statement sets on a row it writes and the rest of it still reads"
            )));
        }
        Some(Seen::Call(name)) => {
            return Err(refused(&format!("beside a call of {name}, which tells whether the statement has written yet")));
        }
        None => {}
    }
    let binding = &with.cte_tables[at];
    let wrapper = &*binding.query;
    let bare = binding.from.is_none()
        && wrapper.with.is_none()
        && wrapper.order_by.is_none()
        && wrapper.limit_clause.is_none()
        && wrapper.fetch.is_none()
        && wrapper.locks.is_empty();
    if !bare {
        return Err(refused("under a clause of its own"));
    }
    let writes = match &*wrapper.body {
        SetExpr::Update(Statement::Update(u)) => Writes::Update(u),
        SetExpr::Delete(Statement::Delete(d)) => Writes::Delete(d),
        SetExpr::Insert(_) => return Err(refused("that is an INSERT")),
        _ => return Err(refused("that is no UPDATE or DELETE")),
    };
    let side = Side { query, at, writes };
    side.not_captured()?;
    Ok(side)
}

impl Side<'_> {
    /// Refuse a binding that writes where one of its names would be read as another relation once
    /// its statement is written as a query. Two rules of Postgres make such names:
    ///
    /// * **A binding is in scope after its own definition.** Inside the binding, a name it shares
    ///   with itself or with a later binding is the base table's:
    ///   `WITH t AS (DELETE FROM t RETURNING *) SELECT * FROM t` deletes from the table and reads
    ///   the binding. The query that states the rows the binding leaves stands in the statement's
    ///   main query, where every binding is in scope, and would read the name as the binding
    ///   there. So no relation the binding's statement names may be called as it is, or as a later
    ///   binding is.
    /// * **The target of a statement that writes is a table, whatever is bound.** In
    ///   `WITH t AS (SELECT ..), w AS (UPDATE t SET .. RETURNING ..) ..` the `UPDATE` writes the
    ///   table `t` and every other `t` in it is the binding. As a query the target is one more
    ///   `FROM` item, which [`inline_ctes`][crate::normalize::inline_ctes] would replace by the
    ///   binding. So the target may be called as no binding of the `WITH` is, the earlier ones
    ///   included: what [`super::target_not_shadowed`] says of a statement that writes under a
    ///   `WITH` of its own.
    fn not_captured(&self) -> Result<()> {
        let with = self.with();
        let names: Vec<String> = with.cte_tables.iter().map(|c| fold_ident(&c.alias.name)).collect();
        let target = match self.writes {
            Writes::Update(u) => target_name(&u.table)?,
            Writes::Delete(d) => target_name(delete_target(d)?)?,
        };
        // On the bare name, as `target_not_shadowed` compares: a schema qualifier on the target is
        // stripped later, and would not keep the two apart.
        if target.0.last().and_then(|p| p.as_ident()).is_some_and(|i| names.contains(&fold_ident(i))) {
            return Err(refused("whose target is called as a binding of its WITH is"));
        }
        let later = &names[self.at..];
        // On the last part of each name, for the same reason: more than Postgres reads as one name.
        let named = visit_relations(&*with.cte_tables[self.at].query, |name: &ObjectName| {
            match name.0.last().and_then(|p| p.as_ident()) {
                Some(i) if later.contains(&fold_ident(i)) => ControlFlow::Break(()),
                _ => ControlFlow::Continue(()),
            }
        });
        match named {
            ControlFlow::Break(()) => {
                Err(refused("that names a relation called as it is, or as a later binding of its WITH is"))
            }
            ControlFlow::Continue(()) => Ok(()),
        }
    }

    /// Whether anything in the statement may name the binding that writes: a relation of its
    /// name, wherever it stands. More than Postgres resolves to the binding, which costs a
    /// refusal where the binding returns nothing ([`reduce`]).
    fn read(&self) -> bool {
        let name = self.name();
        visit_relations(self.query, |n: &ObjectName| match n.0.as_slice() {
            [part] if part.as_ident().is_some_and(|i| fold_ident(i) == name) => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        })
        .is_break()
    }

    /// The statement's bindings, with the one that writes read as the rows it returns, or left
    /// out where it returns none: a query like the others, which
    /// [`inline_ctes`][crate::normalize::inline_ctes] puts where the statement names it.
    fn bindings(&self, returned: Option<Query>) -> Option<With> {
        let mut with = self.with().clone();
        match returned {
            Some(rows) => *with.cte_tables[self.at].query = rows,
            None => {
                with.cte_tables.remove(self.at);
            }
        }
        (!with.cte_tables.is_empty()).then_some(with)
    }

    /// The bindings before the one that writes, which are the ones its statement can name.
    fn before(&self) -> Option<With> {
        let mut with = self.with().clone();
        with.cte_tables.truncate(self.at);
        (!with.cte_tables.is_empty()).then_some(with)
    }

    /// The statement's own query, with no bindings.
    fn main(&self) -> Query {
        let mut main = self.query.clone();
        main.with = None;
        main
    }
}

/// The rows an `UPDATE` in a binding returns, as the query that computes them: its `RETURNING`
/// list over the rows it matched, each as the statement leaves it ([`stored_row`]). `None` where
/// it has no list. See the parent module's docs, "Two `RETURNING` lists that differ", whose
/// reading of a list this is.
fn update_returns(cat: &Catalog, u: &Update) -> Result<Option<Query>> {
    // The checks of a statement's own list, which `update_pair` runs on a copy that has none.
    let (target, sets, pred, joined) = set_map(cat, u)?;
    if joined.is_some() {
        return Err(refused("that is an UPDATE ... FROM whose SET may read the FROM list"));
    }
    let Some(items) = u.returning.as_deref() else { return Ok(None) };
    let name = target_name(target)?;
    let t = find_target(cat, name)
        .map(|i| &cat.tables[i])
        .ok_or_else(|| schema(format!("no declared schema for UPDATE target {}", obj_name(name))))?;
    // Postgres computes a generated column anew from the row an `UPDATE` writes, and the row read
    // here carries it as it was.
    if !t.stated.generated.is_empty() {
        return Err(refused(
            "whose RETURNING is read, over a table with a generated column, which the row returned holds computed anew",
        ));
    }
    let qual = target_qual(target)?;
    let cols: Vec<String> = t.cols[..t.n_declared].iter().map(|(c, _)| c.clone()).collect();
    let read = |why: &str| refused(&format!("whose RETURNING is read{why}"));
    let list = returned_list(items, &qual, &cols, &read)?;
    let rows = select(stored_row(t, &cols, &sets, None, &read)?, target.clone(), pred);
    Ok(Some(select(list, as_relation(rows, &qual), None)))
}

/// The rows a `DELETE` in a binding returns, as the query that computes them: its `RETURNING` list
/// over the rows it deletes, as they were. `None` where it has no list.
fn delete_returns(cat: &Catalog, d: &Delete) -> Result<Option<Query>> {
    let Some(items) = d.returning.as_deref() else { return Ok(None) };
    let (from, filter, qual, cols) = deleted(cat, d)?;
    let read = |why: &str| refused(&format!("whose RETURNING is read{why}"));
    Ok(Some(select(returned_list(items, &qual, &cols, &read)?, from, filter)))
}

/// The rows a `DELETE` deletes: the relation and the filter of [`delete_to_select`], the name
/// the target answers to and its declared columns.
fn deleted(cat: &Catalog, d: &Delete) -> Result<(TableWithJoins, Option<Expr>, String, Vec<String>)> {
    let rows = delete_to_select(d)?;
    let target = delete_target(d)?;
    let name = target_name(target)?;
    let t = find_target(cat, name)
        .map(|i| &cat.tables[i])
        .ok_or_else(|| schema(format!("no declared schema for DELETE target {}", obj_name(name))))?;
    let cols: Vec<String> = t.cols[..t.n_declared].iter().map(|(c, _)| c.clone()).collect();
    let SetExpr::Select(s) = *rows.body else { unreachable!("delete_to_select writes a SELECT") };
    let SelectBody { mut from, selection, .. } = *s;
    Ok((from.pop().expect("delete_to_select reads one relation"), selection, target_qual(target)?, cols))
}

/// A query of one `SELECT` as the block it is.
fn block(q: Query) -> Block {
    let SetExpr::Select(s) = *q.body else { unreachable!("a goal's query is one SELECT") };
    let SelectBody { projection, mut from, selection, .. } = *s;
    (projection, from.pop().expect("a goal's query reads one relation"), selection)
}

/// How many columns the query `q` returns, where its text and the catalog say: `None` where they
/// do not. `bound` holds the bindings in scope, innermost last, each with its own width.
///
/// A select item is one column; `*` is the columns of every relation of the `FROM`, and `r.*`
/// those of `r`. A relation is a table the catalog declares, a binding, a subquery, or a join of
/// them that merges no columns (`USING` and `NATURAL` do, by rules this does not follow).
fn width(cat: &Catalog, q: &Query, bound: &[(String, Option<usize>)]) -> Option<usize> {
    if q.with.is_some() {
        return None;
    }
    body_width(cat, &q.body, bound)
}

fn body_width(cat: &Catalog, body: &SetExpr, bound: &[(String, Option<usize>)]) -> Option<usize> {
    match body {
        SetExpr::Query(q) => width(cat, q, bound),
        SetExpr::Values(v) => v.rows.first().map(|r| r.content.len()),
        // The branches of a set operation have one width, so either says it.
        SetExpr::SetOperation { left, right, .. } => {
            body_width(cat, left, bound).or_else(|| body_width(cat, right, bound))
        }
        SetExpr::Select(s) => {
            let plain = |o: &WildcardAdditionalOptions| *o == WildcardAdditionalOptions::default();
            let mut n = 0;
            for item in &s.projection {
                n += match item {
                    SelectItem::UnnamedExpr(_) | SelectItem::ExprWithAlias { .. } => 1,
                    SelectItem::Wildcard(o) if plain(o) => {
                        s.from.iter().map(|twj| joined_width(cat, twj, bound)).sum::<Option<usize>>()?
                    }
                    SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(name), o) if plain(o) => {
                        let [part] = name.0.as_slice() else { return None };
                        let qual = fold_ident(part.as_ident()?);
                        // `r.*` is the columns of `r` whatever the joins around it merge.
                        let mut factors = Vec::new();
                        for twj in &s.from {
                            using_factors(&twj.relation, &mut factors);
                            twj.joins.iter().for_each(|j| using_factors(&j.relation, &mut factors));
                        }
                        let named = factors.into_iter().find(|tf| factor_name(tf).as_deref() == Some(qual.as_str()))?;
                        factor_width(cat, named, bound)?
                    }
                    _ => return None,
                };
            }
            Some(n)
        }
        _ => None,
    }
}

/// The width of one item of a `FROM` list: its relation's and each joined one's.
fn joined_width(cat: &Catalog, twj: &TableWithJoins, bound: &[(String, Option<usize>)]) -> Option<usize> {
    let mut n = factor_width(cat, &twj.relation, bound)?;
    for join in &twj.joins {
        let on = match &join.join_operator {
            JoinOperator::Join(c)
            | JoinOperator::Inner(c)
            | JoinOperator::Left(c)
            | JoinOperator::LeftOuter(c)
            | JoinOperator::Right(c)
            | JoinOperator::RightOuter(c)
            | JoinOperator::FullOuter(c) => matches!(c, JoinConstraint::On(_) | JoinConstraint::None),
            JoinOperator::CrossJoin(c) => matches!(c, JoinConstraint::None),
            _ => false,
        };
        if !on {
            return None;
        }
        n += factor_width(cat, &join.relation, bound)?;
    }
    Some(n)
}

/// The width of one relation: a binding's, a declared table's, a subquery's.
fn factor_width(cat: &Catalog, tf: &TableFactor, bound: &[(String, Option<usize>)]) -> Option<usize> {
    match tf {
        TableFactor::Table { name, args: None, sample: None, .. } => {
            if let [part] = name.0.as_slice() {
                let bare = fold_ident(part.as_ident()?);
                if let Some((_, w)) = bound.iter().rev().find(|(b, _)| *b == bare) {
                    return *w;
                }
            }
            find_target(cat, name).map(|i| cat.tables[i].n_declared)
        }
        TableFactor::Derived { lateral: false, subquery, .. } => width(cat, subquery, bound),
        TableFactor::NestedJoin { table_with_joins, alias: None } => joined_width(cat, table_with_joins, bound),
        _ => None,
    }
}

/// The width of the statement's own query under its bindings, the one that writes being as wide
/// as the list it returns.
fn main_width(cat: &Catalog, s: &Side, returned: Option<&Query>) -> Option<usize> {
    let mut bound: Vec<(String, Option<usize>)> = Vec::new();
    for (k, binding) in s.with().cte_tables.iter().enumerate() {
        let w = match (k == s.at, returned) {
            (true, Some(rows)) => width(cat, rows, &[]),
            // A binding that returns nothing is no relation; a statement that names it is refused.
            (true, None) => None,
            (false, _) => width(cat, &binding.query, &bound),
        };
        bound.push((fold_ident(&binding.alias.name), w));
    }
    width(cat, &s.main(), &bound)
}

/// One side's two goals as a single query: the rows its binding leaves, and the rows the
/// statement returns, in the tagged `UNION ALL` of [`goal_blocks`].
///
/// ```text
/// WITH <the bindings, the one that writes as the rows it returns>
///           SELECT 0 AS q_goal, <the rows goal's columns>, NULL, …  FROM … WHERE …
/// UNION ALL SELECT 1 AS q_goal, NULL, …,                   q_result.* FROM (<the statement's query>) AS q_result
/// ```
///
/// `rows` is the first block and `n` its width; `wide` is the width of the statement's own query.
fn joined(s: &Side, rows: Block, n: usize, wide: usize, returned: Option<Query>) -> Query {
    let mut parsed = crate::parse::sql(&crate::DIALECT, &format!("SELECT {RESULT}.* FROM t"))
        .expect("the skeleton is a constant");
    let Some(Statement::Query(q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
    let SetExpr::Select(mut skeleton) = *q.body else { unreachable!("the skeleton is a SELECT") };
    let all = skeleton.projection.pop().expect("the skeleton's wildcard");
    let mut union = goal_blocks(rows, (vec![all], as_relation(s.main(), RESULT), None), n, wide);
    union.with = s.bindings(returned);
    union
}

/// Reduce a pair of queries each under a `WITH` one of whose bindings writes, to the queries
/// `which` asks for. `None` where no statement of the pair is one, and in a dialect whose
/// statements of this kind are not read (the pair is then refused where it was).
///
/// See the parent module's docs, "A binding that writes".
pub(super) fn reduce(cat: &Catalog, statements: &mut [Statement], which: Select) -> Result<Option<Reduced>> {
    if !dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false }) {
        return Ok(None);
    }
    if !statements.iter().any(holds) {
        return Ok(None);
    }
    // The pair's two statements: whatever is a query or writes.
    let pair: Vec<usize> = (0..statements.len())
        .filter(|&i| {
            matches!(&statements[i], Statement::Query(_) | Statement::Merge(_)) || super::is_dml(&statements[i])
        })
        .collect();
    // No pair at all is `collect_queries`'s to report.
    let [i, j] = pair[..] else { return Ok(None) };
    if !(holds(&statements[i]) && holds(&statements[j])) {
        return Err(refused("in one of the two queries only"));
    }
    no_default_keyword(&statements[i])?;
    no_default_keyword(&statements[j])?;
    // The parameters each statement names, for `update_pair`.
    let params = [named(&statements[i]), named(&statements[j])];
    let (a, b) = (side(&statements[i])?, side(&statements[j])?);

    // The rows the two bindings leave, compared as two statements of their kind are, and what
    // each returns to the query around it.
    let (rows_a, rows_b, mut stores, n, ret_a, ret_b) = match (a.writes, b.writes) {
        (Writes::Update(ua), Writes::Update(ub)) => {
            let (ret_a, ret_b) = (update_returns(cat, ua)?, update_returns(cat, ub)?);
            // The table each leaves is the goal of an `UPDATE` with no list: the lists are read
            // by the queries around them, and are no result of the pair's.
            let bare = |u: &Update| Update { returning: None, ..u.clone() };
            let (qa, qb, mut stored, assumed) =
                update_pair(cat, &bare(ua), &bare(ub), Select::Joined, [&params[0], &params[1]])?;
            if !assumed.is_empty() {
                return Err(refused("that is an UPDATE ... FROM whose SET may read the FROM list"));
            }
            // What each list reads again of the row its statement stores.
            for (stored, u) in stored.iter_mut().zip([ua, ub]) {
                stored.returned(&Reread::of_update(cat, u));
            }
            let n = stored[0].columns.len();
            (block(qa), block(qb), stored, n, ret_a, ret_b)
        }
        (Writes::Delete(da), Writes::Delete(db)) => {
            let read = |d: &Delete| -> Result<(Block, usize)> {
                let target = delete_target(d)?;
                let qual = target_qual(target)?;
                resolve_returning(d.returning.as_deref(), &delete_scope(cat, d, target)?)?;
                stamped(d.returning.as_deref(), "DELETE")?;
                check_using(cat, d, target, &qual)?;
                let (from, filter, qual, cols) = deleted(cat, d)?;
                let column = |c: &String| {
                    SelectItem::UnnamedExpr(Expr::CompoundIdentifier(vec![spelled(&qual), spelled(c)]))
                };
                Ok(((cols.iter().map(column).collect(), from, filter), cols.len()))
            };
            let ((block_a, n), (block_b, _)) = (read(da)?, read(db)?);
            same_target(delete_target(da)?, delete_target(db)?)?;
            no_trigger(cat, target_name(delete_target(da)?)?)?;
            let (ret_a, ret_b) = (delete_returns(cat, da)?, delete_returns(cat, db)?);
            (block_a, block_b, [Stores::default(), Stores::default()], n, ret_a, ret_b)
        }
        _ => return Err(refused("that is an UPDATE in one query and a DELETE in the other")),
    };
    // The list an `UPDATE`'s checks did not see, on the statement as it is written.
    for s in [&a, &b] {
        if let Writes::Update(u) = s.writes {
            resolve_returning(u.returning.as_deref(), &update_scope(cat, u))?;
            stamped(u.returning.as_deref(), "UPDATE")?;
        }
    }
    // A binding with no list is no relation, and Postgres refuses a statement that names it. Left
    // out of the bindings, its name would be read as a table's.
    for (s, returned) in [(&a, &ret_a), (&b, &ret_b)] {
        if returned.is_none() && s.read() {
            return Err(refused("with no RETURNING, under a statement that may name it"));
        }
    }
    let asked = |s: &Side, rows: Block, returned: Option<Query>| -> Result<Query> {
        match which {
            Select::Joined => {
                let wide = main_width(cat, s, returned.as_ref())
                    .ok_or_else(|| refused("under a query whose text does not say how many columns it returns"))?;
                Ok(joined(s, rows, n, wide, returned))
            }
            // The rows the binding leaves, under the bindings its statement can name.
            Select::Goal(0) => {
                let mut q = select(rows.0, rows.1, rows.2);
                q.with = s.before();
                Ok(q)
            }
            // The statement's own query, the binding being the rows it returns.
            Select::Goal(1) => {
                let mut q = s.main();
                q.with = s.bindings(returned);
                Ok(q)
            }
            Select::Goal(k) => Err(unsupported(format!("internal: goal {k} of a pair that states two"))),
        }
    };
    let (qa, qb) = (asked(&a, rows_a, ret_a)?, asked(&b, rows_b, ret_b)?);
    match which {
        // After the tag, and before the columns of the statement's own query, which store nothing.
        Select::Joined => {
            for stored in &mut stores {
                if stored.stores_any() {
                    stored.columns.insert(0, None);
                }
            }
        }
        Select::Goal(0) => {}
        Select::Goal(_) => stores = [Stores::default(), Stores::default()],
    }
    statements[i] = Statement::Query(Box::new(qa));
    statements[j] = Statement::Query(Box::new(qb));
    Ok(Some(Reduced { stores, goals: vec![GOAL_ROWS, GOAL_RESULT] }))
}

/// The statement of a binding of `st` that writes, where `st` is a query under one such binding:
/// what [`super::listed`] reads the lists of.
pub(super) fn written(st: &Statement) -> Option<&Statement> {
    let Statement::Query(q) = st else { return None };
    let with = q.with.as_ref()?;
    let [at] = writers(with)[..] else { return None };
    match &*with.cte_tables[at].query.body {
        SetExpr::Update(st) | SetExpr::Delete(st) | SetExpr::Insert(st) => Some(st),
        _ => None,
    }
}
