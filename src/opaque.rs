// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Congruence for the nodes a prover cannot read: the same slice, or the same opaque aggregate,
//! of equal sources on the two sides is one relation, whatever it computes.
//!
//! Each prover refuses some nodes however they stand. sqleq-solver refuses a row slice that keeps
//! some of its rows and not others (`ORDER BY … LIMIT $1`, which [`card::slice`] cannot read), and
//! a `GROUP BY` whose aggregate its translation does not model (the frontend's `DISTINCT_ON#…`
//! carriers, `SUM` of the distinct values). sqleq-cvc5 refuses a row slice it has no term for: one
//! whose count is no constant, or whose order leaves two rows tied. Which nodes those are is the
//! prover's to say ([`Reader::refuses`]). Where one stands on each side with the same
//! specification — the same sort keys, counts, group keys and calls — and the two sources are
//! proved to return the same bag ([`Reader::proves`]), the two nodes return the same rows, so both
//! are replaced by a scan of one fresh table and the rest of the pair is proved over it. A proof
//! over a table that may hold anything holds in particular for the rows the nodes return.
//!
//! "The same rows" rests on reading a slice as a function of its source's bag, which real SQL does
//! not promise: rows the ordering ties are kept in whatever order the plan reads them. That is the
//! reading the frontend's own `strip_identical_pagination` and its lowering
//! (`lower::apply_pagination`) already take, and this module takes nothing beyond it. The frontend
//! keeps it honest where a slice could see more than its source's bag: an order key the query does
//! not output is added to the slice's source (`sort_sandwich`), so the sources compared here carry
//! every key; a slice or `DISTINCT ON` over a subquery whose `ORDER BY` lowering drops is refused
//! there; and so is a slice ordered by a string where a column declares a collation.
//!
//! The fresh table is not one that may hold anything where the node says more of its rows. A slice
//! returns some of its source's rows, so a column its source never returns NULL in is `NOT NULL`
//! in the table, and a key of its source is a key of the table (`slice_facts`). Without them a
//! pair that needs either is lost with the slice in it and proved with the slice taken out:
//! `NOT IN` against `NOT EXISTS` needs the column to hold no NULL, and `IN` against a join needs
//! it to be a key (#416). An opaque aggregate keeps the table that may hold anything.
//!
//! The table stands for rows the plan does not hold it to, and its schema says so
//! ([`Schema::left_out`], with no rows needed to break it): a database a prover finds over it is a
//! candidate at most, since the node may not return the rows the table holds there.
//!
//! A node that reads a column of an enclosing query is left alone (its rows differ from one outer
//! row to the next), and so is a pair in which any refused node finds no partner: the prover then
//! refuses it as before. Matching is one to one, so two nodes on one side never share a table.

use crate::card::{self, Slice};
use crate::ir::{Expr, Input, LeftOut, Relation, Schema};

/// Two refused nodes, one of each query of a pair: each by its place among the refused nodes of
/// its query, in the order they are met.
pub type Places = (usize, usize);

/// What this module asks of the prover it abstracts for.
pub struct Reader<'a> {
    /// Whether the prover refuses `r`, at level `base`, for being a node it cannot read. Only a
    /// row slice or a `GROUP BY` is ever given a table: a pair with any other node refused is
    /// left as it is.
    pub refuses: &'a dyn Fn(&Relation, usize, &[Schema]) -> bool,
    /// Whether the prover proves the two queries of a pair to return the same bag: the sources of
    /// two refused nodes, the pair being met that many sub-proofs deep. The last argument names
    /// the two nodes ([`sources`] gives the same pair for the same places).
    pub proves: &'a dyn Fn(&Input, usize, Places) -> bool,
}

/// How many sub-proofs deep a source comparison may nest (a slice inside a slice's source).
pub const MAX_DEPTH: usize = 3;

/// More refused nodes than this on one side and the pair is left to the prover to refuse.
const MAX_NODES: usize = 8;

/// `input` with each node `reader` refuses replaced by a scan of a fresh table shared with its
/// partner on the other side, when every refused node has one. `None` when there is no refused
/// node, or some node is correlated or has no partner. `depth` is how many sub-proofs deep this
/// pair already is.
pub fn abstract_opaque(input: &Input, depth: usize, reader: &Reader) -> Option<Input> {
    let schemas = &input.schemas;
    let (left, right) = refused_nodes(input, reader.refuses)?;
    if left.is_empty() || left.len() != right.len() || left.len() > MAX_NODES {
        return None;
    }

    // `partner[j]`: the left node right node `j` is matched with.
    let mut partner: Vec<Option<usize>> = vec![None; right.len()];
    for (i, l) in left.iter().enumerate() {
        let free = |j: &usize| partner[*j].is_none() && congruent(l, &right[*j], input, depth, reader, (i, *j));
        let j = (0..right.len()).find(free)?;
        partner[j] = Some(i);
    }

    let mut schemas = schemas.clone();
    let first = schemas.len();
    for (i, l) in left.iter().enumerate() {
        let types = l.output_types(&schemas).into_iter().collect::<Option<Vec<_>>>()?;
        let j = partner.iter().position(|p| *p == Some(i)).expect("every left node was matched above");
        let (nullable, key) = slice_facts(l, &right[j], &schemas[..first]);
        // The rows are those the two nodes return, which nothing here holds the table to.
        let what = "the rows of the row slice or the aggregate this table stands for".to_string();
        let left_out = vec![LeftOut { what, rows: 0 }];
        schemas.push(Schema {
            name: format!("#opaque{i}"),
            types,
            key,
            nullable,
            opaque_identity: Vec::new(),
            violations: Vec::new(),
            references: Vec::new(),
            unique: Vec::new(),
            left_out,
            limits: vec![],
        });
    }
    let replace = |q: &Relation, table: &dyn Fn(usize) -> usize| {
        let mut q = q.clone();
        let mut seen = 0;
        each_node(&mut q, 0, &schemas, &mut |r, base| {
            if !(reader.refuses)(r, base, &schemas) {
                return false;
            }
            *r = Relation::Scan(first + table(seen));
            seen += 1;
            true
        });
        q
    };
    let l = replace(&input.queries[0], &|i| i);
    let r = replace(&input.queries[1], &|j| partner[j].expect("every right node was matched above"));
    Some(Input {
        schemas,
        queries: [l, r],
        identity_params: input.identity_params.clone(),
        left_out: input.left_out.clone(),
        dialect: input.dialect,
    })
}

/// The nodes of each query of `input` that `refuses` says the prover refuses, in the order they
/// are met and each renumbered to stand alone; `None` when one reads a column of an enclosing
/// query. Nothing below a refused node is looked at: it belongs to that node's source.
fn refused_nodes(
    input: &Input,
    refuses: &dyn Fn(&Relation, usize, &[Schema]) -> bool,
) -> Option<(Vec<Relation>, Vec<Relation>)> {
    let schemas = &input.schemas;
    let nodes = |q: &Relation| {
        let mut found = Vec::new();
        each_node(&mut q.clone(), 0, schemas, &mut |r, base| {
            if !refuses(r, base, schemas) {
                return false;
            }
            found.push(rebased(r, base));
            true
        });
        found.into_iter().collect::<Option<Vec<Relation>>>()
    };
    Some((nodes(&input.queries[0])?, nodes(&input.queries[1])?))
}

/// The sources of the `i`-th refused node of the first query and the `j`-th of the second, as a
/// pair of their own: the pair [`Reader::proves`] is asked about for those two places. `None`
/// where there are no such two nodes of one kind. For a caller that asks about the pair somewhere
/// else than where it met it, in another process say, and so names it by its places.
pub fn sources(
    input: &Input,
    refuses: &dyn Fn(&Relation, usize, &[Schema]) -> bool,
    i: usize,
    j: usize,
) -> Option<Input> {
    let (left, right) = refused_nodes(input, refuses)?;
    match (left.get(i)?, right.get(j)?) {
        (Relation::Sort { source: ls, .. }, Relation::Sort { source: rs, .. })
        | (Relation::Group { source: ls, .. }, Relation::Group { source: rs, .. }) => Some(pair_of(ls, rs, input)),
        _ => None,
    }
}

/// Two sources as a pair of `input`'s tables, parameters and dialect.
fn pair_of(ls: &Relation, rs: &Relation, input: &Input) -> Input {
    Input {
        schemas: input.schemas.clone(),
        queries: [ls.clone(), rs.clone()],
        identity_params: input.identity_params.clone(),
        left_out: Vec::new(),
        dialect: input.dialect,
    }
}

/// What the table that stands for two matched nodes may be declared with: per column whether it
/// may hold NULL, and its keys. The nodes return the same rows (`congruent`), so what either one
/// guarantees of its rows holds of the table.
///
/// For two slices: a column is `NOT NULL` where either node never returns NULL in it
/// ([`Relation::never_null`]), and a key is a position set no two rows of either node agree on
/// ([`card::Shape::keys`]: a slice keeps a sub-bag of its source, so it keeps its source's), kept
/// where every column of it is `NOT NULL`, which is what [`Schema::enforced_keys`] reads. The empty
/// set, the key of a node with at most one row, says nothing a table's key can.
///
/// For anything else (an opaque aggregate), every column nullable and no key.
fn slice_facts(l: &Relation, r: &Relation, schemas: &[Schema]) -> (Vec<bool>, Vec<Vec<usize>>) {
    let width = l.output_types(schemas).len();
    if !matches!((l, r), (Relation::Sort { .. }, Relation::Sort { .. })) {
        return (vec![true; width], Vec::new());
    }
    let (ln, rn) = (l.never_null_columns(0, schemas), r.never_null_columns(0, schemas));
    let never = |c: usize| ln.get(c) == Some(&true) || rn.get(c) == Some(&true);
    let nullable: Vec<bool> = (0..width).map(|c| !never(c)).collect();
    let mut key: Vec<Vec<usize>> = Vec::new();
    for node in [l, r] {
        for k in card::shape(node, 0, schemas).keys() {
            let k: Vec<usize> = k.into_iter().collect();
            if !k.is_empty() && k.iter().all(|c| *c < width && never(*c)) && !key.contains(&k) {
                key.push(k);
            }
        }
    }
    (nullable, key)
}

/// `r`, at level `base`, renumbered to stand alone at level 0; `None` when it reads a column of an
/// enclosing query. Every level inside it is at least `base`, so one shift renumbers all of them.
fn rebased(r: &Relation, base: usize) -> Option<Relation> {
    let mut r = r.clone();
    let mut correlated = false;
    each_expr(&mut r, &mut |e| {
        if let Expr::Column { index, .. } = e {
            match (*index as usize).checked_sub(base) {
                Some(i) => *index = i as u32,
                None => correlated = true,
            }
        }
    });
    (!correlated).then_some(r)
}

/// Whether two refused nodes of `input`, each standing alone at level 0, return the same rows: the
/// same kind and specification, output types known and equal, and sources proved to return the
/// same bag. `at` is the two nodes' places among the refused nodes of their sides.
fn congruent(l: &Relation, r: &Relation, input: &Input, depth: usize, reader: &Reader, at: Places) -> bool {
    let schemas = &input.schemas[..];
    let (ls, rs) = match (l, r) {
        (
            Relation::Sort { source: ls, offset: lo, limit: ll, keys: lk },
            Relation::Sort { source: rs, offset: ro, limit: rl, keys: rk },
        ) if lk == rk && ll == rl && lo == ro => {
            // Keys over every column leave no tie the arrival order could settle.
            let width = ls.output_types(schemas).len();
            let total = (0..width).all(|c| lk.iter().any(|k| k.column as usize == c));
            if !total && (erases_an_order(ls, schemas) || erases_an_order(rs, schemas)) {
                return false;
            }
            (ls, rs)
        }
        (
            Relation::Group { source: ls, keys: lk, function: lf },
            Relation::Group { source: rs, keys: rk, function: rf },
        ) if lk == rk && lf == rf => {
            if erases_an_order(ls, schemas) || erases_an_order(rs, schemas) {
                return false;
            }
            (ls, rs)
        }
        _ => return false,
    };
    let (lt, rt) = (l.output_types(schemas), r.output_types(schemas));
    if lt != rt || lt.iter().any(Option::is_none) {
        return false;
    }
    ls == rs || (depth < MAX_DEPTH && (reader.proves)(&pair_of(ls, rs, input), depth + 1, at))
}

/// Whether `source` holds an `ORDER BY` a prover erases (one with keys that keeps every row).
/// Postgres hands a slice or a `DISTINCT ON` its rows in that order, so where their own keys tie,
/// it decides which rows they keep, and two sources equal as bags but ordered two ways give two
/// answers. The frontend refuses such a node (`lower::refuse_slice_over_dropped_order` and
/// `refuse_distinct_on_over_dropped_order`); the same refusal is kept here so that the claim this
/// module makes does not rest on it. Conservative: an `ORDER BY` anywhere below counts.
fn erases_an_order(source: &Relation, schemas: &[Schema]) -> bool {
    let mut found = false;
    each_node(&mut source.clone(), 0, schemas, &mut |r, base| {
        if let Relation::Sort { source, offset, limit, keys } = r {
            found |= !keys.is_empty()
                && card::slice(source, offset.as_ref(), limit.as_ref(), base, schemas) == Slice::Identity
                && !card::shape(source, base, schemas).max_one();
        }
        found
    });
    found
}

/// Visits every relation node of `r` in pre-order, subqueries inside its expressions included, with
/// the level each sits at; `f` returning `true` stops the descent below that node. A subquery's
/// level is its enclosing expression's level plus the width of the row that expression reads,
/// exactly as a prover's translation numbers it.
fn each_node(r: &mut Relation, base: usize, schemas: &[Schema], f: &mut dyn FnMut(&mut Relation, usize) -> bool) {
    if f(r, base) {
        return;
    }
    let width = |s: &Relation| s.output_types(schemas).len();
    match r {
        Relation::Scan(_) | Relation::Values { .. } => {}
        Relation::Distinct(source) => each_node(source, base, schemas, f),
        Relation::Filter { source, condition } => {
            let inner = base + width(source);
            each_node(source, base, schemas, f);
            each_node_in(condition, inner, schemas, f);
        }
        Relation::Project { source, target } => {
            let inner = base + width(source);
            each_node(source, base, schemas, f);
            target.iter_mut().for_each(|e| each_node_in(e, inner, schemas, f));
        }
        Relation::Join { left, right, condition, .. } => {
            let inner = base + width(left) + width(right);
            each_node(left, base, schemas, f);
            each_node(right, base, schemas, f);
            each_node_in(condition, inner, schemas, f);
        }
        Relation::Group { source, keys, function } => {
            let inner = base + width(source);
            each_node(source, base, schemas, f);
            keys.iter_mut().chain(function.iter_mut().flat_map(|c| c.operand.iter_mut())).for_each(|e| each_node_in(e, inner, schemas, f));
        }
        Relation::Sort { source, offset, limit, .. } => {
            let inner = base + width(source);
            each_node(source, base, schemas, f);
            offset.iter_mut().chain(limit.iter_mut()).for_each(|e| each_node_in(e, inner, schemas, f));
        }
        Relation::Union(sides) | Relation::Except(sides) | Relation::Intersect(sides) => {
            sides.iter_mut().for_each(|s| each_node(s, base, schemas, f));
        }
        Relation::IntersectAll(sides) | Relation::ExceptAll(sides) => {
            sides.iter_mut().for_each(|s| each_node(s, base, schemas, f));
        }
    }
}

fn each_node_in(e: &mut Expr, base: usize, schemas: &[Schema], f: &mut dyn FnMut(&mut Relation, usize) -> bool) {
    match e {
        Expr::Column { .. } | Expr::Literal { .. } => {}
        Expr::Cast { operand, .. } => each_node_in(operand, base, schemas, f),
        Expr::Call { operand, .. } => operand.iter_mut().for_each(|o| each_node_in(o, base, schemas, f)),
        Expr::Subquery { operand, query, .. } => {
            operand.iter_mut().for_each(|o| each_node_in(o, base, schemas, f));
            each_node(query, base, schemas, f);
        }
    }
}

/// Visits every expression node of `r`, those inside its subqueries included. Sort keys are
/// positions in the sort's source, not levels, and are not expressions.
fn each_expr(r: &mut Relation, f: &mut dyn FnMut(&mut Expr)) {
    match r {
        Relation::Scan(_) => {}
        Relation::Values { content, .. } => content.iter_mut().flatten().for_each(|e| each_subexpr(e, f)),
        Relation::Distinct(source) => each_expr(source, f),
        Relation::Filter { source, condition } => {
            each_expr(source, f);
            each_subexpr(condition, f);
        }
        Relation::Project { source, target } => {
            each_expr(source, f);
            target.iter_mut().for_each(|e| each_subexpr(e, f));
        }
        Relation::Join { left, right, condition, .. } => {
            each_expr(left, f);
            each_expr(right, f);
            each_subexpr(condition, f);
        }
        Relation::Group { source, keys, function } => {
            each_expr(source, f);
            keys.iter_mut().chain(function.iter_mut().flat_map(|c| c.operand.iter_mut())).for_each(|e| each_subexpr(e, f));
        }
        Relation::Sort { source, offset, limit, .. } => {
            each_expr(source, f);
            offset.iter_mut().chain(limit.iter_mut()).for_each(|e| each_subexpr(e, f));
        }
        Relation::Union(sides) | Relation::Except(sides) | Relation::Intersect(sides) => {
            sides.iter_mut().for_each(|s| each_expr(s, f));
        }
        Relation::IntersectAll(sides) | Relation::ExceptAll(sides) => {
            sides.iter_mut().for_each(|s| each_expr(s, f));
        }
    }
}

fn each_subexpr(e: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    f(e);
    match e {
        Expr::Column { .. } | Expr::Literal { .. } => {}
        Expr::Cast { operand, .. } => each_subexpr(operand, f),
        Expr::Call { operand, .. } => operand.iter_mut().for_each(|o| each_subexpr(o, f)),
        Expr::Subquery { operand, query, .. } => {
            operand.iter_mut().for_each(|o| each_subexpr(o, f));
            each_expr(query, f);
        }
    }
}
