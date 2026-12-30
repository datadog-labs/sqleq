// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The rows of an array: `unnest` of closed arrays in a `FROM`, read as a relation.
//!
//! ```sql
//! SELECT id FROM t WHERE (a, b) IN (SELECT * FROM unnest($1::int[], $2::text[]));
//! SELECT t.id FROM t JOIN unnest(ARRAY[1, 2, 3]) AS u (x) ON u.x = t.a;
//! ```
//!
//! A call of `unnest` in a `FROM` returns one row for each position of its longest array: the
//! arrays' elements at that position, `NULL` where an array is shorter or is `NULL`, and with
//! `WITH ORDINALITY` the position, from 1. Where every argument is *closed* (it names no column,
//! so it is one array wherever the pair writes it) those rows are one relation of the pair, and
//! [`rows`] writes that relation in the call's place, before anything lowers the tree:
//!
//! * **Every argument an `ARRAY[..]` of constants and parameters**, with or without a cast around
//!   it: the rows are known, and the call is the `VALUES` list of them. A cast around a
//!   constructor converts each element, as Postgres does.
//! * **Every argument a parameter cast to an array type**, `$n::T[]`: the rows are whatever the
//!   parameter holds. The call is a scan of a table the pair's catalog gets for it
//!   ([`Catalog::declare_rows`]): a column `ordinality` that is its key, and one column of type
//!   `T` for each array. The table is named by its arguments, each type spelled one way, so the
//!   same call is the same table on both sides and wherever it is written, and another call is
//!   another table.
//!
//! # Why the table is sound, and what it is not
//!
//! A prover that proves two queries equal over every table of the plan's schemas proves them
//! equal over the rows the arrays really have, which are one such table: its rows have distinct
//! positions, none `NULL`, and elements of the stated type. Nothing more is assumed of it, and
//! but for the one tie below nothing ties it to the array: not another call that names one of
//! the same parameters, and no other expression over a parameter. That costs proofs and can
//! cost no soundness, since every such tie only narrows the tables a proof is about.
//!
//! It does make a *model* unreliable: a table and a parameter that no database gives together.
//! So the table says so ([`untied`], a `left_out` entry no number of rows escapes), and a cvc5
//! model that reads it is a candidate and not a database of the pair.
//!
//! # The one tie: membership, where only TRUE is read
//!
//! ```sql
//! DELETE FROM t WHERE id = ANY($1::bigint[]);
//! DELETE FROM t WHERE id IN (SELECT * FROM unnest($1::bigint[]));
//! ```
//!
//! Where the pair has the table of `unnest($n::T[])`, a test `x = ANY($n::T[])` that stands
//! where only whether it is TRUE is read (a filter, the condition of a `WHEN`, an aggregate's
//! `FILTER`) is written as `x IN` the elements of that table ([`member`]). Over the rows the
//! array really has the two keep the same rows. Anywhere else, and in a pair no `FROM` of which
//! calls `unnest` over that one array, `= ANY($n)` stays the symbol of the parameter it was.
//!
//! # What is left refused
//!
//! An argument that names a column (`unnest(t.tags)`), a call that mixes the two kinds of
//! argument, an array in any other spelling (a string literal cast to an array type, a function
//! call), an empty or nested `ARRAY[..]`, and an element type that is not one Postgres
//! predefines, written bare or through `pg_catalog`: a domain, an enumeration or a row type of
//! the DDL is typed by the catalog's reading of that DDL, which the table here does not have.
//! A type with a modifier is read only where it is written bare.
//! A set-returning call in a select list is not a `FROM` item and is not read here either.

use std::ops::ControlFlow;

use sqlparser::ast::{
    ArrayElemTypeDef, BinaryOperator, CastKind, DataType, Expr, FunctionArg, FunctionArgExpr, InTarget, Query,
    SetExpr, Statement, TableAlias, TableFactor, UnaryOperator, Value, VisitMut, VisitorMut,
};

use crate::catalog::Catalog;
use crate::error::{unsupported, FrontendError, Result};
use crate::gather::type_key;

/// What a plan says of the table [`rows`] declares for `call`, in its `left_out`: the table's
/// rows are the call's, and the plan does not hold them to the arrays the call is given.
fn untied(call: &str) -> String {
    format!("the rows of {call}, which the plan does not hold to the arrays its parameters are given")
}

/// The prefix of the name of a table [`rows`] declares. No identifier of the input begins with
/// `__sqleq_` (`lower::refuse_reserved_identifiers`), so no statement names such a table.
const TABLE: &str = "__sqleq_rows";

/// A digest of `text` that is the same in every build (FNV-1a, 64 bits): a call's table is named
/// by it, since Postgres keeps 63 bytes of a name and a call can be longer.
fn digest(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3))
}

/// One argument of a call the rewrite reads.
enum Arg<'a> {
    /// `$n::T[]`: the parameter and the element type `T`.
    Param(u32, &'a DataType),
    /// `ARRAY[e1, .., en]`, and the element type a cast around it states.
    List(&'a [Expr], Option<&'a DataType>),
}

fn strip(e: &Expr) -> &Expr {
    match e {
        Expr::Nested(inner) => strip(inner),
        other => other,
    }
}

fn placeholder(e: &Expr) -> Option<u32> {
    match strip(e) {
        Expr::Value(v) => match &v.value {
            Value::Placeholder(s) => s.strip_prefix('$')?.parse().ok(),
            _ => None,
        },
        _ => None,
    }
}

/// `CAST(x AS t)` and `x::t`.
fn postgres_cast(kind: &CastKind) -> bool {
    matches!(kind, CastKind::Cast | CastKind::DoubleColon)
}

/// The element type of `T[]` as the rewrite reads it: one dimension, no size.
fn element(dt: &DataType) -> Option<&DataType> {
    let DataType::Array(ArrayElemTypeDef::SquareBracket(t, None)) = dt else { return None };
    (!matches!(**t, DataType::Array(_))).then_some(&**t)
}

/// Whether `dt` is a type Postgres predefines, written so that it is that type whatever the DDL
/// declares: bare, or through `pg_catalog` (`catalog::RowTypes`). A column of it is typed by its
/// name alone ([`spelling`]).
///
/// With a modifier, or a name that stands for one (`char` is `character(1)`), only bare: through
/// `pg_catalog` such a name can be another type (`pg_catalog.char` is the one-byte `"char"`).
fn predefined(dt: &DataType) -> bool {
    let text = dt.to_string();
    let name = text.split('(').next().unwrap_or_default().trim();
    if name.contains('"') {
        return false;
    }
    let key = type_key(dt);
    let known = !key.array && crate::catalog::PG_CATALOG_TYPES.contains(&key.name.as_str());
    match name.rsplit_once('.') {
        None => known,
        Some((schema, _)) => known && !key.modded && schema.eq_ignore_ascii_case("pg_catalog"),
    }
}

/// A [`predefined`] type spelled one way, so that two spellings of one type are one text: the name
/// Postgres keeps it under ([`type_key`]), or, with a modifier, which is part of what a cast to it
/// does, the type as it is written.
fn spelling(dt: &DataType) -> String {
    let key = type_key(dt);
    if key.modded {
        dt.to_string().to_lowercase()
    } else {
        key.name
    }
}

/// Whether `e` is a constant or a parameter, as an element of an `ARRAY[..]` the rewrite reads:
/// a literal, `$n`, a sign on a number, or a cast of one of these. It names no column and calls
/// nothing, so it is one value wherever it is written.
fn constant(e: &Expr) -> bool {
    match strip(e) {
        Expr::Value(v) => matches!(
            v.value,
            Value::Number(..) | Value::SingleQuotedString(_) | Value::Boolean(_) | Value::Null | Value::Placeholder(_)
        ),
        Expr::UnaryOp { op: UnaryOperator::Minus | UnaryOperator::Plus, expr } => {
            matches!(strip(expr), Expr::Value(v) if matches!(v.value, Value::Number(..)))
        }
        Expr::Cast { kind, expr, format: None, .. } => postgres_cast(kind) && constant(expr),
        _ => false,
    }
}

/// `ARRAY[e1, .., en]` of [`constant`] elements, one or more of them.
fn list(e: &Expr) -> Option<&[Expr]> {
    let Expr::Array(a) = strip(e) else { return None };
    (a.named && !a.elem.is_empty() && a.elem.iter().all(constant)).then_some(a.elem.as_slice())
}

/// An argument the rewrite reads, or `None`.
fn arg(e: &Expr) -> Option<Arg<'_>> {
    if let Some(elems) = list(e) {
        return Some(Arg::List(elems, None));
    }
    let Expr::Cast { kind, expr, data_type, format: None, .. } = strip(e) else { return None };
    if !postgres_cast(kind) {
        return None;
    }
    let elem = element(data_type)?;
    if let Some(n) = placeholder(expr) {
        return predefined(elem).then_some(Arg::Param(n, elem));
    }
    list(expr).map(|elems| Arg::List(elems, Some(elem)))
}

/// A call of `unnest` in a `FROM`: its arguments, its alias and whether it is `WITH ORDINALITY`.
/// `LATERAL` is read as its absence, which it is for a call whose arguments name no column.
struct Call<'a> {
    args: Vec<&'a Expr>,
    alias: Option<&'a TableAlias>,
    ordinality: bool,
}

fn call(tf: &TableFactor) -> Option<Call<'_>> {
    match tf {
        TableFactor::UNNEST { alias, array_exprs, with_offset: false, with_offset_alias: None, with_ordinality } => {
            Some(Call { args: array_exprs.iter().collect(), alias: alias.as_ref(), ordinality: *with_ordinality })
        }
        TableFactor::Function { name, args, alias, with_ordinality, .. }
            if crate::catalog::obj_name(name).eq_ignore_ascii_case("unnest") =>
        {
            let args = args
                .iter()
                .map(|a| match a {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Some(e),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Call { args, alias: alias.as_ref(), ordinality: *with_ordinality })
        }
        _ => None,
    }
}

/// The name the call's rows go by and the name of each of their columns, as Postgres gives them:
/// the alias and its column list first; then `unnest` for a column of the call, or the alias for
/// the one column of a call of one array; and `ordinality` for the position. A name Postgres
/// gives two columns can be written for neither, so each gets one no statement can write.
fn names(alias: Option<&TableAlias>, k: usize, ordinality: bool) -> std::result::Result<(String, Vec<String>), String> {
    let width = k + usize::from(ordinality);
    let listed = alias.map(|a| a.columns.as_slice()).unwrap_or_default();
    if listed.iter().any(|c| c.data_type.is_some()) {
        return Err("an alias that declares a column's type".to_string());
    }
    if listed.len() > width {
        return Err(format!("an alias that names {} columns of {width}", listed.len()));
    }
    // What a reference compares: an unquoted name folded to lower case, a quoted one as written.
    let folded = |c: &sqlparser::ast::Ident| match c.quote_style {
        Some(_) => c.value.clone(),
        None => c.value.to_lowercase(),
    };
    let given = |j: usize| -> (String, String) {
        if ordinality && j == width - 1 {
            return ("ordinality".to_string(), "ordinality".to_string());
        }
        match alias {
            Some(a) if k == 1 => (a.name.to_string(), folded(&a.name)),
            _ => ("unnest".to_string(), "unnest".to_string()),
        }
    };
    // Each column's name as it is written, the name a reference to it compares, and whether the
    // statement wrote it.
    let all: Vec<(String, String, bool)> = (0..width)
        .map(|j| match listed.get(j) {
            Some(c) => (c.name.to_string(), folded(&c.name), true),
            None => {
                let (written, compared) = given(j);
                (written, compared, false)
            }
        })
        .collect();
    let columns = all
        .iter()
        .enumerate()
        .map(|(j, (written, compared, stated))| {
            let shared = all.iter().filter(|(_, other, _)| other == compared).count() > 1;
            if shared && !stated {
                format!("__sqleq_unnest_{}", j + 1)
            } else {
                written.clone()
            }
        })
        .collect();
    let name = alias.map_or_else(|| "unnest".to_string(), |a| a.name.to_string());
    Ok((name, columns))
}

/// The `VALUES` list of a call whose arguments are all `ARRAY[..]`: row `i` holds element `i` of
/// each array, `NULL` past an array's end, and the position where the call is `WITH ORDINALITY`.
fn values(lists: &[(&[Expr], Option<&DataType>)], ordinality: bool) -> String {
    let longest = lists.iter().map(|(elems, _)| elems.len()).max().unwrap_or(0);
    (0..longest)
        .map(|i| {
            let mut cells: Vec<String> = lists
                .iter()
                .map(|(elems, cast)| match (elems.get(i), cast) {
                    (Some(e), Some(t)) => format!("CAST({e} AS {t})"),
                    (Some(e), None) => e.to_string(),
                    (None, Some(t)) => format!("CAST(NULL AS {t})"),
                    (None, None) => "NULL".to_string(),
                })
                .collect();
            if ordinality {
                cells.push(format!("CAST({} AS BIGINT)", i + 1));
            }
            format!("({})", cells.join(", "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A call whose arguments are all `$n::T[]`, each type spelled one way ([`spelling`]), so that
/// two spellings of one call are one text.
fn spelled(params: &[(u32, &DataType)]) -> String {
    let args: Vec<String> = params.iter().map(|(n, elem)| format!("${n}::{}[]", spelling(elem))).collect();
    format!("unnest({})", args.join(", "))
}

/// The relation in the place of `tf`, where it is a call the rewrite reads; `None` leaves it as
/// it is, for the lowering to refuse.
fn relation(cat: &mut Catalog, tf: &TableFactor) -> Result<Option<TableFactor>> {
    let Some(call) = call(tf) else { return Ok(None) };
    let Some(args) = call.args.iter().map(|e| arg(e)).collect::<Option<Vec<_>>>() else { return Ok(None) };
    if args.is_empty() {
        return Ok(None);
    }
    let refused = |why: String| unsupported(format!("unnest in a FROM with {why}"));
    let (name, columns) = names(call.alias, args.len(), call.ordinality).map_err(refused)?;
    let lists: Vec<(&[Expr], Option<&DataType>)> = args
        .iter()
        .filter_map(|a| match a {
            Arg::List(elems, cast) => Some((*elems, *cast)),
            Arg::Param(..) => None,
        })
        .collect();
    let params: Vec<(u32, &DataType)> = args
        .iter()
        .filter_map(|a| match a {
            Arg::Param(n, elem) => Some((*n, *elem)),
            Arg::List(..) => None,
        })
        .collect();
    let source = if lists.len() == args.len() {
        format!("(VALUES {})", values(&lists, call.ordinality))
    } else if params.len() == args.len() {
        let call_text = spelled(&params);
        let table = table_of(&call_text);
        // The columns are declared by the spelling the table is named by, so the table is the
        // same whichever spelling of the call declares it.
        let types: Vec<String> = params.iter().map(|(_, elem)| spelling(elem)).collect();
        let made = cat
            .declare_rows(&table, &types, &untied(&call_text))
            .map_err(|e| refused(format!("arrays whose rows are not declared: {e}")))?;
        let mut picked: Vec<&str> = made.iter().skip(1).map(String::as_str).collect();
        if call.ordinality {
            picked.push(&made[0]);
        }
        format!("(SELECT {} FROM {table})", picked.join(", "))
    } else {
        // A parameter beside a constructor: the rows are neither known nor one parameter's.
        return Ok(None);
    };
    let text = format!("SELECT * FROM {source} AS {name} ({})", columns.join(", "));
    let internal = |what: &str| unsupported(format!("internal: the rows of unnest are {what}: {text}"));
    let mut parsed = crate::parse::sql(&crate::DIALECT, &text).map_err(|e| internal(&e.to_string()))?;
    let Some(Statement::Query(q)) = parsed.pop() else { return Err(internal("not a query")) };
    let SetExpr::Select(mut select) = *q.body else { return Err(internal("not a SELECT")) };
    match select.from.pop() {
        Some(twj) if twj.joins.is_empty() && select.from.is_empty() => Ok(Some(twj.relation)),
        _ => Err(internal("not one FROM item")),
    }
}

struct Rows<'a> {
    cat: &'a mut Catalog,
}

impl VisitorMut for Rows<'_> {
    type Break = FrontendError;

    fn pre_visit_table_factor(&mut self, tf: &mut TableFactor) -> ControlFlow<FrontendError> {
        match relation(self.cat, tf) {
            Ok(Some(rows)) => *tf = rows,
            Ok(None) => {}
            Err(e) => return ControlFlow::Break(e),
        }
        ControlFlow::Continue(())
    }
}

/// The name of the table of a call over parameters, by the call spelled one way ([`spelled`]).
fn table_of(call: &str) -> String {
    format!("{TABLE}_{:016x}", digest(call))
}

/// `x = ANY($n::T[])` as `x IN` the rows of `unnest($n::T[])`, where `e` is the first and the
/// pair has the table of the second: some `FROM` of it calls `unnest` over that one array.
///
/// For an expression that stands where only whether it is TRUE is read
/// (`normalize::each_truth_leaf`). There the two are one predicate over the rows the array really
/// has: they are the same value over every array that is not NULL, an array of more dimensions
/// included, since `ANY` ranges over its elements as `unnest` flattens it; and over a NULL array
/// the first is NULL and the second FALSE, the array having no rows, which are both not TRUE.
/// So a proof over every table covers the statement as it is written.
///
/// One value on the left: a row there compares with rows of as many columns, which this table
/// has not.
fn member(cat: &Catalog, e: &mut Expr) {
    let Expr::AnyOp { left, compare_op: BinaryOperator::Eq, right, .. } = e else { return };
    if matches!(strip(left), Expr::Tuple(_)) {
        return;
    }
    let Some(Arg::Param(n, elem)) = arg(right) else { return };
    let call = spelled(&[(n, elem)]);
    let table = table_of(&call);
    if cat.declared_rows(&table, &untied(&call)) != Some(1) {
        return;
    }
    let element = &Catalog::rows_columns(1)[1];
    let text = format!("SELECT 1 WHERE 1 IN (SELECT {element} FROM {table})");
    let Ok(mut parsed) = crate::parse::sql(&crate::DIALECT, &text) else { return };
    let Some(Statement::Query(q)) = parsed.pop() else { return };
    let SetExpr::Select(select) = *q.body else { return };
    let Some(Expr::In { target: target @ InTarget::Subquery(_), negated: false, global: false, .. }) = select.selection
    else {
        return;
    };
    *e = Expr::In { expr: left.clone(), target, negated: false, global: false };
}

/// [`member`] wherever it applies: the filters of every query, and the conditions every
/// expression itself tests (`normalize::each_tested_leaf`).
struct Link<'a> {
    cat: &'a Catalog,
}

impl VisitorMut for Link<'_> {
    type Break = ();

    fn pre_visit_query(&mut self, q: &mut Query) -> ControlFlow<()> {
        crate::normalize::each_filter_leaf(&mut q.body, &mut |leaf| member(self.cat, leaf));
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<()> {
        crate::normalize::each_tested_leaf(e, &mut |leaf| member(self.cat, leaf));
        ControlFlow::Continue(())
    }
}

/// Write, in the place of each call of `unnest` in a `FROM` whose arguments are closed arrays,
/// the relation its rows are (the module docs), declaring in `cat` the table of a call over
/// parameters. A call the rewrite does not read is left as it is.
///
/// Then, where the pair has the table of `unnest($n::T[])`, a test `x = ANY($n::T[])` that only
/// filters is membership in that table ([`member`]): the one tie between a call's rows and
/// another expression over its parameter that the plan states.
pub(crate) fn rows(cat: &mut Catalog, queries: &mut [Query]) -> Result<()> {
    let mut rows = Rows { cat };
    for q in queries.iter_mut() {
        if let ControlFlow::Break(e) = VisitMut::visit(q, &mut rows) {
            return Err(e);
        }
    }
    let mut link = Link { cat };
    for q in queries.iter_mut() {
        let _ = VisitMut::visit(q, &mut link);
    }
    Ok(())
}
