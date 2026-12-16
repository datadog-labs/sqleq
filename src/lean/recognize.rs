// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Read one `INSERT` into the parts the Lean checker models, or say why not.
//!
//! The fragment is `INSERT INTO t [AS a] (c₁, …, cₖ) <source> [ON CONFLICT …] [RETURNING …]` where
//! the source is either `VALUES` rows of parameters, `NULL`s, generated cells (`DEFAULT`, or a
//! generator such as `now()`) and computed cells (an expression with no effect besides its value,
//! such as `now() + make_interval(days := $2)` or a scalar subquery), or
//! `SELECT * FROM unnest($1::T₁[], …, $k::Tₖ[])`. Everything after the source is kept as rendered
//! text, the *tail*: the checker never interprets it, it only requires the two sides' tails to be
//! parameter-free and identical once their identifiers are resolved as Postgres resolves them
//! ([`crate::lean::idents`]).
//!
//! **Exhaustiveness is checked, not assumed.** An `INSERT` field this module fails to read would be
//! a clause silently deleted from the Lean statement. So after extracting the parts, [`recognize`]
//! renders a statement from those parts alone, reparses it, and requires sqlparser's canonical
//! rendering of it to equal that of the original. A clause the extraction missed (a `WHERE` on the
//! unnest, an `ORDER BY` on the `VALUES`, a hint, a `WITH`) makes the two differ, and the statement
//! is refused.

use sqlparser::ast::{
    CastKind, DataType, Expr, Insert, ObjectName, OnInsert, Query, SelectItem, SetExpr, Statement,
    TableAliasWithoutColumns, TableFactor, TableObject, Value,
};
use sqlparser::parser::Parser;

use crate::lean::schema::{fold, last_name, type_key};

/// Why a statement or pair gets no proof attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Outside the fragment the checker models. Not a claim about the pair.
    Unsupported(String),
    /// SQL Postgres itself rejects, so there is no equivalence question to ask.
    InvalidSql(String),
}

impl Refusal {
    pub fn verdict(&self) -> &'static str {
        match self {
            Refusal::Unsupported(_) => "unsupported",
            Refusal::InvalidSql(_) => "invalid-sql",
        }
    }
    pub fn reason(&self) -> &str {
        match self {
            Refusal::Unsupported(r) | Refusal::InvalidSql(r) => r,
        }
    }
}

fn unsupported(r: impl Into<String>) -> Refusal {
    Refusal::Unsupported(r.into())
}

/// A `VALUES` cell: `$n`, optionally cast (by `CAST` or `::`) to a type, `NULL`, a cell the
/// database fills in, or a cell that computes its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    Param(u32, Option<DataType>),
    Null,
    Gen(Generated),
    Comp(Computed),
}

/// What fills a generated cell, as the witness models it (`Sqleq.GenKind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GenKind {
    /// `DEFAULT`: the column's own default.
    Default,
    /// A new value per row: a sequence, a random uuid.
    Fresh,
    /// A value not known to differ between rows: a clock.
    Once,
}

/// A cell the database fills in: `DEFAULT`, or a call to one of [`GENERATORS`] or `nextval`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Generated {
    pub kind: GenKind,
    /// `default`, or the generator's name.
    pub func: String,
    /// The sequence `nextval` draws from.
    pub seq: Option<Seq>,
}

/// The sequence a `nextval` call names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Seq {
    /// A string literal, as [`seq_name`] reads it.
    Named(String),
    /// A parameter, `nextval($n)`: which sequence is known only when the statement runs.
    Param(u32),
}

/// A cell that computes its value (`Sqleq.Cell.comp`): an expression over literals, parameters,
/// the statement's clock and the database, which the recognizer has read to have no effect
/// besides its value. What it computes is not modelled: the claim holds for every value the cell
/// could take.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Computed {
    /// The parameters the cell writes, in the order its text has them.
    pub params: Vec<u32>,
    /// The functions it calls, unqualified and folded. The translator refuses one the DDL declares.
    pub calls: Vec<String>,
    /// The relations its subqueries read, by their last name, folded. The translator refuses one
    /// that is not a table the DDL declares.
    pub reads: Vec<String>,
    /// It has a subquery, so its value depends on the database.
    pub subquery: bool,
    /// It reads the statement's clock.
    pub clock: bool,
    /// It casts, which a cast the DDL declares could stand in for.
    pub casts: bool,
}

impl Cell {
    /// The parameter numbers this cell takes in reading order: its own, the sequence name's in
    /// `nextval($n)`, or the ones a computed cell writes.
    pub fn numbers(&self) -> &[u32] {
        match self {
            Cell::Param(n, _) => std::slice::from_ref(n),
            Cell::Gen(Generated { seq: Some(Seq::Param(n)), .. }) => std::slice::from_ref(n),
            Cell::Comp(c) => &c.params,
            _ => &[],
        }
    }

    /// A cell whose value is the database's: generated or computed.
    pub fn filled_in(&self) -> bool {
        matches!(self, Cell::Gen(_) | Cell::Comp(_))
    }
}

const UUID: &[&str] = &["uuid"];
const CLOCK: &[&str] = &["timestamptz", "timestamp", "date"];
/// The column types `nextval`'s `bigint` may be assigned to.
pub const SEQUENCE_TYPES: &[&str] = &["int8", "int4", "int2", "numeric"];

/// The generator calls a `VALUES` cell may be, besides `nextval`: called with no argument and
/// nothing else, each with the kind of value it gives and the column base types that value may be
/// assigned to. Kept short on purpose. The claim holds for any value a cell could take, so this list
/// is not what makes a proof true; it is what keeps "generated" meaning a cell the database fills in,
/// and what the witness can model.
pub const GENERATORS: &[(&str, GenKind, &[&str])] = &[
    ("gen_random_uuid", GenKind::Fresh, UUID),
    ("uuid_generate_v1", GenKind::Fresh, UUID),
    ("uuid_generate_v1mc", GenKind::Fresh, UUID),
    ("uuid_generate_v4", GenKind::Fresh, UUID),
    ("uuid_generate_v7", GenKind::Fresh, UUID),
    ("uuidv4", GenKind::Fresh, UUID),
    ("uuidv7", GenKind::Fresh, UUID),
    ("now", GenKind::Once, CLOCK),
    ("current_timestamp", GenKind::Once, CLOCK),
    ("localtimestamp", GenKind::Once, CLOCK),
    ("statement_timestamp", GenKind::Once, CLOCK),
    ("transaction_timestamp", GenKind::Once, CLOCK),
    // Differs between rows, but can repeat, so the witness treats it as one value.
    ("clock_timestamp", GenKind::Once, CLOCK),
    ("current_date", GenKind::Once, CLOCK),
];

/// The sequence a `nextval('…')` string names, as Postgres resolves the regclass text: the last
/// dot-separated part, folded to lower case unless double-quoted. Schema qualifiers are dropped, as
/// everywhere else in sqleq.
pub fn seq_name(text: &str) -> String {
    let last = text.rsplit('.').next().unwrap_or(text).trim();
    match last.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        Some(q) => q.to_string(),
        None => last.to_ascii_lowercase(),
    }
}

/// An `unnest` argument `$param::elem[]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnnestArg {
    pub param: u32,
    pub elem: DataType,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Values(Vec<Vec<Cell>>),
    Unnest {
        /// How the table function was named, `unnest` / `UNNEST`, for the re-render.
        func: String,
        /// sqlparser's dedicated `UNNEST` table factor (as opposed to a generic table function).
        dedicated: bool,
        args: Vec<UnnestArg>,
        /// `AS u(a, b)`: renames only, so `SELECT *` still yields every column in order.
        alias: Option<String>,
    },
}

/// Everything after the source, rendered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tail {
    pub alias: Option<String>,
    pub on: Option<String>,
    pub returning: Option<String>,
}

impl Tail {
    fn of(
        alias: &Option<TableAliasWithoutColumns>,
        on: &Option<OnInsert>,
        returning: &Option<Vec<SelectItem>>,
    ) -> Tail {
        Tail {
            alias: alias.as_ref().map(|a| format!("{}{}", if a.explicit { "AS " } else { "" }, a.alias)),
            on: on.as_ref().map(|o| o.to_string().trim().to_string()),
            returning: returning
                .as_ref()
                .map(|items| items.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")),
        }
    }

    /// One string for the whole tail, with a separator no rendering contains unquoted.
    pub fn text(&self) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}",
            self.alias.as_deref().unwrap_or(""),
            self.on.as_deref().unwrap_or(""),
            self.returning.as_deref().unwrap_or("")
        )
    }
}

#[derive(Clone, Debug)]
pub struct Parts {
    /// The target's last name, folded: what the schema is keyed by.
    pub target: String,
    /// Every part of the target's name, folded: what tells `a.events` from `b.events`, so what the
    /// two sides are compared on.
    pub target_path: Vec<String>,
    target_obj: ObjectName,
    /// Target columns, folded. Empty for an INSERT without a column list until the translator, which
    /// has the table, fills it in (see [`Parts::implicit_cols`]).
    pub cols: Vec<String>,
    col_text: Vec<String>,
    pub src: Source,
    /// Each `VALUES` cell or `unnest` argument as the original spells it, for the re-render.
    /// Spelling only: `(($1))` and `$1` are one cell, and the extraction already read which.
    src_text: Vec<Vec<String>>,
    /// The tail as written, for the re-render.
    pub tail: Tail,
    /// The tail with its identifiers resolved ([`crate::lean::idents`]): what the two sides are compared
    /// on, and what the Lean statement carries.
    pub key: Tail,
    /// The conflict clause itself, for the witness. The tail already carries it as text.
    pub on: Option<sqlparser::ast::OnInsert>,
    /// The conflict clause or `RETURNING` calls a function, which could read anything, sequence
    /// state included.
    pub tail_calls: bool,
    /// The INSERT has no column list: Postgres then targets the table's columns in declared order,
    /// or the first `n` of them when the source supplies only `n`.
    pub implicit_cols: bool,
    /// Some `VALUES` cell is a parameter cast through a string type, which is `$n::t` only by `t`'s
    /// input function: refused where the DDL declares a cast of its own.
    pub string_casts: bool,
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

fn strip(e: &Expr) -> &Expr {
    match e {
        Expr::Nested(inner) => strip(inner),
        other => other,
    }
}

/// `CAST(x AS t)` and `x::t` are one cast. `TRY_CAST` / `SAFE_CAST` turn a failure into NULL,
/// which is not a cast Postgres has.
fn postgres_cast(kind: &CastKind) -> bool {
    matches!(kind, CastKind::Cast | CastKind::DoubleColon)
}

fn cell(e: &Expr) -> Result<Cell, Refusal> {
    if let Some(n) = placeholder(e) {
        return Ok(Cell::Param(n, None));
    }
    match strip(e) {
        Expr::Value(v) if matches!(v.value, Value::Null) => Ok(Cell::Null),
        Expr::Cast { kind, expr, data_type, format: None, .. } => {
            let n = postgres_cast(kind)
                .then(|| {
                    placeholder(expr)
                        .or_else(|| string_cast_param(expr, data_type))
                        .or_else(|| repeated_cast_param(expr, data_type))
                })
                .flatten();
            match n {
                Some(n) => Ok(Cell::Param(n, Some(data_type.clone()))),
                // Casts over a parameter and nothing else are a parameter cell this cannot read as
                // one: `$1::varchar(8)::uuid` truncates, `$1::int::bigint` goes through another
                // type. The cell's only input is the parameter the `unnest` side is given, so
                // calling it computed would hide that the two sides do not treat it alike.
                None if casts_a_parameter(expr) => {
                    Err(unsupported("VALUES cell is a cast of something other than a parameter"))
                }
                // A cast of anything else computes a value.
                None => computed(e).map(Cell::Comp),
            }
        }
        Expr::Identifier(id) if id.quote_style.is_none() && id.value.eq_ignore_ascii_case("default") => {
            Ok(Cell::Gen(Generated { kind: GenKind::Default, func: "default".into(), seq: None }))
        }
        // A plain generator call is a generated cell. Any other call computes a value, where it is
        // one a computed cell may make; a call named as a generator keeps the generator's reason.
        Expr::Function(f) => match generator(f) {
            Ok(g) => Ok(Cell::Gen(g)),
            Err(why) => computed(e).map(Cell::Comp).map_err(|other| {
                let named = last_name(&f.name)
                    .is_some_and(|n| n == "nextval" || GENERATORS.iter().any(|(g, _, _)| *g == n));
                if named {
                    why
                } else {
                    other
                }
            }),
        },
        _ => computed(e).map(Cell::Comp),
    }
}

/// Whether `e` is a parameter under any number of casts and parentheses.
fn casts_a_parameter(e: &Expr) -> bool {
    match strip(e) {
        Expr::Cast { expr, .. } => casts_a_parameter(expr),
        other => placeholder(other).is_some(),
    }
}

/// The functions that read the statement's clock: one value for the whole statement. Each takes
/// no argument.
const STATEMENT_CLOCK: &[&str] = &[
    "now",
    "current_timestamp",
    "current_date",
    "current_time",
    "localtime",
    "localtimestamp",
    "statement_timestamp",
    "transaction_timestamp",
];

/// The functions a computed cell may call, besides the clock's and
/// [`crate::catalog::IMMUTABLE_FUNCTIONS`]: built-ins Postgres does not mark `VOLATILE`, so a call
/// does nothing but give a value. Kept short on purpose, as [`GENERATORS`] is: a function that is
/// not here is refused, never guessed at.
const STABLE_FUNCTIONS: &[&str] = &[
    "make_interval",
    "make_date",
    "make_time",
    "make_timestamp",
    "make_timestamptz",
    "date_trunc",
    "date_part",
    "age",
    "timezone",
    "to_char",
    "to_timestamp",
    "to_date",
    "to_number",
    "md5",
    "concat",
    "concat_ws",
    "left",
    "right",
    "lpad",
    "rpad",
    "initcap",
    "trunc",
    "power",
    "sqrt",
];

/// The aggregates a subquery of a computed cell may call.
const AGGREGATES: &[&str] = &["count", "sum", "avg", "min", "max", "bool_and", "bool_or", "every"];

/// A call a computed cell may make: a function of [`STATEMENT_CLOCK`], [`STABLE_FUNCTIONS`] or
/// [`crate::catalog::IMMUTABLE_FUNCTIONS`], or inside a subquery one of [`AGGREGATES`], unqualified
/// or in `pg_catalog`, with plain arguments and no other clause. Its name, folded, and the names
/// its arguments are passed by (`days` in `make_interval(days := $1)`), which are not columns.
///
/// A volatile function is refused wherever it is, `nextval` and `clock_timestamp()` included: what
/// it does besides give a value (advance a sequence, write a row) would happen on the `VALUES` side
/// alone. So is any function this does not know, which a user's is.
fn pure_call(f: &sqlparser::ast::Function, in_subquery: bool) -> Result<(String, Vec<&Expr>), Refusal> {
    use sqlparser::ast::{FunctionArg, FunctionArgExpr, FunctionArguments};
    let unknown = || {
        unsupported(format!(
            "VALUES cell calls {}, which the checker does not know to have no effect besides its value",
            f.name
        ))
    };
    match f.name.0.as_slice() {
        [_] => {}
        [schema, _] if schema.as_ident().is_some_and(|s| fold(s) == "pg_catalog") => {}
        _ => return Err(unknown()),
    }
    let Some(name) = last_name(&f.name) else { return Err(unknown()) };
    let listed = |list: &[&str]| list.contains(&name.as_str());
    let aggregate = listed(AGGREGATES);
    if aggregate && !in_subquery {
        return Err(unsupported(format!("VALUES cell calls the aggregate {name} outside a subquery")));
    }
    if !(aggregate || listed(STATEMENT_CLOCK) || listed(STABLE_FUNCTIONS) || listed(&crate::catalog::IMMUTABLE_FUNCTIONS)) {
        return Err(unknown());
    }
    let clause = || unsupported(format!("VALUES cell calls {name} with a clause the checker does not read"));
    let plain = !f.uses_odbc_syntax
        && matches!(f.parameters, FunctionArguments::None)
        && f.filter.is_none()
        && f.null_treatment.is_none()
        && f.over.is_none()
        && f.within_group.is_empty();
    if !plain {
        return Err(clause());
    }
    let args: &[FunctionArg] = match &f.args {
        FunctionArguments::None => &[],
        // `count(DISTINCT x)` is still only a value.
        FunctionArguments::List(l) if l.clauses.is_empty() && (aggregate || l.duplicate_treatment.is_none()) => {
            &l.args
        }
        _ => return Err(clause()),
    };
    if listed(STATEMENT_CLOCK) && !args.is_empty() {
        return Err(unsupported(format!("VALUES cell calls {name} with an argument")));
    }
    let mut names = Vec::new();
    for a in args {
        match a {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(_)) | FunctionArg::Named { arg: FunctionArgExpr::Expr(_), .. } => {}
            // How the Postgres dialect reads `name := value` and `name => value`.
            FunctionArg::ExprNamed { name: by @ Expr::Identifier(_), arg: FunctionArgExpr::Expr(_), .. } => {
                names.push(by)
            }
            FunctionArg::Unnamed(FunctionArgExpr::Wildcard) if name == "count" => {}
            _ => return Err(clause()),
        }
    }
    Ok((name, names))
}

/// Reads a cell for [`computed`]: every call, operator, subquery and relation in it.
struct Scan {
    /// How many subqueries enclose the node being read.
    depth: usize,
    /// The identifiers that name a call's argument, by address: they are read as expressions, and
    /// are not columns.
    argument_names: Vec<usize>,
    out: Computed,
}

impl sqlparser::ast::Visitor for Scan {
    type Break = Refusal;

    fn pre_visit_query(&mut self, q: &Query) -> std::ops::ControlFlow<Refusal> {
        use std::ops::ControlFlow::{Break, Continue};
        self.depth += 1;
        self.out.subquery = true;
        // A lock is something the `VALUES` side does besides compute a value.
        if !q.locks.is_empty() {
            return Break(unsupported("VALUES cell has a subquery that locks the rows it reads"));
        }
        // A `WITH` can hold a statement that writes; none is read.
        if q.with.is_some() {
            return Break(unsupported("VALUES cell has a subquery with a WITH clause"));
        }
        fn reads_only(body: &SetExpr) -> bool {
            match body {
                SetExpr::Select(s) => s.into.is_none(),
                SetExpr::Query(_) => true,
                SetExpr::SetOperation { left, right, .. } => reads_only(left) && reads_only(right),
                _ => false,
            }
        }
        if !reads_only(&q.body) {
            return Break(unsupported("VALUES cell has a subquery that is not a plain SELECT"));
        }
        Continue(())
    }

    fn post_visit_query(&mut self, _: &Query) -> std::ops::ControlFlow<Refusal> {
        self.depth -= 1;
        std::ops::ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, t: &TableFactor) -> std::ops::ControlFlow<Refusal> {
        use std::ops::ControlFlow::{Break, Continue};
        match t {
            TableFactor::Table {
                name, args: None, with_ordinality: false, sample: None, json_path: None, version: None, ..
            } => {
                // A system relation is not the DDL's table of that bare name (#202).
                if crate::internals::system_relation(name) {
                    return Break(unsupported(format!("VALUES cell has a subquery that reads the system relation {name}")));
                }
                match last_name(name) {
                    Some(n) => {
                        if !self.out.reads.contains(&n) {
                            self.out.reads.push(n);
                        }
                        Continue(())
                    }
                    None => Break(unsupported("VALUES cell has a subquery that reads something other than a table")),
                }
            }
            TableFactor::Derived { lateral: false, .. } | TableFactor::NestedJoin { .. } => Continue(()),
            // A function in FROM is a call like any other, and none is on the lists.
            _ => Break(unsupported("VALUES cell has a subquery that reads something other than a table")),
        }
    }

    fn pre_visit_expr(&mut self, e: &Expr) -> std::ops::ControlFlow<Refusal> {
        use sqlparser::ast::BinaryOperator as B;
        use std::ops::ControlFlow::{Break, Continue};
        match e {
            Expr::Function(f) => match pure_call(f, self.depth > 0) {
                Ok((name, by)) => {
                    self.argument_names.extend(by.into_iter().map(|e| e as *const Expr as usize));
                    self.out.clock |= STATEMENT_CLOCK.contains(&name.as_str());
                    if !self.out.calls.contains(&name) {
                        self.out.calls.push(name);
                    }
                    Continue(())
                }
                Err(r) => Break(r),
            },
            // An operator written by name is one Postgres looks up, a user's included.
            Expr::BinaryOp { op: B::Custom(_) | B::PGCustomBinaryOperator(_), .. } => {
                Break(unsupported("VALUES cell uses an operator the checker does not know"))
            }
            // A `VALUES` row has no row to read a column of. (An unquoted `DEFAULT` that is the
            // whole cell never reaches here.)
            Expr::Identifier(_) | Expr::CompoundIdentifier(_)
                if self.depth == 0 && !self.argument_names.contains(&(e as *const Expr as usize)) =>
            {
                Break(unsupported("VALUES cell names a column, which a VALUES row has none of"))
            }
            Expr::Cast { kind, .. } => {
                if !postgres_cast(kind) {
                    return Break(unsupported("VALUES cell has a cast Postgres does not have"));
                }
                self.out.casts = true;
                Continue(())
            }
            _ => Continue(()),
        }
    }
}

/// The parameters `e` writes, in the order its text has them. Read off the tokens of sqlparser's
/// rendering, so that "reading order" is the text's and not the order a tree walk happens to take.
fn params_in_order(e: &Expr) -> Result<Vec<u32>, Refusal> {
    use sqlparser::tokenizer::{Token, Tokenizer};
    let text = e.to_string();
    let tokens = Tokenizer::new(&crate::internals::DIALECT, &text)
        .tokenize()
        .map_err(|e| unsupported(format!("VALUES cell does not read back ({e})")))?;
    tokens
        .iter()
        .filter_map(|t| match t {
            Token::Placeholder(p) => Some(
                p.strip_prefix('$')
                    .and_then(|n| n.parse().ok())
                    .ok_or_else(|| unsupported(format!("VALUES cell has the parameter {p}, which is not $n"))),
            ),
            _ => None,
        })
        .collect()
}

/// A cell that computes its value: any expression that is not a parameter, a cast parameter,
/// `NULL` or a generator, and that does nothing but give a value.
///
/// What is read, wherever it is in the cell:
/// - every call is one [`pure_call`] admits, so none is volatile, `nextval` included, and none is
///   a function of the user's;
/// - no operator is written by name (`OPERATOR(s.+)`, or one sqlparser does not know);
/// - a subquery is a plain `SELECT` (or a set operation of them) with no `WITH`, no `INTO` and no
///   locking clause, over tables and derived tables only;
/// - outside a subquery nothing names a column.
///
/// What the cell computes is not read at all. Its type is not checked against its column's either:
/// a cell whose value the column cannot take makes the `VALUES` side fail on every run, which only
/// the Postgres replay sees.
fn computed(e: &Expr) -> Result<Computed, Refusal> {
    use sqlparser::ast::Visit;
    let mut scan = Scan { depth: 0, argument_names: Vec::new(), out: Computed::default() };
    if let std::ops::ControlFlow::Break(r) = e.visit(&mut scan) {
        return Err(r);
    }
    let mut out = scan.out;
    out.params = params_in_order(e)?;
    Ok(out)
}

/// `$n` in `CAST(CAST($n AS text) AS t)` or `$n::varchar::t`: a parameter cast to a string type and
/// then to `outer`. A cast from a string type to `t` is `t`'s input function, the same parse the
/// unnest side's array elements get, for every `t` but the string types and those with a cast of
/// their own from `text` or `varchar` (`bpchar`, `"char"`, `name`, `regclass`, `xml`). So the cell is
/// `$n::t`, as Postgres would read the value. The inner cast must take no length, which would
/// truncate. A cast the DDL declares itself could stand in for the input function; the translator
/// refuses a pair with one ([`Parts::string_casts`]).
fn string_cast_param(inner: &Expr, outer: &DataType) -> Option<u32> {
    let Expr::Cast { kind, expr, data_type, format: None, .. } = strip(inner) else { return None };
    let n = placeholder(expr).filter(|_| postgres_cast(kind))?;
    let (via, to) = (type_key(data_type), type_key(outer));
    let string = |name: &str| matches!(name, "text" | "varchar");
    let own_cast = matches!(to.name.as_str(), "bpchar" | "char" | "character" | "name" | "regclass" | "xml");
    (string(&via.name) && via.plain() && !string(&to.name) && !own_cast).then_some(n)
}

/// `$n` in `$n::t::t`: a cast to the type the operand already has is the identity, so the cell is
/// `$n::t`. The type must take no modifier, which the second cast would apply again.
fn repeated_cast_param(inner: &Expr, outer: &DataType) -> Option<u32> {
    let Expr::Cast { kind, expr, data_type, format: None, .. } = strip(inner) else { return None };
    let n = placeholder(expr).filter(|_| postgres_cast(kind))?;
    let via = type_key(data_type);
    (via.plain() && via == type_key(outer)).then_some(n)
}

/// Some `VALUES` cell is a parameter cast through a string type ([`string_cast_param`]).
fn has_string_cast(q: &Query) -> bool {
    let SetExpr::Values(v) = q.body.as_ref() else { return false };
    v.rows.iter().flat_map(|r| &r.content).any(|e| match strip(e) {
        Expr::Cast { expr, data_type, .. } => placeholder(expr).is_none() && string_cast_param(expr, data_type).is_some(),
        _ => false,
    })
}

/// A placeholder anywhere inside `e`.
fn has_placeholder(e: &Expr) -> bool {
    let mut found = false;
    let _ = sqlparser::ast::visit_expressions(e, |x| {
        if placeholder(x).is_some() {
            found = true;
            return std::ops::ControlFlow::Break(());
        }
        std::ops::ControlFlow::Continue(())
    });
    found
}

/// A generator call: an unqualified (or `pg_catalog.`) name from [`GENERATORS`] with no argument, or
/// `nextval` of one string literal or parameter, optionally cast to `regclass`; and no `FILTER`,
/// `OVER`, `DISTINCT` or other clause.
pub(crate) fn generator(f: &sqlparser::ast::Function) -> Result<Generated, Refusal> {
    use sqlparser::ast::{FunctionArg, FunctionArgExpr, FunctionArguments};
    let not_one = || unsupported(format!("VALUES cell calls {}, which is not a generator the checker models", f.name));
    // A function in any schema but `pg_catalog` is a user's, whatever its name.
    match f.name.0.as_slice() {
        [_] => {}
        [schema, _] if schema.as_ident().is_some_and(|s| fold(s) == "pg_catalog") => {}
        _ => return Err(not_one()),
    }
    let Some(name) = last_name(&f.name) else { return Err(not_one()) };
    if name != "nextval" && !GENERATORS.iter().any(|(g, _, _)| *g == name) {
        return Err(not_one());
    }
    let with_param = || unsupported(format!("VALUES cell calls {name} with a parameter"));
    if name != "nextval" && has_placeholder(&Expr::Function(f.clone())) {
        return Err(with_param());
    }
    let plain = !f.uses_odbc_syntax
        && matches!(f.parameters, FunctionArguments::None)
        && f.filter.is_none()
        && f.null_treatment.is_none()
        && f.over.is_none()
        && f.within_group.is_empty();
    if !plain {
        return Err(not_one());
    }
    let args: &[FunctionArg] = match &f.args {
        FunctionArguments::None => &[],
        FunctionArguments::List(l) if l.duplicate_treatment.is_none() && l.clauses.is_empty() => &l.args,
        _ => return Err(not_one()),
    };
    if name == "nextval" {
        let [FunctionArg::Unnamed(FunctionArgExpr::Expr(e))] = args else { return Err(not_one()) };
        let arg = match strip(e) {
            Expr::Cast { kind, expr, data_type, format: None, .. }
                if postgres_cast(kind) && data_type.to_string().eq_ignore_ascii_case("regclass") =>
            {
                strip(expr)
            }
            other => other,
        };
        if let Some(n) = placeholder(arg) {
            return Ok(Generated { kind: GenKind::Fresh, func: name, seq: Some(Seq::Param(n)) });
        }
        if has_placeholder(arg) {
            return Err(with_param());
        }
        let Expr::Value(v) = arg else { return Err(not_one()) };
        let Value::SingleQuotedString(s) = &v.value else { return Err(not_one()) };
        return Ok(Generated { kind: GenKind::Fresh, func: name, seq: Some(Seq::Named(seq_name(s))) });
    }
    match GENERATORS.iter().find(|(g, _, _)| *g == name) {
        Some(&(_, kind, _)) if args.is_empty() => Ok(Generated { kind, func: name, seq: None }),
        _ => Err(not_one()),
    }
}

fn unnest_arg(e: &Expr) -> Result<UnnestArg, Refusal> {
    let Expr::Cast { kind, expr, data_type, format: None, .. } = strip(e) else {
        return Err(unsupported("unnest argument is not a parameter cast to an array type"));
    };
    let (true, Some(n)) = (postgres_cast(kind), placeholder(expr)) else {
        return Err(unsupported("unnest argument is not a parameter cast to an array type"));
    };
    let DataType::Array(elem) = data_type else {
        return Err(unsupported("unnest argument is cast to a non-array type"));
    };
    use sqlparser::ast::ArrayElemTypeDef as E;
    let elem = match elem {
        E::SquareBracket(t, None) | E::AngleBracket(t) | E::Parenthesis(t) => (**t).clone(),
        E::SquareBracket(_, Some(_)) => return Err(unsupported("unnest argument has a sized array type")),
        E::None => return Err(unsupported("unnest argument has an array type with no element type")),
        E::ParenthesisNotNull(_) => return Err(unsupported("unnest argument has an array type Postgres does not spell")),
        // Postgres reads `T ARRAY` as `T[]`, but the frontend refuses that spelling, and so does
        // this, so that the two agree on which pairs they will look at.
        E::Qualified(..) => return Err(unsupported("unnest argument uses the `T ARRAY` spelling")),
    };
    if matches!(elem, DataType::Array(_)) {
        return Err(unsupported("unnest argument is a multi-dimensional array"));
    }
    Ok(UnnestArg { param: n, elem })
}

fn source(q: &Query) -> Result<Source, Refusal> {
    match q.body.as_ref() {
        SetExpr::Values(v) => {
            let rows = v
                .rows
                .iter()
                .map(|r| r.content.iter().map(cell).collect::<Result<Vec<_>, _>>())
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Source::Values(rows))
        }
        SetExpr::Select(sel) => {
            let [SelectItem::Wildcard(_)] = sel.projection.as_slice() else {
                return Err(unsupported("INSERT ... SELECT that is not SELECT * FROM unnest(..)"));
            };
            let [twj] = sel.from.as_slice() else {
                return Err(unsupported("INSERT ... SELECT that is not SELECT * FROM unnest(..)"));
            };
            if !twj.joins.is_empty() {
                return Err(unsupported("unnest source has a join"));
            }
            match &twj.relation {
                TableFactor::UNNEST { alias, array_exprs, with_offset: false, with_offset_alias: None, with_ordinality: false } => {
                    Ok(Source::Unnest {
                        func: "UNNEST".into(),
                        dedicated: true,
                        args: array_exprs.iter().map(unnest_arg).collect::<Result<_, _>>()?,
                        alias: alias.as_ref().map(|a| a.to_string()),
                    })
                }
                TableFactor::Function { lateral: false, name, args, with_ordinality: false, alias }
                    if last_name(name).as_deref() == Some("unnest") && name.0.len() == 1 =>
                {
                    use sqlparser::ast::{FunctionArg, FunctionArgExpr};
                    let exprs = args
                        .iter()
                        .map(|a| match a {
                            FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => unnest_arg(e),
                            _ => Err(unsupported("unnest argument is named or a wildcard")),
                        })
                        .collect::<Result<_, _>>()?;
                    Ok(Source::Unnest {
                        func: name.to_string(),
                        dedicated: false,
                        args: exprs,
                        alias: alias.as_ref().map(|a| a.to_string()),
                    })
                }
                TableFactor::UNNEST { .. } | TableFactor::Function { .. } => {
                    Err(unsupported("unnest WITH ORDINALITY / WITH OFFSET / LATERAL"))
                }
                _ => Err(unsupported("INSERT ... SELECT that is not SELECT * FROM unnest(..)")),
            }
        }
        _ => Err(unsupported("INSERT source is neither VALUES nor SELECT")),
    }
}

impl Parts {
    /// The target table as the statement names it.
    pub fn target_sql(&self) -> String {
        self.target_obj.to_string()
    }

    /// The `VALUES` clause as the statement writes it, cell for cell. For the Postgres replay's
    /// probe, which runs this clause into a copy of the table to learn what its generated cells
    /// evaluate to.
    pub fn values_text(&self) -> Option<String> {
        match &self.src {
            Source::Values(_) => {
                let rows: Vec<String> =
                    self.src_text.iter().map(|r| format!("({})", r.join(", "))).collect();
                Some(format!("VALUES {}", rows.join(", ")))
            }
            Source::Unnest { .. } => None,
        }
    }

    /// The statement these parts describe, as SQL text.
    fn render(&self) -> String {
        let src = match &self.src {
            Source::Values(_) => self.values_text().unwrap_or_default(),
            Source::Unnest { func, alias, .. } => {
                let args: Vec<String> = self.src_text.first().cloned().unwrap_or_default();
                // sqlparser's rendering of the alias carries its own `AS` when one was written.
                let alias = alias.as_ref().map(|a| format!(" {a}")).unwrap_or_default();
                format!("SELECT * FROM {func}({}){alias}", args.join(", "))
            }
        };
        let alias = self.tail.alias.as_ref().map(|a| format!(" {a}")).unwrap_or_default();
        let on = self.tail.on.as_ref().map(|o| format!(" {o}")).unwrap_or_default();
        let ret = self.tail.returning.as_ref().map(|r| format!(" RETURNING {r}")).unwrap_or_default();
        let cols = if self.implicit_cols { String::new() } else { format!(" ({})", self.col_text.join(", ")) };
        format!("INSERT INTO {}{alias}{cols} {src}{on}{ret}", self.target_obj)
    }
}

/// Read an `INSERT` into its [`Parts`]. `original` is the whole statement, for the re-render check.
pub fn recognize(original: &Statement) -> Result<Parts, Refusal> {
    let Statement::Insert(i) = original else {
        return Err(unsupported("statement is not an INSERT"));
    };
    let parts = extract(i)?;
    // The exhaustiveness check described in the module docs.
    let rendered = parts.render();
    let reparsed = Parser::parse_sql(&crate::internals::DIALECT, &rendered)
        .map_err(|e| unsupported(format!("re-render did not parse ({e})")))?;
    let [again] = reparsed.as_slice() else {
        return Err(unsupported("re-render is not one statement"));
    };
    let (want, got) = (original.to_string(), again.to_string());
    if want != got {
        let at = want.chars().zip(got.chars()).take_while(|(x, y)| x == y).count();
        let near: String = want.chars().skip(at.saturating_sub(12)).take(40).collect();
        return Err(unsupported(format!(
            "INSERT has a clause the Lean fragment does not model, near `{near}`"
        )));
    }
    Ok(parts)
}

fn extract(i: &Insert) -> Result<Parts, Refusal> {
    // Everything here but the source, target, column list and tail is refused. The re-render
    // check would catch these too; naming them gives a better reason.
    if i.or.is_some() || i.ignore || i.replace_into || i.priority.is_some() {
        return Err(unsupported("INSERT OR / IGNORE / REPLACE / <priority>"));
    }
    if i.overwrite || i.partitioned.is_some() || !i.after_columns.is_empty() {
        return Err(unsupported("INSERT OVERWRITE / PARTITION"));
    }
    if !i.assignments.is_empty() || i.output.is_some() || i.insert_alias.is_some() {
        return Err(unsupported("INSERT ... SET / OUTPUT / row alias"));
    }
    if i.settings.is_some() || i.format_clause.is_some() || !i.optimizer_hints.is_empty() {
        return Err(unsupported("INSERT ... SETTINGS / FORMAT / optimizer hint"));
    }
    if i.by_name {
        return Err(unsupported("INSERT ... BY NAME"));
    }
    if i.multi_table_insert_type.is_some()
        || !i.multi_table_into_clauses.is_empty()
        || !i.multi_table_when_clauses.is_empty()
    {
        return Err(unsupported("multi-table INSERT"));
    }
    if matches!(i.on, Some(sqlparser::ast::OnInsert::DuplicateKeyUpdate(_))) {
        return Err(unsupported("ON DUPLICATE KEY UPDATE"));
    }
    // Not in the fragment. The re-render check below would refuse it too, as `Parts` does not
    // carry it; naming it gives a better reason.
    if i.overriding.is_some() {
        return Err(unsupported("INSERT ... OVERRIDING { SYSTEM | USER } VALUE"));
    }
    // Which unique index is the arbiter depends on this predicate. The witness reads one that is
    // nothing but `IS [NOT] NULL` tests (`translate::conflict`); any other it could not compare
    // with an index's, and the re-render check cannot catch that: `Parts` carries the whole
    // `ON CONFLICT` clause, so the predicate renders back and would be silently left out of the
    // model. It has to be refused by name.
    if let Some(sqlparser::ast::OnInsert::OnConflict(c)) = &i.on {
        if let Some(sqlparser::ast::ConflictTarget::Columns { predicate: Some(p), .. }) = &c.conflict_target {
            if crate::lean::schema::null_tests(p, &crate::lean::schema::fold).is_none() {
                return Err(unsupported(
                    "ON CONFLICT target predicate other than IS [NOT] NULL tests on columns joined by AND",
                ));
            }
        }
    }
    let TableObject::TableName(name) = &i.table else {
        return Err(unsupported("INSERT target is not a plain table"));
    };
    // As the frontend refuses it (#202): a bare `pg_*` target is `pg_catalog`'s relation, which
    // Postgres searches before the search path, and a target under a system schema is that schema's.
    // The schema is keyed by the bare name, so either would be read as the DDL's table of that name.
    if crate::internals::system_relation(name) {
        return Err(unsupported(format!(
            "INSERT target {name} names a system relation, which Postgres writes in place of any table the DDL declares"
        )));
    }
    let Some(target) = last_name(name) else {
        return Err(unsupported("INSERT target is not a plain name"));
    };
    let Some(target_path) = name.0.iter().map(|p| p.as_ident().map(fold)).collect::<Option<Vec<_>>>() else {
        return Err(unsupported("INSERT target is not a plain name"));
    };
    let Some(q) = i.source.as_deref() else {
        return Err(unsupported("INSERT ... DEFAULT VALUES"));
    };
    let implicit_cols = i.columns.is_empty();
    let mut cols = Vec::new();
    let mut col_text = Vec::new();
    for c in &i.columns {
        let [part] = c.0.as_slice() else {
            return Err(unsupported("qualified INSERT column"));
        };
        let Some(id) = part.as_ident() else {
            return Err(unsupported("INSERT column is not an identifier"));
        };
        let f = fold(id);
        if cols.contains(&f) {
            return Err(Refusal::InvalidSql(format!("INSERT lists column {f} twice")));
        }
        cols.push(f);
        col_text.push(id.to_string());
    }
    let src = source(q)?;
    let src_text = source_text(q);
    let string_casts = has_string_cast(q);
    let tail = Tail::of(&i.table_alias, &i.on, &i.returning);
    let (mut alias, mut on, mut returning) = (i.table_alias.clone(), i.on.clone(), i.returning.clone());
    crate::lean::idents::resolve(&mut alias, &mut on, &mut returning);
    let key = Tail::of(&alias, &on, &returning);
    let tail_calls = calls_a_function(&i.on) || calls_a_function(&i.returning);
    Ok(Parts {
        target,
        target_path,
        target_obj: name.clone(),
        cols,
        col_text,
        src,
        src_text,
        tail,
        key,
        on: i.on.clone(),
        tail_calls,
        implicit_cols,
        string_casts,
    })
}

/// A function call anywhere inside `node`.
pub(crate) fn calls_a_function<V: sqlparser::ast::Visit>(node: &V) -> bool {
    sqlparser::ast::visit_expressions(node, |e| match e {
        Expr::Function(_) => std::ops::ControlFlow::Break(()),
        _ => std::ops::ControlFlow::Continue(()),
    })
    .is_break()
}

/// The original text of each `VALUES` cell (one inner list per row), or of each `unnest` argument
/// (one inner list). Only called once [`source`] has accepted the shape.
fn source_text(q: &Query) -> Vec<Vec<String>> {
    match q.body.as_ref() {
        SetExpr::Values(v) => {
            v.rows.iter().map(|r| r.content.iter().map(|e| e.to_string()).collect()).collect()
        }
        SetExpr::Select(sel) => match sel.from.first().map(|t| &t.relation) {
            Some(TableFactor::UNNEST { array_exprs, .. }) => {
                vec![array_exprs.iter().map(|e| e.to_string()).collect()]
            }
            Some(TableFactor::Function { args, .. }) => vec![args.iter().map(|a| a.to_string()).collect()],
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(sql: &str) -> Statement {
        let mut v = Parser::parse_sql(&crate::internals::DIALECT, sql).unwrap();
        v.remove(0)
    }

    fn rec(sql: &str) -> Result<Parts, Refusal> {
        recognize(&parse(sql))
    }

    #[test]
    fn a_values_insert() {
        let p = rec("INSERT INTO t (a, b) VALUES ($1, $2::text), ($3, NULL)").unwrap();
        assert_eq!(p.cols, ["a", "b"]);
        let Source::Values(rows) = p.src else { panic!() };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1][1], Cell::Null);
        assert!(matches!(rows[0][1], Cell::Param(2, Some(_))));
    }

    #[test]
    fn an_unnest_insert_either_spelling() {
        for sql in [
            "INSERT INTO t (a, b) SELECT * FROM unnest($1::int[], $2::text[])",
            "INSERT INTO t (a, b) SELECT * FROM UNNEST(CAST($1 AS INT[]), $2::TEXT[]) AS u(x, y)",
        ] {
            let p = rec(sql).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
            let Source::Unnest { args, .. } = p.src else { panic!() };
            assert_eq!(args.iter().map(|a| a.param).collect::<Vec<_>>(), [1, 2]);
        }
    }

    #[test]
    fn parenthesised_cells_are_the_same_cells() {
        let p = rec("INSERT INTO t (a, b) VALUES (($1), (($2)::text)), ($3, (NULL))").unwrap();
        let Source::Values(rows) = p.src else { panic!() };
        assert_eq!(rows[0][0], Cell::Param(1, None));
        assert!(matches!(rows[0][1], Cell::Param(2, Some(_))));
        assert_eq!(rows[1][1], Cell::Null);
    }

    #[test]
    fn the_tail_is_kept_whole() {
        let p = rec("INSERT INTO t AS x (a) VALUES ($1) ON CONFLICT (a) DO UPDATE SET a = EXCLUDED.a RETURNING a, x.a").unwrap();
        assert!(p.tail.on.as_deref().unwrap().starts_with("ON CONFLICT"));
        assert_eq!(p.tail.returning.as_deref(), Some("a, x.a"));
        assert!(p.tail.alias.is_some());
    }

    #[test]
    fn clauses_outside_the_fragment_are_refused() {
        for sql in [
            "INSERT INTO t (a) SELECT * FROM unnest($1::int[]) WHERE true",
            "INSERT INTO t (a) SELECT * FROM unnest($1::int[]) ORDER BY 1",
            "INSERT INTO t (a) SELECT * FROM unnest($1::int[]) WITH ORDINALITY",
            "INSERT INTO t (a) SELECT DISTINCT * FROM unnest($1::int[])",
            "INSERT INTO t (a) SELECT * FROM unnest($1::int[]) LIMIT 1",
            "INSERT INTO t (a) VALUES ($1) LIMIT 1",
            "INSERT INTO t (a) WITH w AS (SELECT 1) SELECT * FROM unnest($1::int[])",
            "INSERT INTO t (a) SELECT * FROM unnest($1)",
            "INSERT INTO t (a) SELECT * FROM unnest(CAST($1 AS INT ARRAY))",
            "INSERT INTO t DEFAULT VALUES",
        ] {
            assert!(matches!(rec(sql), Err(Refusal::Unsupported(_))), "{sql} was not refused");
        }
    }

    /// A target Postgres resolves into a system schema is not the DDL's table of that bare name
    /// (#202), and a `pg_*` table in a user's schema still is.
    #[test]
    fn a_system_relation_target_is_refused() {
        for sql in [
            "INSERT INTO pg_attribute (attname) VALUES ($1)",
            "INSERT INTO pg_catalog.t (a) VALUES ($1)",
            "INSERT INTO information_schema.t (a) VALUES ($1)",
        ] {
            assert!(matches!(rec(sql), Err(Refusal::Unsupported(r)) if r.contains("system relation")), "{sql}");
        }
        rec("INSERT INTO public.pg_attribute (attname) VALUES ($1)").unwrap();
    }

    #[test]
    fn an_insert_without_a_column_list_is_read_and_re_rendered() {
        for sql in ["INSERT INTO t VALUES ($1, $2)", "INSERT INTO t SELECT * FROM unnest($1::int[], $2::text[])"] {
            let p = rec(sql).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
            assert!(p.implicit_cols && p.cols.is_empty(), "{sql}");
        }
        assert!(!rec("INSERT INTO t (a) VALUES ($1)").unwrap().implicit_cols);
    }

    fn first_cell(sql: &str) -> Result<Cell, Refusal> {
        let p = rec(sql)?;
        let Source::Values(rows) = p.src else { panic!("{sql}: not VALUES") };
        Ok(rows[0][0].clone())
    }

    #[test]
    fn generated_cells_are_read_with_their_kind() {
        for (sql, kind, func, seq) in [
            ("INSERT INTO t (a) VALUES (DEFAULT)", GenKind::Default, "default", None),
            ("INSERT INTO t (a) VALUES (default)", GenKind::Default, "default", None),
            ("INSERT INTO t (a) VALUES (now())", GenKind::Once, "now", None),
            ("INSERT INTO t (a) VALUES (CURRENT_TIMESTAMP)", GenKind::Once, "current_timestamp", None),
            ("INSERT INTO t (a) VALUES (current_date)", GenKind::Once, "current_date", None),
            ("INSERT INTO t (a) VALUES (pg_catalog.now())", GenKind::Once, "now", None),
            ("INSERT INTO t (a) VALUES (gen_random_uuid())", GenKind::Fresh, "gen_random_uuid", None),
            ("INSERT INTO t (a) VALUES (nextval('s'))", GenKind::Fresh, "nextval", Some(Seq::Named("s".into()))),
            ("INSERT INTO t (a) VALUES (nextval('public.\"S\"'::regclass))", GenKind::Fresh, "nextval", Some(Seq::Named("S".into()))),
            ("INSERT INTO t (a) VALUES (nextval('My_Seq'))", GenKind::Fresh, "nextval", Some(Seq::Named("my_seq".into()))),
            ("INSERT INTO t (a) VALUES (nextval($1))", GenKind::Fresh, "nextval", Some(Seq::Param(1))),
            ("INSERT INTO t (a) VALUES (nextval ( $3 ))", GenKind::Fresh, "nextval", Some(Seq::Param(3))),
            ("INSERT INTO t (a) VALUES (nextval(($2)::regclass))", GenKind::Fresh, "nextval", Some(Seq::Param(2))),
        ] {
            let got = first_cell(sql).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
            assert_eq!(got, Cell::Gen(Generated { kind, func: func.into(), seq }), "{sql}");
        }
        assert_eq!(first_cell("INSERT INTO t (a) VALUES (nextval($4))").unwrap().numbers(), [4]);
        assert!(first_cell("INSERT INTO t (a) VALUES (nextval('s'))").unwrap().numbers().is_empty());
    }

    #[test]
    fn a_parameter_cast_through_a_string_type_is_the_parameter_cast_to_the_cell_type() {
        for sql in [
            "INSERT INTO t (a) VALUES (CAST($1::varchar AS uuid))",
            "INSERT INTO t (a) VALUES ($1::text::uuid)",
            "INSERT INTO t (a) VALUES (CAST(CAST($1 AS character varying) AS my_enum))",
        ] {
            match first_cell(sql) {
                Ok(Cell::Param(1, Some(_))) => {}
                other => panic!("{sql}: {other:?}"),
            }
            assert!(rec(sql).unwrap().string_casts, "{sql}");
        }
        assert!(!rec("INSERT INTO t (a) VALUES ($1::uuid)").unwrap().string_casts);
        // A cast to the type the operand already has is the identity.
        assert!(matches!(first_cell("INSERT INTO t (a) VALUES ($1::uuid::UUID)"), Ok(Cell::Param(1, Some(_)))));
        assert!(!rec("INSERT INTO t (a) VALUES ($1::uuid::UUID)").unwrap().string_casts);
        for sql in [
            // A length truncates; a string target and the types with a cast of their own from text are
            // not their input function; a cast through a non-string type is not one at all. Casts
            // over a parameter and nothing else are never read as a computed cell (#221).
            "INSERT INTO t (a) VALUES (CAST($1::varchar(8) AS uuid))",
            "INSERT INTO t (a) VALUES ($1::text::varchar)",
            "INSERT INTO t (a) VALUES ($1::text::regclass)",
            "INSERT INTO t (a) VALUES ($1::text::name)",
            "INSERT INTO t (a) VALUES ($1::text::xml)",
            "INSERT INTO t (a) VALUES ($1::text::char(3))",
            "INSERT INTO t (a) VALUES ($1::int::bigint)",
            "INSERT INTO t (a) VALUES ($1::varchar(3)::varchar(3))",
            "INSERT INTO t (a) VALUES ((($1)::int)::int::bigint)",
        ] {
            assert!(
                matches!(rec(sql), Err(Refusal::Unsupported(r)) if r.contains("cast of something other than a parameter")),
                "{sql} was not refused"
            );
        }
    }

    #[test]
    fn calls_that_are_not_plain_generators_are_refused() {
        for sql in [
            // A parameter inside the sequence name, or cast to something other than `regclass`.
            "INSERT INTO t (a) VALUES (nextval('s' || $1))",
            "INSERT INTO t (a) VALUES (nextval($1::text))",
            // An argument where the generator takes none, or a sequence that is not a literal.
            "INSERT INTO t (a) VALUES (now(1))",
            "INSERT INTO t (a) VALUES (nextval(x))",
            // A function in a user's schema, and a quoted `DEFAULT`, which is a column reference.
            "INSERT INTO t (a) VALUES (app.now())",
            "INSERT INTO t (a) VALUES (\"default\")",
            // Clauses on the call.
            "INSERT INTO t (a) VALUES (now() OVER ())",
            "INSERT INTO t (a) VALUES (current_timestamp(3))",
        ] {
            assert!(matches!(rec(sql), Err(Refusal::Unsupported(_))), "{sql} was not refused");
        }
    }

    fn comp(sql: &str) -> Computed {
        match first_cell(sql) {
            Ok(Cell::Comp(c)) => c,
            other => panic!("{sql}: {other:?}"),
        }
    }

    /// A cell that is not a parameter, a cast parameter, `NULL` or a generator computes its value
    /// (#221), and is read for what the translator has to know about it.
    #[test]
    fn a_cell_that_computes_its_value_is_read_with_what_it_reads() {
        let c = comp("INSERT INTO t (a) VALUES (now() + make_interval(days := $1))");
        assert_eq!((c.params.as_slice(), c.clock, c.subquery, c.casts), (&[1][..], true, false, false));
        assert_eq!(c.calls, ["now", "make_interval"]);
        // A literal, a call of a function that gives nothing but a value, a cast over a generator.
        assert_eq!(comp("INSERT INTO t (a) VALUES (1)"), Computed::default());
        assert_eq!(comp("INSERT INTO t (a) VALUES ('x')"), Computed::default());
        assert_eq!(comp("INSERT INTO t (a) VALUES (lower($1))").calls, ["lower"]);
        let c = comp("INSERT INTO t (a) VALUES (now()::date)");
        assert!(c.clock && c.casts);
        assert!(comp("INSERT INTO t (a) VALUES (NULL::int)").casts);
        assert_eq!(comp("INSERT INTO t (a) VALUES (COALESCE($1, $2) || 'x')").params, [1, 2]);
        // A scalar subquery, with the tables it reads and its parameters in the order it writes them.
        let c = comp("INSERT INTO t (a) VALUES ((SELECT o.id FROM app.orders o JOIN lines l ON l.oid = o.id WHERE o.code = $2 ORDER BY 1 LIMIT $3))");
        assert_eq!((c.params.as_slice(), c.subquery, c.clock), (&[2, 3][..], true, false));
        assert_eq!(c.reads, ["orders", "lines"]);
        // An aggregate is a call a subquery may make, and only a subquery.
        assert_eq!(comp("INSERT INTO t (a) VALUES ((SELECT count(*) FROM u WHERE k = $1))").calls, ["count"]);
        assert_eq!(comp("INSERT INTO t (a) VALUES ((SELECT max(n) + 1 FROM (SELECT n FROM u) d))").reads, ["u"]);
        // The numbers a cell takes in reading order.
        assert_eq!(first_cell("INSERT INTO t (a) VALUES (lower($3) || $4)").unwrap().numbers(), [3, 4]);
        assert!(first_cell("INSERT INTO t (a) VALUES (1)").unwrap().filled_in());
        assert!(!first_cell("INSERT INTO t (a) VALUES ($1)").unwrap().filled_in());
    }

    /// What a computed cell does besides give a value would happen on the `VALUES` side alone, so
    /// a cell that could do anything is refused, each for its reason.
    #[test]
    fn a_cell_that_could_do_more_than_compute_a_value_is_refused() {
        for (sql, why) in [
            // A volatile function, wherever it is: a sequence, the wall clock, a random source.
            ("INSERT INTO t (a) VALUES (nextval('s') + 1)", "calls nextval"),
            ("INSERT INTO t (a) VALUES (COALESCE($1, nextval('s')))", "calls nextval"),
            ("INSERT INTO t (a) VALUES (clock_timestamp() + make_interval(days := $1))", "calls clock_timestamp"),
            ("INSERT INTO t (a) VALUES (lower(gen_random_uuid()::text))", "calls gen_random_uuid"),
            ("INSERT INTO t (a) VALUES ((SELECT setval('s', $1)))", "calls setval"),
            ("INSERT INTO t (a) VALUES ((SELECT id FROM u WHERE k = random()))", "calls random"),
            // A function the checker does not know, which a user's is, however it is spelled.
            ("INSERT INTO t (a) VALUES (my_fn($1))", "calls my_fn"),
            ("INSERT INTO t (a) VALUES (app.lower($1))", "calls app.lower"),
            ("INSERT INTO t (a) VALUES (\"LOWER\"($1))", "calls \"LOWER\""),
            ("INSERT INTO t (a) VALUES ((SELECT get_id($1)))", "calls get_id"),
            // A call with a clause, the clock with an argument, an aggregate with no rows to read.
            ("INSERT INTO t (a) VALUES (lower($1) OVER ())", "with a clause"),
            ("INSERT INTO t (a) VALUES (1 + now(1))", "calls now with an argument"),
            ("INSERT INTO t (a) VALUES (count(*))", "aggregate count outside a subquery"),
            // An operator written by name.
            ("INSERT INTO t (a) VALUES ($1 OPERATOR(app.+) 1)", "operator the checker does not know"),
            // A subquery that locks, writes, or reads something other than a table.
            ("INSERT INTO t (a) VALUES ((SELECT id FROM u WHERE k = $1 FOR UPDATE))", "locks the rows it reads"),
            ("INSERT INTO t (a) VALUES ((WITH w AS (SELECT 1) SELECT 1 FROM w))", "WITH clause"),
            ("INSERT INTO t (a) VALUES ((SELECT n FROM generate_series(1, $1) AS g(n)))", "something other than a table"),
            ("INSERT INTO t (a) VALUES ((SELECT relname FROM pg_class LIMIT 1))", "system relation"),
            // A column outside a subquery, an argument's name aside.
            ("INSERT INTO t (a) VALUES (b + 1)", "names a column"),
            ("INSERT INTO t (a) VALUES (make_interval(days := d))", "names a column"),
        ] {
            match rec(sql) {
                Err(Refusal::Unsupported(r)) if r.contains(why) => {}
                other => panic!("{sql}: {other:?}"),
            }
        }
    }

    #[test]
    fn the_values_clause_is_kept_as_written() {
        let p = rec("INSERT INTO t (a, b) VALUES (DEFAULT, $1), (now(), (($2)))").unwrap();
        assert_eq!(p.values_text().as_deref(), Some("VALUES (DEFAULT, $1), (now(), (($2)))"));
    }

    #[test]
    fn a_repeated_column_is_invalid_sql() {
        assert!(matches!(rec("INSERT INTO t (a, a) VALUES ($1, $2)"), Err(Refusal::InvalidSql(_))));
    }

    /// A conflict target's predicate is read where it is a chain of `IS [NOT] NULL` tests, which
    /// the witness can compare with a partial index's (#212), and refused by name otherwise.
    #[test]
    fn a_conflict_target_predicate_is_read_only_as_null_tests() {
        for sql in [
            "INSERT INTO t (a, b) VALUES ($1, $2) ON CONFLICT (a) WHERE b IS NULL DO NOTHING",
            "INSERT INTO t (a, b) VALUES ($1, $2) ON CONFLICT (a) WHERE ((b IS NOT NULL) AND (a IS NOT NULL)) DO UPDATE SET b = EXCLUDED.b",
        ] {
            rec(sql).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
        }
        for sql in [
            "INSERT INTO t (a, b) VALUES ($1, $2) ON CONFLICT (a) WHERE b > 0 DO NOTHING",
            "INSERT INTO t (a, b) VALUES ($1, $2) ON CONFLICT (a) WHERE b IS NULL OR a IS NULL DO NOTHING",
            // An unquoted keyword is the function, not a column of that name (#300's review).
            "INSERT INTO t (a, b) VALUES ($1, $2) ON CONFLICT (a) WHERE current_role IS NULL DO NOTHING",
            "INSERT INTO t (a, b) VALUES ($1, $2) ON CONFLICT (a) WHERE b IS NULL AND current_user IS NULL DO NOTHING",
        ] {
            assert!(
                matches!(rec(sql), Err(Refusal::Unsupported(r)) if r.contains("ON CONFLICT target predicate other than")),
                "{sql}"
            );
        }
    }
}
