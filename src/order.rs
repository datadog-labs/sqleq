// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The order the two queries of a pair return their rows in: what the frontend finds about it
//! (#474).
//!
//! A plan says which rows a query returns and not in which order: every prover compares two bags,
//! and the fuzzer two multisets. A query that ends in an `ORDER BY` returns a list, and two queries
//! that return one bag can return two lists. `SELECT a FROM t ORDER BY a` and `SELECT a FROM t ORDER
//! BY a DESC` lower to one plan. So the frontend says, once for the pair, whether the two lists are
//! ordered alike, and whatever reports a verdict on the pair reads that finding
//! (`sqleq-check`, [`crate::check`]): a proof of a pair whose order is not shown the same is a
//! proof of the rows only.
//!
//! # A query's final ordering
//!
//! The `ORDER BY` of the outermost query, or, where that query has none and is another in
//! parentheses, of the one in the parentheses ([`owner`]). It is the last thing the query does to
//! its rows, with or without a `LIMIT` after it. An `ORDER BY` further in (a subquery's, a derived
//! table's, a branch of a set operation's) is not one: SQL promises the client nothing of it, and
//! what the queries above it can read of it the lowering refuses or keeps
//! (`lower::apply_pagination`). A pair of `DELETE`s, `UPDATE`s or `INSERT`s returns no list, and
//! has none.
//!
//! The clause is taken aside before the two rewrites that drop it
//! (`normalize::strip_identical_pagination`, `normalize::strip_dead_order_by`), so the trees
//! those rewrites leave, and the plan lowered from them, are what they were before anything read
//! the order ([`aside`]).
//!
//! # The finding
//!
//! [`compare`] reads the two orderings key by key, in clause order. A key is the output column it
//! sorts by, where it is one ([`Key::at`]), with its direction and where it puts NULLs
//! ([`Key::ord`]).
//!
//! * Neither query has a final ordering: no finding (`None`), and the plan has no `order` field.
//! * [`Order::Same`]: the two orderings have the same keys, in the same order: each pair of keys
//!   sorts by one output position, in one direction, with NULLs at one end, on a column of one
//!   type. A proof says the two results hold the same rows, column for column, so sorting both by
//!   the same columns gives two lists that differ at most in the places of rows that tie on every
//!   key, which no `ORDER BY` settles. A key that is no output column is the other's where the
//!   two queries are one tree but for their final orderings and the two keys are one expression:
//!   the same expression over the same query is the same value on every row. One that calls a
//!   function whose value differs from call to call is not ([`volatile`]): `ORDER BY random()`
//!   is the order of one query only where the two are one query, final orderings and all.
//! * [`Order::Keys`]: the two orderings pair off key for key in the same way, in direction and
//!   NULLs, and of some pair a key is a value its query does not return, which reading the two
//!   queries does not show to be the other key's. That is left to the provers: the pair is
//!   lowered with the two values of each such pair of keys as one more column of each query,
//!   after its own (`lower::lower_query_keyed`), and the plan's `order.added` says how many. A
//!   proof of that plan says the two results hold the same rows with the same values of those
//!   keys, so the two lists differ at most in the places of rows that tie on every key, as under
//!   [`Order::Same`]. A plan that is not proved says nothing of the rows alone, which nothing
//!   then compared. Only a key its query's select list can take is added: one of a plain select
//!   (no `DISTINCT`, no grouping, no set operation) that lowers there, of the type the other key
//!   has. Where the pair with the keys does not lower, or a check refuses it that passes the
//!   pair without them, the plan is the pair's own and the finding [`Unordered::NotCompared`].
//! * [`Order::Unordered`] otherwise, with the reason: one query ends in an `ORDER BY` and the
//!   other in none ([`Unordered::OneSide`]); both do, and the two orderings differ in a key's
//!   column, its direction, its NULLs or the number of keys ([`Unordered::Differs`]); both do, and
//!   the frontend did not compare them ([`Unordered::NotCompared`]): a key no returned column
//!   holds and the select list cannot take, a key it does not read, one column of two types, or
//!   a string under two collations it cannot tell apart.
//!
//! A key that orders nothing is no key (`lower::DeadKeys`): `ORDER BY tenant, id` under `WHERE
//! tenant = $1` is `ORDER BY id`. So an ordering whose every key orders nothing is no ordering,
//! and a query with one beside a query with none is [`Order::Same`]. Beside a query that ends in
//! an `ORDER BY` of its own it is one ordering of two that differ, unless the two are the same as
//! written: two orderings that sort the same columns the same way are one, whatever in them
//! orders nothing, so they are compared as written first and without those keys after.
//!
//! [`Unordered::OneSide`] is said by the text alone: exactly one of the two queries ends in an
//! `ORDER BY`. A reader that compares two results in order only where both queries end in one
//! (the benchmark suite's rule, `bench/suite`) compares no order there, and does wherever the
//! reason is another.
//!
//! # The columns a query sorts by
//!
//! Beside the finding, the plan's `order` field names the returned columns each query's final
//! ordering leads with ([`SortKeys`], under `sorted`), for a tool that runs the two queries and can
//! then look at the two lists it gets: `sqleq-fuzz` checks that the other query's rows hold the
//! same values in those columns, place by place ([`Orderings`]). No prover reads them.

use std::cell::Cell;

use serde_json::{json, Value};
use sqlparser::ast::{Expr, OrderBy, OrderByKind, Query, SetExpr};
use sqlparser::keywords::Keyword;
use sqlparser::tokenizer::{Token, Tokenizer};

/// What the frontend finds about the order of the two queries' rows, where at least one of them
/// ends in an `ORDER BY`. See the module docs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    /// The two queries order their rows alike: a proof of the pair's plan is a proof of the two
    /// lists, up to rows that tie on every key.
    Same,
    /// The two queries order their rows by keys that pair off, some of them values a query does
    /// not return: the plan carries those as columns after each query's own, so a proof of it is
    /// a proof of the two lists as [`Order::Same`]'s is. See the module docs.
    Keys,
    /// The frontend does not show the two orders the same: a proof of the pair's plan is a proof
    /// of the rows, and says nothing of their order.
    Unordered(Unordered),
}

/// Why an order is [`Order::Unordered`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unordered {
    /// One query ends in an `ORDER BY`, which orders its rows or which the frontend did not read,
    /// and the other ends in none.
    OneSide,
    /// Both do, and the two orderings differ: in a key's column, direction or NULLs placement, or
    /// in how many keys there are.
    Differs,
    /// Both do, and the frontend did not compare them: a key is not a column the query returns, or
    /// is one it does not read.
    NotCompared,
}

impl Unordered {
    /// The reason as a plan, a report and a note spell it.
    pub fn name(self) -> &'static str {
        match self {
            Unordered::OneSide => "one-side",
            Unordered::Differs => "differs",
            Unordered::NotCompared => "not-compared",
        }
    }

    fn parse(name: &str) -> Option<Unordered> {
        [Unordered::OneSide, Unordered::Differs, Unordered::NotCompared].into_iter().find(|r| r.name() == name)
    }
}

/// The line `sqleq-frontend` writes to stderr, after [`crate::REFLEXIVE_NOTE`], of a refused pair
/// whose two sides normalize to one query but for final orderings it does not show the same; the
/// reason follows in parentheses. See [`Order::note`].
const UNORDERED_NOTE: &str = "order: unordered";

/// The line that says the frontend shows the two orders the same ([`Order::line`]). The frontend
/// itself never writes it: a pair it refuses with nothing to say of its order gets no line.
const SAME_NOTE: &str = "order: same";

/// The line that says the plan carries the keys the two queries sort by ([`Order::Keys`]), as
/// [`SAME_NOTE`] says they are the same.
const KEYS_NOTE: &str = "order: keys";

impl Order {
    /// The finding as a plan's `order.finding` spells it.
    pub fn finding(self) -> &'static str {
        match self {
            Order::Same => "same",
            Order::Keys => "keys",
            Order::Unordered(_) => "unordered",
        }
    }

    /// The reason of an [`Order::Unordered`].
    pub fn reason(self) -> Option<Unordered> {
        match self {
            Order::Same | Order::Keys => None,
            Order::Unordered(why) => Some(why),
        }
    }

    /// The plan's top-level `order` field.
    pub fn to_json(self) -> Value {
        match self {
            Order::Same | Order::Keys => json!({ "finding": self.finding() }),
            Order::Unordered(why) => json!({ "finding": self.finding(), "reason": why.name() }),
        }
    }

    /// The finding a plan carries in its top-level `order` field: `None` of a plan with none,
    /// whose queries end in no `ORDER BY`. A field this cannot read is an order that was not
    /// compared, never one that is the same.
    pub fn of_plan(plan: &Value) -> Option<Order> {
        let field = plan.get("order")?;
        let reason = field.get("reason").and_then(Value::as_str).and_then(Unordered::parse);
        Some(match field.get("finding").and_then(Value::as_str) {
            Some("same") => Order::Same,
            Some("keys") => Order::Keys,
            _ => Order::Unordered(reason.unwrap_or(Unordered::NotCompared)),
        })
    }

    /// The line that says an order is unordered where there is no plan to say it: `None` of
    /// [`Order::Same`] and [`Order::Keys`], which need no line.
    pub fn note(self) -> Option<String> {
        self.reason().map(|why| format!("{UNORDERED_NOTE} ({})", why.name()))
    }

    /// The finding as one line, whichever it is: [`Order::note`], `order: same` or `order: keys`.
    /// For a tool that reports a difference in the order of a pair's rows (`sqleq-fuzz`), where
    /// that the frontend had shown the two orders the same is as much to the point as that it
    /// had not.
    pub fn line(self) -> String {
        self.note().unwrap_or_else(|| if self == Order::Keys { KEYS_NOTE } else { SAME_NOTE }.to_string())
    }

    /// The finding a line of [`Order::note`] or of [`Order::line`] states, if `line` is one.
    pub fn of_note(line: &str) -> Option<Order> {
        if line.trim() == SAME_NOTE {
            return Some(Order::Same);
        }
        if line.trim() == KEYS_NOTE {
            return Some(Order::Keys);
        }
        let reason = line.trim().strip_prefix(UNORDERED_NOTE)?.trim().strip_prefix('(')?.strip_suffix(')')?;
        Some(Order::Unordered(Unordered::parse(reason).unwrap_or(Unordered::NotCompared)))
    }
}

/// The returned columns one query's final ordering sorts by first: what a tool that runs the pair
/// reads the query's list by ([`Orderings`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SortKeys {
    /// The keys the ordering leads with that are columns the query returns, as positions from 0,
    /// in clause order: every key up to the first that no returned column was found to hold. A
    /// list sorted by `a, b, c` is sorted by `a, b`, so what is left out weakens nothing said of
    /// these.
    pub columns: Vec<usize>,
    /// How many columns the query returns, as the frontend lowered it. A result of another width
    /// is not the result the positions were read against.
    pub width: usize,
}

impl SortKeys {
    /// The leading keys of `side` that are returned columns of a query of `width` columns: `None`
    /// of a query with no final ordering, of one that was not read, and of one whose first key no
    /// returned column holds.
    pub(crate) fn of(side: &Side, width: usize) -> Option<SortKeys> {
        let Side::Keys(keys) = side else { return None };
        let columns: Vec<usize> = keys.iter().map_while(|k| k.at).collect();
        (!columns.is_empty() && columns.iter().all(|&i| i < width)).then_some(SortKeys { columns, width })
    }

    fn to_json(&self) -> Value {
        json!({ "columns": self.columns, "of": self.width })
    }

    fn of_json(v: &Value) -> Option<SortKeys> {
        let columns: Vec<usize> =
            v.get("columns")?.as_array()?.iter().map(|i| i.as_u64().map(|i| i as usize)).collect::<Option<_>>()?;
        let width = v.get("of")?.as_u64()? as usize;
        (!columns.is_empty() && columns.iter().all(|&i| i < width)).then_some(SortKeys { columns, width })
    }
}

/// The finding about a pair's order, and the columns each of its two queries sorts by: all a tool
/// that runs the pair needs to compare the two lists it gets, and not only the two bags
/// (`sqleq-fuzz`, the `fuzz` module).
///
/// A query that ends in `ORDER BY a, b` returns a list sorted by those two columns, whatever the
/// database, and every list it can return holds the same values of `a` and `b` at each place: two
/// rows change places only where they tie on both. So where the other query returned the same
/// rows with another value of `a` or `b` at some place, it returned a list this one never does.
/// That needs each key's column and nothing else of it: the direction, the NULLs and the
/// collation are the database's to apply, and it has.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Orderings {
    /// What the frontend finds about the two orders.
    pub order: Order,
    /// Each query's sort columns, in the pair's order.
    pub sorted: [Option<SortKeys>; 2],
    /// How many columns each query of the plan has after its own, which hold the values it sorts
    /// by ([`Order::Keys`]): 0 under any other finding. The positions and the width in `sorted`
    /// are of the query's own columns, which come first.
    pub added: usize,
}

impl Orderings {
    /// A finding with no sort columns read: for a pair that has no plan.
    pub(crate) fn unread(order: Order) -> Orderings {
        Orderings { order, sorted: [None, None], added: 0 }
    }

    /// The plan's top-level `order` field: [`Order::to_json`], under `added` the number of key
    /// columns of an [`Order::Keys`] plan, and under `sorted` each query's [`SortKeys`] (`null`
    /// of a query with none), where either has any.
    pub fn to_json(&self) -> Value {
        let mut field = self.order.to_json();
        if self.order == Order::Keys {
            field["added"] = json!(self.added);
        }
        if self.sorted.iter().any(Option::is_some) {
            field["sorted"] = Value::Array(self.sorted.iter().map(|k| k.as_ref().map_or(Value::Null, SortKeys::to_json)).collect());
        }
        field
    }

    /// What a plan's `order` field says: `None` of a plan with none. Sort columns this cannot read
    /// are none.
    pub fn of_plan(plan: &Value) -> Option<Orderings> {
        let order = Order::of_plan(plan)?;
        let side = |i: usize| plan["order"].get("sorted").and_then(|k| k.get(i)).and_then(SortKeys::of_json);
        let added = plan["order"].get("added").and_then(Value::as_u64).filter(|_| order == Order::Keys).unwrap_or(0);
        Some(Orderings { order, sorted: [side(0), side(1)], added: added as usize })
    }

    /// [`Orderings::of_plan`] for a tool that runs the pair on a database: of a plan lowered
    /// against `source`, with the sort columns only where that catalog holds the tables as they
    /// are declared.
    ///
    /// A catalog inferred from the pair's own text ([`crate::CatalogSource::Inferred`]) gives a
    /// table the columns the pair names and no others, in an order of its own. A `SELECT *` there
    /// is not the `*` the database returns: it may be as wide, with the sort column at another
    /// place. So the finding stands, which is about the two queries, and the positions are not
    /// handed on.
    pub(crate) fn of_lowered(plan: &Value, source: crate::CatalogSource) -> Option<Orderings> {
        let found = Orderings::of_plan(plan)?;
        Some(match source {
            crate::CatalogSource::Inferred => Orderings::unread(found.order),
            crate::CatalogSource::Declared | crate::CatalogSource::InferredSeeded => found,
        })
    }
}

thread_local! {
    static KEYED: Cell<bool> = const { Cell::new(true) };
}

/// Whether the lowering this thread is in puts into a plan the sort keys no returned column
/// holds ([`Order::Keys`]): it does, outside [`rows_alone`].
pub(crate) fn keyed() -> bool {
    KEYED.with(Cell::get)
}

/// What [`rows_alone`] hands back: plans carry sort keys again when it is dropped.
pub struct RowsAlone(bool);

impl Drop for RowsAlone {
    fn drop(&mut self) {
        KEYED.with(|c| c.set(self.0));
    }
}

/// Until the value returned is dropped, every pair this thread lowers is lowered as its rows
/// alone: no sort key is added to a plan, and a pair whose order would be [`Order::Keys`] is
/// [`Unordered::NotCompared`], with the plan it had before any key was read. For a caller that
/// compares no order (`sqleq-check --order ignore`), to whom the keys are columns to prove for
/// nothing.
#[must_use = "plans carry sort keys again when this is dropped"]
pub fn rows_alone() -> RowsAlone {
    RowsAlone(KEYED.with(|c| c.replace(false)))
}

/// Whether `q` has an `ORDER BY` with a key in it.
fn ordered(q: &Query) -> bool {
    q.order_by.as_ref().is_some_and(|o| !matches!(&o.kind, OrderByKind::Expressions(keys) if keys.is_empty()))
}

/// The query whose `ORDER BY` is `q`'s final ordering, and how many pairs of parentheses down it
/// is: `q` itself, or, where `q` has none and its body is a query in parentheses, that one's.
/// PostgreSQL rejects an `ORDER BY` both inside and outside the parentheses, so there is at most
/// one to find.
pub(crate) fn owner(q: &Query) -> Option<(&Query, usize)> {
    let (mut q, mut depth) = (q, 0);
    loop {
        if ordered(q) {
            return Some((q, depth));
        }
        match q.body.as_ref() {
            SetExpr::Query(inner) => (q, depth) = (inner, depth + 1),
            _ => return None,
        }
    }
}

/// Put `taken`, the final ordering [`aside`] read off `q`, back where a rewrite has dropped it
/// since. A query that still has one there keeps it, and one whose parentheses are gone gets none.
pub(crate) fn restore(q: &mut Query, taken: &Final) {
    let mut q = q;
    for _ in 0..taken.depth {
        match q.body.as_mut() {
            SetExpr::Query(inner) => q = inner,
            _ => return,
        }
    }
    if q.order_by.is_none() {
        q.order_by = Some(taken.clause.clone());
    }
}

/// `q` without its final ordering.
fn unordered(q: &Query) -> Query {
    fn strip(q: &mut Query) {
        if ordered(q) {
            q.order_by = None;
        } else if let SetExpr::Query(inner) = q.body.as_mut() {
            strip(inner);
        }
    }
    let mut q = q.clone();
    strip(&mut q);
    q
}

/// One query's final ordering, as it was written.
#[derive(Clone, Debug)]
pub(crate) struct Final {
    /// The clause.
    pub clause: OrderBy,
    /// How many pairs of parentheses the query that carries it is inside the outermost one
    /// ([`owner`]).
    pub depth: usize,
    /// For each key, the select item it sorts by as far as the text says
    /// (`normalize::order_key_positions`): a position, a name the select list gives, or an item
    /// written as the key. `None` of a key the text does not place, and of every key of a select
    /// list with a `*`, whose positions only the lowering knows.
    pub written: Vec<Option<usize>>,
}

/// The two queries' final orderings, taken aside. See the module docs.
#[derive(Clone, Debug, Default)]
pub(crate) struct Aside {
    /// Each query's, in order: `None` of a query that ends in no `ORDER BY`.
    pub sides: [Option<Final>; 2],
    /// Whether the two queries are one tree but for their final orderings.
    pub one_body: bool,
    /// Whether the two queries are one tree with them: one query, ordered as itself.
    pub one_query: bool,
}

impl Aside {
    /// Whether neither query has a final ordering.
    pub fn is_empty(&self) -> bool {
        self.sides.iter().all(Option::is_none)
    }
}

/// The final orderings of a pair of queries. Anything but a pair has none.
pub(crate) fn aside(queries: &[Query]) -> Aside {
    let [a, b] = queries else { return Aside::default() };
    let side = |q: &Query| {
        let (owner, depth) = owner(q)?;
        let clause = owner.order_by.clone()?;
        let keys = match &clause.kind {
            OrderByKind::Expressions(keys) => keys.len(),
            OrderByKind::All(_) => 0,
        };
        let written = crate::normalize::order_key_positions(owner).unwrap_or_else(|| vec![None; keys]);
        Some(Final { clause, depth, written })
    };
    let sides = [side(a), side(b)];
    if sides.iter().all(Option::is_none) {
        return Aside::default();
    }
    Aside { sides, one_body: unordered(a) == unordered(b), one_query: a == b }
}

/// Whether a key, as written, calls a function whose value differs from one call to the next
/// (`VOLATILE_FUNCTIONS`), anywhere in it: such a key is no one value of a row, so two queries
/// that sort by it are not shown to sort alike, though they spell it alike. The lowering refuses
/// every such call, so no plan carries one; this is for a key nothing lowers.
///
/// The names are PostgreSQL's. In the MySQL dialect every key is lowered, and the dialect reads
/// its functions from a list with no such function on it (`RAND`, `UUID`, `SYSDATE` and their
/// kin are refused, and the pair with them), so there no pair reaches this with one. A function
/// of that kind added to the dialect's list has to be known here first; `tests/final_order.rs`
/// and the pinned pair `tests/pairs-mysql/refusals/order_by_a_volatile_call.sql` fail on the day.
fn volatile(key: &Expr) -> bool {
    crate::calls(key, &crate::lower::is_volatile)
}

/// One key of a final ordering, as far as it was resolved.
#[derive(Clone, Debug)]
pub(crate) struct Key<'a> {
    /// The output column the key sorts by, as a position: `None` of a key no returned column was
    /// found to hold.
    pub at: Option<usize>,
    /// That column's type, as the lowering names it.
    pub ty: Option<String>,
    /// The key's direction and where it puts NULLs, defaults resolved (`lower::ord_string`).
    pub ord: String,
    /// The key as written.
    pub expr: &'a Expr,
    /// Whether the key orders nothing in its own query (`lower::DeadKeys`).
    pub dead: bool,
    /// The type of the key's value, where no returned column holds it and the query's select
    /// list can take it as one more item (`lower::final_order`): `None` of any other key.
    pub add: Option<String>,
}

impl Key<'_> {
    /// The type the key's value has as a column after its query's own: the returned column's it
    /// sorts by, which is then there twice, or the value's the select list can take.
    fn column(&self) -> Option<&str> {
        match self.at {
            Some(_) => self.ty.as_deref(),
            None => self.add.as_deref(),
        }
    }
}

/// What [`compare`] finds of two final orderings.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Found {
    /// The finding.
    pub order: Order,
    /// Under [`Order::Keys`], the keys whose values the plan is to carry: for each query, in the
    /// pair's order, their places among its keys ([`Side::Keys`]), the n-th of one paired with
    /// the n-th of the other. Empty under any other finding.
    pub add: [Vec<usize>; 2],
}

impl Found {
    fn of(order: Order) -> Found {
        Found { order, add: [Vec::new(), Vec::new()] }
    }
}

/// One query's final ordering, resolved.
#[derive(Clone, Debug)]
pub(crate) enum Side<'a> {
    /// The query ends in no `ORDER BY`.
    None,
    /// Its keys, in clause order, those that order nothing among them ([`Key::dead`]).
    Keys(Vec<Key<'a>>),
    /// It ends in one that was not read: `ORDER BY … USING`, a position outside the select list, a
    /// name two output columns have.
    Unread,
}

/// The finding for two final orderings, `sides`, resolved from the clauses `taken`. `varies` says
/// that a column the pair reads declares a collation (`collation::varies`): two columns of equal
/// strings may then sort in two orders, and which collation an output column sorts under is not
/// followed. See the module docs.
pub(crate) fn compare(sides: [&Side; 2], taken: &Aside, varies: bool) -> Option<Found> {
    fn keys<'s, 'k>(side: &'s Side<'k>) -> Option<&'s [Key<'k>]> {
        match side {
            Side::None => Some(&[]),
            Side::Keys(keys) => Some(keys),
            Side::Unread => None,
        }
    }
    if taken.is_empty() {
        return None;
    }
    // One query is ordered as itself, read or not.
    if taken.one_query {
        return Some(Found::of(Order::Same));
    }
    let one_body = taken.one_body;
    // An `ORDER BY` on one side only: the other query returns its rows in no order of its own, so
    // the two lists are one only where that `ORDER BY` orders nothing.
    let written = [taken.sides[0].is_some(), taken.sides[1].is_some()];
    if written[0] != written[1] {
        let ordered = if written[0] { sides[0] } else { sides[1] };
        return Some(Found::of(match keys(ordered) {
            Some(keys) if keys.iter().all(|k| k.dead) => Order::Same,
            _ => Order::Unordered(Unordered::OneSide),
        }));
    }
    let (Some(a), Some(b)) = (keys(sides[0]), keys(sides[1])) else {
        return Some(Found::of(Order::Unordered(Unordered::NotCompared)));
    };
    // Two lists of keys, each key with its place in its query's clause, key for key.
    let key_for_key = |a: &[(usize, &Key)], b: &[(usize, &Key)]| {
        if a.len() != b.len() {
            return Found::of(Order::Unordered(Unordered::Differs));
        }
        let string = |ty: Option<&str>| ty.is_none_or(|ty| ty == "VARCHAR");
        let mut compared = true;
        let mut add = [Vec::new(), Vec::new()];
        for ((i, x), (j, y)) in a.iter().zip(b) {
            if x.ord != y.ord {
                return Found::of(Order::Unordered(Unordered::Differs));
            }
            match (x.at, y.at) {
                (Some(i), Some(j)) if i != j => return Found::of(Order::Unordered(Unordered::Differs)),
                // One column of both results. Of one query it is one column, of one type and one
                // collation; of two, the two columns hold the same values, and sort alike where
                // they are of one type that reads no collation the two could differ in.
                (Some(_), Some(_)) => {
                    if !one_body && (x.ty != y.ty || (varies && string(x.ty.as_deref()))) {
                        compared = false;
                    }
                }
                // A key no returned column holds, of one query or of both. It is the same value
                // on both sides where it is one expression over one query, and a value at all.
                _ if one_body && x.expr == y.expr && !volatile(x.expr) => {}
                // Else whether it is is the provers' to say, of the two values as columns: where
                // each can be one, and the two are of one type that sorts in one order.
                _ => match (x.column(), y.column()) {
                    (Some(tx), Some(ty)) if tx == ty && !(varies && string(Some(tx))) => {
                        add[0].push(*i);
                        add[1].push(*j);
                    }
                    _ => compared = false,
                },
            }
        }
        match (compared, add[0].is_empty()) {
            (false, _) => Found::of(Order::Unordered(Unordered::NotCompared)),
            (true, true) => Found::of(Order::Same),
            (true, false) => Found { order: Order::Keys, add },
        }
    };
    // As written, the two orderings are one: the same columns sorted the same way, whatever in
    // them orders nothing. A key that orders nothing in one query may not be known to in the
    // other (a key, say, that only one of them shows to hold a single row), and with the same
    // rows it orders nothing there either.
    let all_a: Vec<(usize, &Key)> = a.iter().enumerate().collect();
    let all_b: Vec<(usize, &Key)> = b.iter().enumerate().collect();
    let written = key_for_key(&all_a, &all_b);
    if written.order == Order::Same {
        return Some(written);
    }
    // Else each without the keys that order nothing in it. Where that reading pairs the keys
    // off, the ones to carry are its own, which are the fewer to prove equal: `ORDER BY id, b`
    // and `ORDER BY id, c` are one order by a unique `id`. Where it does not (the two queries
    // show different keys to order nothing), the keys as written are, if those pair off: a
    // proof then shows them equal whatever they order.
    let live = |k: &(usize, &Key)| !k.1.dead;
    let live_a: Vec<(usize, &Key)> = all_a.iter().copied().filter(live).collect();
    let live_b: Vec<(usize, &Key)> = all_b.iter().copied().filter(live).collect();
    let lived = key_for_key(&live_a, &live_b);
    Some(if matches!(lived.order, Order::Unordered(_)) && written.order == Order::Keys { written } else { lived })
}

/// The finding for a pair nothing lowered, read off the two trees with their final orderings in
/// place: for [`crate::reflexive_order`], whose two queries are one tree without them.
///
/// Two queries that are one tree with them are one query. Otherwise a key is placed as far as the
/// text places it (`normalize::order_key_positions`), which is nowhere under a `SELECT *`; so
/// `ORDER BY 1` meets `ORDER BY a` over `SELECT a, b`, and under `SELECT *` only a key written the
/// same way meets its like. There are no types here and no catalog, so two keys at one position
/// are one column only where the two queries are one tree but for their orderings.
pub(crate) fn of_trees(a: &Query, b: &Query) -> Option<Order> {
    let pair = [a.clone(), b.clone()];
    let taken = aside(&pair);
    fn side(taken: &Option<Final>) -> Side<'_> {
        let Some(Final { clause, written, .. }) = taken else { return Side::None };
        let OrderByKind::Expressions(keys) = &clause.kind else { return Side::Unread };
        let mut out = Vec::with_capacity(keys.len());
        for (key, at) in keys.iter().zip(written) {
            let Ok(ord) = crate::lower::ord_string(&key.options) else { return Side::Unread };
            if key.with_fill.is_some() {
                return Side::Unread;
            }
            out.push(Key { at: *at, ty: None, ord, expr: &key.expr, dead: false, add: None });
        }
        Side::Keys(out)
    }
    let (x, y) = (side(&taken.sides[0]), side(&taken.sides[1]));
    compare([&x, &y], &taken, !taken.one_body).map(|found| found.order)
}

/// The finding for a pair nothing lowered and whose keys nothing here reads: for a pair in MySQL,
/// where a key's name is resolved as MySQL resolves it and not as [`of_trees`] places it, and for
/// one the normalizations decline. One query is ordered as itself; an ordering on one side only is
/// that; any other two were not compared.
pub(crate) fn of_unread(queries: &[Query]) -> Option<Order> {
    let taken = aside(queries);
    let side = |taken: &Option<Final>| if taken.is_some() { Side::Unread } else { Side::None };
    let (x, y) = (side(&taken.sides[0]), side(&taken.sides[1]));
    compare([&x, &y], &taken, true).map(|found| found.order)
}

/// The tokens of `text` in the dialect, without its spaces and comments: `None` of text that does
/// not tokenize.
fn tokens(text: &str, dialect: crate::Dialect) -> Option<Vec<Token>> {
    let all = match dialect {
        crate::Dialect::Postgres => Tokenizer::new(&sqlparser::dialect::PostgreSqlDialect {}, text).tokenize(),
        crate::Dialect::MySql => Tokenizer::new(&sqlparser::dialect::MySqlDialect {}, text).tokenize(),
        crate::Dialect::Sqlite => Tokenizer::new(&sqlparser::dialect::SQLiteDialect {}, text).tokenize(),
    };
    Some(all.ok()?.into_iter().filter(|t| !matches!(t, Token::Whitespace(_))).collect())
}

/// Whether the statement `toks` is a query that ends in an `ORDER BY`, as far as its tokens say:
/// the two words outside every parenthesis, a statement wholly in parentheses read without them.
/// A statement that changes a table returns no list and ends in none.
fn ends_ordered(mut toks: &[Token]) -> bool {
    fn word(t: &Token, k: Keyword) -> bool {
        matches!(t, Token::Word(w) if w.quote_style.is_none() && w.keyword == k)
    }
    /// Whether the parenthesis `toks` opens with closes at its end.
    fn wholly(toks: &[Token]) -> bool {
        let mut depth = 0usize;
        for (i, t) in toks.iter().enumerate() {
            match t {
                Token::LParen => depth += 1,
                Token::RParen => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return i + 1 == toks.len();
                    }
                }
                _ => {}
            }
        }
        false
    }
    while toks.len() >= 2 && toks[0] == Token::LParen && wholly(toks) {
        toks = &toks[1..toks.len() - 1];
    }
    let (mut depth, mut found) = (0usize, false);
    for (i, t) in toks.iter().enumerate() {
        match t {
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            _ if depth > 0 => {}
            _ if [Keyword::INSERT, Keyword::DELETE, Keyword::MERGE, Keyword::REPLACE].iter().any(|k| word(t, *k)) => {
                // A function of that name is called, and a column of it is not followed by a name.
                if !matches!(toks.get(i + 1), Some(Token::LParen | Token::Comma | Token::Period) | None) {
                    return false;
                }
            }
            // `UPDATE` after `FOR` or `KEY` is a row lock of a query.
            _ if word(t, Keyword::UPDATE) => {
                let lock = i > 0 && (word(&toks[i - 1], Keyword::FOR) || word(&toks[i - 1], Keyword::KEY));
                if !lock {
                    return false;
                }
            }
            _ if word(t, Keyword::ORDER) && toks.get(i + 1).is_some_and(|n| word(n, Keyword::BY)) => found = true,
            _ => {}
        }
    }
    found
}

/// Whether `text` says `ORDER BY` anywhere, in any case: for text that does not tokenize.
fn says_order_by(text: &str) -> bool {
    let low = text.to_ascii_lowercase();
    low.match_indices("order").any(|(i, _)| {
        let rest = &low[i + "order".len()..];
        rest.starts_with(char::is_whitespace) && rest.trim_start().starts_with("by")
    })
}

/// The finding for two statements as tokens, each without a `;`.
fn of_tokens(a: &[Token], b: &[Token]) -> Option<Order> {
    match (ends_ordered(a), ends_ordered(b)) {
        (false, false) => None,
        _ if a == b => Some(Order::Same),
        (true, true) => Some(Order::Unordered(Unordered::NotCompared)),
        _ => Some(Order::Unordered(Unordered::OneSide)),
    }
}

/// The finding for two queries whose text nothing here parses, read off their tokens: for a tool
/// that runs the pair on an engine whatever the frontend makes of it (`sqleq-fuzz`), which must
/// not call two lists compared as bags one list because the frontend could not read them.
///
/// A query ends in an `ORDER BY` where the two words stand outside every parenthesis
/// ([`ends_ordered`]). One text twice is one query, ordered as itself; an ordering on one side
/// only is that; any other two were not compared. Text that does not tokenize either is taken to
/// end in an `ORDER BY` wherever it says the words at all.
pub(crate) fn of_texts(a: &str, b: &str, dialect: crate::Dialect) -> Option<Order> {
    let cut = |t: Vec<Token>| -> Vec<Token> { t.into_iter().filter(|t| *t != Token::SemiColon).collect() };
    match (tokens(a, dialect), tokens(b, dialect)) {
        (Some(x), Some(y)) => of_tokens(&cut(x), &cut(y)),
        _ if !says_order_by(a) && !says_order_by(b) => None,
        _ if a.trim() == b.trim() => Some(Order::Same),
        _ => Some(Order::Unordered(Unordered::NotCompared)),
    }
}

/// [`of_texts`] for a pair file: its last two statements are the pair, after the DDL.
pub(crate) fn of_source(src: &str, dialect: crate::Dialect) -> Option<Order> {
    let Some(all) = tokens(src, dialect) else {
        return says_order_by(src).then_some(Order::Unordered(Unordered::NotCompared));
    };
    let statements: Vec<&[Token]> = all.split(|t| *t == Token::SemiColon).filter(|s| !s.is_empty()).collect();
    match statements.as_slice() {
        [.., a, b] => of_tokens(a, b),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn queries(a: &str, b: &str) -> [Query; 2] {
        let parse = |sql: &str| match crate::parse::sql(&crate::DIALECT, sql).expect("parses").remove(0) {
            sqlparser::ast::Statement::Query(q) => *q,
            other => panic!("not a query: {other}"),
        };
        [parse(a), parse(b)]
    }

    fn finding(a: &str, b: &str) -> Option<Order> {
        let [a, b] = queries(a, b);
        of_trees(&a, &b)
    }

    #[test]
    fn a_plan_field_and_a_note_read_back() {
        for order in [
            Order::Same,
            Order::Keys,
            Order::Unordered(Unordered::OneSide),
            Order::Unordered(Unordered::Differs),
            Order::Unordered(Unordered::NotCompared),
        ] {
            assert_eq!(Order::of_plan(&json!({ "order": order.to_json() })), Some(order));
            assert_eq!(Order::of_note(&order.line()), Some(order));
            match order.note() {
                Some(line) => assert_eq!(Order::of_note(&line), Some(order)),
                None => assert!(matches!(order, Order::Same | Order::Keys)),
            }
        }
        assert_eq!(Order::of_plan(&json!({ "queries": [] })), None);
        // A field this does not read is never the same order.
        assert_eq!(
            Order::of_plan(&json!({ "order": { "finding": "sorted" } })),
            Some(Order::Unordered(Unordered::NotCompared))
        );
        assert_eq!(Order::of_note("reflexive: refused, but both sides normalize to one query"), None);
    }

    #[test]
    fn no_final_ordering_is_no_finding() {
        assert_eq!(finding("SELECT a FROM t", "SELECT a FROM t"), None);
        // A subquery's ORDER BY is not the query's.
        assert_eq!(
            finding("SELECT a FROM (SELECT a FROM t ORDER BY a) s", "SELECT a FROM (SELECT a FROM t ORDER BY a DESC) s"),
            None
        );
    }

    #[test]
    fn one_query_is_ordered_as_itself() {
        assert_eq!(finding("SELECT * FROM t ORDER BY b", "SELECT * FROM t ORDER BY b"), Some(Order::Same));
        assert_eq!(finding("SELECT a FROM t ORDER BY b DESC", "SELECT a FROM t ORDER BY b DESC"), Some(Order::Same));
        assert_eq!(finding("SELECT a FROM t ORDER BY random()", "SELECT a FROM t ORDER BY random()"), Some(Order::Same));
    }

    /// One expression over one query is one value on every row, unless it calls a function whose
    /// value differs from call to call: two queries that sort by `random()` sort alike only
    /// where they are one query.
    #[test]
    fn a_volatile_key_is_no_value_two_queries_share() {
        let not_compared = Some(Order::Unordered(Unordered::NotCompared));
        assert_eq!(finding("SELECT a FROM t ORDER BY b + 1, a", "SELECT a FROM t ORDER BY b + 1, 1"), Some(Order::Same));
        for key in ["random()", "b + random()", "(SELECT random())", "pg_catalog.random()", "gen_random_uuid()"] {
            let (a, b) = (format!("SELECT a FROM t ORDER BY {key}, a"), format!("SELECT a FROM t ORDER BY {key}, 1"));
            assert_eq!(finding(&a, &b), not_compared, "{key}");
            assert!(volatile(&queries(&a, &b)[0].order_by.as_ref().map(first_key).unwrap()), "{key}");
        }
    }

    fn first_key(clause: &OrderBy) -> Expr {
        match &clause.kind {
            OrderByKind::Expressions(keys) => keys[0].expr.clone(),
            OrderByKind::All(_) => panic!("ORDER BY ALL"),
        }
    }

    #[test]
    fn keys_meet_by_position() {
        assert_eq!(finding("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY 1"), Some(Order::Same));
        assert_eq!(
            finding("SELECT a, b FROM t ORDER BY a ASC NULLS LAST", "SELECT a, b FROM t ORDER BY a"),
            Some(Order::Same)
        );
        assert_eq!(
            finding("SELECT a + 1 AS x FROM t ORDER BY a + 1", "SELECT a + 1 AS x FROM t ORDER BY x"),
            Some(Order::Same)
        );
    }

    #[test]
    fn two_orderings_differ() {
        let differs = Some(Order::Unordered(Unordered::Differs));
        assert_eq!(finding("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a DESC"), differs);
        assert_eq!(finding("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY b"), differs);
        assert_eq!(finding("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a, b"), differs);
        assert_eq!(finding("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a NULLS FIRST"), differs);
        // In parentheses too.
        assert_eq!(finding("(SELECT a FROM t ORDER BY a)", "(SELECT a FROM t ORDER BY a DESC)"), differs);
    }

    #[test]
    fn an_ordering_on_one_side_only() {
        let one_side = Some(Order::Unordered(Unordered::OneSide));
        assert_eq!(finding("SELECT a FROM t ORDER BY a", "SELECT a FROM t"), one_side);
        assert_eq!(finding("SELECT * FROM t", "SELECT * FROM t ORDER BY 1"), one_side);
        // Read or not: the other query still ends in none.
        assert_eq!(finding("SELECT a FROM t ORDER BY a USING <", "SELECT a FROM t"), one_side);
    }

    /// The reason is `one-side` exactly where one query ends in an `ORDER BY` and the other does
    /// not: a query whose `ORDER BY` orders nothing still ends in one.
    #[test]
    fn one_side_is_said_of_the_text() {
        let taken = aside(&queries("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY b"));
        let (key, other) = (Expr::Identifier("a".into()), Expr::Identifier("b".into()));
        let side = |at: usize, expr, dead| {
            Side::Keys(vec![Key {
                at: Some(at),
                ty: Some("INTEGER".into()),
                ord: "ASC NULLS LAST".into(),
                expr,
                dead,
                add: None,
            }])
        };
        let compare = |sides, taken: &Aside, varies| compare(sides, taken, varies).map(|found| found.order);
        let (live, dead) = (side(0, &key, false), side(0, &key, true));
        // Both end in one, and the second's keys all order nothing.
        let elsewhere = side(1, &other, true);
        assert_eq!(compare([&live, &elsewhere], &taken, false), Some(Order::Unordered(Unordered::Differs)));
        assert_eq!(compare([&dead, &elsewhere], &taken, false), Some(Order::Same));
        // The same key on both sides is one ordering, though only one query shows it orders nothing.
        assert_eq!(compare([&live, &dead], &taken, false), Some(Order::Same));
        assert_eq!(compare([&dead, &dead], &taken, false), Some(Order::Same));
        // One ends in one, which orders nothing: no ordering at all.
        let taken = aside(&queries("SELECT a FROM t ORDER BY a", "SELECT a FROM t"));
        assert_eq!(compare([&dead, &Side::None], &taken, false), Some(Order::Same));
        assert_eq!(compare([&live, &Side::None], &taken, false), Some(Order::Unordered(Unordered::OneSide)));
        assert_eq!(compare([&Side::Unread, &Side::None], &taken, false), Some(Order::Unordered(Unordered::OneSide)));
    }

    #[test]
    fn a_key_the_text_does_not_place_is_not_compared() {
        let not_compared = Some(Order::Unordered(Unordered::NotCompared));
        // Under a `*` the text places no key, and the two spell one column two ways.
        assert_eq!(finding("SELECT * FROM t ORDER BY a", "SELECT * FROM t ORDER BY 1"), not_compared);
        // A key no column returns, spelled two ways.
        assert_eq!(finding("SELECT a FROM t ORDER BY b", "SELECT a FROM t ORDER BY t.b"), not_compared);
        assert_eq!(finding("SELECT a FROM t ORDER BY a USING <", "SELECT a FROM t ORDER BY a"), not_compared);
    }

    #[test]
    fn keys_nothing_reads_are_not_compared() {
        let unread = |a: &str, b: &str| of_unread(&queries(a, b));
        assert_eq!(unread("SELECT a FROM t", "SELECT a FROM t"), None);
        assert_eq!(unread("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY a"), Some(Order::Same));
        let not_compared = Some(Order::Unordered(Unordered::NotCompared));
        assert_eq!(unread("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY 1"), not_compared);
        assert_eq!(unread("SELECT a FROM t ORDER BY a", "SELECT a FROM t"), Some(Order::Unordered(Unordered::OneSide)));
    }

    /// Text nothing parses is read off its tokens, so a tool that runs it anyway still says what
    /// it did not compare.
    #[test]
    fn text_nothing_parses_is_read_off_its_tokens() {
        let not_compared = Some(Order::Unordered(Unordered::NotCompared));
        let one_side = Some(Order::Unordered(Unordered::OneSide));
        use crate::Dialect::{MySql, Postgres, Sqlite};
        for dialect in [Postgres, MySql, Sqlite] {
            let of = |a: &str, b: &str| of_texts(a, b, dialect);
            assert_eq!(of("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY a DESC"), not_compared);
            assert_eq!(of("SELECT a FROM t ORDER BY a;", "SELECT a FROM t"), one_side);
            assert_eq!(of("SELECT a FROM t", "select a from t order\n by 1 limit 3"), one_side);
            assert_eq!(of("SELECT a FROM t ORDER BY a", "SELECT  a FROM t -- the same\n ORDER BY a;"), Some(Order::Same));
            assert_eq!(of("SELECT a FROM t", "SELECT b FROM t"), None);
            // In parentheses the query is read without them; a subquery's, a window's and an
            // aggregate's `ORDER BY` are not the query's.
            assert_eq!(of("(SELECT a FROM t ORDER BY a)", "((SELECT a FROM t))"), one_side);
            assert_eq!(of("SELECT a FROM (SELECT a FROM t ORDER BY a) x", "SELECT a FROM t"), None);
            assert_eq!(of("SELECT rank() OVER (ORDER BY a) FROM t", "SELECT 1 FROM t"), None);
            assert_eq!(of("(SELECT a FROM t ORDER BY a) UNION ALL (SELECT a FROM t)", "SELECT a FROM t"), None);
            // A lock is part of a query; a statement that changes a table returns no list.
            assert_eq!(of("SELECT a FROM t ORDER BY a FOR UPDATE", "SELECT a FROM t FOR UPDATE"), one_side);
            assert_eq!(of("WITH x AS (SELECT 1) DELETE FROM t", "DELETE FROM t"), None);
            assert_eq!(of("INSERT INTO t SELECT a FROM u ORDER BY a", "INSERT INTO t SELECT a FROM u"), None);
            // A quoted name is no keyword.
            assert_eq!(of("SELECT a AS `order` FROM t", "SELECT a FROM t"), None);
        }
        // The pair of a file is its last two statements.
        let ddl = "CREATE TABLE t (a INT); CREATE TABLE u (a INT);";
        assert_eq!(of_source(&format!("{ddl}\nSELECT a FROM t ORDER BY a;\nSELECT a FROM t;\n"), MySql), one_side);
        assert_eq!(of_source(&format!("{ddl} SELECT a FROM t; SELECT a FROM u"), Postgres), None);
        assert_eq!(of_source("SELECT a FROM t ORDER BY a", Postgres), None);
        // Text that does not tokenize: an `ORDER BY` anywhere is one not compared.
        let broken = "SELECT 'unterminated FROM t ORDER BY a";
        assert_eq!(tokens(broken, Postgres), None);
        assert_eq!(of_texts(broken, "SELECT a FROM t", Postgres), not_compared);
        assert_eq!(of_texts(broken, broken, Postgres), Some(Order::Same));
        assert_eq!(of_texts("SELECT 'unterminated", "SELECT a FROM t", Postgres), None);
        assert_eq!(of_source(&format!("{ddl} {broken}; SELECT 1"), Postgres), not_compared);
    }

    #[test]
    fn a_hidden_key_counts_only_over_one_body() {
        // One expression over one query, under two spellings of the direction.
        assert_eq!(finding("SELECT a FROM t ORDER BY b", "SELECT a FROM t ORDER BY b ASC"), Some(Order::Same));
        // One spelling over two queries says nothing of the two values.
        assert_eq!(
            finding("SELECT a FROM t ORDER BY b", "SELECT a FROM u ORDER BY b"),
            Some(Order::Unordered(Unordered::NotCompared))
        );
        // Nor does one position, with no types to compare.
        assert_eq!(
            finding("SELECT a FROM t ORDER BY a", "SELECT a FROM u ORDER BY 1"),
            Some(Order::Unordered(Unordered::NotCompared))
        );
    }
}
