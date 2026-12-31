// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The gather rule as a binding the frontend lowers a pair under, where a caller asks for it
//! ([`gathering`]).
//!
//! The pair is an `INSERT … VALUES` against an `INSERT` whose source reads `unnest` of parameters:
//!
//! ```sql
//! INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
//! INSERT INTO t (a, b) SELECT u.a, u.b FROM unnest($1::int[], $2::text[]) AS u (a, b) WHERE u.a > 0;
//! ```
//!
//! `$1` is a value on one side and an array on the other, so binding `$N` alike compares nothing
//! the caller paired, and the frontend refuses the pair (`params::check_shape`). The gather rule
//! (`docs/LEAN.md`) relates the two instead: the `unnest` side's array `$j` is column `j` of the
//! `VALUES` rows, in row order. Under it the second statement above is
//!
//! ```sql
//! INSERT INTO t (a, b) SELECT u.a, u.b FROM (VALUES ($1, $2), ($3, $4)) AS u (a, b) WHERE u.a > 0;
//! ```
//!
//! in the `VALUES` side's parameters, and the pair is one `$N` means one thing in. `bind` writes
//! that statement in place of the `unnest` side, and the pair is lowered as any other pair of
//! `INSERT`s is. The plan says `"binding": "gather"` ([`NAME`]): what a prover proves of it is that
//! the two statements store and return the same *given the arrays the rule gathers*, which is not
//! the pair with `$N` bound alike and is no caller's to read as that.
//!
//! # What the rule binds
//!
//! The conditions are `docs/LEAN.md`'s, read off the `VALUES` side and the `unnest` call and never
//! off what the `unnest` side does with its rows:
//!
//! * **Cells.** A `VALUES` cell is `$n`, `$n` cast to its column's base type, or `NULL`. A cell
//!   that generates or computes its value is Lean's to prove under its weaker claims
//!   (`proved-gather-generated`, `proved-gather-computed`), and is not bound here.
//! * **Columns.** The `VALUES` side's column `j` is stored in the `j`-th column of its list, or
//!   without a list in the table's `j`-th column as the DDL declares them, which is how
//!   `dml::insert_pair` reads any `INSERT`.
//! * **Types.** Each `unnest` argument is `$j::T[]`, and `T` is the base type of the column the
//!   `VALUES` side stores its column `j` in, or one that holds every value of it ([`WIDENS`]).
//!   The array then holds the cells' values exactly. No modifier on a cast, no array or row type.
//! * **Placement.** `$n` sits in column `(n − 1) mod k` of the `VALUES` rows, no number goes
//!   unused, and neither statement has a parameter anywhere else. The `unnest` arguments are
//!   `$1..$k` in order, in one `unnest` call in a `FROM`, with no `WITH ORDINALITY`.
//!
//! Unlike Lean's reader, the `unnest` side may be any query over that call: a projection, a
//! filter, a join. Where it is `SELECT * FROM unnest(…)` and nothing else, the bound source is the
//! `VALUES` list itself, whose rows come in the order written, as the rows of that query do (the
//! rule's "in row order"). Any other bound source reads the list as a derived table, and its rows
//! come in whatever order a query's do (`dml::insert_pair`).

use std::cell::Cell as Flag;
use std::ops::ControlFlow;

use sqlparser::ast::{
    ArrayElemTypeDef, CastKind, DataType, Expr, FunctionArg, FunctionArgExpr, Ident, Insert, Query, SelectItem, SetExpr,
    Statement, TableAlias, TableFactor, TableObject, Value, Visit, VisitMut, Visitor, VisitorMut,
};

use crate::catalog::Catalog;

/// What a plan lowered under the rule names in its `binding` field ([`crate::ir::binding`]).
pub const NAME: &str = "gather";

thread_local! {
    static ASKED: Flag<bool> = const { Flag::new(false) };
}

/// Whether the lowering this thread is in lowers a pair of the rule's shape under the rule: it
/// does inside [`gathering`], and refuses it as it always did outside.
pub(crate) fn asked() -> bool {
    ASKED.with(Flag::get)
}

/// What [`gathering`] hands back: a pair of the rule's shape is refused again when it is dropped.
pub struct Gathering(bool);

impl Drop for Gathering {
    fn drop(&mut self) {
        ASKED.with(|c| c.set(self.0));
    }
}

/// Until the value returned is dropped, a pair this thread lowers that is refused for wanting a row
/// value and an array at one `$N` is lowered under the gather rule where the rule binds it (the
/// module docs), and its plan says `"binding": "gather"`. For a caller that reads that field and
/// words what a prover says of the plan by it, as `sqleq-check` does. Every other caller gets the
/// refusal: a reader that does not know the field would take a proof of such a plan for a proof of
/// the pair.
#[must_use = "a pair of the gather rule's shape is refused again when this is dropped"]
pub fn gathering() -> Gathering {
    Gathering(ASKED.with(|c| c.replace(true)))
}

/// A column type, canonical enough that two spellings of one Postgres type compare equal.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct TypeKey {
    /// Base type with aliases resolved, e.g. `int4` for `INT`, `INTEGER` and `SERIAL`.
    pub name: String,
    /// Written with a modifier, e.g. `varchar(10)`. Allowed on a *column*: both sides then apply the
    /// same assignment coercion from the base type (the length check, the rounding). Refused on a
    /// *cast*: an explicit cast to `varchar(10)` truncates, where assignment raises.
    pub modded: bool,
    /// An array type. Refused as a column: `unnest` flattens every dimension.
    pub array: bool,
}

impl TypeKey {
    pub fn plain(&self) -> bool {
        !self.modded && !self.array
    }
}

/// Canonicalise a type as sqlparser renders it.
pub fn type_key(dt: &DataType) -> TypeKey {
    let (inner, array) = match dt {
        DataType::Array(elem) => {
            use ArrayElemTypeDef as E;
            match elem {
                // `T ARRAY` is Postgres's other spelling of `T[]`.
                E::SquareBracket(t, _) | E::AngleBracket(t) | E::Parenthesis(t) | E::Qualified(t, _) => {
                    (format!("{t}"), true)
                }
                E::None => ("".to_string(), true),
                // `ARRAY(T NOT NULL)` is no Postgres type; keyed by its whole spelling, it equals no
                // type the rule accepts.
                E::ParenthesisNotNull(_) => (format!("{dt}"), true),
            }
        }
        other => (format!("{other}"), false),
    };
    let mut s = inner.trim().to_string();
    let mut array = array;
    while let Some(stripped) = s.strip_suffix("[]") {
        s = stripped.trim_end().to_string();
        array = true;
    }
    // A modifier is anything in parentheses. It can sit inside the name: `timestamp(3) with time
    // zone` is `timestamptz` with a precision, so what follows the parentheses is kept.
    let (mut base, modded) = match s.find('(') {
        Some(i) => {
            let after = s[i..].find(')').map_or("", |j| s[i + j + 1..].trim());
            (format!("{} {after}", s[..i].trim()).trim().to_string(), true)
        }
        None => (s, false),
    };
    // `pg_catalog` is where the built-in types live, so `pg_catalog.date` is `date`; and schema
    // qualifiers are dropped, as everywhere else in sqleq, so `public.e` is `e`.
    if base.len() > 11 && base[..11].eq_ignore_ascii_case("pg_catalog.") {
        base = base[11..].to_string();
    }
    for public in ["public.", "\"public\"."] {
        if base.len() > public.len() && base[..public.len()].eq_ignore_ascii_case(public) {
            base = base[public.len()..].to_string();
        }
    }
    // A quoted name is exactly its contents (`"json"` is `json`); an unquoted one folds to lower case.
    let lower = match base.strip_prefix('"').and_then(|b| b.strip_suffix('"')) {
        Some(inner) if !inner.contains('"') => inner.to_string(),
        _ => base.to_ascii_lowercase(),
    };
    let name = match lower.as_str() {
        "int" | "integer" | "int4" | "serial" | "serial4" => "int4",
        "bigint" | "int8" | "bigserial" | "serial8" => "int8",
        "smallint" | "int2" | "smallserial" | "serial2" => "int2",
        "bool" | "boolean" => "bool",
        "real" | "float4" => "float4",
        "double precision" | "float8" | "double" => "float8",
        "numeric" | "decimal" => "numeric",
        "varchar" | "character varying" => "varchar",
        "timestamp" | "timestamp without time zone" => "timestamp",
        "timestamptz" | "timestamp with time zone" => "timestamptz",
        "time" | "time without time zone" => "time",
        "timetz" | "time with time zone" => "timetz",
        other => other,
    }
    .to_string();
    // `char`/`character` without a length is `char(1)`, and so is `nchar`, which the parser reads
    // as a name like any other; a bare `float` is `float8` only by default precision. Treat each
    // as modified rather than guess.
    //
    // An unquoted `bit` without a length is `bit(1)` as well, and a cast to it truncates:
    // `unnest($2::bit[])` stores one bit of each element where `VALUES ($1, $2)` raises on a longer
    // one. The quoted `"bit"` is the type with no length, and `base` still has its quotes.
    let modded = modded
        || base.eq_ignore_ascii_case("bit")
        || base.eq_ignore_ascii_case("nchar")
        || matches!(name.as_str(), "char" | "character" | "bpchar" | "float");
    TypeKey { name, modded, array }
}

/// `(element, column)` base types for which an unnest element may differ from its column's type: the
/// element type holds every value of the column's type, and assigning it back gives the same value.
/// Lean's kernel checks the same list, `Sqleq.widens`, by id.
pub const WIDENS: &[(&str, &str)] =
    &[("int8", "int4"), ("int8", "int2"), ("int4", "int2"), ("text", "varchar"), ("varchar", "text")];

/// How a base type [`WIDENS`] names as a column's is spelled in a cast.
fn spelled(name: &str) -> Option<&'static str> {
    Some(match name {
        "int2" => "SMALLINT",
        "int4" => "INTEGER",
        "text" => "TEXT",
        "varchar" => "VARCHAR",
        _ => return None,
    })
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

/// `CAST(x AS t)` and `x::t`; `TRY_CAST` and `SAFE_CAST` are not Postgres casts.
fn postgres_cast(kind: &CastKind) -> bool {
    matches!(kind, CastKind::Cast | CastKind::DoubleColon)
}

/// A `VALUES` cell the rule binds.
enum Cell<'a> {
    /// `$n`, and the type it is cast to when it is.
    Param(u32, Option<&'a DataType>),
    Null,
}

const NOT_PLAIN: &str = "a VALUES cell that is not a parameter, a parameter cast to its column's type, or NULL; \
                         Lean's weaker claims for a generated or computed cell are not a prover's";

fn cell(e: &Expr) -> Result<Cell<'_>, String> {
    if let Some(n) = placeholder(e) {
        return Ok(Cell::Param(n, None));
    }
    match strip(e) {
        Expr::Value(v) if matches!(v.value, Value::Null) => Ok(Cell::Null),
        Expr::Cast { kind, expr, data_type, format: None, .. } if postgres_cast(kind) => match placeholder(expr) {
            Some(n) => Ok(Cell::Param(n, Some(data_type))),
            None => Err(NOT_PLAIN.to_string()),
        },
        _ => Err(NOT_PLAIN.to_string()),
    }
}

/// An `unnest` argument `$p::T[]`: the parameter and the element type `T`.
fn unnest_arg(e: &Expr) -> Result<(u32, &DataType), String> {
    let not_one = || "an unnest argument that is not a parameter cast to an array type".to_string();
    let Expr::Cast { kind, expr, data_type: DataType::Array(elem), format: None, .. } = strip(e) else {
        return Err(not_one());
    };
    let (true, Some(n)) = (postgres_cast(kind), placeholder(expr)) else {
        return Err(not_one());
    };
    use ArrayElemTypeDef as E;
    let elem = match elem {
        E::SquareBracket(t, None) | E::AngleBracket(t) | E::Parenthesis(t) => &**t,
        // A sized array, one with no element type, and the spellings the frontend does not read
        // (`T ARRAY`) or Postgres does not have.
        E::SquareBracket(_, Some(_)) | E::None | E::ParenthesisNotNull(_) | E::Qualified(..) => {
            return Err(format!("unnest argument ${n} is cast to an array type the rule does not read"));
        }
    };
    if matches!(elem, DataType::Array(_)) {
        return Err(format!("unnest argument ${n} is a multi-dimensional array"));
    }
    Ok((n, elem))
}

/// The rows of a source that is a `VALUES` list as it stands.
fn values_rows(i: &Insert) -> Option<Vec<&Vec<Expr>>> {
    let q = i.source.as_deref()?;
    let SetExpr::Values(v) = q.body.as_ref() else {
        return None;
    };
    // A clause around the list (`ORDER BY`, `LIMIT`, `WITH`) renders, so this is the list alone.
    if q.to_string() != q.body.to_string() {
        return None;
    }
    Some(v.rows.iter().map(|r| &r.content).collect())
}

/// A call of `unnest` in a `FROM`: its arguments and its alias.
type Call<'a> = (Vec<&'a Expr>, Option<&'a TableAlias>);

/// The arguments and the alias of `tf`, where it is a call of `unnest` in a `FROM`. `Err` for one
/// the rule does not read: with `WITH ORDINALITY` or an offset, `LATERAL`, or a named argument.
fn unnest_call(tf: &TableFactor) -> Option<Result<Call<'_>, String>> {
    let unread = || Some(Err("unnest WITH ORDINALITY, WITH OFFSET or LATERAL".to_string()));
    match tf {
        TableFactor::UNNEST { alias, array_exprs, with_offset: false, with_offset_alias: None, with_ordinality: false } => {
            Some(Ok((array_exprs.iter().collect(), alias.as_ref())))
        }
        TableFactor::UNNEST { .. } => unread(),
        TableFactor::Function { name, .. } if !crate::catalog::obj_name(name).eq_ignore_ascii_case("unnest") => None,
        TableFactor::Function { lateral: false, args, with_ordinality: false, alias, .. } => Some(
            args.iter()
                .map(|a| match a {
                    FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Ok(e),
                    _ => Err("an unnest argument that is named or a wildcard".to_string()),
                })
                .collect::<Result<Vec<_>, _>>()
                .map(|args| (args, alias.as_ref())),
        ),
        TableFactor::Function { .. } => unread(),
        _ => None,
    }
}

/// Every `$N` a statement writes, and every call of `unnest` in a `FROM` it holds.
#[derive(Default)]
struct Reads {
    placeholders: usize,
    calls: Vec<TableFactor>,
}

impl Visitor for Reads {
    type Break = ();

    fn pre_visit_table_factor(&mut self, tf: &TableFactor) -> ControlFlow<()> {
        if unnest_call(tf).is_some() {
            self.calls.push(tf.clone());
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<()> {
        if matches!(e, Expr::Value(v) if matches!(v.value, Value::Placeholder(_))) {
            self.placeholders += 1;
        }
        ControlFlow::Continue(())
    }
}

fn reads(st: &Statement) -> Reads {
    let mut found = Reads::default();
    let _ = Visit::visit(st, &mut found);
    found
}

/// Writes the bound rows where the statement's one call of `unnest` stands.
struct Replace(Option<TableFactor>);

impl VisitorMut for Replace {
    type Break = ();

    fn pre_visit_table_factor(&mut self, tf: &mut TableFactor) -> ControlFlow<()> {
        if unnest_call(tf).is_some() {
            if let Some(rows) = self.0.take() {
                *tf = rows;
            }
        }
        ControlFlow::Continue(())
    }
}

/// A column's declared type, as the catalog keeps its spelling, read back as a type.
pub(crate) fn declared(text: &str) -> Option<DataType> {
    let mut parsed = crate::parse::sql(&crate::DIALECT, &format!("SELECT CAST(NULL AS {text})")).ok()?;
    let Some(Statement::Query(q)) = parsed.pop() else { return None };
    let SetExpr::Select(s) = *q.body else { return None };
    match s.projection.into_iter().next() {
        Some(SelectItem::UnnamedExpr(Expr::Cast { data_type, .. })) => Some(data_type),
        _ => None,
    }
}

/// The `VALUES` rows as the `unnest` side's arrays hold them: cell `(i, j)` is element `i` of
/// array `$j`, written in the `VALUES` side's parameters. Each is cast to the array's element
/// type, which is the type a query over the call reads it at. `stored` says the rows are the
/// `INSERT`'s source as they stand, where a `NULL` needs no type: it is stored as the column's
/// `NULL` whatever type it had, and the list is then the `VALUES` side's own.
fn bound_rows(
    cat: &Catalog,
    a: &Insert,
    rows: &[&Vec<Expr>],
    args: &[&Expr],
    stored: bool,
) -> Result<Vec<Vec<String>>, String> {
    let TableObject::TableName(name) = &a.table else {
        return Err("an INSERT target that is not a plain table".to_string());
    };
    let table = cat
        .resolve(name)
        .map(|i| &cat.tables[i])
        .ok_or_else(|| format!("no declared schema for INSERT target {}", crate::catalog::display_name(name)))?;
    // The columns the rows go to. Without a list they are the table's first columns, in the order
    // the DDL declares them and as many as a row has, which is how `dml::insert_pair` reads the
    // statement the rule binds.
    let of_table = &table.cols[..table.n_declared];
    let listed: Vec<String> = match a.columns.is_empty() {
        false => {
            let mut listed = Vec::with_capacity(a.columns.len());
            for c in &a.columns {
                let [part] = c.0.as_slice() else { return Err("a qualified INSERT column".to_string()) };
                let col = part.as_ident().map(crate::dml::fold_ident);
                listed.push(col.ok_or("an INSERT column that is not an identifier")?);
            }
            listed
        }
        true => {
            let width = rows.first().map_or(0, |r| r.len());
            if width > of_table.len() {
                return Err(format!(
                    "a VALUES row {width} cells wide, for the {} columns of {}",
                    of_table.len(),
                    table.name
                ));
            }
            of_table[..width].iter().map(|(d, _)| d.clone()).collect()
        }
    };
    let k = listed.len();
    if rows.iter().any(|r| r.len() != k) {
        return Err(format!("a VALUES row that is not {k} cells wide, for {k} target columns"));
    }
    if args.len() != k {
        return Err(format!("unnest has {} arrays for the {k} columns of the VALUES rows", args.len()));
    }
    // The column each `VALUES` column is stored in, by its declared type.
    let mut columns = Vec::with_capacity(k);
    for col in listed {
        let at = of_table
            .iter()
            .position(|(d, _)| *d == col)
            .ok_or_else(|| format!("INSERT lists {col}, which {} does not declare", table.name))?;
        let ty = table.declared_types.get(at).filter(|t| !t.is_empty()).and_then(|t| declared(t));
        let ty = ty.ok_or_else(|| format!("column {col} has no declared type to hold the unnest argument to"))?;
        let key = type_key(&ty);
        // `unnest` flattens every dimension of an array, and returns one column for each field
        // of a row, so no gather produces either.
        if key.array {
            return Err(format!("column {col} has an array type"));
        }
        if cat.row_types.names(&ty) {
            return Err(format!("column {col} has a row type"));
        }
        columns.push((col, key));
    }
    let mut elems = Vec::with_capacity(k);
    for (j, arg) in args.iter().enumerate() {
        let (p, elem) = unnest_arg(arg)?;
        if p as usize != j + 1 {
            return Err("unnest arguments that are not $1..$k in order".to_string());
        }
        let (col, key) = &columns[j];
        let e = type_key(elem);
        if e.modded {
            return Err(format!("unnest argument ${p} is cast to {elem}[]: an explicit cast with a modifier truncates"));
        }
        let widens = WIDENS.contains(&(e.name.as_str(), key.name.as_str()));
        if e.array || !(e.name == key.name || widens) {
            return Err(format!(
                "unnest argument ${p} is {elem}[], not the type of column {col} or one that holds its every value"
            ));
        }
        elems.push((elem, widens));
    }
    let mut used = Vec::new();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let mut bound = Vec::with_capacity(k);
        for (j, e) in row.iter().enumerate() {
            let (col, key) = &columns[j];
            let (elem, widens) = elems[j];
            // The cell's value, of the column's base type, as the `VALUES` side computes it.
            let value = match cell(e)? {
                Cell::Null => {
                    bound.push(if stored { "NULL".to_string() } else { format!("CAST(NULL AS {elem})") });
                    continue;
                }
                Cell::Param(n, cast) => {
                    if n == 0 || (n as usize - 1) % k != j {
                        return Err(format!("${n} is not pinned to one column: it is in column {}", j + 1));
                    }
                    used.push(n);
                    match cast {
                        Some(t) => {
                            let cast = type_key(t);
                            if cast.name != key.name || !cast.plain() {
                                return Err(format!("${n} is cast to {t}, not the type of column {col}"));
                            }
                            format!("CAST(${n} AS {t})")
                        }
                        // The parameter's type is the column's, as Postgres infers it of a cell.
                        // It is stated where the array's element type is another, and is the
                        // element type otherwise.
                        None => match (widens, spelled(&key.name)) {
                            (false, _) => format!("${n}"),
                            (true, Some(base)) => format!("CAST(${n} AS {base})"),
                            (true, None) => return Err(format!("column {col} has a type the rule spells no cast to")),
                        },
                    }
                }
            };
            bound.push(format!("CAST({value} AS {elem})"));
        }
        out.push(bound);
    }
    // A number no cell uses has nothing to take its type from, so Postgres does not prepare the
    // `VALUES` side.
    used.sort_unstable();
    used.dedup();
    if let Some((_, missing)) = used.iter().zip(1..).find(|(n, i)| **n != *i) {
        return Err(format!("${missing} is never used, so the VALUES side does not prepare"));
    }
    Ok(out)
}

/// Whether `q` is `SELECT * FROM <tf>` and nothing else: no `WHERE`, join, `DISTINCT`, `ORDER BY`
/// or `LIMIT`, each of which renders.
fn selects_all_of(q: &Query, tf: &TableFactor) -> bool {
    q.to_string() == format!("SELECT * FROM {tf}")
}

/// The names the columns of a call of `unnest` go by, and the name of the call's rows. A name
/// the statement does not give is one no statement can write (`__sqleq_` begins no identifier of
/// the input, `lower::refuse_reserved_identifiers`): Postgres calls each such column `unnest`,
/// which a derived table's columns cannot all be.
fn alias_of(alias: Option<&TableAlias>, k: usize) -> Result<String, String> {
    let fresh = |j: usize| format!("__sqleq_gather_{}", j + 1);
    let (name, columns) = match alias {
        // One array and no name: Postgres calls the rows and their column `unnest`.
        None if k == 1 => (Ident::new("unnest"), vec!["unnest".to_string()]),
        None => (Ident::new("__sqleq_gather"), Vec::new()),
        Some(a) => {
            if a.columns.iter().any(|c| c.data_type.is_some()) {
                return Err("an unnest alias that declares a column's type".to_string());
            }
            (a.name.clone(), a.columns.iter().map(|c| c.name.to_string()).collect())
        }
    };
    if columns.len() > k {
        return Err(format!("an unnest alias that names {} columns of {k}", columns.len()));
    }
    // One array and a name for its rows alone: Postgres calls the column by that name.
    let columns: Vec<String> = match (alias, columns.is_empty(), k) {
        (Some(a), true, 1) => vec![a.name.to_string()],
        _ => (0..k).map(|j| columns.get(j).cloned().unwrap_or_else(|| fresh(j))).collect(),
    };
    Ok(format!("{name} ({})", columns.join(", ")))
}

/// Rewrite a pair of the gather rule's shape into the pair the rule binds it to: the `unnest`
/// side's call of `unnest` becomes the `VALUES` side's rows (the module docs). `Err` says why the
/// rule does not bind the pair, and leaves the statements as they were.
pub(crate) fn bind(cat: &Catalog, statements: &mut [Statement]) -> Result<(), String> {
    let inserts: Vec<usize> =
        (0..statements.len()).filter(|&i| matches!(statements[i], Statement::Insert(_))).collect();
    let &[i, j] = inserts.as_slice() else {
        return Err("the pair is not two INSERT statements".to_string());
    };
    let insert = |at: usize| match &statements[at] {
        Statement::Insert(i) => i,
        _ => unreachable!("picked as an INSERT"),
    };
    let (v, u) = match (values_rows(insert(i)).is_some(), values_rows(insert(j)).is_some()) {
        (true, false) => (i, j),
        (false, true) => (j, i),
        (true, true) => return Err("both statements insert a VALUES list".to_string()),
        (false, false) => return Err("neither statement inserts a VALUES list as it stands".to_string()),
    };
    let (a, b) = (insert(v), insert(u));
    let rows = values_rows(a).expect("read above");
    let source = b.source.as_deref().ok_or("an INSERT with no source")?;
    let found = reads(&statements[u]);
    let [call] = found.calls.as_slice() else {
        return Err(format!("the unnest side calls unnest in a FROM {} times, not once", found.calls.len()));
    };
    let (args, alias) = unnest_call(call).expect("found as a call")?;
    if found.placeholders != args.len() {
        return Err("a parameter outside the unnest arguments".to_string());
    }
    let stored = selects_all_of(source, call);
    let bound = bound_rows(cat, a, &rows, &args, stored)?;
    // Every parameter of the `VALUES` side is a cell: a `$N` in a tail is numbered for one side.
    let cells = rows.iter().flat_map(|r| r.iter()).filter(|e| matches!(cell(e), Ok(Cell::Param(..)))).count();
    if reads(&statements[v]).placeholders != cells {
        return Err("a parameter outside the VALUES rows".to_string());
    }
    let list = bound.iter().map(|r| format!("({})", r.join(", "))).collect::<Vec<_>>().join(", ");
    let parse = |text: String| {
        let mut parsed = crate::parse::sql(&crate::DIALECT, &text).map_err(|e| format!("internal: {e}"))?;
        match parsed.pop() {
            Some(Statement::Query(q)) if parsed.is_empty() => Ok(*q),
            _ => Err("internal: the bound rows are not one query".to_string()),
        }
    };
    if stored {
        // The rows of `SELECT * FROM unnest(…)` in the order of the arrays, which is the order of
        // the list.
        let rows = parse(format!("VALUES {list}"))?;
        let Statement::Insert(b) = &mut statements[u] else { unreachable!("picked as an INSERT") };
        b.source = Some(Box::new(rows));
        return Ok(());
    }
    let derived = parse(format!("SELECT * FROM (VALUES {list}) AS {}", alias_of(alias, args.len())?))?;
    let SetExpr::Select(mut select) = *derived.body else {
        return Err("internal: the bound rows are not a SELECT".to_string());
    };
    let rows = select.from.pop().map(|twj| twj.relation).ok_or("internal: the bound rows have no FROM")?;
    let mut replace = Replace(Some(rows));
    let _ = VisitMut::visit(&mut statements[u], &mut replace);
    match replace.0 {
        None => Ok(()),
        Some(_) => Err("internal: the call of unnest was not found again".to_string()),
    }
}
