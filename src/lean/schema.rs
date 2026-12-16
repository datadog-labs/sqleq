// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The target tables' columns, read from DDL, at the precision the Lean checker needs.
//!
//! The frontend's catalog is not enough here: it collapses every type to one of five prover types,
//! and the gather rule's soundness turns on whether an `unnest` element type *is* the column's type.
//! `int4[]` into a `bigint` column, or `varchar(10)[]` into a `varchar(20)` one, gives the two sides
//! different assignment coercions. So this keeps each column's type as Postgres names it, with
//! aliases resolved, and marks the two things the checker refuses outright: a type modifier (the
//! length in `varchar(10)`, the precision in `numeric(10,2)`) and an array type.

use std::collections::{HashMap, HashSet};

use crate::internals::enforced_per_statement;
use sqlparser::ast::{DataType, Expr, Ident, ObjectName, Statement, Value};

use crate::lean::recognize::{Generated, Seq};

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
            use sqlparser::ast::ArrayElemTypeDef as E;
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

/// An identifier as Postgres resolves it: unquoted names fold to lower case, in ASCII only (so `Éx`
/// stays `Éx`), and quoted ones do not fold.
pub fn fold(id: &Ident) -> String {
    match id.quote_style {
        None => id.value.to_ascii_lowercase(),
        Some(_) => id.value.clone(),
    }
}

/// The last part of a possibly qualified name, folded. `None` for a non-identifier part.
pub fn last_name(name: &ObjectName) -> Option<String> {
    name.0.last().and_then(|p| p.as_ident()).map(fold)
}

/// How a column the `INSERT` omits gets its value, as the witness model sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultKind {
    /// No default, or `DEFAULT NULL`.
    Null,
    /// One value for every row of the statement: a constant, a statement clock (`now()`), or a
    /// default we do not recognise. Unrecognised defaults land here on purpose: it is the choice
    /// that makes rows collide most, so it can only withhold a witness, never invent one.
    Same,
    /// A new value per row: a sequence, an identity, `gen_random_uuid()`.
    Fresh,
}

/// The functions a `DEFAULT` of which gives each row a new value, [`DefaultKind::Fresh`].
///
/// A function that gives a new value per call is volatile, so each of these must also be on the
/// frontend's [`crate::VOLATILE_FUNCTIONS`], the one list of volatile functions;
/// [`default_kind`] checks both, and a test keeps every entry here on that list. Volatile is not
/// enough to be here: a clock (`clock_timestamp`), a sequence read (`currval`) or a function called
/// for its effect can give two rows the same value, so a default calling one stays
/// [`DefaultKind::Same`], the direction that can only withhold a witness.
const FRESH_DEFAULTS: &[&str] = &[
    "nextval",
    "gen_random_uuid",
    "uuid_generate_v1",
    "uuid_generate_v1mc",
    "uuid_generate_v4",
    "uuid_generate_v7",
    "uuidv4",
    "uuidv7",
    "random",
    "gen_random_bytes",
];

/// Classify a `DEFAULT` expression.
pub fn default_kind(e: &Expr) -> DefaultKind {
    match e {
        Expr::Nested(inner) => default_kind(inner),
        Expr::Value(v) if matches!(v.value, Value::Null) => DefaultKind::Null,
        Expr::Function(f) => {
            let name = last_name(&f.name).unwrap_or_default();
            if FRESH_DEFAULTS.contains(&name.as_str()) && crate::is_volatile(&name) {
                DefaultKind::Fresh
            } else {
                DefaultKind::Same
            }
        }
        // `'x'::text`, `nextval('s'::regclass)` is a Function above; a cast of anything else is
        // judged by what it casts.
        Expr::Cast { expr, .. } => match default_kind(expr) {
            DefaultKind::Null => DefaultKind::Null,
            k => k,
        },
        _ => DefaultKind::Same,
    }
}

/// What a column's default is, at the precision a `DEFAULT` cell needs: whether its value is fixed
/// by the schema, drawn from a sequence, or made by a generator the checker knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefaultSource {
    /// No default, or a constant: a literal, possibly cast, or `NULL`.
    Constant,
    /// `nextval('s')`, a serial or an identity, by the sequence's name.
    Sequence(String),
    /// One of the recognised generators, such as `now()` or `gen_random_uuid()`.
    Generator,
    /// Anything else: an unrecognised function, or an expression around one.
    Other,
}

/// The names of the functions raw DDL declares, by its words (lower-cased): `create [or replace]
/// function [schema.]name(`. Read off the text, so that a declaration sqlparser cannot read still
/// counts. A quoted name is folded with the rest, which can only declare more.
fn declared_functions(words: &[String]) -> HashSet<String> {
    let mut out = HashSet::new();
    for (i, w) in words.iter().enumerate() {
        let after_create = i >= 1 && words[i - 1] == "create";
        let after_replace = i >= 3 && words[i - 1] == "replace" && words[i - 2] == "or" && words[i - 3] == "create";
        if w != "function" || !(after_create || after_replace) {
            continue;
        }
        if let Some(name) = words.get(i + 1) {
            let name = name.split('(').next().unwrap_or(name);
            let bare = name.rsplit('.').next().unwrap_or(name).trim_matches('"');
            if !bare.is_empty() {
                out.insert(bare.to_string());
            }
        }
    }
    out
}

/// Classify a `DEFAULT` expression for a `DEFAULT` cell. `declared` holds the names of the functions
/// the DDL itself declares, folded and unqualified.
///
/// A generator is recognised by its name, and the captured DDL is what says whose function a name
/// is. One it declares is its author's, and may do anything, read a sequence included, so a default
/// that calls it is [`DefaultSource::Other`] however it is spelled. One it does not declare is the
/// extension's or the server's, and then the schema it is written under does not matter:
/// `public.uuid_generate_v4()` is `uuid_generate_v4()`. Only a default is read so; a `VALUES` cell
/// keeps the rule of `recognize::generator`.
///
/// An expression over the statement's clock is a generator too (`statement_clock`):
/// `EXTRACT(epoch FROM CURRENT_TIMESTAMP) * 1000` takes one value per statement, as `now()` does.
pub fn default_source(e: &Expr, declared: &HashSet<String>) -> DefaultSource {
    use crate::lean::recognize::generator;
    let clock_or_other = |e: &Expr| match statement_clock(e, declared) {
        Some(true) => DefaultSource::Generator,
        _ => DefaultSource::Other,
    };
    match e {
        Expr::Nested(inner) => default_source(inner, declared),
        Expr::Value(_) | Expr::TypedString(_) => DefaultSource::Constant,
        Expr::UnaryOp { expr, .. } if matches!(expr.as_ref(), Expr::Value(_)) => DefaultSource::Constant,
        Expr::Cast { expr, .. } => match default_source(expr, declared) {
            // A cast of an expression is an expression: the clock decides.
            DefaultSource::Other => clock_or_other(e),
            source => source,
        },
        Expr::Function(f) => {
            if last_name(&f.name).is_some_and(|n| declared.contains(&n)) {
                return DefaultSource::Other;
            }
            match generator(f).or_else(|refused| bare_generator(f).map_or(Err(refused), |bare| generator(&bare))) {
                Ok(g) => match g.seq {
                    Some(Seq::Named(s)) => DefaultSource::Sequence(s),
                    // A DDL default has no parameter to name a sequence with.
                    Some(Seq::Param(_)) => DefaultSource::Other,
                    None => DefaultSource::Generator,
                },
                Err(_) => clock_or_other(e),
            }
        }
        other => clock_or_other(other),
    }
}

/// `f` under its bare name, when it is a schema-qualified call to one of the generators that take
/// no argument ([`crate::lean::recognize::GENERATORS`]). Not `nextval`: its argument names a
/// sequence, and which `nextval` a qualified one is has never been asked.
fn bare_generator(f: &sqlparser::ast::Function) -> Option<sqlparser::ast::Function> {
    let name = last_name(&f.name)?;
    if f.name.0.len() < 2 || !crate::lean::recognize::GENERATORS.iter().any(|(g, _, _)| *g == name) {
        return None;
    }
    let mut bare = f.clone();
    bare.name = ObjectName(vec![f.name.0.last()?.clone()]);
    Some(bare)
}

/// Whether `e` is built of the statement's clock and constants alone: `Some(true)` when it reads
/// the clock, `Some(false)` when it is a constant expression, `None` when anything else is in it.
///
/// The clock is one of the generators that take one value per statement (`now()`,
/// `CURRENT_TIMESTAMP`, `statement_timestamp()`, ...), so an expression over it and constants takes
/// one value per statement too. `clock_timestamp()` is not one here: it differs between rows, and
/// what an expression makes of two readings a moment apart is not the one value the witness gives
/// the column. Around the clock only what is immutable or depends on the session alone is read:
/// parentheses, a cast, unary `+` and `-`, the arithmetic operators, `EXTRACT`, `AT TIME ZONE`, and
/// a few functions by name, none of which the DDL may declare. A column, a subquery, a volatile or
/// an unknown function is `None`.
fn statement_clock(e: &Expr, declared: &HashSet<String>) -> Option<bool> {
    use sqlparser::ast::{BinaryOperator as B, FunctionArg, FunctionArgExpr, FunctionArguments, UnaryOperator as U};
    const AROUND: &[&str] = &["date_trunc", "date_part", "timezone", "ceiling", "round", "trunc"];
    let both = |a: bool, b: bool| a || b;
    match e {
        Expr::Value(_) | Expr::TypedString(_) => Some(false),
        // `floor(x)` and `ceil(x)` have nodes of their own in sqlparser's tree.
        Expr::Nested(x)
        | Expr::Cast { expr: x, .. }
        | Expr::Extract { expr: x, .. }
        | Expr::Floor { expr: x, .. }
        | Expr::Ceil { expr: x, .. } => statement_clock(x, declared),
        Expr::UnaryOp { op: U::Plus | U::Minus, expr } => statement_clock(expr, declared),
        Expr::BinaryOp { left, op: B::Plus | B::Minus | B::Multiply | B::Divide | B::Modulo, right } => {
            Some(both(statement_clock(left, declared)?, statement_clock(right, declared)?))
        }
        Expr::AtTimeZone { timestamp, time_zone } => {
            Some(both(statement_clock(timestamp, declared)?, statement_clock(time_zone, declared)?))
        }
        Expr::Function(f) => {
            let name = last_name(&f.name)?;
            if declared.contains(&name) {
                return None;
            }
            if let Ok(g) = crate::lean::recognize::generator(f) {
                return (g.seq.is_none() && g.kind == crate::lean::recognize::GenKind::Once && g.func != "clock_timestamp")
                    .then_some(true);
            }
            let builtin = match f.name.0.as_slice() {
                [_] => true,
                [schema, _] => schema.as_ident().is_some_and(|s| fold(s) == "pg_catalog"),
                _ => false,
            };
            let plain = !f.uses_odbc_syntax
                && matches!(f.parameters, FunctionArguments::None)
                && f.filter.is_none()
                && f.null_treatment.is_none()
                && f.over.is_none()
                && f.within_group.is_empty();
            let FunctionArguments::List(list) = &f.args else { return None };
            if !builtin || !plain || !AROUND.contains(&name.as_str()) || list.duplicate_treatment.is_some() || !list.clauses.is_empty() {
                return None;
            }
            let mut clock = false;
            for a in &list.args {
                let FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) = a else { return None };
                clock |= statement_clock(x, declared)?;
            }
            Some(clock)
        }
        _ => None,
    }
}

/// What `e` does to sequences: the sequences whose `nextval` it calls (by string literal), and
/// whether it reads or sets sequence state any other way (`currval`, `lastval`, `setval`, or
/// `nextval` of something that is not a literal).
pub fn sequence_use(e: &Expr) -> (Vec<String>, bool) {
    let mut seqs = Vec::new();
    let mut state = false;
    let _ = sqlparser::ast::visit_expressions(e, |x| {
        if let Expr::Function(f) = x {
            match last_name(&f.name).as_deref() {
                Some("nextval") => match crate::lean::recognize::generator(f) {
                    Ok(Generated { seq: Some(Seq::Named(s)), .. }) => seqs.push(s),
                    _ => state = true,
                },
                Some("currval" | "lastval" | "setval") => state = true,
                _ => {}
            }
        }
        std::ops::ControlFlow::<()>::Continue(())
    });
    (seqs, state)
}

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    /// The type as the DDL writes it, e.g. `character varying(8)`. For the Postgres replay.
    pub raw_type: String,
    /// The `DEFAULT` expression as written, if any. For the Postgres replay.
    pub default_text: Option<String>,
    pub ty: TypeKey,
    pub nullable: bool,
    pub default: DefaultKind,
    /// `GENERATED ALWAYS` (an identity or a computed column): an explicit value is an error.
    pub always: bool,
    /// The default, as a `DEFAULT` cell sees it.
    pub source: DefaultSource,
    /// The sequences the default draws from. A serial or identity draws from `<table>_<column>_seq`.
    pub seqs: Vec<String>,
    /// The default reads or sets sequence state another way: `currval`, `lastval`, `setval`.
    pub seq_state: bool,
}

/// A uniqueness constraint or unique index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unique {
    /// The constraint's name, where `ON CONFLICT ON CONSTRAINT` could name it.
    pub name: Option<String>,
    pub cols: Vec<usize>,
    /// `NULLS NOT DISTINCT`
    pub nnd: bool,
    /// A partial index (`WHERE …`): treated as total when checking collisions, which only adds
    /// them. It is inferred as an arbiter only through `pred`.
    pub partial: bool,
    /// A partial index's predicate, where it is nothing but `IS [NOT] NULL` tests on the table's
    /// columns joined by `AND` (`null_tests`): each column and whether its test is `IS NULL`,
    /// sorted. `None` for a total index, and for a partial one whose predicate is anything else:
    /// that one is never the witness's arbiter, though Postgres may infer it, so a target that
    /// could imply it gets no witness (`translate::conflict`).
    pub pred: Option<Vec<(usize, bool)>>,
    /// On expressions rather than bare columns: `cols` are the columns the expressions read.
    /// Never inferred as an arbiter.
    pub expr: bool,
    /// `DEFERRABLE`, or `INITIALLY DEFERRED`, which implies it: the frontend's own test
    /// (`enforced_per_statement`). Postgres never takes such a constraint as an `ON CONFLICT`
    /// arbiter, and raises instead (see `translate::conflict`). It still counts for collisions: a
    /// witness is a run that commits on its own, so a deferred key is checked all the same.
    pub deferrable: bool,
}

/// The tests of a predicate that is nothing but `col IS [NOT] NULL` on unqualified columns, joined
/// by `AND`, under any parentheses: each column, named as `ident` reads it, and whether its test is
/// `IS NULL`; sorted, each once. `None` for any other predicate.
///
/// These are the predicates of a partial unique index, and of the `ON CONFLICT` target that infers
/// one, that this model reads. Postgres infers the index when the target's predicate implies the
/// index's, and it proves that of two such chains by finding each clause of the index's among the
/// target's. So the index's tests being among the target's is exactly when it is an arbiter, and
/// the order and the parentheses pg_dump adds do not matter. Any other predicate (a comparison, a
/// call, an `OR`) would need Postgres's own prover to compare, and is left out.
///
/// An unquoted word that Postgres does not take as a column's name (`idents::keyword`) is not a
/// column: `current_role IS NULL` tests the function's result, whatever columns the table has,
/// and only `"current_role" IS NULL` the column. sqlparser reads some such words as calls and
/// hands the rest back as identifiers, so they are told apart here.
pub(crate) fn null_tests(e: &Expr, ident: &dyn Fn(&Ident) -> String) -> Option<Vec<(String, bool)>> {
    fn walk(e: &Expr, ident: &dyn Fn(&Ident) -> String, out: &mut Vec<(String, bool)>) -> Option<()> {
        match e {
            Expr::Nested(x) => walk(x, ident, out),
            Expr::BinaryOp { left, op: sqlparser::ast::BinaryOperator::And, right } => {
                walk(left, ident, out)?;
                walk(right, ident, out)
            }
            Expr::IsNull(x) | Expr::IsNotNull(x) => {
                let mut col = &**x;
                while let Expr::Nested(inner) = col {
                    col = inner;
                }
                let Expr::Identifier(id) = col else { return None };
                if id.quote_style.is_none() && crate::lean::idents::keyword(&id.value.to_ascii_lowercase()) {
                    return None;
                }
                out.push((ident(id), matches!(e, Expr::IsNull(_))));
                Some(())
            }
            _ => None,
        }
    }
    let mut out = Vec::new();
    walk(e, ident, &mut out)?;
    out.sort();
    out.dedup();
    Some(out)
}

/// The name Postgres gives an unnamed constraint: `t_pkey`, or `t_a_b_key` for `UNIQUE (a, b)`.
/// Only used to resolve `ON CONFLICT ON CONSTRAINT`; truncation at 63 bytes and the numeric suffix
/// Postgres adds on a clash are not reproduced, so such a name simply does not resolve.
fn default_name(table: &str, cols: &[&str], pk: bool) -> String {
    if pk {
        format!("{table}_pkey")
    } else {
        format!("{table}_{}_key", cols.join("_"))
    }
}

#[derive(Clone, Debug)]
pub struct Table {
    pub name: String,
    pub columns: Vec<Column>,
    pub uniques: Vec<Unique>,
    pub has_check: bool,
    /// Some `CHECK` on the table, one of its columns or a column's domain calls a function, which
    /// could read anything, sequence state included.
    pub check_calls: bool,
    pub has_fk: bool,
    /// Parsed only after the frontend's retry, which can drop a `NOT NULL`. Nullability is then
    /// not trustworthy in the direction a witness needs, so such a table gets none.
    pub retried: bool,
    /// The DDL also `ALTER`s this table. Constraints added that way (`ADD PRIMARY KEY`, `SET NOT
    /// NULL`) are not read, and a missed constraint is the direction that invents a witness, so
    /// such a table gets none.
    pub altered: bool,
    pub has_trigger: bool,
    /// The DDL has a rule on this table (`CREATE RULE … TO t`). A rule rewrites the `INSERT`: what
    /// runs is the rule's statement, with each cell's expression (not its value) where the rule
    /// says `NEW.column`, so a `nextval` in a cell is drawn again. No pair over such a table is read.
    pub has_rule: bool,
    /// Some DDL statement naming this table could not be read, so a constraint may be missing.
    pub unread: bool,
    /// The table has an `EXCLUDE` constraint, which the witness model does not know.
    pub has_exclude: bool,
}

impl Table {
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == name)
    }

    /// Resolve an index column to the table columns it reads. `None` flags an expression.
    fn index_cols(&self, e: &Expr, fold_names: bool) -> (Vec<usize>, bool) {
        let ident = |id: &Ident| if fold_names { id.value.to_lowercase() } else { fold(id) };
        match e {
            Expr::Identifier(id) => (self.column(&ident(id)).into_iter().collect(), false),
            Expr::CompoundIdentifier(p) => {
                (p.last().and_then(|id| self.column(&ident(id))).into_iter().collect(), false)
            }
            other => {
                let mut cols = Vec::new();
                let _ = sqlparser::ast::visit_expressions(other, |x| {
                    if let Expr::Identifier(id) = x {
                        if let Some(i) = self.column(&ident(id)) {
                            if !cols.contains(&i) {
                                cols.push(i);
                            }
                        }
                    }
                    std::ops::ControlFlow::<()>::Continue(())
                });
                (cols, true)
            }
        }
    }
}

/// Tables keyed by their unqualified, folded name. A name that two `CREATE TABLE`s share (say in
/// two schemas) maps to `None`: which one an `INSERT` means is not decidable from the name alone.
#[derive(Default, Debug)]
pub struct Schema {
    tables: HashMap<String, Option<Table>>,
    /// The DDL declares a cast of its own (`CREATE CAST`), which can stand in for a type's input
    /// function. Read off the raw text, so a mention in a comment counts too.
    pub user_casts: bool,
    /// The first statement of the DDL that is not one a computed `VALUES` cell is read beside (a
    /// `CREATE TABLE`, `INDEX`, `SCHEMA` or `SEQUENCE`, an enum type, an `INSERT`), by what it is;
    /// `None` where every statement is one.
    ///
    /// A computed cell is read off its text to do nothing but give a value, and that text means
    /// what it says only where the DDL declares nothing that a name, an operator, a cast or a
    /// read in it could resolve to: a function (`c.f` and `ceil(x)` call one without the syntax of
    /// a call), an aggregate, an operator, a cast (an assignment goes through one with no cast
    /// written), a domain (a cast to it runs its `CHECK`), a view, a rule or a policy.
    pub other_ddl: Option<&'static str>,
    /// The types the DDL declares whose values are rows, by [`bare_lower`] name: a composite type
    /// (`CREATE TYPE … AS (…)`), the row type every table and view has (a table `SELECT … INTO`
    /// creates included), and a domain over one.
    row_types: HashSet<String>,
}

/// Whether `st` is a statement a pair with a computed cell is read beside: one that declares a
/// table, an index, a schema, a sequence or an enum, or writes rows. `Err` says what it is instead.
///
/// An allow-list, and a short one: every statement off it either declares something Postgres can
/// run where the cell's text shows no call, or is one nobody has needed read beside such a cell.
fn beside_computed(st: &Statement) -> Result<(), &'static str> {
    use sqlparser::ast::UserDefinedTypeRepresentation as R;
    match st {
        Statement::CreateTable(_)
        | Statement::CreateIndex(_)
        | Statement::CreateSchema { .. }
        | Statement::CreateSequence { .. }
        | Statement::Insert(_) => Ok(()),
        Statement::CreateType { representation: Some(R::Enum { .. }), .. } => Ok(()),
        Statement::CreateType { .. } => Err("a CREATE TYPE that is not an enum"),
        Statement::CreateFunction(_) => Err("a CREATE FUNCTION"),
        Statement::CreateAggregate(_) => Err("a CREATE AGGREGATE"),
        Statement::CreateOperator(_) => Err("a CREATE OPERATOR"),
        Statement::CreateDomain(_) => Err("a CREATE DOMAIN"),
        Statement::CreateView(_) => Err("a CREATE VIEW"),
        Statement::CreateRule(_) => Err("a CREATE RULE"),
        Statement::CreatePolicy(_) => Err("a CREATE POLICY"),
        Statement::CreateTrigger(_) => Err("a CREATE TRIGGER"),
        Statement::CreateExtension(_) => Err("a CREATE EXTENSION"),
        Statement::AlterTable(_) => Err("an ALTER TABLE"),
        _ => Err("a statement that is not CREATE TABLE, INDEX, SCHEMA or SEQUENCE, or an enum type"),
    }
}

impl Schema {
    pub fn table(&self, name: &str) -> Result<&Table, String> {
        match self.tables.get(name) {
            Some(Some(t)) => Ok(t),
            Some(None) => Err(format!("table {name} is declared more than once")),
            None => Err(format!("table {name} is not declared")),
        }
    }

    /// Whether a value `col` holds is a row: its type is a composite type, a table's or a view's
    /// row type, or a domain over one, as far as the DDL declares it, or a system catalog's.
    ///
    /// `unnest` in `FROM` returns one column for each field of such an element, not one column
    /// holding the row, so `SELECT * FROM unnest($1::int[], $2::pair[])` is three columns wide.
    ///
    /// A name Postgres predefines a type under is that type, whatever the DDL declares: it looks
    /// an unqualified name up in `pg_catalog` first, so beside `CREATE TABLE point (…)` a column
    /// written `point` is still the geometric type. Written through another schema
    /// (`public.point`), it is the table's row type.
    pub fn row_type(&self, col: &Column) -> bool {
        let name = bare_lower(&col.ty.name);
        // The schema the type is written through, if any; a modifier or `[]` follows the name.
        let written = col.raw_type.split(['(', '[']).next().unwrap_or_default().trim();
        let schema = written.rsplit_once('.').map(|(q, _)| q.trim_matches('"').to_lowercase());
        let predefined = crate::catalog::PG_CATALOG_TYPES.contains(&name.as_str());
        match schema.as_deref() {
            // The views of `information_schema`, and its handful of domains with them.
            Some("information_schema") => true,
            None | Some("pg_catalog") if predefined => false,
            // Every catalog relation has a row type (`pg_class`).
            None | Some("pg_catalog") if name.starts_with("pg_") => true,
            _ => self.row_types.contains(&name),
        }
    }

    fn add(&mut self, t: Table) {
        self.tables
            .entry(t.name.clone())
            .and_modify(|e| *e = None)
            .or_insert(Some(t));
    }

    /// Read every `CREATE TABLE` among `statements`. `retried` marks statements that only parsed
    /// after the frontend's retry, which quotes every column name: their names are folded
    /// regardless of quoting, as the frontend's own catalog does.
    pub fn from_statements<'a>(statements: impl IntoIterator<Item = (&'a Statement, bool)>) -> Schema {
        Schema::from_statements_declaring(statements, HashSet::new())
    }

    /// [`Schema::from_statements`], with the names of the functions the DDL declares in statements
    /// that are not among `statements` (ones sqlparser could not read).
    fn from_statements_declaring<'a>(
        statements: impl IntoIterator<Item = (&'a Statement, bool)>,
        mut declared: HashSet<String>,
    ) -> Schema {
        use sqlparser::ast::{ColumnOption as O, GeneratedAs, NullsDistinctOption, TableConstraint as C};
        let statements: Vec<(&Statement, bool)> = statements.into_iter().collect();
        // The functions the DDL declares, before any column: a default that calls one is the
        // author's function, whatever generator it is named after (`default_source`).
        for (st, _) in &statements {
            if let Statement::CreateFunction(f) = st {
                declared.extend(last_name(&f.name));
            }
        }
        // Domains first, whatever the order of the DDL: a column of a domain type takes the
        // domain's default unless it declares its own, and the domain's CHECK applies to it.
        let mut domains: HashMap<String, (Option<&Expr>, bool, bool)> = HashMap::new();
        for (st, _) in &statements {
            if let Statement::CreateDomain(d) = st {
                if let Some(name) = last_name(&d.name) {
                    let checks = || d.constraints.iter().filter(|c| matches!(c, C::Check(_)));
                    let check_calls = checks().any(crate::lean::recognize::calls_a_function);
                    domains.insert(name, (d.default.as_ref(), checks().next().is_some(), check_calls));
                }
            }
        }
        let other_ddl = statements.iter().find_map(|(st, _)| beside_computed(st).err());
        let mut s = Schema::default();
        // The row types, whatever the order of the DDL, and then the domains over them (a domain
        // can be over a domain).
        for (st, _) in &statements {
            use sqlparser::ast::{SetExpr, UserDefinedTypeRepresentation as R};
            let name = match st {
                Statement::CreateTable(ct) => last_name(&ct.name),
                Statement::CreateView(v) => last_name(&v.name),
                Statement::CreateType { name, representation: Some(R::Composite { .. }), .. } => last_name(name),
                // `SELECT … INTO t` creates `t`, as `CREATE TABLE t AS` does.
                Statement::Query(q) => match q.body.as_ref() {
                    SetExpr::Select(sel) => sel.into.iter().flat_map(|into| &into.targets).find_map(|e| match e {
                        Expr::Identifier(id) => Some(fold(id)),
                        Expr::CompoundIdentifier(parts) => parts.last().map(fold),
                        _ => None,
                    }),
                    _ => None,
                },
                _ => None,
            };
            s.row_types.extend(name.map(|n| bare_lower(&n)));
        }
        loop {
            let before = s.row_types.len();
            for (st, _) in &statements {
                if let Statement::CreateDomain(d) = st {
                    let over = type_key(&d.data_type);
                    if !over.array && s.row_types.contains(&bare_lower(&over.name)) {
                        s.row_types.extend(last_name(&d.name).map(|n| bare_lower(&n)));
                    }
                }
            }
            if s.row_types.len() == before {
                break;
            }
        }
        let mut indexes = Vec::new();
        let mut altered = Vec::new();
        let mut triggered = Vec::new();
        let mut ruled = Vec::new();
        for (st, retried) in statements {
            let ct = match st {
                Statement::CreateTable(ct) => ct,
                Statement::CreateIndex(ci) if ci.unique => {
                    indexes.push((ci, retried));
                    continue;
                }
                Statement::AlterTable(at) => {
                    altered.extend(last_name(&at.name));
                    continue;
                }
                Statement::CreateTrigger(tr) => {
                    triggered.extend(last_name(&tr.table_name));
                    continue;
                }
                Statement::CreateRule(r) => {
                    ruled.extend(last_name(&r.table_name));
                    continue;
                }
                _ => continue,
            };
            let Some(name) = last_name(&ct.name) else { continue };
            let mut t = Table {
                name: name.clone(),
                columns: Vec::new(),
                uniques: Vec::new(),
                has_check: false,
                check_calls: false,
                has_fk: false,
                retried,
                altered: false,
                has_trigger: false,
                has_rule: false,
                unread: false,
                has_exclude: false,
            };
            for c in &ct.columns {
                let ty = type_key(&c.data_type);
                let serial = {
                    let raw = format!("{}", c.data_type).to_lowercase();
                    matches!(raw.as_str(), "serial" | "serial2" | "serial4" | "serial8" | "smallserial" | "bigserial")
                };
                let col_name = if retried { c.name.value.to_lowercase() } else { fold(&c.name) };
                // The sequence a serial or identity column creates, as Postgres names it (names
                // over 63 bytes, which Postgres truncates, are not reproduced).
                let implicit_seq = format!("{name}_{col_name}_seq");
                let mut col = Column {
                    name: col_name,
                    raw_type: format!("{}", c.data_type),
                    default_text: None,
                    ty,
                    nullable: !serial,
                    default: if serial { DefaultKind::Fresh } else { DefaultKind::Null },
                    always: false,
                    source: if serial { DefaultSource::Sequence(implicit_seq.clone()) } else { DefaultSource::Constant },
                    seqs: if serial { vec![implicit_seq.clone()] } else { Vec::new() },
                    seq_state: false,
                };
                if let Some(&(default, check, check_calls)) = domains.get(unqualified(&col.ty.name)).filter(|_| !col.ty.array) {
                    if let Some(e) = default {
                        col.default = default_kind(e);
                        col.default_text = Some(e.to_string());
                        col.source = default_source(e, &declared);
                        (col.seqs, col.seq_state) = sequence_use(e);
                    }
                    t.has_check |= check;
                    t.check_calls |= check_calls;
                }
                let idx = t.columns.len();
                for o in &c.options {
                    match &o.option {
                        O::NotNull => col.nullable = false,
                        O::Default(e) => {
                            col.default = default_kind(e);
                            col.default_text = Some(e.to_string());
                            col.source = default_source(e, &declared);
                            (col.seqs, col.seq_state) = sequence_use(e);
                        }
                        O::PrimaryKey(pk) => {
                            col.nullable = false;
                            let name = pk.name.as_ref().or(o.name.as_ref()).map(fold)
                                .or_else(|| Some(default_name(&name, &[], true)));
                            let deferrable = !enforced_per_statement(pk.characteristics.as_ref());
                            t.uniques.push(Unique { name, cols: vec![idx], nnd: false, partial: false, pred: None, expr: false, deferrable });
                        }
                        O::Unique(uc) => {
                            let name = uc.name.as_ref().or(o.name.as_ref()).map(fold)
                                .or_else(|| Some(default_name(&name, &[&col.name], false)));
                            let nnd = matches!(uc.nulls_distinct, NullsDistinctOption::NotDistinct);
                            let deferrable = !enforced_per_statement(uc.characteristics.as_ref());
                            t.uniques.push(Unique { name, cols: vec![idx], nnd, partial: false, pred: None, expr: false, deferrable });
                        }
                        O::Check(e) => {
                            t.has_check = true;
                            t.check_calls |= crate::lean::recognize::calls_a_function(e);
                        }
                        O::ForeignKey(_) => t.has_fk = true,
                        O::Generated { generated_as, generation_expr, .. } => {
                            if generation_expr.is_some() {
                                col.always = true;
                                col.default = DefaultKind::Same;
                                col.source = DefaultSource::Other;
                            } else {
                                col.default = DefaultKind::Fresh;
                                col.nullable = false;
                                col.always = matches!(generated_as, GeneratedAs::Always);
                                col.source = DefaultSource::Sequence(implicit_seq.clone());
                                col.seqs = vec![implicit_seq.clone()];
                            }
                        }
                        O::Identity(_) => {
                            col.default = DefaultKind::Fresh;
                            col.source = DefaultSource::Sequence(implicit_seq.clone());
                            col.seqs = vec![implicit_seq.clone()];
                        }
                        _ => {}
                    }
                }
                t.columns.push(col);
            }
            for con in &ct.constraints {
                let (name, cols, nnd, pk, deferrable) = match con {
                    C::Unique(uc) => (
                        uc.name.as_ref(),
                        &uc.columns,
                        matches!(uc.nulls_distinct, NullsDistinctOption::NotDistinct),
                        false,
                        !enforced_per_statement(uc.characteristics.as_ref()),
                    ),
                    C::PrimaryKey(pk) => {
                        (pk.name.as_ref(), &pk.columns, false, true, !enforced_per_statement(pk.characteristics.as_ref()))
                    }
                    C::Check(c) => {
                        t.has_check = true;
                        t.check_calls |= crate::lean::recognize::calls_a_function(c);
                        continue;
                    }
                    C::ForeignKey(_) => {
                        t.has_fk = true;
                        continue;
                    }
                    // An exclusion constraint can reject a row, and decide a target-less
                    // `ON CONFLICT DO NOTHING`, much as a unique key does. It is not modelled.
                    C::Exclude(_) => {
                        t.has_exclude = true;
                        continue;
                    }
                    _ => continue,
                };
                let mut set = Vec::new();
                let mut expr = false;
                for ic in cols {
                    let (cs, e) = t.index_cols(&ic.column.expr, retried);
                    expr |= e;
                    set.extend(cs);
                }
                if set.is_empty() {
                    continue;
                }
                if pk {
                    for &i in &set {
                        t.columns[i].nullable = false;
                    }
                }
                let names: Vec<&str> = set.iter().map(|&i| t.columns[i].name.as_str()).collect();
                let name = name.map(fold).or_else(|| Some(default_name(&t.name, &names, pk)));
                t.uniques.push(Unique { name, cols: set, nnd, partial: false, pred: None, expr, deferrable });
            }
            s.add(t);
        }
        for (names, flag) in [(altered, 0), (triggered, 1), (ruled, 2)] {
            for n in names {
                if let Some(Some(t)) = s.tables.get_mut(&n) {
                    match flag {
                        0 => t.altered = true,
                        1 => t.has_trigger = true,
                        _ => t.has_rule = true,
                    }
                }
            }
        }
        for (ci, retried) in indexes {
            let Some(tname) = last_name(&ci.table_name) else { continue };
            let Some(Some(t)) = s.tables.get_mut(&tname) else { continue };
            let mut set = Vec::new();
            let mut expr = false;
            for ic in &ci.columns {
                let (cs, e) = t.index_cols(&ic.column.expr, retried);
                expr |= e;
                set.extend(cs);
            }
            if set.is_empty() {
                continue;
            }
            // A test on a column the table has not got is no test this reads.
            let pred = ci.predicate.as_ref().and_then(|p| {
                let ident = |id: &Ident| if retried { id.value.to_lowercase() } else { fold(id) };
                let mut tests = null_tests(p, &ident)?
                    .into_iter()
                    .map(|(c, null)| t.column(&c).map(|i| (i, null)))
                    .collect::<Option<Vec<_>>>()?;
                tests.sort_unstable();
                tests.dedup();
                Some(tests)
            });
            t.uniques.push(Unique {
                // An index is not a constraint: `ON CONFLICT ON CONSTRAINT` cannot name it.
                name: None,
                cols: set,
                nnd: ci.nulls_distinct == Some(false),
                partial: ci.predicate.is_some(),
                pred,
                expr,
                // A unique index cannot be deferrable; only a constraint can.
                deferrable: false,
            });
        }
        s.other_ddl = other_ddl;
        s
    }

    /// Read raw Postgres DDL, one statement at a time, as the frontend's schema reader does.
    ///
    /// A statement neither sqlparser nor the frontend's retry can read might declare a constraint,
    /// and a missed constraint is the direction that invents a witness. So a table named by any
    /// such statement is marked [`Table::unread`] and gets no witness. One common case is repaired
    /// first: pg_dump's `CREATE [UNIQUE] INDEX … ON ONLY t` (for a partitioned table), which
    /// sqlparser does not accept, is read as the same index without `ONLY`.
    pub fn from_ddl(raw: &str) -> Schema {
        // Without what a `ROLLBACK` undid, as the frontend's catalog is read.
        let (mut statements, rejected, unfollowed) = crate::pgddl::parse_statements_in_effect(raw);
        let mut unread = Vec::new();
        for r in rejected {
            match repair_on_only(&r.statement) {
                Some(st) => statements.extend(st.into_iter().map(|s| (s, false))),
                None => unread.push(r.statement),
            }
        }
        let words: Vec<String> = raw.split_whitespace().map(str::to_ascii_lowercase).collect();
        let mut s = Schema::from_statements_declaring(statements.iter().map(|(s, r)| (s, *r)), declared_functions(&words));
        s.user_casts = words.windows(2).any(|w| w[0] == "create" && w[1].starts_with("cast"));
        // A statement nothing here could read is one of any kind, and so is whatever a transaction
        // that is not followed left in effect.
        if !unread.is_empty() {
            s.other_ddl.get_or_insert("a statement the reader could not read");
        }
        if unfollowed {
            s.other_ddl.get_or_insert("a transaction the reader does not follow");
        }
        // A domain sqlparser cannot read (it has no domain-level `NOT NULL`, for one) constrains
        // every column of its type, and those statements never name a table.
        let domains: Vec<String> = unread.iter().filter_map(|u| unread_domain(u)).collect();
        for t in s.tables.values_mut().flatten() {
            t.unread = unread.iter().any(|u| mentions(u, &t.name))
                || t.columns.iter().any(|c| domains.iter().any(|d| d == unqualified(&c.ty.name)));
            // A rule that did not parse is a rule on whichever table it names.
            t.has_rule |= unread.iter().any(|u| unread_rule(u) && mentions(u, &t.name));
        }
        // A table, view or type that did not parse declares a row type all the same, and an
        // unread domain is one over a row type where it names one.
        s.row_types.extend(unread.iter().filter_map(|u| unread_row_type(u)));
        loop {
            let before = s.row_types.len();
            for u in &unread {
                if let Some(d) = unread_domain(u) {
                    if s.row_types.iter().any(|r| *r != bare_lower(&d) && mentions(u, r)) {
                        s.row_types.insert(bare_lower(&d));
                    }
                }
            }
            if s.row_types.len() == before {
                break;
            }
        }
        if unfollowed {
            s.unread_all();
        }
        s
    }

    /// Every table is [unread][Table::unread]: the DDL has a transaction the reader does not
    /// follow, which may have undone any statement of it.
    pub fn unread_all(&mut self) {
        self.tables.values_mut().flatten().for_each(|t| t.unread = true);
    }
}

/// A type name without its schema: domains are keyed by their bare name, as tables are.
fn unqualified(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// A type's or a relation's name as the row types are keyed: its last part, without quotes, in
/// lower case. Coarser than Postgres, which tells `"Pair"` from `pair`: the coarse reading only
/// refuses more.
fn bare_lower(name: &str) -> String {
    unqualified(name).trim_matches('"').to_lowercase()
}

/// Whether an unreadable statement is a `CREATE [OR REPLACE] RULE`.
fn unread_rule(stmt: &str) -> bool {
    let mut words = stmt.split_whitespace().map(str::to_ascii_lowercase);
    words.next().as_deref() == Some("create")
        && match words.next().as_deref() {
            Some("rule") => true,
            Some("or") => words.next().as_deref() == Some("replace") && words.next().as_deref() == Some("rule"),
            _ => false,
        }
}

/// The row type an unreadable `CREATE … TABLE`, `VIEW` or `TYPE` statement declares, by
/// [`bare_lower`] name. A type that is not written as an enum or a range counts: what it is was
/// not read.
fn unread_row_type(stmt: &str) -> Option<String> {
    let words: Vec<&str> = stmt.split_whitespace().collect();
    if !words.first()?.eq_ignore_ascii_case("create") {
        return None;
    }
    // `CREATE [OR REPLACE] [GLOBAL | LOCAL] [TEMP | UNLOGGED] [MATERIALIZED | RECURSIVE | FOREIGN]`
    let kind = words.iter().take(7).position(|w| ["table", "view", "type"].iter().any(|k| w.eq_ignore_ascii_case(k)))?;
    let mut rest = &words[kind + 1..];
    if rest.len() > 3 && rest[0].eq_ignore_ascii_case("if") {
        rest = &rest[3..];
    }
    let name = rest.first()?.split('(').next()?;
    if words[kind].eq_ignore_ascii_case("type")
        && rest.get(1).is_some_and(|w| w.eq_ignore_ascii_case("as"))
        && rest.get(2).is_some_and(|w| {
            let w = w.split('(').next().unwrap_or(w);
            w.eq_ignore_ascii_case("enum") || w.eq_ignore_ascii_case("range")
        })
    {
        return None;
    }
    (!name.is_empty()).then(|| bare_lower(name))
}

/// The domain an unreadable `CREATE DOMAIN name …` declares, folded as `type_key` folds a type name.
fn unread_domain(stmt: &str) -> Option<String> {
    let mut words = stmt.split_whitespace();
    let (Some(c), Some(d), Some(name)) = (words.next(), words.next(), words.next()) else { return None };
    if !(c.eq_ignore_ascii_case("create") && d.eq_ignore_ascii_case("domain")) {
        return None;
    }
    let last = name.rsplit('.').next().unwrap_or(name);
    Some(match last.strip_prefix('"').and_then(|n| n.strip_suffix('"')) {
        Some(q) => q.to_string(),
        None => last.to_ascii_lowercase(),
    })
}

/// `CREATE [UNIQUE] INDEX … ON ONLY t …`, parsed as the same statement without `ONLY`.
fn repair_on_only(stmt: &str) -> Option<Vec<Statement>> {
    let up = stmt.to_ascii_uppercase();
    let head = up.trim_start();
    if !(head.starts_with("CREATE INDEX") || head.starts_with("CREATE UNIQUE INDEX")) {
        return None;
    }
    let at = up.find(" ON ONLY ")?;
    let fixed = format!("{}{}", &stmt[..at + 4], &stmt[at + 9..]);
    sqlparser::parser::Parser::parse_sql(&sqlparser::dialect::PostgreSqlDialect {}, &fixed).ok()
}

/// Whether `stmt` names the table `name` as a whole word, ignoring case and quotes. Generous on
/// purpose: a false match only withholds a witness.
fn mentions(stmt: &str, name: &str) -> bool {
    let hay = stmt.to_lowercase().replace('"', "");
    let needle = name.to_lowercase();
    hay.match_indices(&needle).any(|(i, _)| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + needle.len()..].chars().next();
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        !word(before) && !word(after)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlparser::dialect::PostgreSqlDialect;
    use sqlparser::parser::Parser;

    fn key(sql_type: &str) -> TypeKey {
        let sql = format!("CREATE TABLE t (c {sql_type})");
        let Statement::CreateTable(ct) = &Parser::parse_sql(&PostgreSqlDialect {}, &sql).unwrap()[0] else {
            unreachable!()
        };
        type_key(&ct.columns[0].data_type)
    }

    #[test]
    fn aliases_resolve_to_one_name() {
        for t in ["int", "INTEGER", "int4", "serial"] {
            assert_eq!(key(t), TypeKey { name: "int4".into(), modded: false, array: false }, "{t}");
        }
        assert_eq!(key("bigserial").name, "int8");
        assert_eq!(key("character varying").name, "varchar");
        assert_eq!(key("timestamp with time zone").name, "timestamptz");
        // A precision sits inside the name, and does not make the type `timestamp` or `time`.
        let tz = key("timestamp(3) with time zone");
        assert_eq!((tz.name.as_str(), tz.modded), ("timestamptz", true));
        assert_eq!(key("time(6) with time zone").name, "timetz");
        assert_eq!(key("timestamp(0) without time zone").name, "timestamp");
        assert_eq!(key("timestamptz(3)").name, "timestamptz");
        assert_eq!(key("TIMESTAMP").name, "timestamp");
        assert_eq!(key("pg_catalog.date").name, "date");
        assert_eq!(key("\"json\"").name, "json");
        assert_eq!(key("\"MyEnum\"").name, "MyEnum", "a quoted name keeps its case");
    }

    #[test]
    fn modifiers_and_arrays_are_marked() {
        assert!(key("varchar(10)").modded);
        assert!(key("numeric(10,2)").modded);
        assert!(key("char").modded, "bare char is char(1)");
        assert!(key("nchar").modded && key("NCHAR[]").modded, "bare nchar is char(1) too");
        assert!(!key("\"nchar\"").modded, "the quoted nchar is a type of the schema's");
        assert!(key("bit").modded && key("BIT[]").modded, "bare bit is bit(1)");
        assert!(key("bit(4)").modded);
        assert!(!key("\"bit\"").modded && !key("varbit").modded, "the quoted bit has no length");
        assert!(key("int[]").array);
        assert!(!key("text").modded && !key("text").array);
    }

    #[test]
    fn the_public_schema_qualifier_is_dropped_from_a_type() {
        let key = |t: &str| {
            let st = format!("CREATE TABLE x (c {t})");
            let Statement::CreateTable(ct) = &Parser::parse_sql(&crate::internals::DIALECT, &st).unwrap()[0] else {
                panic!()
            };
            type_key(&ct.columns[0].data_type)
        };
        assert_eq!(key("public.document_state"), key("document_state"));
        assert_eq!(key("\"public\".\"document_state\""), key("document_state"));
        assert_ne!(key("other.document_state"), key("document_state"));
    }

    #[test]
    fn folding_follows_postgres() {
        let s = Schema::from_ddl(r#"CREATE TABLE "Foo" (a int, "B" text NOT NULL); CREATE TABLE bar (x int);"#);
        let foo = s.table("Foo").unwrap();
        assert_eq!(foo.column("a"), Some(0));
        assert_eq!(foo.column("B"), Some(1));
        assert!(!foo.columns[1].nullable);
        assert!(s.table("foo").is_err(), "a quoted name does not fold");
        assert!(s.table("bar").is_ok());
    }

    #[test]
    fn folding_is_ascii_only() {
        // Postgres folds an unquoted identifier's ASCII letters only: `Éx` stays `Éx`.
        let s = Schema::from_ddl("CREATE TABLE Ünits (Éx int, ABC int);");
        let t = s.table("Ünits").unwrap();
        assert_eq!(t.column("Éx"), Some(0));
        assert_eq!(t.column("éx"), None);
        assert_eq!(t.column("abc"), Some(1));
        assert!(s.table("ünits").is_err());
    }

    #[test]
    fn defaults_are_classified_for_the_witness() {
        let s = Schema::from_ddl(
            "CREATE TABLE t (
               a serial, b bigint GENERATED ALWAYS AS IDENTITY, c int GENERATED BY DEFAULT AS IDENTITY,
               d timestamptz DEFAULT now(), e uuid DEFAULT gen_random_uuid(), f text DEFAULT NULL,
               g text DEFAULT 'x'::text, h int DEFAULT nextval('s'::regclass), i int,
               j int GENERATED ALWAYS AS (i + 1) STORED, k text NOT NULL DEFAULT lower('X'));",
        );
        let t = s.table("t").unwrap();
        let k = |n: &str| t.columns[t.column(n).unwrap()].clone();
        assert_eq!((k("a").default, k("a").nullable, k("a").always), (DefaultKind::Fresh, false, false));
        assert_eq!((k("b").default, k("b").always), (DefaultKind::Fresh, true));
        assert_eq!((k("c").default, k("c").always), (DefaultKind::Fresh, false));
        assert_eq!(k("d").default, DefaultKind::Same, "a statement clock is one value per statement");
        assert_eq!(k("e").default, DefaultKind::Fresh);
        assert_eq!(k("f").default, DefaultKind::Null);
        assert_eq!(k("g").default, DefaultKind::Same);
        assert_eq!(k("h").default, DefaultKind::Fresh);
        assert_eq!(k("i").default, DefaultKind::Null);
        assert!(k("j").always, "a computed column takes no explicit value");
        assert_eq!((k("k").default, k("k").nullable), (DefaultKind::Same, false), "an unknown function is Same");
    }

    #[test]
    fn a_domain_gives_its_columns_its_default_and_check() {
        let s = Schema::from_ddl(
            "CREATE TABLE t (a email, b email DEFAULT 'own', c public.email, d int, e email[]);
             CREATE DOMAIN email AS text DEFAULT 'nobody' CHECK (VALUE <> '');
             CREATE TABLE plain (a int);",
        );
        let t = s.table("t").unwrap();
        let k = |n: &str| t.columns[t.column(n).unwrap()].clone();
        assert_eq!(k("a").default_text.as_deref(), Some("'nobody'"), "the domain's default, declared after the table");
        assert_eq!((k("a").default, k("a").source), (DefaultKind::Same, DefaultSource::Constant));
        assert_eq!(k("b").default_text.as_deref(), Some("'own'"), "a column's own default wins");
        assert_eq!(k("c").default_text.as_deref(), Some("'nobody'"), "a qualified domain name");
        assert_eq!(k("e").default_text, None, "an array of the domain is not the domain");
        assert!(t.has_check, "the domain's CHECK applies to the table");
        assert!(!s.table("plain").unwrap().has_check);
    }

    #[test]
    fn an_unreadable_domain_marks_the_tables_that_use_it() {
        // sqlparser has no domain-level NOT NULL, so this domain is not read, and the NOT NULL
        // it puts on `t.a` would be missed.
        let s = Schema::from_ddl(
            "CREATE DOMAIN pos AS int NOT NULL;
             CREATE TABLE t (a pos, b text);
             CREATE TABLE u (a int);",
        );
        assert!(s.table("t").unwrap().unread);
        assert!(!s.table("u").unwrap().unread);
    }

    #[test]
    fn defaults_are_classified_for_a_default_cell() {
        let s = Schema::from_ddl(
            "CREATE TABLE t (
               a serial, b bigint GENERATED ALWAYS AS IDENTITY, d timestamptz DEFAULT now(),
               f text DEFAULT NULL, g text DEFAULT 'x'::text, m int DEFAULT -1,
               h int DEFAULT nextval('public.\"S\"'::regclass), i int, j int GENERATED ALWAYS AS (i + 1) STORED,
               k text DEFAULT lower('X'), l bigint DEFAULT currval('t_a_seq'),
               n text DEFAULT 'p' || nextval('s2'));",
        );
        let t = s.table("t").unwrap();
        let k = |n: &str| t.columns[t.column(n).unwrap()].clone();
        let seq = |s: &str| DefaultSource::Sequence(s.to_string());
        assert_eq!((k("a").source, k("a").seqs), (seq("t_a_seq"), vec!["t_a_seq".to_string()]));
        assert_eq!(k("b").source, seq("t_b_seq"), "an identity draws from its own sequence");
        assert_eq!(k("d").source, DefaultSource::Generator);
        for c in ["f", "g", "m", "i"] {
            assert_eq!(k(c).source, DefaultSource::Constant, "{c}");
        }
        assert_eq!(k("h").source, seq("S"), "a quoted, qualified sequence name");
        assert_eq!(k("j").source, DefaultSource::Other);
        assert_eq!(k("k").source, DefaultSource::Other, "an unknown function");
        assert_eq!((k("l").source.clone(), k("l").seq_state), (DefaultSource::Other, true));
        assert_eq!((k("n").source.clone(), k("n").seqs, k("n").seq_state), (DefaultSource::Other, vec!["s2".to_string()], false));
    }

    #[test]
    fn a_generator_under_a_schema_and_a_clock_expression_are_generators() {
        // #215. A generator is one by its name, whatever schema it is written under, unless the DDL
        // declares a function of that name; and an expression over the statement's clock takes one
        // value per statement, as the clock does.
        let source = |ddl: &str, column: &str| {
            let s = Schema::from_ddl(ddl);
            let t = s.table("t").unwrap();
            t.columns[t.column(column).unwrap()].source.clone()
        };
        let one = |default: &str| source(&format!("CREATE TABLE t (id int, c text DEFAULT {default});"), "c");
        for default in [
            "public.uuid_generate_v4()",
            "extensions.gen_random_uuid()",
            "\"MySchema\".uuid_generate_v4()",
            "pg_catalog.now()",
            "(EXTRACT(epoch FROM CURRENT_TIMESTAMP) * 1000)",
            "(EXTRACT(epoch FROM now()) * 1000)::bigint",
            "now() + '1 day'::interval",
            "date_trunc('day', now())",
            "floor(EXTRACT(epoch FROM statement_timestamp()))",
            "ceil(EXTRACT(epoch FROM now()) / 60)",
            "round(EXTRACT(epoch FROM now()))",
            "(CURRENT_TIMESTAMP AT TIME ZONE 'UTC')",
            "-EXTRACT(epoch FROM now())",
        ] {
            assert_eq!(one(default), DefaultSource::Generator, "{default}");
        }
        for default in [
            // Not one value per statement, or not known to be.
            "EXTRACT(epoch FROM clock_timestamp())",
            "now() + random() * '1 day'::interval",
            "lower(now()::text)",
            "my_schema.date_trunc('day', now())",
            // No clock in it: an expression, as before.
            "(1 + 2)",
            // A sequence under a schema is not asked about.
            "public.nextval('s')",
            "public.frobnicate()",
        ] {
            assert_eq!(one(default), DefaultSource::Other, "{default}");
        }
        // A function the DDL declares is its author's, under a schema or not, however it is spelled.
        for declare in [
            "CREATE FUNCTION public.uuid_generate_v4() RETURNS uuid LANGUAGE sql AS 'SELECT gen_random_uuid()';",
            "CREATE OR REPLACE FUNCTION uuid_generate_v4() RETURNS uuid AS $$ SELECT gen_random_uuid() $$ LANGUAGE sql;",
        ] {
            for default in ["public.uuid_generate_v4()", "uuid_generate_v4()"] {
                let ddl = format!("{declare}\nCREATE TABLE t (id int, c uuid DEFAULT {default});");
                assert_eq!(source(&ddl, "c"), DefaultSource::Other, "{declare} / {default}");
            }
        }
        let ddl = "CREATE FUNCTION now() RETURNS timestamptz LANGUAGE sql AS 'SELECT clock_timestamp()';\n\
                   CREATE TABLE t (id int, c numeric DEFAULT EXTRACT(epoch FROM now()));";
        assert_eq!(source(ddl, "c"), DefaultSource::Other, "a declared function inside a clock expression");
        // Without a declaration the same defaults are generators.
        assert_eq!(source("CREATE TABLE t (id int, c uuid DEFAULT uuid_generate_v4());", "c"), DefaultSource::Generator);
    }

    #[test]
    fn every_uniqueness_spelling_is_read() {
        let s = Schema::from_ddl(
            "CREATE TABLE t (id int PRIMARY KEY, a text UNIQUE, b int, c int, email text,
               CONSTRAINT t_bc UNIQUE NULLS NOT DISTINCT (b, c), CHECK (b > 0),
               FOREIGN KEY (c) REFERENCES p (id));
             CREATE UNIQUE INDEX t_live ON t (a) WHERE b IS NULL;
             CREATE UNIQUE INDEX t_email ON t (lower(email));
             CREATE INDEX t_plain ON t (b);",
        );
        let t = s.table("t").unwrap();
        assert!(!t.columns[0].nullable, "a primary key is NOT NULL");
        let u = &t.uniques;
        assert_eq!(u.len(), 5, "{u:?}");
        assert_eq!(u[0].cols, [0]);
        assert_eq!(u[1].cols, [1]);
        assert_eq!((u[2].name.as_deref(), u[2].cols.clone(), u[2].nnd), (Some("t_bc"), vec![2, 3], true));
        assert!(u[3].partial && !u[3].expr && u[3].name.is_none());
        assert!(u[4].expr && u[4].cols == [4]);
        assert!(t.has_check && t.has_fk && !t.retried && !t.altered);
    }

    #[test]
    fn what_a_rollback_undid_is_not_in_the_schema() {
        // #349. An index made in a transaction that was rolled back is no arbiter.
        let table = "CREATE TABLE t (a int, b text)";
        let index = "CREATE UNIQUE INDEX t_a ON t (a)";
        let uniques = |ddl: String| Schema::from_ddl(&ddl).table("t").unwrap().uniques.len();
        assert_eq!(uniques(format!("{table}; {index};")), 1);
        assert_eq!(uniques(format!("{table}; BEGIN; {index}; ROLLBACK;")), 0);
        assert_eq!(uniques(format!("{table}; BEGIN; SAVEPOINT s; {index}; ROLLBACK TO s; COMMIT;")), 0);
        assert_eq!(uniques(format!("{table}; BEGIN; {index}; COMMIT;")), 1);
        // A two-phase transaction is not followed: no table of the DDL gets a witness.
        let s = Schema::from_ddl(&format!("{table}; BEGIN; {index}; PREPARE TRANSACTION 'x'; ROLLBACK PREPARED 'x';"));
        assert!(s.table("t").unwrap().unread);
    }

    #[test]
    fn an_index_on_only_is_read_and_an_unreadable_statement_marks_its_table() {
        let s = Schema::from_ddl(
            "CREATE TABLE t (a int, b text); CREATE UNIQUE INDEX t_ab ON ONLY public.t USING btree (a, b);
             CREATE TABLE u (x int); CREATE UNIQUE INDEX u_x ON u USING some_new_syntax !! (x);
             CREATE TABLE v (y int);",
        );
        let t = s.table("t").unwrap();
        assert_eq!(t.uniques.len(), 1, "ON ONLY is read");
        assert!(!t.unread);
        assert!(s.table("u").unwrap().unread, "an unreadable index on u");
        assert!(!s.table("v").unwrap().unread);
    }

    #[test]
    fn the_t_array_spelling_is_an_array() {
        assert!(key("int ARRAY").array);
        assert_eq!(key("int ARRAY").name, "int4");
        assert!(key("text ARRAY[3]").array);
    }

    #[test]
    fn an_exclusion_constraint_is_marked() {
        let s = Schema::from_ddl(
            "CREATE TABLE r (room int, during tsrange, EXCLUDE USING gist (room WITH =, during WITH &&));
             CREATE TABLE q (x int);",
        );
        assert!(s.table("r").unwrap().has_exclude, "EXCLUDE parses in sqlparser 0.63 and must be seen");
        assert!(!s.table("q").unwrap().has_exclude);
    }

    #[test]
    fn deferrable_keys_are_marked_on_columns_and_tables() {
        let s = Schema::from_ddl(
            "CREATE TABLE t (
               a int PRIMARY KEY DEFERRABLE, b int UNIQUE DEFERRABLE INITIALLY DEFERRED,
               c int UNIQUE INITIALLY IMMEDIATE, d int UNIQUE NOT DEFERRABLE, e int, f int, g int, h int,
               CONSTRAINT k_e UNIQUE (e) DEFERRABLE INITIALLY IMMEDIATE, CONSTRAINT k_f UNIQUE (f),
               CONSTRAINT k_h UNIQUE (h) INITIALLY DEFERRED);
             CREATE UNIQUE INDEX t_g ON t (g);",
        );
        let t = s.table("t").unwrap();
        let deferrable = |c: &str| {
            let i = t.column(c).unwrap();
            t.uniques.iter().find(|u| u.cols == [i]).unwrap_or_else(|| panic!("no key on {c}")).deferrable
        };
        // `INITIALLY DEFERRED` implies `DEFERRABLE`; `INITIALLY IMMEDIATE` alone does not.
        for (c, want) in [("a", true), ("b", true), ("c", false), ("d", false), ("e", true), ("f", false), ("h", true)] {
            assert_eq!(deferrable(c), want, "{c}");
        }
        assert!(!deferrable("g"), "a unique index is never deferrable");
    }

    #[test]
    fn an_altered_or_triggered_table_is_marked() {
        let s = Schema::from_ddl(
            "CREATE TABLE a (x int); ALTER TABLE a ADD PRIMARY KEY (x);
             CREATE TABLE b (y int);
             CREATE TRIGGER tg BEFORE INSERT ON b FOR EACH ROW EXECUTE FUNCTION f();",
        );
        assert!(s.table("a").unwrap().altered);
        assert!(!s.table("b").unwrap().altered && s.table("b").unwrap().has_trigger);
        assert!(!s.table("a").unwrap().has_rule && !s.table("b").unwrap().has_rule);
    }

    #[test]
    fn a_table_with_a_rule_is_marked() {
        let s = Schema::from_ddl(
            "CREATE TABLE a (x int); CREATE TABLE b (y int); CREATE TABLE c (z int);
             CREATE OR REPLACE RULE r AS ON INSERT TO public.a DO INSTEAD NOTHING;
             CREATE RULE r2 AS ON INSERT TO c DO ALSO (DELETE FROM c; DELETE FROM c);",
        );
        assert!(s.table("a").unwrap().has_rule, "a rule that parses");
        assert!(s.table("c").unwrap().has_rule, "a rule that does not");
        assert!(!s.table("b").unwrap().has_rule);
    }

    #[test]
    fn the_row_types_are_the_composites_the_relations_and_the_domains_over_them() {
        let ddl = "CREATE TYPE pair AS (a int, b int); CREATE TYPE e AS ENUM ('x'); CREATE TABLE t (x int);
             CREATE MATERIALIZED VIEW mv AS SELECT 1 AS x; CREATE DOMAIN d AS pair; CREATE DOMAIN n AS int;
             CREATE DOMAIN arr AS pair[]; CREATE SEQUENCE sq; SELECT 1 AS x, 2 AS y INTO made;
             CREATE TABLE point (x int, y int);";
        let row = |ty: &str| {
            let s = Schema::from_ddl(&format!("{ddl} CREATE TABLE probe (c {ty});"));
            s.row_type(&s.table("probe").unwrap().columns[0])
        };
        for ty in ["pair", "public.pair", "\"pair\"", "t", "mv", "made", "d", "pg_class", "pg_catalog.pg_class", "information_schema.tables"] {
            assert!(row(ty), "{ty}");
        }
        // A sequence has no row type a column can have, and a domain over an array is an array.
        for ty in ["e", "n", "arr", "sq", "int", "text", "pg_lsn", "pg_catalog.pg_lsn", "uuid", "varchar(8)"] {
            assert!(!row(ty), "{ty}");
        }
        // `point` is the type Postgres predefines, which it finds before the table's row type;
        // through the table's schema it is the row type.
        assert!(!row("point") && !row("pg_catalog.point") && !row("POINT"));
        assert!(row("public.point") && row("\"public\".point"));
        assert_eq!(unread_row_type("CREATE TYPE p AS (a int)"), Some("p".into()));
        assert_eq!(unread_row_type("create unlogged table if not exists s.\"T\"(a int)"), Some("t".into()));
        assert_eq!(unread_row_type("CREATE OR REPLACE TEMP RECURSIVE VIEW v AS SELECT 1"), Some("v".into()));
        assert_eq!(unread_row_type("CREATE TYPE e AS ENUM('x')"), None);
        assert_eq!(unread_row_type("CREATE TYPE r AS RANGE (subtype = int)"), None);
        assert_eq!(unread_row_type("CREATE UNIQUE INDEX i ON t (x)"), None);
        assert!(unread_rule("create  or replace RULE r AS ON INSERT TO t DO NOTHING"));
        assert!(unread_rule("CREATE RULE r AS ON INSERT TO t DO NOTHING") && !unread_rule("CREATE TABLE rule (x int)"));
    }

    #[test]
    fn a_name_declared_twice_is_ambiguous() {
        let s = Schema::from_ddl("CREATE TABLE a.t (x int); CREATE TABLE b.t (y int);");
        assert!(s.table("t").unwrap_err().contains("more than once"));
    }
}

/// [`FRESH_DEFAULTS`] against the frontend's list of volatile functions.
#[cfg(test)]
mod fresh_defaults {
    use super::*;

    #[test]
    fn every_fresh_default_is_on_the_frontends_volatile_list() {
        for f in FRESH_DEFAULTS {
            assert!(crate::is_volatile(f), "{f} is not on crate::VOLATILE_FUNCTIONS");
        }
    }

    #[test]
    fn a_volatile_default_that_can_repeat_is_same() {
        let s = Schema::from_ddl(
            "CREATE TABLE t (a timestamptz DEFAULT clock_timestamp(), b bigint DEFAULT currval('s'));",
        );
        let t = s.table("t").unwrap();
        for c in ["a", "b"] {
            assert_eq!(t.columns[t.column(c).unwrap()].default, DefaultKind::Same, "{c}");
        }
    }

    #[test]
    fn a_partial_index_keeps_a_predicate_of_null_tests_and_no_other() {
        let s = Schema::from_ddl(
            "CREATE TABLE t (id int, a int, b text, c text);
             CREATE UNIQUE INDEX t_live ON public.t USING btree (id, a) WHERE ((c IS NULL) AND (b IS NOT NULL));
             CREATE UNIQUE INDEX t_pos ON t (id) WHERE a > 0;
             CREATE UNIQUE INDEX t_qual ON t (id) WHERE t.b IS NULL;
             CREATE UNIQUE INDEX t_or ON t (id) WHERE b IS NULL OR c IS NULL;
             CREATE UNIQUE INDEX t_not ON t (id) WHERE NOT (b IS NULL);
             CREATE UNIQUE INDEX t_all ON t (a);",
        );
        let u = &s.table("t").unwrap().uniques;
        // Columns in table order, `IS NULL` as `true`, whatever order and parentheses the DDL wrote.
        assert_eq!(u[0].pred, Some(vec![(2, false), (3, true)]));
        for other in &u[1..=4] {
            assert!(other.partial && other.pred.is_none(), "{other:?}");
        }
        assert!(!u[5].partial && u[5].pred.is_none());
    }

    #[test]
    fn null_tests_reads_a_chain_of_null_tests_only() {
        let read = |sql: &str| {
            let dialect = sqlparser::dialect::PostgreSqlDialect {};
            let e = sqlparser::parser::Parser::new(&dialect).try_with_sql(sql).unwrap().parse_expr().unwrap();
            null_tests(&e, &fold)
        };
        assert_eq!(read("b IS NULL"), Some(vec![("b".to_string(), true)]));
        assert_eq!(
            read("((B IS NOT NULL) AND (c IS NULL)) AND b IS NOT NULL"),
            Some(vec![("b".to_string(), false), ("c".to_string(), true)])
        );
        assert_eq!(read("\"B\" IS NULL"), Some(vec![("B".to_string(), true)]));
        for other in ["b > 0", "b IS NULL OR c IS NULL", "NOT (b IS NULL)", "t.b IS NULL", "lower(b) IS NULL", "b IS NOT TRUE"] {
            assert_eq!(read(other), None, "{other}");
        }
        // An unquoted keyword is not a column, whether sqlparser reads it as a call
        // (`current_user`) or hands it back as an identifier (`current_role`). Quoted, it is one.
        for word in ["current_role", "CURRENT_ROLE", "current_schema", "system_user", "current_user", "user"] {
            assert_eq!(read(&format!("{word} IS NULL")), None, "{word}");
            assert_eq!(read(&format!("b IS NULL AND {word} IS NOT NULL")), None, "{word}");
        }
        assert_eq!(read("\"current_role\" IS NULL"), Some(vec![("current_role".to_string(), true)]));
        assert_eq!(read("\"user\" IS NOT NULL"), Some(vec![("user".to_string(), false)]));
        // A word Postgres takes as a column's name stays one.
        assert_eq!(read("timestamp IS NULL"), Some(vec![("timestamp".to_string(), true)]));
    }
}
