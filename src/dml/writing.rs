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
    no_default_keyword, no_trigger, resolve_returning, returned_list, same_target, select, set_map, spelled, stamped,
    stored_row, tagged_blocks, target_name, target_qual, update_pair, update_scope, using_factors, Block, Reduced,
    Reread, Select, Stores, GOAL_RESULT, GOAL_ROWS,
};
use crate::catalog::{obj_name, Catalog, Ctid};
use crate::dialect::{self, ByDialect};
use crate::params::named;
use crate::error::{schema, unsupported, FrontendError, Result};

/// The name the rows a statement returns answer to in the query that states every goal
/// ([`reduce`]). It is the alias of a derived table and of nothing inside it, so no name of the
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

/// The first thing in the statement `node`, any query and any binding of it included, that sees
/// a write of the statement's where the reduction reads the tables as they were.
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
fn seen<N: Visit>(node: &N) -> Option<Seen> {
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
    match node.visit(&mut Look) {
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

/// A statement that writes, in a binding or as the statement itself.
#[derive(Clone, Copy)]
enum Writes<'a> {
    Update(&'a Update),
    Delete(&'a Delete),
}

impl<'a> Writes<'a> {
    /// The table it writes, as it names it.
    fn target(self) -> Result<&'a TableWithJoins> {
        match self {
            Writes::Update(u) => Ok(&u.table),
            Writes::Delete(d) => delete_target(d),
        }
    }
}

/// One of a side's statements that write.
#[derive(Clone, Copy)]
struct Writer<'a> {
    /// The place of the binding it is, or `None` for the statement itself, which stands after
    /// every binding and can name each.
    at: Option<usize>,
    writes: Writes<'a>,
    /// The table it writes, by its place in the catalog.
    table: usize,
}

/// One side of the pair, read: its bindings, its statements that write in the order they are
/// written (the bindings, then the statement itself where it writes), and its own query where
/// it is one.
struct Side<'a> {
    st: &'a Statement,
    with: Option<&'a With>,
    writers: Vec<Writer<'a>>,
    query: Option<&'a Query>,
}

/// The refusal for a binding that writes, in one voice.
fn refused(why: &str) -> FrontendError {
    unsupported(format!("a data-modifying WITH binding {why}"))
}

/// Read one side, refusing every shape the reduction does not state.
fn side<'a>(cat: &Catalog, st: &'a Statement) -> Result<Side<'a>> {
    // The statement itself: a query, or an `UPDATE` or a `DELETE`, bare or under a `WITH`, which
    // the parser hangs on a query whose body the statement is (`super::as_delete`).
    let (with, own, query) = match st {
        Statement::Query(q) => match &*q.body {
            SetExpr::Update(Statement::Update(u)) => (q.with.as_ref(), Some(Writes::Update(u)), None),
            SetExpr::Delete(Statement::Delete(d)) => (q.with.as_ref(), Some(Writes::Delete(d)), None),
            body if writes(body) => return Err(refused("under a statement that is itself an INSERT or a MERGE")),
            _ => (q.with.as_ref(), None, Some(&**q)),
        },
        Statement::Update(u) => (None, Some(Writes::Update(u)), None),
        Statement::Delete(d) => (None, Some(Writes::Delete(d)), None),
        _ => return Err(refused("beside a statement that is no query, UPDATE or DELETE")),
    };
    // A recursive binding is a fixpoint, and one that writes beside it runs once all the same;
    // nothing here reads the two together.
    if with.is_some_and(|w| w.recursive) {
        return Err(refused("under WITH RECURSIVE"));
    }
    match seen(st) {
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
    let mut found: Vec<(Option<usize>, Writes<'a>)> = Vec::new();
    for (at, binding) in with.iter().flat_map(|w| w.cte_tables.iter()).enumerate() {
        let wrapper = &*binding.query;
        if !writes(&wrapper.body) {
            continue;
        }
        let bare = binding.from.is_none()
            && wrapper.with.is_none()
            && wrapper.order_by.is_none()
            && wrapper.limit_clause.is_none()
            && wrapper.fetch.is_none()
            && wrapper.locks.is_empty();
        if !bare {
            return Err(refused("under a clause of its own"));
        }
        found.push((
            Some(at),
            match &*wrapper.body {
                SetExpr::Update(Statement::Update(u)) => Writes::Update(u),
                SetExpr::Delete(Statement::Delete(d)) => Writes::Delete(d),
                SetExpr::Insert(_) => return Err(refused("that is an INSERT")),
                _ => return Err(refused("that is no UPDATE or DELETE")),
            },
        ));
    }
    found.extend(own.map(|own| (None, own)));
    let mut writers = Vec::new();
    for (at, writes) in found {
        let name = target_name(writes.target()?)?;
        let kind = match writes {
            Writes::Update(_) => "UPDATE",
            Writes::Delete(_) => "DELETE",
        };
        let table = find_target(cat, name)
            .ok_or_else(|| schema(format!("no declared schema for {kind} target {}", obj_name(name))))?;
        writers.push(Writer { at, writes, table });
    }
    let side = Side { st, with, writers, query };
    side.not_captured()?;
    side.apart(cat)?;
    Ok(side)
}

impl Side<'_> {
    /// Refuse a statement that writes where one of its names would be read as another relation
    /// once it is written as a query. Two rules of Postgres make such names:
    ///
    /// * **A binding is in scope after its own definition.** Inside the binding, a name it shares
    ///   with itself or with a later binding is the base table's:
    ///   `WITH t AS (DELETE FROM t RETURNING *) SELECT * FROM t` deletes from the table and reads
    ///   the binding. The query that states the rows the binding leaves stands in the statement's
    ///   main query, where every binding is in scope, and would read the name as the binding
    ///   there. So no relation the binding's statement names may be called as it is, or as a later
    ///   binding is. The statement itself stands after every binding, and names each as it is.
    /// * **The target of a statement that writes is a table, whatever is bound.** In
    ///   `WITH t AS (SELECT ..), w AS (UPDATE t SET .. RETURNING ..) ..` the `UPDATE` writes the
    ///   table `t` and every other `t` in it is the binding. As a query the target is one more
    ///   `FROM` item, which [`inline_ctes`][crate::normalize::inline_ctes] would replace by the
    ///   binding. So the target may be called as no binding of the `WITH` is, the earlier ones
    ///   included: what [`super::target_not_shadowed`] says of a statement that writes under a
    ///   `WITH` of its own.
    fn not_captured(&self) -> Result<()> {
        let Some(with) = self.with else { return Ok(()) };
        let names: Vec<String> = with.cte_tables.iter().map(|c| fold_ident(&c.alias.name)).collect();
        for w in &self.writers {
            let target = target_name(w.writes.target()?)?;
            // On the bare name, as `target_not_shadowed` compares: a schema qualifier on the target
            // is stripped later, and would not keep the two apart.
            if target.0.last().and_then(|p| p.as_ident()).is_some_and(|i| names.contains(&fold_ident(i))) {
                return Err(refused(match w.at {
                    Some(_) => "whose target is called as a binding of its WITH is",
                    None => "under a statement whose target is called as a binding of its WITH is",
                }));
            }
            let Some(at) = w.at else { continue };
            let later = &names[at..];
            // On the last part of each name, for the same reason: more than Postgres reads as one
            // name.
            let named = visit_relations(&*with.cte_tables[at].query, |name: &ObjectName| {
                match name.0.last().and_then(|p| p.as_ident()) {
                    Some(i) if later.contains(&fold_ident(i)) => ControlFlow::Break(()),
                    _ => ControlFlow::Continue(()),
                }
            });
            if named.is_break() {
                return Err(refused("that names a relation called as it is, or as a later binding of its WITH is"));
            }
        }
        Ok(())
    }

    /// Refuse a statement that may write one row twice, or whose writes may reach one another's
    /// rows: each of its statements that write is then read by itself, over the tables as they
    /// were, and what it leaves of its table is what the whole statement does (see the parent
    /// module's docs, "Several statements that write").
    ///
    /// * **One table written twice.** Which of two writes of one row stands is by rules this does
    ///   not read: the `DELETE` of a binding loses to the `UPDATE` of the statement itself, and of
    ///   two bindings the one the executor runs first writes the row and the other writes nothing.
    /// * **Two tables that may hold one row.** A partitioned table holds its partitions' rows and
    ///   a table those of the ones that inherit from it, and a view holds a table's. So where
    ///   more than one table is written, each is one the DDL creates and shows to keep its rows
    ///   in one heap of its own ([`Ctid::Key`]).
    /// * **A foreign key that acts.** `ON DELETE CASCADE` deletes the rows of another table,
    ///   `SET NULL` and `SET DEFAULT` write them, and so do the three `ON UPDATE`. Where two of
    ///   the written tables are at an end of such a key ([`Stated::acted`][crate::catalog::Stated]),
    ///   one statement's write may reach the other's rows, or both a third table's. A key that
    ///   refuses (`NO ACTION`, `RESTRICT`) writes nothing, and a statement that errors is outside
    ///   the claim.
    fn apart(&self, cat: &Catalog) -> Result<()> {
        for (k, w) in self.writers.iter().enumerate() {
            if self.writers[..k].iter().any(|v| v.table == w.table) {
                return Err(refused(
                    "beside another statement that writes the same table: one row may be written twice",
                ));
            }
        }
        if self.writers.len() < 2 {
            return Ok(());
        }
        for w in &self.writers {
            let t = &cat.tables[w.table];
            if t.ctid != Ctid::Key {
                return Err(refused(&format!(
                    "beside another statement that writes, on {}, which the DDL does not show to keep its rows in one \
                     heap of its own",
                    t.name
                )));
            }
        }
        if self.writers.iter().filter(|w| cat.tables[w.table].stated.acted).count() > 1 {
            return Err(refused(
                "beside another statement that writes, on tables a foreign key with an action may tie",
            ));
        }
        Ok(())
    }

    /// How many bindings the statement has.
    fn bound(&self) -> usize {
        self.with.map_or(0, |w| w.cte_tables.len())
    }

    /// Whether anything in the statement may name its binding at `at`: a relation of its name,
    /// wherever it stands. More than Postgres resolves to the binding, which costs a refusal
    /// where the binding returns nothing ([`reduce`]).
    fn reads(&self, at: usize) -> bool {
        let name = self.with.map(|w| fold_ident(&w.cte_tables[at].alias.name));
        visit_relations(self.st, |n: &ObjectName| match n.0.as_slice() {
            [part] if part.as_ident().map(fold_ident) == name => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        })
        .is_break()
    }

    /// The statement's first `upto` bindings, each one that writes read as the rows it returns,
    /// or left out where it returns none: queries like the others, which
    /// [`inline_ctes`][crate::normalize::inline_ctes] puts where the statement names them.
    /// `returned` is parallel to the side's statements that write.
    fn bindings(&self, upto: usize, returned: &[Option<Query>]) -> Option<With> {
        let mut with = self.with?.clone();
        with.cte_tables.truncate(upto);
        // From the last, so that the places before it stay where they are.
        for (w, rows) in self.writers.iter().zip(returned).rev() {
            let Some(at) = w.at.filter(|at| *at < upto) else { continue };
            match rows {
                Some(rows) => *with.cte_tables[at].query = rows.clone(),
                None => {
                    with.cte_tables.remove(at);
                }
            }
        }
        (!with.cte_tables.is_empty()).then_some(with)
    }

    /// The rows the statement returns, as a query with no bindings: its own query, or, where it
    /// writes itself, the rows its `RETURNING` returns. `None` where it returns none.
    fn result(&self, returned: &[Option<Query>]) -> Option<Query> {
        match self.query {
            Some(query) => {
                let mut main = query.clone();
                main.with = None;
                Some(main)
            }
            // The statement itself is the last of those that write.
            None => returned.last().cloned().flatten(),
        }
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
        return Err(refused("that is an UPDATE ... FROM whose SET or RETURNING may read the FROM list"));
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

/// The width of the rows a side returns (`result`, [`Side::result`]) under its bindings, each
/// one that writes being as wide as the list it returns.
fn result_width(cat: &Catalog, s: &Side, returned: &[Option<Query>], result: &Query) -> Option<usize> {
    let mut bound: Vec<(String, Option<usize>)> = Vec::new();
    for (k, binding) in s.with.iter().flat_map(|w| w.cte_tables.iter()).enumerate() {
        let w = match s.writers.iter().position(|w| w.at == Some(k)) {
            // A binding that returns nothing is no relation; a statement that names it is refused.
            Some(writer) => returned[writer].as_ref().and_then(|rows| width(cat, rows, &[])),
            None => width(cat, &binding.query, &bound),
        };
        bound.push((fold_ident(&binding.alias.name), w));
    }
    width(cat, result, &bound)
}

/// What one table the pair writes is to it: on each side the rows goal's block and what it
/// stores, the goal's width, and the rows each side's statement returns, where it returns any.
struct Part {
    rows: [Block; 2],
    stores: [Stores; 2],
    n: usize,
    returned: [Option<Query>; 2],
}

/// Read the two statements that write one table, one of each side, as two statements of their
/// kind are: the rows the two leave, with every check such a pair passes, and what each returns
/// to the statement around it.
fn part(cat: &Catalog, a: Writes, b: Writes, params: [&crate::params::Named; 2]) -> Result<Part> {
    match (a, b) {
        (Writes::Update(ua), Writes::Update(ub)) => {
            let returned = [update_returns(cat, ua)?, update_returns(cat, ub)?];
            // The table each leaves is the goal of an `UPDATE` with no list: the lists are read
            // by the statements around them, and are no result of the pair's.
            let bare = |u: &Update| Update { returning: None, ..u.clone() };
            let (qa, qb, mut stores, assumed) = update_pair(cat, &bare(ua), &bare(ub), Select::Joined, params)?;
            if !assumed.is_empty() {
                return Err(refused("that is an UPDATE ... FROM whose SET or RETURNING may read the FROM list"));
            }
            for (stored, u) in stores.iter_mut().zip([ua, ub]) {
                // What each list reads again of the row its statement stores.
                stored.returned(&Reread::of_update(cat, u));
                // The list an `UPDATE`'s checks did not see, on the statement as it is written.
                resolve_returning(u.returning.as_deref(), &update_scope(cat, u))?;
                stamped(u.returning.as_deref(), "UPDATE")?;
            }
            let n = stores[0].columns.len();
            Ok(Part { rows: [block(qa), block(qb)], stores, n, returned })
        }
        (Writes::Delete(da), Writes::Delete(db)) => {
            let read = |d: &Delete| -> Result<(Block, usize)> {
                let target = delete_target(d)?;
                let qual = target_qual(target)?;
                resolve_returning(d.returning.as_deref(), &delete_scope(cat, d, target)?)?;
                stamped(d.returning.as_deref(), "DELETE")?;
                check_using(cat, d, target, &qual)?;
                let (from, filter, qual, cols) = deleted(cat, d)?;
                let column =
                    |c: &String| SelectItem::UnnamedExpr(Expr::CompoundIdentifier(vec![spelled(&qual), spelled(c)]));
                Ok(((cols.iter().map(column).collect(), from, filter), cols.len()))
            };
            let ((rows_a, n), (rows_b, _)) = (read(da)?, read(db)?);
            same_target(delete_target(da)?, delete_target(db)?)?;
            no_trigger(cat, target_name(delete_target(da)?)?)?;
            let returned = [delete_returns(cat, da)?, delete_returns(cat, db)?];
            Ok(Part { rows: [rows_a, rows_b], stores: [Stores::default(), Stores::default()], n, returned })
        }
        _ => Err(refused("that is an UPDATE in one statement and a DELETE of the same table in the other")),
    }
}

/// Reduce a pair of statements of which one at least is under a `WITH` binding that writes, to
/// the queries `which` asks for. `None` where no statement of the pair is one, and in a dialect
/// whose statements of this kind are not read (the pair is then refused where it was).
///
/// See the parent module's docs, "A binding that writes" and "Several statements that write".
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
    no_default_keyword(&statements[i])?;
    no_default_keyword(&statements[j])?;
    // The parameters each statement names, for `update_pair`.
    let params = [named(&statements[i]), named(&statements[j])];
    let (a, b) = (side(cat, &statements[i])?, side(cat, &statements[j])?);

    // The two statements write the same tables, and each table by statements of one kind: a goal
    // for each, in the order the first statement writes them.
    let written = |s: &Side| {
        let mut tables: Vec<usize> = s.writers.iter().map(|w| w.table).collect();
        tables.sort_unstable();
        tables
    };
    if written(&a) != written(&b) {
        return Err(refused("in a pair whose two statements do not write the same tables"));
    }
    // For each goal, the place of the second statement's writer among its own.
    let theirs: Vec<usize> = a
        .writers
        .iter()
        .map(|w| b.writers.iter().position(|v| v.table == w.table).expect("the two write the same tables"))
        .collect();
    let mut parts: Vec<Part> = Vec::new();
    for (w, &k) in a.writers.iter().zip(&theirs) {
        parts.push(part(cat, w.writes, b.writers[k].writes, [&params[0], &params[1]])?);
    }
    // What each side's statements return, parallel to its own writers.
    let ret_a: Vec<Option<Query>> = parts.iter().map(|p| p.returned[0].clone()).collect();
    let mut ret_b: Vec<Option<Query>> = vec![None; b.writers.len()];
    for (p, &k) in parts.iter().zip(&theirs) {
        ret_b[k] = p.returned[1].clone();
    }
    // A binding with no list is no relation, and Postgres refuses a statement that names it. Left
    // out of the bindings, its name would be read as a table's.
    for (s, returned) in [(&a, &ret_a), (&b, &ret_b)] {
        for (w, rows) in s.writers.iter().zip(returned) {
            if w.at.is_some_and(|at| rows.is_none() && s.reads(at)) {
                return Err(refused("with no RETURNING, under a statement that may name it"));
            }
        }
    }
    // The rows each statement returns: both, or neither.
    let (res_a, res_b) = (a.result(&ret_a), b.result(&ret_b));
    if res_a.is_some() != res_b.is_some() {
        return Err(refused("in a pair of which one statement returns rows and the other returns none"));
    }
    let mut goals: Vec<String> = match parts.len() {
        1 => vec![GOAL_ROWS.to_string()],
        _ => a.writers.iter().map(|w| format!("{GOAL_ROWS}:{}", cat.tables[w.table].name)).collect(),
    };
    if res_a.is_some() {
        goals.push(GOAL_RESULT.to_string());
    }
    // A pair of one goal names none, and no statement read here is one: where one table is
    // written and nothing returned, no binding writes.
    if goals.len() < 2 {
        return Err(unsupported("internal: a pair under a binding that writes that states one goal"));
    }

    let stated = |s: &Side, at: usize, returned: &[Option<Query>], result: Option<&Query>| -> Result<Query> {
        // The place of the side's writer for each goal.
        let writer = |k: usize| if at == 0 { k } else { theirs[k] };
        match which {
            Select::Joined => {
                let mut blocks: Vec<(Block, usize)> = parts.iter().map(|p| (p.rows[at].clone(), p.n)).collect();
                if let Some(result) = result {
                    let wide = result_width(cat, s, returned, result)
                        .ok_or_else(|| refused("under a query whose text does not say how many columns it returns"))?;
                    blocks.push(((vec![all_of(RESULT)], as_relation(result.clone(), RESULT), None), wide));
                }
                let mut union = tagged_blocks(blocks);
                union.with = s.bindings(s.bound(), returned);
                Ok(union)
            }
            // The rows one of its statements leaves, under the bindings that statement can name.
            Select::Goal(k) if k < parts.len() => {
                let (items, from, filter) = parts[k].rows[at].clone();
                let mut q = select(items, from, filter);
                q.with = s.bindings(s.writers[writer(k)].at.unwrap_or(s.bound()), returned);
                Ok(q)
            }
            // The rows the statement returns, each binding that writes being the rows it returns.
            Select::Goal(k) => match result {
                Some(result) if k == parts.len() => {
                    let mut q = result.clone();
                    q.with = s.bindings(s.bound(), returned);
                    Ok(q)
                }
                _ => Err(unsupported(format!("internal: goal {k} of a pair that states {}", goals.len()))),
            },
        }
    };
    let qa = stated(&a, 0, &ret_a, res_a.as_ref())?;
    let qb = stated(&b, 1, &ret_b, res_b.as_ref())?;
    let stores = match which {
        // After the tag, each goal's columns in turn; the rows a statement returns store nothing.
        Select::Joined => [0, 1].map(|at| {
            if !parts.iter().any(|p| p.stores[at].stores_any()) {
                return Stores::default();
            }
            let mut columns = vec![None];
            for p in &parts {
                columns.extend((0..p.n).map(|k| p.stores[at].columns.get(k).cloned().flatten()));
            }
            Stores { columns, insert: false, conflict: parts.iter().any(|p| p.stores[at].conflict) }
        }),
        Select::Goal(k) => match parts.get(k) {
            Some(part) => part.stores.clone(),
            None => [Stores::default(), Stores::default()],
        },
    };
    statements[i] = Statement::Query(Box::new(qa));
    statements[j] = Statement::Query(Box::new(qb));
    Ok(Some(Reduced { stores, goals }))
}

/// The select item `name.*`.
fn all_of(name: &str) -> SelectItem {
    let mut parsed =
        crate::parse::sql(&crate::DIALECT, &format!("SELECT {name}.* FROM t")).expect("the skeleton is a constant");
    let Some(Statement::Query(q)) = parsed.pop() else { unreachable!("the skeleton is one query") };
    let SetExpr::Select(mut skeleton) = *q.body else { unreachable!("the skeleton is a SELECT") };
    skeleton.projection.pop().expect("the skeleton's wildcard")
}

/// The statements of the bindings of `st` that write, where `st` is a statement under a `WITH`:
/// what [`super::listed`] reads the lists of.
pub(super) fn written(st: &Statement) -> Vec<&Statement> {
    let Statement::Query(q) = st else { return Vec::new() };
    let Some(with) = q.with.as_ref() else { return Vec::new() };
    with.cte_tables
        .iter()
        .filter_map(|binding| match &*binding.query.body {
            SetExpr::Update(st) | SetExpr::Delete(st) | SetExpr::Insert(st) => Some(st),
            _ => None,
        })
        .collect()
}
