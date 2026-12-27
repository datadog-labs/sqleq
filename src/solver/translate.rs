// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `Relation`/`Expr` (from `ir.rs`) to `UTerm` translation. Follows the Java reference algorithm
//! (`UExprConcreteTranslator.java`), but departs from it in deliberate ways documented inline as
//! they come up -- among them: a single `Value{is_null,value}` pair replaces Java's general `ComposedUTerm`, and
//! set-op translation mints a fresh output var and re-projects both branches onto it (Java's
//! substitution-by-position approach only works when both branches expose the same number of
//! existential vars, which isn't guaranteed -- e.g. a `Join`-shaped branch unioned with a
//! `Project`-shaped one).
//!
//! ## NULL representation
//!
//! Every value-producing translation returns a [`Value`]: a term that might be null (`is_null`,
//! 0/1-valued) paired with a term that's only meaningful when it isn't (`value`). `value` must never
//! be read directly -- always through `value_eq`, the one place a `Value` is bound to a target
//! column/position. This is what makes `UConst::Null`-as-a-placeholder safe: a null literal's `value`
//! is a dummy (`Const(Int(0))`), and that's fine because nothing ever looks at it without checking
//! `is_null` first.
//!
//! A bare column reference is the only place nullness is *derived*, via equality with the `Null`
//! sentinel (see `column_value`); everywhere else, `is_null` is tracked compositionally by each
//! operator's own formula, never re-derived after the fact.
//!
//! ## Three-valued logic
//!
//! A boolean expression translates to a [`Truth`]: two mutually exclusive 0/1 terms, `t` (the
//! expression is TRUE) and `u` (it is UNKNOWN); FALSE is neither. Every connective follows SQL's
//! truth tables on the pair, so `NOT` of an UNKNOWN stays UNKNOWN. A `WHERE`/`ON`/`CASE WHEN`
//! position reads `t` alone (UNKNOWN rejects the row), and a boolean in value position becomes a
//! [`Value`] with `is_null = u`. Collapsing UNKNOWN to FALSE *before* a `NOT` -- what a single 0/1
//! term per predicate forces -- would make `NOT (a = 1)` true on a NULL `a`, a false-proof channel
//! (`NOT (a = 1)` would equal `a IS DISTINCT FROM 1`), and would get `NOT IN` wrong whenever the
//! subquery yields a NULL.
//!
//! ## Types
//!
//! A `UTerm` carries no types, so the translation keeps every distinction a type makes in the
//! terms themselves. A constant keeps its own (see [`UConst`]: `1`, `1.0` and `1.00` are three
//! values). Every uninterpreted symbol is named after the IR types of its operands and of its
//! result (see `typed_symbol`), because Postgres picks a function by its name and argument types:
//! `/` on two integers truncates and on a decimal does not, and `CAST(1 AS TEXT)` and
//! `CAST(1.0 AS TEXT)` spell different strings. And SQL's `=` is read as identity of the two
//! values -- the reading that lets normalization substitute one side for the other -- only between
//! two values of one type on which `=` *is* identity; anywhere else (two decimals, an integer
//! against a decimal, two intervals, two opaque values) it compares the values' images under a key
//! function, so that `a = 2.0` says nothing about what `a` *is* (see `sql_eq`). Deduplication
//! (`DISTINCT`, `GROUP BY`, `UNION`, `INTERSECT`, `EXCEPT`) binds its output to its input by
//! identity too, so it is translated only over columns whose `=` is identity, and refused over any
//! other (see `dedup_by_identity`). So does `MAX`/`MIN`, which binds the extremum to an input by
//! identity, and is refused the same way (see `extremum_by_identity`).

use std::collections::BTreeSet;
use std::rc::Rc;

use crate::solver::card::{self, Slice};
use crate::solver::ir::{AggCall, Expr, JoinKind, Relation, Schema, TranslateError, Type};
use crate::solver::uterm::{mk_add, mk_mul, mk_neg, mk_or, mk_squash, mk_sum, Order, PredKind, UConst, UTerm, UVar};

/// The key function SQL's `=` compares two numbers (INTEGER or REAL, in any mix) through: their
/// exact numeric value, whatever their type or scale. Normalization and the evaluator interpret it
/// as exactly that, and nothing else does; see `sql_eq`.
pub const NUMERIC_EQ_KEY: &str = "eq:numeric";

/// The prefix of the symbol a product is when it is not a product of integers: `numeric` has `NaN`
/// and `±Infinity`, and `NaN * 0` is `NaN`, so such a product is not one a `0` annihilates (see
/// `translate_call_value`). The symbol is uninterpreted but for one thing, that a product commutes,
/// which holds at those values too and for every type Postgres multiplies. Its name
/// (`times_symbol`) carries its two operand types in a fixed order, so that it is one symbol
/// whichever way the product was written; normalization keeps its two operands in one order, and
/// the evaluator reads it as a function of the pair, not of the order.
pub const TIMES: &str = "times:";

/// Whether `name` is a `times_symbol`. No other symbol is: every name `typed_symbol` gives a
/// function of the IR has a `(` in it, whatever the function is called, and this one has none.
pub fn is_times(name: &str) -> bool {
    name.starts_with(TIMES) && !name.contains('(')
}

/// The [`TIMES`] symbol over operands of the IR types `args`, in any order, with result type `ret`.
fn times_symbol(args: &[Type], ret: Type) -> String {
    let mut args: Vec<&str> = args.iter().map(|t| t.name()).collect();
    args.sort_unstable();
    format!("{TIMES}{}->{}", args.join(","), ret.name())
}

/// The name of an uninterpreted symbol for `base` over operands of the IR types `args`, with
/// result type `ret`. Postgres resolves a function or operator by its name *and* its argument
/// types, so a symbol that left the types out would stand for several functions at once, and an
/// uninterpreted symbol is sound only while it stands for one: the real function must be one of its
/// interpretations.
fn typed_symbol(base: &str, args: &[Type], ret: Type) -> String {
    let args: Vec<&str> = args.iter().map(|t| t.name()).collect();
    format!("{base}({})->{}", args.join(","), ret.name())
}

fn types_of(operand: &[Expr]) -> Vec<Type> {
    operand.iter().map(Expr::ty).collect()
}

/// A value's IR type as SQL's `=` reads it: the type, and whether `=` between two values of it is
/// identity of the values. That is the type's own answer ([`EqType::of`]) except on the opaque
/// VARBINARY, which stands for many Postgres types: there it is identity only on a column the
/// frontend vouched for (`Schema::opaque_identity`, `bytea` or `uuid` say), read through a bare
/// reference to it, and kept through projections, filters, joins, groups and set operations whose
/// two branches are both vouched for. Any other expression, a cast or a `CASE` over such a column
/// included, is what its IR type says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EqType {
    ty: Type,
    identity: bool,
}

impl EqType {
    /// What `ty` alone says: identity on every type but REAL (`2.0 = 2.00`), INTERVAL (`'1 day' =
    /// '24 hours'`) and VARBINARY (see [`eq_key`]).
    fn of(ty: Type) -> EqType {
        EqType { ty, identity: !matches!(ty, Type::Real | Type::Interval | Type::Varbinary) }
    }

    /// A set-operation column, from its two branches' columns: the type both have, with an identity
    /// `=` only if both do; `None` when the branches disagree on the type.
    fn meet(a: Option<EqType>, b: Option<EqType>) -> Option<EqType> {
        match (a, b) {
            (Some(a), Some(b)) if a.ty == b.ty => Some(EqType { ty: a.ty, identity: a.identity && b.identity }),
            _ => None,
        }
    }
}

/// The [`Order`] two operands are compared in: the order of their type when both have the same
/// type, its `=` is identity on both, and the type is one whose order the encoding knows the laws of
/// (INTEGER, VARCHAR, DATE, TIME, TIMESTAMP). Anything else is [`Order::Opaque`], an order nothing
/// is assumed about: REAL, whose `=` is not identity, so `x <= y AND y <= x` makes them `=`-equal
/// but not the same value; INTERVAL likewise; VARBINARY, which stands for many types; BOOLEAN; and
/// two operands of different types.
fn order_of(a: EqType, b: EqType) -> Order {
    if a.ty != b.ty || !a.identity || !b.identity {
        return Order::Opaque;
    }
    match a.ty {
        Type::Integer => Order::Integer,
        Type::Varchar => Order::Text,
        Type::Date => Order::Date,
        Type::Time => Order::Time,
        Type::Timestamp => Order::Timestamp,
        _ => Order::Opaque,
    }
}

/// The key function through which SQL's `=` between a value of type `a` and one of type `b` is
/// read, or `None` when it is identity of the two values. It is identity only between two values of
/// one type whose `=` holds exactly when the values are the same: integers, strings (under a
/// deterministic collation, which compares bytes), booleans, dates, times and timestamps, and an
/// opaque value the frontend vouched for ([`EqType`]). It is not between two decimals (`2.0 =
/// 2.00`, yet they print, cast and divide differently), an integer and a decimal, two intervals
/// (`'1 day' = '24 hours'`), or two other values of the opaque VARBINARY, which stands for types
/// whose `=` is not identity either: `double precision` (`0 = -0`), and arrays, which compare
/// elements with the element type's `=` (`'{2.0}' = '{2.00}'`). There the two sides are compared
/// through a key, which a substitution cannot see through, so an equality never licenses putting one
/// value where the other was.
fn eq_key(a: EqType, b: EqType) -> Option<String> {
    if a.ty == b.ty && a.identity && b.identity {
        return None;
    }
    let (a, b) = (a.ty, b.ty);
    let numeric = |t: Type| matches!(t, Type::Integer | Type::Real);
    if numeric(a) && numeric(b) {
        return Some(NUMERIC_EQ_KEY.to_string());
    }
    let (x, y) = if a.name() <= b.name() { (a, b) } else { (b, a) };
    Some(if x == y { format!("eq:{}", x.name()) } else { format!("eq:{}|{}", x.name(), y.name()) })
}

/// SQL's `a = b` on two non-NULL values of the types `ta` and `tb`, as a 0/1 term: identity of the
/// values where that is what `=` means, their images under [`eq_key`]'s key otherwise. `None` for a
/// type the IR could not resolve, which is compared through a key of its own.
fn sql_eq(a: UTerm, ta: Option<EqType>, b: UTerm, tb: Option<EqType>) -> UTerm {
    sql_equality(PredKind::Eq, a, ta, b, tb)
}

/// [`sql_eq`], or with `kind` `Ne` its negation, SQL's `<>`.
fn sql_equality(kind: PredKind, a: UTerm, ta: Option<EqType>, b: UTerm, tb: Option<EqType>) -> UTerm {
    let key = match (ta, tb) {
        (Some(ta), Some(tb)) => eq_key(ta, tb),
        _ => Some("eq:unresolved".to_string()),
    };
    let args = match key {
        None => vec![a, b],
        Some(k) => vec![UTerm::Func { name: k.clone(), args: vec![a] }, UTerm::Func { name: k, args: vec![b] }],
    };
    UTerm::Pred { kind, args }
}

/// Whether SQL's `=` between two values of the type `ty` is identity of the values, the reading
/// [`eq_key`] gives it. `None`, a set-operation column whose two branches disagree on the type, is
/// not known to be.
fn eq_is_identity(ty: Option<EqType>) -> bool {
    ty.is_some_and(|t| eq_key(t, t).is_none())
}

/// Refuses a deduplication -- `DISTINCT`, a `GROUP BY` key, `UNION`, `INTERSECT`, `EXCEPT` -- over a
/// column whose `=` is not identity ([`eq_is_identity`]). Postgres keeps one row per class of
/// `=`-equal values, and this translation, which binds each output column to its source by
/// identity, keeps one per value: over `0` and `-0`, `2.0` and `2.00`, or `'1 day'` and
/// `'24 hours'` it has two rows where Postgres has one. That makes `f(DISTINCT x)` have the rows of
/// `DISTINCT f(x)` for every `f`, a cast to text or `scale()` included, which Postgres does not
/// promise. Deduplicating on [`eq_key`]'s key instead would leave the output column to be one value
/// of its class, and which one Postgres keeps depends on its plan and the input order, not on the
/// class alone: an uninterpreted representative shared by two deduplications would claim they keep
/// the same one. So the plan is refused.
fn dedup_by_identity(types: &[Option<EqType>]) -> Result<(), TranslateError> {
    match types.iter().find(|t| !eq_is_identity(**t)) {
        None => Ok(()),
        Some(t) => Err(TranslateError::DedupNotIdentity(t.map_or("unresolved", |t| t.ty.name()).to_string())),
    }
}

/// Refuses a `MAX` or `MIN` over a column whose `=` is not identity ([`eq_is_identity`]), for the
/// reason [`dedup_by_identity`] refuses a deduplication. The translation binds the extremum to an
/// input by identity: no input is beyond it, and some input is it. Where `=` is identity, one value
/// per group satisfies both. Where it is not, every input with nothing strictly beyond it does, and
/// two inputs that `=` calls equal are neither above the other: over `2.0` and `2.00`, `0` and `-0`,
/// or two `numrange[]` arrays whose bounds differ only in scale, the group has two extrema where
/// Postgres returns one of them, which one depending on the order it reads them. A cast to text
/// then tells them apart. Binding the extremum by [`eq_key`]'s key instead would leave it one value
/// of its class, chosen by that order, so its uninterpreted representative would have to be fresh
/// for each aggregate call, and no two extrema could then be shown to agree. So the plan is refused.
fn extremum_by_identity(ty: EqType) -> Result<(), TranslateError> {
    if eq_is_identity(Some(ty)) {
        Ok(())
    } else {
        Err(TranslateError::ExtremumNotIdentity(ty.ty.name().to_string()))
    }
}

/// A value that might be null. See the module doc for the invariant governing `value`.
#[derive(Debug, Clone)]
pub struct Value {
    pub is_null: UTerm,
    pub value: UTerm,
}

impl Value {
    fn not_null(value: UTerm) -> Value {
        Value { is_null: UTerm::Const(UConst::Int(0)), value }
    }

    /// A placeholder value for NULL literals. Safe only because nothing ever reads `.value` without
    /// checking `.is_null` first (see the module doc and [`value_eq`]).
    fn null() -> Value {
        Value { is_null: UTerm::Const(UConst::Int(1)), value: UTerm::Const(UConst::Int(0)) }
    }
}

/// `target == Null` when `v` is null, `target == v.value` otherwise, as one identity equality
/// `[target = v′]` with `v′` the value's NULL-sentinel form ([`sentinel_value`]). This is the *only*
/// sanctioned way to bind a `Value` to an output column -- a bare `[target = v.value]` would wrongly
/// force `target` to a real value (e.g. `0`) instead of `Null` whenever `v.is_null` might hold.
///
/// Keeping it one predicate matters: the null split lives in value position, which normalization
/// leaves alone, instead of as a two-branch sum at the multiplicity level, where a projection of
/// n such columns distributes into 2^n products.
fn value_eq(target: &UTerm, v: &Value) -> UTerm {
    UTerm::Pred { kind: PredKind::Eq, args: vec![target.clone(), sentinel_value(v)] }
}

/// The value with NULL represented by the `Null` constant: `v.value` itself when its nullness is read
/// off it (a bare column already holds `Null`) or when it is never null; otherwise a selection
/// `null·Null + ¬null·value` between exclusive guards (the CASE idiom `eval` evaluates, and Java's
/// `ComposedUTerm` flattening in value position).
fn sentinel_value(v: &Value) -> UTerm {
    match &v.is_null {
        UTerm::Const(UConst::Int(0)) => v.value.clone(),
        UTerm::Const(UConst::Int(1)) => UTerm::Const(UConst::Null),
        null if *null == is_null_of(&v.value) => v.value.clone(),
        null => mk_add([
            mk_mul([null.clone(), UTerm::Const(UConst::Null)]),
            mk_mul([mk_neg(null.clone()), v.value.clone()]),
        ]),
    }
}

/// A three-valued boolean: `t` is 1 iff TRUE, `f` is 1 iff FALSE, never both; UNKNOWN is neither.
/// Carrying FALSE rather than UNKNOWN keeps every connective sum-free inside products -- `NOT`
/// swaps the two, `AND` is `Π t` / `‖Σ f‖`, `OR` the dual -- which is what keeps sum-of-products
/// normalization from distributing a product of `(t + u)` sums into 2^n terms. See the module doc.
#[derive(Debug, Clone)]
pub struct Truth {
    pub t: UTerm,
    pub f: UTerm,
}

impl Truth {
    /// A predicate that is never UNKNOWN (`IS NULL`, `EXISTS`, `IS DISTINCT FROM`, ...).
    fn two_valued(t: UTerm) -> Truth {
        Truth { f: mk_neg(t.clone()), t }
    }

    /// A comparison-like predicate: UNKNOWN when `unknown` holds, otherwise whether `holds` (0/1).
    fn guarded(unknown: UTerm, holds: UTerm) -> Truth {
        let known = mk_neg(unknown);
        Truth { t: mk_mul([known.clone(), holds.clone()]), f: mk_mul([known, mk_neg(holds)]) }
    }

    /// UNKNOWN: neither TRUE nor FALSE.
    pub fn u(&self) -> UTerm {
        mk_mul([mk_neg(self.t.clone()), mk_neg(self.f.clone())])
    }
}

/// A value used as a boolean, as a 0/1 term. Values that are structurally 0/1 already pass through;
/// anything else (an uninterpreted function's result) is compared against 1, so a predicate can never
/// contribute a multiplicity other than 0 or 1.
fn truthy(value: UTerm) -> UTerm {
    match value {
        UTerm::Pred { .. } | UTerm::Squash(_) | UTerm::Neg(_) | UTerm::Const(UConst::Int(0 | 1)) => value,
        other => UTerm::Pred { kind: PredKind::Eq, args: vec![other, UTerm::Const(UConst::Int(1))] },
    }
}

fn is_null_of(t: &UTerm) -> UTerm {
    UTerm::Pred { kind: PredKind::Eq, args: vec![t.clone(), UTerm::Const(UConst::Null)] }
}

fn is_null_row(vars: &[UVar]) -> UTerm {
    mk_mul(vars.iter().map(|v| is_null_of(&UTerm::Var(v.clone()))))
}

/// The only place nullness is *derived* rather than tracked compositionally: a bare column is null
/// iff it equals the `Null` sentinel.
fn column_value(v: UVar) -> Value {
    let t = UTerm::Var(v);
    Value { is_null: is_null_of(&t), value: t }
}

/// Functions that are NULL exactly when some argument is: strict (NULL in, NULL out) *and* never NULL
/// on non-NULL input. Only these may derive their nullness from their arguments; everything else goes
/// through [`Translator::opaque_value`]. `QCASTk` are the frontend's uninterpreted casts
/// (`src/casts.rs`), and a cast of a non-NULL value is never NULL.
///
/// A name is such a function only over the operand types it is one for, so `operand` decides
/// where Postgres has the name for others (#321):
///
/// * `upper` and `lower` of a string. Of a range they are its bounds, NULL where the range has
///   none or is empty, and a range is a `VARBINARY` like every other opaque value.
/// * `to_char` of a number. Of a timestamp or a date it is NULL for an infinite one, and for an
///   empty format.
/// * `substring` with integer positions, the form the frontend lowers under this name. With a
///   pattern it is NULL where nothing matches.
fn is_null_exactly_on_null_input(op: &str, operand: &[Type]) -> bool {
    match op {
        "UPPER" | "LOWER" => return operand.iter().all(|t| *t == Type::Varchar),
        "TO_CHAR" => return matches!(operand.first(), Some(Type::Integer | Type::Real)),
        "SUBSTRING" => return operand.iter().skip(1).all(|t| *t == Type::Integer),
        _ => {}
    }
    matches!(op, "ABS" | "DATE" | "DATE_TRUNC" | "TO_TIMESTAMP" | "CARDINALITY" | "NLEVEL")
        || op.strip_prefix("QCAST").is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()))
        // The frontend's temporal conversions and temporal operators: Postgres casts and the
        // date/time operators are all strict.
        || op.starts_with("q_conv_")
        || op.starts_with("q_arith_")
        // The frontend's named casts: a cast to a qualified or opaque target (`q_cast_float8`), and
        // a value coerced into an opaque type, named after the type it is read at. A cast of a
        // non-NULL value is never NULL, as for `CAST` itself.
        || op.starts_with("q_cast_")
        || is_sqlite_string_function(op)
}

/// SQLite's functions of strings, and its casts of a string to a number, as the frontend names
/// them in a pair written in SQLite (`src/sqlite.rs`), but `q_lite_replace`, which returns its first argument where the second is
/// the empty string, whatever the third is: each is NULL where an argument is and of no other arguments, as
/// `tests/fuzz/sqlite_engine.rs` asks SQLite. `sqleq-cvc5` holds the same list
/// (`strict_function`).
fn is_sqlite_string_function(op: &str) -> bool {
    matches!(
        op,
        "q_lite_lower"
            | "q_lite_upper"
            | "q_lite_length"
            | "q_lite_instr"
            | "q_lite_substr"
            | "q_lite_trim"
            | "q_lite_ltrim"
            | "q_lite_rtrim"
            | "q_lite_text_int"
            | "q_lite_text_real"
    )
}

/// The operators with a three-valued meaning of their own (see [`Translator::truth_call`]), at the
/// arities that meaning is defined for.
fn is_boolean_operator(op: &str, arity: usize) -> bool {
    match op {
        "AND" | "OR" => true,
        "NOT" | "IS NULL" | "IS NOT NULL" | "IS TRUE" | "IS NOT TRUE" => arity == 1,
        "=" | "<>" | "<" | "<=" | ">" | ">=" | "IS DISTINCT FROM" | "IS NOT DISTINCT FROM" | "LIKE" | "= ANY" => arity == 2,
        _ => false,
    }
}

fn pred_kind(op: &str, order: Order) -> PredKind {
    match op {
        "=" => PredKind::Eq,
        "<>" => PredKind::Ne,
        "<" => PredKind::Lt(order),
        "<=" => PredKind::Le(order),
        ">" => PredKind::Gt(order),
        ">=" => PredKind::Ge(order),
        // Every call site matches one of these six strings in its own guard before calling this;
        // reaching here would be this module's own bug, not a possible shape of real input.
        other => unreachable!("pred_kind called with non-comparison operator {other:?}"),
    }
}

/// The row of a query a subquery sits in, as the subquery sees it: the vars standing for logical
/// columns `base..base + local.len()`, and their [`EqType`]s.
#[derive(Debug)]
struct Frame {
    base: usize,
    local: Vec<UVar>,
    types: Vec<Option<EqType>>,
}

/// Column-resolution scope: `local[i]` is the `UVar` standing for logical column `base + i`, and
/// `types[i]` its [`EqType`]. `base` is constant across a non-subquery-crossing relation subtree and
/// only advances when translation descends into a nested subquery.
///
/// `outer` holds the rows of the queries a subquery sits in, innermost last. A column below `base`
/// is one of theirs -- a correlated reference -- and resolves to the var their translation bound it
/// to, with its [`EqType`]. That var is bound by a sum enclosing every place the subquery's term
/// lands: a filter's condition, a projection's values, a join's `ON` (both of an outer join's
/// branches) and a group all sit inside the sum over their source's vars, so a correlated term is
/// an ordinary term with a free var its context binds, which every later stage already handles (an
/// uncorrelated `IN` puts the outer operand inside the inner sum in just this way).
struct Scope {
    base: usize,
    local: Vec<UVar>,
    types: Vec<Option<EqType>>,
    outer: Vec<Rc<Frame>>,
    /// The parameter carriers whose `=` is identity ([`crate::solver::ir::Input::identity_params`]).
    params: Rc<BTreeSet<String>>,
}

impl Scope {
    /// The scope a relation's output makes for the expressions over it, inside the enclosing rows
    /// `outer` (the translator's frames, empty outside any subquery).
    fn over(src: &Translated, base: usize, outer: &[Rc<Frame>]) -> Scope {
        Scope { base, local: src.local.clone(), types: src.types.clone(), outer: outer.to_vec(), params: Rc::default() }
    }

    /// This scope's row, as a subquery inside it sees it.
    fn frame(&self) -> Rc<Frame> {
        Rc::new(Frame { base: self.base, local: self.local.clone(), types: self.types.clone() })
    }

    /// The enclosing frame holding column `index` (below `base`), and its position there.
    fn outer_column(&self, index: usize) -> Option<(&Frame, usize)> {
        self.outer.iter().rev().find_map(|f| (f.base <= index && index < f.base + f.local.len()).then(|| (&**f, index - f.base)))
    }

    /// A column no frame holds is still refused as `correlated`.
    fn resolve(&self, index: u32) -> Result<UVar, TranslateError> {
        let index = index as usize;
        if index < self.base {
            return self.outer_column(index).map(|(f, i)| f.local[i].clone()).ok_or(TranslateError::Correlated);
        }
        self.local.get(index - self.base).cloned().ok_or(TranslateError::ColumnOutOfRange)
    }

    /// The [`EqType`] of `e` here: a bare column reference has its column's -- an enclosing
    /// query's, for a correlated one -- when the two agree on the IR type; anything else has what
    /// its IR type says.
    fn eq_type(&self, e: &Expr) -> EqType {
        let own = EqType::of(e.ty());
        match e {
            Expr::Column { index, ty } => {
                let i = *index as usize;
                let declared = match i.checked_sub(self.base) {
                    Some(j) => self.types.get(j).copied().flatten(),
                    None => self.outer_column(i).and_then(|(f, j)| f.types.get(j).copied().flatten()),
                };
                declared.filter(|t| t.ty == *ty).unwrap_or(own)
            }
            // A parameter the frontend lists holds a value of an opaque type whose `=` is identity.
            Expr::Call { operator, ty: Type::Varbinary, .. } if self.params.contains(operator) => EqType { ty: Type::Varbinary, identity: true },
            _ => own,
        }
    }
}

/// The result of translating one `Relation`: its indicator term, the vars its output columns are
/// bound to (`local`) and their [`EqType`]s (`types`), and the existential vars a parent must sum
/// over to consume it (`exposed`).
#[derive(Debug)]
struct Translated {
    term: UTerm,
    local: Vec<UVar>,
    types: Vec<Option<EqType>>,
    exposed: Vec<UVar>,
}

pub struct Translator<'s> {
    schemas: &'s [Schema],
    /// `widths[i]` is the column count of `Base(i)`; its length is the next fresh id.
    widths: Vec<usize>,
    /// The rows of the queries the subquery being translated sits in, innermost last (see
    /// [`Scope`]); empty outside any subquery.
    frames: Vec<Rc<Frame>>,
    /// The parameter carriers whose `=` is identity, which every scope this builds is given.
    params: Rc<BTreeSet<String>>,
}

impl<'s> Translator<'s> {
    pub fn new(schemas: &'s [Schema]) -> Self {
        Translator { schemas, widths: Vec::new(), frames: Vec::new(), params: Rc::default() }
    }

    /// Reads `=` on the parameter carriers `params` names as identity.
    pub fn with_identity_params(mut self, params: &BTreeSet<String>) -> Self {
        self.params = Rc::new(params.clone());
        self
    }

    /// The scope `src`'s output makes at `base`, inside this translator's frames.
    fn scope_over(&self, src: &Translated, base: usize) -> Scope {
        Scope { params: self.params.clone(), ..Scope::over(src, base, &self.frames) }
    }

    /// Translates a subquery's relation inside `scope`: its own scopes see `scope`'s row, and the
    /// rows of the queries around it, as enclosing frames.
    fn subquery(&mut self, query: &Relation, scope: &Scope) -> Result<Translated, TranslateError> {
        let mut frames = scope.outer.clone();
        frames.push(scope.frame());
        let saved = std::mem::replace(&mut self.frames, frames);
        let inner = self.rel(query, scope.base + scope.local.len());
        self.frames = saved;
        inner
    }

    fn fresh_var(&mut self, width: usize) -> UVar {
        let v = UVar::Base(self.widths.len() as u32);
        self.widths.push(width);
        v
    }

    fn rel(&mut self, r: &Relation, base: usize) -> Result<Translated, TranslateError> {
        match r {
            Relation::Scan(i) => self.scan(*i),
            Relation::Values { schema, content } => self.values(schema, content, base),
            Relation::Filter { source, condition } => self.filter(source, condition, base),
            Relation::Project { source, target } => self.project(source, target, base),
            Relation::Distinct(source) => self.distinct(source, base),
            Relation::Join { left, right, kind, condition } => self.join(left, right, *kind, condition, base),
            Relation::Group { source, keys, function } => self.group(source, keys, function, base),
            // The order is erased (bag semantics). A slice is read only where it keeps every row or
            // none (`card::slice`); any other is refused here, and translated only as the same slice
            // of an equal source on both sides (`opaque`).
            Relation::Sort { source, offset, limit, .. } => {
                match card::slice(source, offset.as_ref(), limit.as_ref(), base, self.schemas) {
                    Slice::Identity => self.rel(source, base),
                    Slice::Empty => Ok(Translated { term: UTerm::Const(UConst::Int(0)), ..self.rel(source, base)? }),
                    Slice::Opaque => Err(TranslateError::UnsupportedSort),
                }
            }
            Relation::Union(sides) => self.set_op(SetOpKind::Union, sides, base),
            Relation::Except(sides) => self.set_op(SetOpKind::Except, sides, base),
            Relation::Intersect(sides) => self.set_op(SetOpKind::Intersect, sides, base),
            Relation::IntersectAll(_) | Relation::ExceptAll(_) => Err(TranslateError::UnsupportedBagSetOp),
        }
    }

    fn scan(&mut self, i: usize) -> Result<Translated, TranslateError> {
        let schema = self.schemas.get(i).ok_or(TranslateError::ScanOutOfRange)?;
        let var = self.fresh_var(schema.types.len());
        let local: Vec<UVar> = (0..schema.types.len() as u32).map(|idx| UVar::proj(idx, var.clone())).collect();
        let vouched = |idx: usize| schema.opaque_identity.get(idx).copied().unwrap_or(false);
        let types = schema
            .types
            .iter()
            .enumerate()
            .map(|(idx, &ty)| match ty {
                Type::Varbinary if vouched(idx) => Some(EqType { ty, identity: true }),
                _ => Some(EqType::of(ty)),
            })
            .collect();
        let term = UTerm::Table { name: schema.name.clone(), var: var.clone() };
        Ok(Translated { term, local, types, exposed: vec![var] })
    }

    /// A computed cell is the value it computes over no columns of its own: a parameter or a cast
    /// is read as anywhere else, and a column reference can only reach an enclosing query, which is
    /// refused (`correlated`). Its IR type must be its column's, since the cell's value is bound to
    /// the column as is. With no columns at all (the `"singleton"` a `FROM`-less query is lowered
    /// over) the rows are copies of the empty tuple, a multiplicity with no var to sum over.
    fn values(&mut self, schema: &[Type], content: &[Vec<Expr>], base: usize) -> Result<Translated, TranslateError> {
        if schema.is_empty() {
            if content.iter().any(|row| !row.is_empty()) {
                return Err(TranslateError::MalformedShape("values row width does not match schema".into()));
            }
            let term = UTerm::Const(UConst::Int(content.len() as i64));
            return Ok(Translated { term, local: Vec::new(), types: Vec::new(), exposed: Vec::new() });
        }
        let var = self.fresh_var(schema.len());
        let local: Vec<UVar> = (0..schema.len() as u32).map(|idx| UVar::proj(idx, var.clone())).collect();
        let no_columns = Scope { base, local: Vec::new(), types: Vec::new(), outer: self.frames.clone(), params: self.params.clone() };
        let mut rows = Vec::with_capacity(content.len());
        for row in content {
            if row.len() != local.len() {
                return Err(TranslateError::MalformedShape("values row width does not match schema".into()));
            }
            let mut factors = Vec::with_capacity(row.len());
            for ((col, cell), ty) in local.iter().zip(row.iter()).zip(schema) {
                let v = match cell {
                    Expr::Literal { value, ty } => self.literal_value(value, *ty)?,
                    // `ir::Relation::parse` refuses a subquery cell before this stage runs.
                    Expr::Subquery { .. } => return Err(TranslateError::ValuesNonLiteral),
                    computed if computed.ty() == *ty => self.translate_value(computed, &no_columns)?,
                    _ => return Err(TranslateError::ValuesNonLiteral),
                };
                factors.push(value_eq(&UTerm::Var(col.clone()), &v));
            }
            rows.push(mk_mul(factors));
        }
        let types = schema.iter().map(|&t| Some(EqType::of(t))).collect();
        Ok(Translated { term: mk_add(rows), local, types, exposed: vec![var] })
    }

    fn filter(&mut self, source: &Relation, condition: &Expr, base: usize) -> Result<Translated, TranslateError> {
        let src = self.rel(source, base)?;
        let scope = self.scope_over(&src, base);
        let cond = self.translate_predicate(condition, &scope)?;
        Ok(Translated { term: mk_mul([src.term, cond]), local: src.local, types: src.types, exposed: src.exposed })
    }

    /// Shared tail for `Project` and `Distinct`: mint a fresh output var, existentially close over
    /// the source's exposed vars, bind each output column via [`value_eq`]. `types` are the output
    /// columns' [`EqType`]s.
    fn project_values(&mut self, src: Translated, values: Vec<Value>, types: Vec<Option<EqType>>) -> Translated {
        let out = self.fresh_var(values.len());
        let local: Vec<UVar> = (0..values.len() as u32).map(|i| UVar::proj(i, out.clone())).collect();
        let mut factors = vec![src.term];
        for (col, v) in local.iter().zip(values.iter()) {
            factors.push(value_eq(&UTerm::Var(col.clone()), v));
        }
        let term = mk_sum(src.exposed, mk_mul(factors));
        Translated { term, local, types, exposed: vec![out] }
    }

    fn project(&mut self, source: &Relation, target: &[Expr], base: usize) -> Result<Translated, TranslateError> {
        let src = self.rel(source, base)?;
        let scope = self.scope_over(&src, base);
        let values: Vec<Value> = target.iter().map(|e| self.translate_value(e, &scope)).collect::<Result<_, _>>()?;
        let types = target.iter().map(|e| Some(scope.eq_type(e))).collect();
        Ok(self.project_values(src, values, types))
    }

    /// `Distinct` = `Squash` of an identity projection: reuses `project_values`'s shape with each
    /// source column passed through unchanged, then clamps the result to 0/1. Refused over a column
    /// whose `=` is not identity ([`dedup_by_identity`]).
    fn distinct(&mut self, source: &Relation, base: usize) -> Result<Translated, TranslateError> {
        let src = self.rel(source, base)?;
        dedup_by_identity(&src.types)?;
        let values: Vec<Value> = src.local.iter().cloned().map(column_value).collect();
        let types = src.types.clone();
        let projected = self.project_values(src, values, types);
        Ok(Translated { term: mk_squash(projected.term), ..projected })
    }

    fn join(
        &mut self,
        left: &Relation,
        right: &Relation,
        kind: JoinKind,
        condition: &Expr,
        base: usize,
    ) -> Result<Translated, TranslateError> {
        let l = self.rel(left, base)?;
        let r = self.rel(right, base)?;
        let local: Vec<UVar> = l.local.iter().chain(r.local.iter()).cloned().collect();
        let types: Vec<Option<EqType>> = l.types.iter().chain(r.types.iter()).copied().collect();
        let scope = Scope { base, local: local.clone(), types: types.clone(), outer: self.frames.clone(), params: self.params.clone() };
        let cond = self.translate_predicate(condition, &scope)?;

        let matched = mk_mul([l.term.clone(), r.term.clone(), cond.clone()]);
        let mut branches = vec![matched];

        // LEFT/FULL: rows of `l` with no matching `r` row, padded with an all-null `r` side.
        if matches!(kind, JoinKind::Left | JoinKind::Full) {
            let exists_match = mk_squash(mk_sum(r.exposed.clone(), mk_mul([r.term.clone(), cond.clone()])));
            branches.push(mk_mul([l.term.clone(), mk_neg(exists_match), is_null_row(&r.local)]));
        }
        // RIGHT/FULL: the symmetric case, rows of `r` with no matching `l` row.
        if matches!(kind, JoinKind::Right | JoinKind::Full) {
            let exists_match = mk_squash(mk_sum(l.exposed.clone(), mk_mul([l.term.clone(), cond.clone()])));
            branches.push(mk_mul([r.term.clone(), mk_neg(exists_match), is_null_row(&l.local)]));
        }

        let term = mk_add(branches);
        let exposed: Vec<UVar> = l.exposed.into_iter().chain(r.exposed).collect();
        Ok(Translated { term, local, types, exposed })
    }

    fn group(
        &mut self,
        source: &Relation,
        keys: &[Expr],
        function: &[AggCall],
        base: usize,
    ) -> Result<Translated, TranslateError> {
        let src = self.rel(source, base)?;
        let scope = self.scope_over(&src, base);

        let mut key_vars = Vec::with_capacity(keys.len());
        for k in keys {
            match k {
                Expr::Column { index, .. } => key_vars.push(scope.resolve(*index)?),
                _ => return Err(TranslateError::GroupKeyNonRef),
            }
        }
        // A group is one class of `=`-equal keys, and `SELECT DISTINCT` arrives as a keys-only group.
        let mut types: Vec<Option<EqType>> = keys.iter().map(|k| Some(scope.eq_type(k))).collect();
        dedup_by_identity(&types)?;

        let out = self.fresh_var(key_vars.len() + function.len());
        let key_out: Vec<UVar> = (0..key_vars.len() as u32).map(|i| UVar::proj(i, out.clone())).collect();

        let key_eq = mk_mul(key_vars.iter().zip(key_out.iter()).map(|(kv, ov)| UTerm::Pred {
            kind: PredKind::Eq,
            args: vec![UTerm::Var(kv.clone()), UTerm::Var(ov.clone())],
        }));
        let group_by_term = mk_mul([src.term.clone(), key_eq]);

        // Scalar aggregation (no GROUP BY keys) must produce exactly one group even over an empty
        // input -- forcing presence unconditionally true is what makes that hold, rather than the
        // group vanishing the way a non-empty-keys existential check would (the historical bug class
        // `qed-scalar-agg-bug-fix` fixed on the Rust QED prover's own Group handling).
        let key_presence = if keys.is_empty() { UTerm::Const(UConst::Int(1)) } else { mk_squash(mk_sum(src.exposed.clone(), group_by_term.clone())) };

        let mut conjuncts = vec![key_presence];
        let mut local = key_out;
        for call in function {
            let col = UVar::proj(local.len() as u32, out.clone());
            conjuncts.push(self.agg_eq(call, &group_by_term, &src.exposed, &scope, &col)?);
            local.push(col);
            types.push(Some(EqType::of(call.ty)));
        }

        Ok(Translated { term: mk_mul(conjuncts), local, types, exposed: vec![out] })
    }

    /// An aggregate's lone operand, required to be a bare column reference (matching the Java
    /// translator, which only ever indexes a `RexInputRef` here -- `SUM(a+b)` etc. is out of scope).
    fn agg_arg(operand: &[Expr], scope: &Scope) -> Result<Value, TranslateError> {
        match operand.first() {
            Some(Expr::Column { index, .. }) => Ok(column_value(scope.resolve(*index)?)),
            _ => Err(TranslateError::AggArgNonRef),
        }
    }

    fn agg_eq(
        &mut self,
        call: &AggCall,
        group_by_term: &UTerm,
        source_exposed: &[UVar],
        scope: &Scope,
        col: &UVar,
    ) -> Result<UTerm, TranslateError> {
        // `MAX`/`MIN` of the distinct values is `MAX`/`MIN` of the values.
        if call.distinct && !matches!(call.operator.as_str(), "COUNT" | "MAX" | "MIN") {
            return Err(TranslateError::DistinctAggregateUnsupported);
        }
        let outcol = UTerm::Var(col.clone());
        match call.operator.as_str() {
            // `COUNT(DISTINCT x)`: one per value some non-NULL `x` of the group is, SQLSolver's
            // nested existential sum. Telling values apart by identity is deduplication, faithful
            // only where `=` is identity ([`dedup_by_identity`]).
            "COUNT" if call.distinct => {
                let [Expr::Column { .. }] = call.operand.as_slice() else { return Err(TranslateError::AggArgNonRef) };
                let x = Self::agg_arg(&call.operand, scope)?;
                dedup_by_identity(&[Some(scope.eq_type(&call.operand[0]))])?;
                let v = self.fresh_var(1);
                let is_v = UTerm::Pred { kind: PredKind::Eq, args: vec![UTerm::Var(UVar::proj(0, v.clone())), x.value] };
                let some_row = mk_squash(mk_sum(source_exposed.to_vec(), mk_mul([group_by_term.clone(), mk_neg(x.is_null), is_v])));
                Ok(value_eq(&outcol, &Value::not_null(mk_sum(vec![v], some_row))))
            }
            "COUNT" => {
                let count = if call.operand.is_empty() {
                    mk_sum(source_exposed.to_vec(), group_by_term.clone())
                } else {
                    let x = Self::agg_arg(&call.operand, scope)?;
                    mk_sum(source_exposed.to_vec(), mk_mul([group_by_term.clone(), mk_neg(x.is_null)]))
                };
                Ok(value_eq(&outcol, &Value::not_null(count)))
            }
            "SUM" | "AVG" => {
                let x = Self::agg_arg(&call.operand, scope)?;
                let arg_ty: Vec<Type> = types_of(&call.operand);
                let notnull_x = mk_neg(x.is_null.clone());
                let nx = mk_sum(source_exposed.to_vec(), mk_mul([group_by_term.clone(), notnull_x.clone()]));
                let sum_x = mk_sum(source_exposed.to_vec(), mk_mul([group_by_term.clone(), notnull_x, x.value]));
                let is_null = UTerm::Pred { kind: PredKind::Eq, args: vec![nx.clone(), UTerm::Const(UConst::Int(0))] };
                let value = if call.operator == "SUM" {
                    sum_x
                } else {
                    // Not `/` of the two: `avg` of integers is a decimal, while `/` of the
                    // integer sum by the count truncates. Its own symbol, typed like any other.
                    UTerm::Func { name: typed_symbol("avg", &arg_ty, call.ty), args: vec![sum_x, nx] }
                };
                Ok(value_eq(&outcol, &Value { is_null, value }))
            }
            // `some_equal` binds the extremum to an input by identity, faithful only where `=` is
            // identity ([`extremum_by_identity`]).
            "MAX" | "MIN" => {
                let x = Self::agg_arg(&call.operand, scope)?;
                let ex = scope.eq_type(&call.operand[0]);
                extremum_by_identity(ex)?;
                let notnull_x = mk_neg(x.is_null.clone());
                let some_nonnull =
                    mk_squash(mk_sum(source_exposed.to_vec(), mk_mul([group_by_term.clone(), notnull_x.clone()])));
                // In the column's own order, so that it is the predicate a written `u.x > t.x` is:
                // an extremum and the anti-join that spells it out then match. Not over strings:
                // `MIN` and `MAX` order them by the database's default collation, while a VARCHAR
                // `<` reaches the IR only under `C` or `POSIX` (the frontend writes one under any
                // other collation as an uninterpreted `q_str_lt` call), and the two orders differ:
                // under `en_US.utf8` `MAX` of `'a'` and `'B'` is `'B'`, under `C` it is `'a'`.
                let order = if ex.ty == Type::Varchar { Order::Opaque } else { order_of(ex, ex) };
                let beyond = if call.operator == "MAX" { PredKind::Gt(order) } else { PredKind::Lt(order) };
                let some_beyond = mk_squash(mk_sum(
                    source_exposed.to_vec(),
                    mk_mul([group_by_term.clone(), notnull_x.clone(), UTerm::Pred { kind: beyond, args: vec![x.value.clone(), outcol.clone()] }]),
                ));
                let some_equal = mk_squash(mk_sum(
                    source_exposed.to_vec(),
                    mk_mul([group_by_term.clone(), notnull_x, UTerm::Pred { kind: PredKind::Eq, args: vec![x.value, outcol.clone()] }]),
                ));
                let extremum_holds = mk_mul([mk_neg(some_beyond), some_equal]);
                Ok(mk_add([
                    mk_mul([some_nonnull.clone(), extremum_holds]),
                    mk_mul([mk_neg(some_nonnull), is_null_of(&outcol)]),
                ]))
            }
            other => Err(TranslateError::Aggregate(other.to_string())),
        }
    }

    /// `UNION ALL` adds the two sides; `INTERSECT` and `EXCEPT` deduplicate, and are refused over a
    /// column whose `=` is not identity ([`dedup_by_identity`]). `UNION` arrives as a `Distinct` over
    /// a `UNION ALL`.
    fn set_op(&mut self, kind: SetOpKind, sides: &[Box<Relation>; 2], base: usize) -> Result<Translated, TranslateError> {
        let l = self.rel(&sides[0], base)?;
        let r = self.rel(&sides[1], base)?;
        if l.local.len() != r.local.len() {
            return Err(TranslateError::MalformedShape("set-op branches have different column counts".into()));
        }
        let types: Vec<Option<EqType>> = l.types.iter().zip(&r.types).map(|(a, b)| EqType::meet(*a, *b)).collect();
        if !matches!(kind, SetOpKind::Union) {
            dedup_by_identity(&types)?;
        }
        let out = self.fresh_var(l.local.len());
        let out_local: Vec<UVar> = (0..l.local.len() as u32).map(|i| UVar::proj(i, out.clone())).collect();
        let l_term = set_side_term(l.term, l.exposed, &l.local, &out_local);
        let r_term = set_side_term(r.term, r.exposed, &r.local, &out_local);
        let term = match kind {
            SetOpKind::Union => mk_add([l_term, r_term]),
            SetOpKind::Except => mk_squash(mk_mul([l_term, mk_neg(r_term)])),
            SetOpKind::Intersect => mk_squash(mk_mul([l_term, r_term])),
        };
        Ok(Translated { term, local: out_local, types, exposed: vec![out] })
    }

    // -- predicate/value context dispatch --------------------------------------------------------

    /// A boolean expression in a filtering position (`WHERE`, `ON`, `CASE WHEN`): only TRUE passes.
    fn translate_predicate(&mut self, e: &Expr, scope: &Scope) -> Result<UTerm, TranslateError> {
        Ok(self.translate_truth(e, scope)?.t)
    }

    fn translate_truth(&mut self, e: &Expr, scope: &Scope) -> Result<Truth, TranslateError> {
        match e {
            Expr::Call { operator, operand, .. } if is_boolean_operator(operator, operand.len()) => {
                self.truth_call(operator, operand, scope)
            }
            Expr::Subquery { operator, query, .. } if operator == "EXISTS" => {
                Ok(Truth::two_valued(self.exists_predicate(query, scope)?))
            }
            Expr::Subquery { operator, operand, query, .. } if operator == "IN" => self.in_truth(operand, query, scope),
            _ => {
                let v = self.translate_value(e, scope)?;
                Ok(Truth::guarded(v.is_null, truthy(v.value)))
            }
        }
    }

    /// The operators [`Self::truth_call`] gives a three-valued meaning of their own; every other call is a
    /// value first and read as a boolean afterwards.
    fn truth_call(&mut self, operator: &str, operand: &[Expr], scope: &Scope) -> Result<Truth, TranslateError> {
        match operator {
            // TRUE iff all are TRUE; FALSE iff any is FALSE.
            "AND" => {
                let parts: Vec<Truth> = operand.iter().map(|o| self.translate_truth(o, scope)).collect::<Result<_, _>>()?;
                let t = mk_mul(parts.iter().map(|p| p.t.clone()));
                let f = mk_squash(mk_add(parts.iter().map(|p| p.f.clone())));
                Ok(Truth { t, f })
            }
            // TRUE iff any is TRUE; FALSE iff all are FALSE.
            "OR" => {
                let parts: Vec<Truth> = operand.iter().map(|o| self.translate_truth(o, scope)).collect::<Result<_, _>>()?;
                let t = mk_squash(mk_add(parts.iter().map(|p| p.t.clone())));
                let f = mk_mul(parts.iter().map(|p| p.f.clone()));
                Ok(Truth { t, f })
            }
            // TRUE and FALSE swap; UNKNOWN stays UNKNOWN.
            "NOT" => {
                let p = self.translate_truth(&operand[0], scope)?;
                Ok(Truth { t: p.f, f: p.t })
            }
            "=" | "<>" | "<" | "<=" | ">" | ">=" => {
                let a = self.translate_value(&operand[0], scope)?;
                let b = self.translate_value(&operand[1], scope)?;
                let (ea, eb) = (scope.eq_type(&operand[0]), scope.eq_type(&operand[1]));
                let (ta, tb) = (Some(ea), Some(eb));
                let holds = match pred_kind(operator, order_of(ea, eb)) {
                    kind @ (PredKind::Eq | PredKind::Ne) => sql_equality(kind, a.value, ta, b.value, tb),
                    // An order comparison is never read as identity, so it needs no key: values
                    // equal under `=` are simply neither less than the other. Its domain says
                    // what the encoding may assume about the order ([`order_of`]).
                    kind => UTerm::Pred { kind, args: vec![a.value, b.value] },
                };
                Ok(Truth::guarded(mk_or(a.is_null, b.is_null), holds))
            }
            "IS NULL" => Ok(Truth::two_valued(self.translate_value(&operand[0], scope)?.is_null)),
            "IS NOT NULL" => Ok(Truth::two_valued(mk_neg(self.translate_value(&operand[0], scope)?.is_null))),
            "IS DISTINCT FROM" => Ok(Truth::two_valued(mk_neg(self.not_distinct(operand, scope)?))),
            "IS NOT DISTINCT FROM" => Ok(Truth::two_valued(self.not_distinct(operand, scope)?)),
            "IS TRUE" => Ok(Truth::two_valued(self.translate_truth(&operand[0], scope)?.t)),
            "IS NOT TRUE" => Ok(Truth::two_valued(mk_neg(self.translate_truth(&operand[0], scope)?.t))),
            "LIKE" => {
                let a = self.translate_value(&operand[0], scope)?;
                let b = self.translate_value(&operand[1], scope)?;
                let name = typed_symbol("like", &types_of(operand), Type::Boolean);
                let holds = truthy(UTerm::Func { name, args: vec![a.value, b.value] });
                Ok(Truth::guarded(mk_or(a.is_null, b.is_null), holds))
            }
            // `x = ANY(arr)` is TRUE only with both operands non-NULL (`NULL = ANY(..)` and
            // `x = ANY(NULL)` are never TRUE), so TRUE carries that guard. Whether a non-TRUE
            // outcome is UNKNOWN or FALSE (an empty array, a NULL element) is left to an
            // uninterpreted symbol over the operands' (null flag, value) pairs: the real split is one
            // of its interpretations.
            "= ANY" => {
                let a = self.translate_value(&operand[0], scope)?;
                let b = self.translate_value(&operand[1], scope)?;
                let args = vec![a.is_null.clone(), a.value, b.is_null.clone(), b.value];
                let name = typed_symbol("= ANY", &types_of(operand), Type::Boolean);
                let holds = truthy(UTerm::Func { name: name.clone(), args: args.clone() });
                let t = mk_mul([mk_neg(a.is_null), mk_neg(b.is_null), holds]);
                let unknown = truthy(UTerm::Func { name: format!("unknown:{name}"), args });
                Ok(Truth { f: mk_mul([mk_neg(t.clone()), mk_neg(unknown)]), t })
            }
            other => unreachable!("truth_call reached with non-boolean operator {other:?}"),
        }
    }

    /// `a IS NOT DISTINCT FROM b`, two-valued: both NULL, or neither and SQL's `=` holds.
    ///
    /// One 0/1 term, the squash of the two cases. They exclude each other, so their sum is already
    /// 0 or 1 and the squash changes no value; what it changes is the shape. A bare sum in a join's
    /// product distributes, and the row's term becomes two summands, `X·[c = NULL] + X·¬[c = NULL]`,
    /// that nothing merges back into `X` once a key has made the two rows one. Under the squash the
    /// two cases stay one factor, as an `OR` of them is.
    fn not_distinct(&mut self, operand: &[Expr], scope: &Scope) -> Result<UTerm, TranslateError> {
        let a = self.translate_value(&operand[0], scope)?;
        let b = self.translate_value(&operand[1], scope)?;
        let both_null = mk_mul([a.is_null.clone(), b.is_null.clone()]);
        let both_nonnull = mk_mul([mk_neg(a.is_null), mk_neg(b.is_null)]);
        let eq = sql_eq(a.value, Some(scope.eq_type(&operand[0])), b.value, Some(scope.eq_type(&operand[1])));
        Ok(mk_squash(mk_add([both_null, mk_mul([both_nonnull, eq])])))
    }

    /// Whether `query` returns a row, which a `LIMIT` of one or more does not change
    /// ([`card::strip_nonempty_slices`]).
    fn exists_predicate(&mut self, query: &Relation, scope: &Scope) -> Result<UTerm, TranslateError> {
        let stripped = card::strip_nonempty_slices(query);
        let inner = self.subquery(stripped.as_ref().unwrap_or(query), scope)?;
        Ok(mk_squash(mk_sum(inner.exposed, inner.term)))
    }

    /// `(l1, ..) IN (subquery)`. TRUE iff some row equals the operand column-by-column. UNKNOWN iff
    /// no row does but some row *might*: every column either equal or with a NULL on one side, and at
    /// least one NULL. This is the case that makes `x NOT IN (..)` reject every row once the subquery
    /// yields a NULL, and why `NOT IN` is not `NOT EXISTS`.
    fn in_truth(&mut self, operand: &[Expr], query: &Relation, scope: &Scope) -> Result<Truth, TranslateError> {
        let lhs: Vec<Value> = operand.iter().map(|e| self.translate_value(e, scope)).collect::<Result<_, _>>()?;
        let inner = self.subquery(query, scope)?;
        if inner.local.len() != lhs.len() {
            return Err(TranslateError::MalformedShape("IN operand arity does not match subquery width".into()));
        }
        let mut eqs = Vec::with_capacity(lhs.len());
        let mut nulls = Vec::with_capacity(lhs.len());
        for (i, (l, col)) in lhs.iter().zip(inner.local.iter()).enumerate() {
            let rhs = column_value(col.clone());
            let null = mk_or(l.is_null.clone(), rhs.is_null);
            let eq = sql_eq(l.value.clone(), Some(scope.eq_type(&operand[i])), rhs.value, inner.types.get(i).copied().flatten());
            eqs.push(mk_mul([mk_neg(null.clone()), eq]));
            nulls.push(null);
        }
        let matches = mk_mul(eqs.iter().cloned());
        let t = mk_squash(mk_sum(inner.exposed.clone(), mk_mul([inner.term.clone(), matches])));
        let might_match = mk_mul(eqs.into_iter().zip(nulls.iter()).map(|(eq, null)| mk_add([eq, null.clone()])));
        let some_null = mk_squash(mk_add(nulls));
        let possible = mk_squash(mk_sum(inner.exposed, mk_mul([inner.term, might_match, some_null])));
        // FALSE iff no row matches and none might.
        Ok(Truth { f: mk_mul([mk_neg(t.clone()), mk_neg(possible)]), t })
    }

    /// Only numerically correct when at most one row of the inner query satisfies its own term (SQL
    /// raises an error otherwise). Java asserts that precondition globally, through a `ScalarTerm`
    /// constraint; this port does not model it yet.
    ///
    /// The value is NULL when no row satisfies the term *or* the one that does holds NULL in its
    /// column: under that precondition, exactly when no row holds a non-NULL value. Reading it as
    /// NULL only when there is no row would make `(SELECT y …) IS NULL` say `NOT EXISTS (…)`, never
    /// let a scalar aggregate (which always has its one row) be NULL, and turn `x = (SELECT …)`
    /// over a NULL value into FALSE where SQL says UNKNOWN -- which a `NOT` then makes TRUE.
    fn scalar_subquery_value(&mut self, query: &Relation, scope: &Scope) -> Result<Value, TranslateError> {
        let inner = self.subquery(query, scope)?;
        if inner.local.len() != 1 {
            return Err(TranslateError::ScalarSubqueryArity);
        }
        let col = UTerm::Var(inner.local[0].clone());
        let non_null_row = mk_squash(mk_sum(inner.exposed.clone(), mk_mul([inner.term.clone(), mk_neg(is_null_of(&col))])));
        let value = mk_sum(inner.exposed, mk_mul([inner.term, col]));
        Ok(Value { is_null: mk_neg(non_null_row), value })
    }

    fn translate_value(&mut self, e: &Expr, scope: &Scope) -> Result<Value, TranslateError> {
        match e {
            Expr::Column { index, .. } => Ok(column_value(scope.resolve(*index)?)),
            Expr::Literal { value, ty } => self.literal_value(value, *ty),
            Expr::Cast { ty, operand } => self.cast_value(*ty, operand, scope),
            Expr::Call { operator, operand, ty } => self.translate_call_value(operator, operand, *ty, scope),
            Expr::Subquery { operator, operand, query, .. } => match operator.as_str() {
                "EXISTS" => Ok(Value::not_null(self.exists_predicate(query, scope)?)),
                "IN" => {
                    let tr = self.in_truth(operand, query, scope)?;
                    Ok(Value { is_null: tr.u(), value: tr.t })
                }
                "$SCALAR_QUERY" => self.scalar_subquery_value(query, scope),
                other => Err(TranslateError::Subquery(other.to_string())),
            },
        }
    }

    /// Every cast is an uninterpreted function of its operand, one symbol per source and target
    /// type (`typed_symbol`), and null exactly when the operand is. Java erases every cast
    /// (`UExprConcreteTranslator`), which is a false-proof channel: `CAST(a AS REAL) / b` and
    /// `a / b` become the same term although integer division differs. An uninterpreted symbol
    /// cannot license a false proof, because the real conversion is one of its interpretations (the
    /// argument `src/casts.rs` makes for the frontend's own `qcastK`) -- provided one symbol never
    /// stands for two different conversions.
    ///
    /// Not even a cast between equal IR types is the identity. The frontend already drops the
    /// casts it knows compute nothing (`src/casts.rs` rule 4), so one that reaches the IR is one it
    /// did not: the IR's `INTEGER` also stands for DATE and TIMESTAMP, so `CAST(ts AS DATE)` over a
    /// timestamp arrives as INTEGER-to-INTEGER, and truncating to a day changes the value. The
    /// catch-all `VARBINARY` likewise does not record which real type it stands for, so the
    /// one-symbol-per-conversion proviso holds only as far as the IR carries the types. The source
    /// type is part of the name because the target alone does not fix the conversion: `CAST(1 AS
    /// TEXT)` is `'1'`, `CAST(1.0 AS TEXT)` is `'1.0'` and `CAST(TRUE AS TEXT)` is `'true'`.
    fn cast_value(&mut self, ty: Type, operand: &Expr, scope: &Scope) -> Result<Value, TranslateError> {
        let v = self.translate_value(operand, scope)?;
        let name = typed_symbol("cast", &[operand.ty()], ty);
        Ok(Value { is_null: v.is_null, value: UTerm::Func { name, args: vec![v.value] } })
    }

    fn translate_call_value(&mut self, operator: &str, operand: &[Expr], ty: Type, scope: &Scope) -> Result<Value, TranslateError> {
        if is_boolean_operator(operator, operand.len()) {
            // A boolean in value position is NULL exactly when it is UNKNOWN.
            let tr = self.truth_call(operator, operand, scope)?;
            return Ok(Value { is_null: tr.u(), value: tr.t });
        }
        match operator {
            "+" | "-" | "*" | "/" if operand.len() == 2 => {
                let a = self.translate_value(&operand[0], scope)?;
                let b = self.translate_value(&operand[1], scope)?;
                let is_null = mk_or(a.is_null, b.is_null);
                let value = match operator {
                    "+" => mk_add([a.value, b.value]),
                    "-" => mk_add([a.value, mk_mul([UTerm::Const(UConst::Int(-1)), b.value])]),
                    // A product of integers is a product. A product with a `numeric` in it is not
                    // one a `0` annihilates: `numeric` has `NaN` and `±Infinity`, and `NaN * 0` and
                    // `Infinity * 0` are `NaN`. A `Mul` is read as zero wherever a factor is, by
                    // `normalize::simplify_value`, by a substitution that puts a `0` in place of a
                    // factor it is equal to, and by the selection reading in `smt`, since a `CASE`
                    // is a product of a guard and a value too. So it is a symbol ([`TIMES`]), as
                    // `/` is, that none of them looks into. It keeps that a product commutes. It
                    // gives up `x * 1 = x` and that a product associates, which hold for `NaN` as
                    // well; `+`, `-` and unary `-` keep their reading, whose only constant factor
                    // is `-1`.
                    "*" if types_of(operand).iter().all(|t| *t == Type::Integer) => mk_mul([a.value, b.value]),
                    "*" => UTerm::Func { name: times_symbol(&types_of(operand), ty), args: vec![a.value, b.value] },
                    // Integer division truncates and decimal division does not, so `/` is one
                    // symbol per operand and result types (`typed_symbol`), never one for all.
                    _ => UTerm::Func { name: typed_symbol("divide", &types_of(operand), ty), args: vec![a.value, b.value] },
                };
                Ok(Value { is_null, value })
            }
            "+" if operand.len() == 1 => self.translate_value(&operand[0], scope),
            "-" if operand.len() == 1 => {
                let a = self.translate_value(&operand[0], scope)?;
                Ok(Value { is_null: a.is_null, value: mk_mul([UTerm::Const(UConst::Int(-1)), a.value]) })
            }
            "CASE" => self.case_value(operand, scope),
            "COALESCE" => self.coalesce_value(operand, scope),
            "NULLIF" if operand.len() == 2 => {
                let a = self.translate_value(&operand[0], scope)?;
                let b = self.translate_value(&operand[1], scope)?;
                let both_nonnull = mk_neg(mk_or(a.is_null.clone(), b.is_null.clone()));
                let eq = sql_eq(a.value.clone(), Some(scope.eq_type(&operand[0])), b.value, Some(scope.eq_type(&operand[1])));
                Ok(Value { is_null: mk_or(a.is_null, mk_mul([both_nonnull, eq])), value: a.value })
            }
            "||" if operand.len() == 2 => self.strict_value(&typed_symbol("concat", &types_of(operand), ty), operand, scope),
            _ if is_null_exactly_on_null_input(operator, &types_of(operand)) => {
                self.strict_value(&typed_symbol(&operator.to_lowercase(), &types_of(operand), ty), operand, scope)
            }
            _ => self.opaque_value(&typed_symbol(operator, &types_of(operand), ty), operand, scope),
        }
    }

    /// A function known to be NULL exactly when some argument is NULL (strict, and total on non-null
    /// input). Its nullness is then derived, and its value is a function of the argument values.
    fn strict_value(&mut self, name: &str, operand: &[Expr], scope: &Scope) -> Result<Value, TranslateError> {
        let args: Vec<Value> = operand.iter().map(|e| self.translate_value(e, scope)).collect::<Result<_, _>>()?;
        let is_null = mk_squash(mk_add(args.iter().map(|a| a.is_null.clone())));
        let value = UTerm::Func { name: name.to_string(), args: args.into_iter().map(|a| a.value).collect() };
        Ok(Value { is_null, value })
    }

    /// Any other function: nothing is assumed about how it treats NULL, which rules out both
    /// "NULL in, NULL out" (false for `concat`, `greatest`, `concat_ws`, ...) and "non-NULL in,
    /// non-NULL out" (false for JSON extraction on a missing key). The function sees every argument
    /// as its (null flag, value) pair, and whether its result is NULL is a second uninterpreted
    /// symbol over the same arguments. Parameter carriers (`QPn`) land here too, since a parameter
    /// may be bound to NULL.
    fn opaque_value(&mut self, name: &str, operand: &[Expr], scope: &Scope) -> Result<Value, TranslateError> {
        let mut args = Vec::with_capacity(2 * operand.len());
        for e in operand {
            let v = self.translate_value(e, scope)?;
            args.push(v.is_null);
            args.push(v.value);
        }
        let is_null = truthy(UTerm::Func { name: format!("isnull:{name}"), args: args.clone() });
        Ok(Value { is_null, value: UTerm::Func { name: name.to_string(), args } })
    }

    /// `operand` is Calcite's flattened `[cond, then, cond, then, ..., else]`, always odd-length (a
    /// trailing `ELSE` is always present). Guards accumulate the negation of every prior condition so
    /// exactly one branch's guard is 1 for any input, making a plain sum over `guard * branch` correct.
    fn case_value(&mut self, operand: &[Expr], scope: &Scope) -> Result<Value, TranslateError> {
        if operand.is_empty() || operand.len().is_multiple_of(2) {
            return Err(TranslateError::MalformedShape("CASE operand must be [cond, then, ..., else]".into()));
        }
        let n = (operand.len() - 1) / 2;
        let mut remaining = UTerm::Const(UConst::Int(1));
        let mut value_terms = Vec::with_capacity(n + 1);
        let mut null_terms = Vec::with_capacity(n + 1);
        for i in 0..n {
            let cond = self.translate_predicate(&operand[2 * i], scope)?;
            let then = self.translate_value(&operand[2 * i + 1], scope)?;
            let guard = mk_mul([remaining.clone(), cond.clone()]);
            value_terms.push(mk_mul([guard.clone(), then.value]));
            null_terms.push(mk_mul([guard, then.is_null]));
            remaining = mk_mul([remaining, mk_neg(cond)]);
        }
        let else_val = self.translate_value(&operand[operand.len() - 1], scope)?;
        value_terms.push(mk_mul([remaining.clone(), else_val.value]));
        null_terms.push(mk_mul([remaining, else_val.is_null]));
        Ok(Value { is_null: mk_add(null_terms), value: mk_add(value_terms) })
    }

    /// First non-null operand wins; null only if every operand is null.
    fn coalesce_value(&mut self, operand: &[Expr], scope: &Scope) -> Result<Value, TranslateError> {
        if operand.is_empty() {
            return Err(TranslateError::MalformedShape("COALESCE needs at least one operand".into()));
        }
        let mut remaining = UTerm::Const(UConst::Int(1));
        let mut value_terms = Vec::with_capacity(operand.len());
        for e in operand {
            let v = self.translate_value(e, scope)?;
            let guard = mk_mul([remaining.clone(), mk_neg(v.is_null.clone())]);
            value_terms.push(mk_mul([guard, v.value]));
            remaining = mk_mul([remaining, v.is_null]);
        }
        Ok(Value { is_null: remaining, value: mk_add(value_terms) })
    }

    /// A literal as the constant it denotes, exactly, or a refusal (`literal:<type>`) when its text
    /// does not denote one of its type: an INTEGER literal must be an `i64` (`1e-5` or a number past
    /// the `bigint` range is not, and reading it through a float would make it `0` or `i64::MAX`), a
    /// REAL literal a decimal number, a BOOLEAN literal `true` or `false`. A REAL literal stays a
    /// decimal even when integral (`2.0` is not `2`), and a BOOLEAN one is the 0/1 a predicate in
    /// value position is; booleans and integers never meet in one position, since no Postgres
    /// operator or function takes either for the other and every symbol is named by its operand
    /// types, and `prove` compares the two sides' output types.
    fn literal_value(&self, value: &str, ty: Type) -> Result<Value, TranslateError> {
        if value == "NULL" {
            return Ok(Value::null());
        }
        let refuse = || TranslateError::Literal(ty.name().to_string());
        let term = match ty {
            Type::Integer => UTerm::Const(UConst::Int(value.parse::<i64>().map_err(|_| refuse())?)),
            Type::Boolean => match value.to_ascii_lowercase().as_str() {
                "true" => UTerm::Const(UConst::Int(1)),
                "false" => UTerm::Const(UConst::Int(0)),
                _ => return Err(refuse()),
            },
            Type::Real => UTerm::Const(UConst::decimal(value).ok_or_else(refuse)?),
            Type::Varchar | Type::Varbinary => UTerm::Const(UConst::Str(value.to_string())),
            // Refused by `ir::Expr::literal` before translation; keyed by type anyway, so that a
            // date and a timestamp spelled alike could never be one constant.
            Type::Date | Type::Time | Type::Timestamp | Type::Interval => {
                UTerm::Const(UConst::Str(format!("{}:{value}", ty.name())))
            }
        };
        Ok(Value::not_null(term))
    }
}

enum SetOpKind {
    Union,
    Except,
    Intersect,
}

/// One set-op branch's contribution, reprojected onto the shared `out_local` vars so both sides speak
/// about the same output identity before being combined by the caller.
fn set_side_term(term: UTerm, exposed: Vec<UVar>, side_local: &[UVar], out_local: &[UVar]) -> UTerm {
    let col_eq = mk_mul(side_local.iter().zip(out_local.iter()).map(|(sv, ov)| UTerm::Pred {
        kind: PredKind::Eq,
        args: vec![UTerm::Var(sv.clone()), UTerm::Var(ov.clone())],
    }));
    mk_sum(exposed, mk_mul([term, col_eq]))
}

/// Id of the output tuple var. Both sides are closed over this same free var, so their terms are
/// functions of one shared variable and can be compared directly (Java's `alignOutVar`,
/// `UExprConcreteTranslator.java:178-187`). `fresh_var` counts up from 0 and never reaches it.
pub const OUT_VAR_ID: u32 = u32::MAX;

/// One side, closed: `term` is a function of `Base(OUT_VAR_ID)` alone (every other var is bound by a
/// `Sum`), and that var has exactly `arity` columns, `Proj(0..arity)`. `widths` gives the column
/// count of every base var the term mentions, the output var included, and `types` the IR type of
/// each output column ([`Relation::output_types`]), which the term itself does not carry.
#[derive(Debug, Clone)]
pub struct Query {
    pub term: UTerm,
    pub arity: usize,
    pub widths: std::collections::HashMap<u32, usize>,
    pub types: Vec<Option<Type>>,
}

/// Closes a top-level translation over the shared output var. When the relation already exposes a
/// single var whose columns are exactly its output (every operator but `Join` mints one), that var
/// simply becomes the output var. Otherwise -- a top-level join, whose output is the concatenation
/// of several vars -- the exposed vars are summed out and bound column-by-column to the output var.
/// The binding is identity (`Null` equals `Null`), not SQL `=`, so null output columns are kept.
fn close_output(t: Translated, widths: Vec<usize>, types: Vec<Option<Type>>) -> Query {
    let arity = t.local.len();
    let mut widths: std::collections::HashMap<u32, usize> =
        widths.into_iter().enumerate().map(|(id, w)| (id as u32, w)).collect();
    widths.insert(OUT_VAR_ID, arity);
    if let [v @ UVar::Base(id)] = t.exposed.as_slice() {
        if t.local.iter().enumerate().all(|(i, l)| *l == UVar::proj(i as u32, v.clone())) {
            return Query { term: t.term.rename_base(*id, OUT_VAR_ID), arity, widths, types };
        }
    }
    let out = UVar::Base(OUT_VAR_ID);
    let bind = mk_mul(t.local.iter().enumerate().map(|(i, l)| UTerm::Pred {
        kind: PredKind::Eq,
        args: vec![UTerm::Var(UVar::proj(i as u32, out.clone())), UTerm::Var(l.clone())],
    }));
    Query { term: mk_sum(t.exposed, mk_mul([t.term, bind])), arity, widths, types }
}

/// Translates both sides of an `Input` independently -- each gets its own freshly-seeded `Translator`
/// (var numbering starting at 0), since the two sides are never compared by raw var identity, only by
/// alpha-equivalence, which treats bound vars as fully interchangeable. The one var they do
/// share is the output var (see `close_output`).
pub fn translate_input(input: &crate::solver::ir::Input) -> Result<[Query; 2], TranslateError> {
    let types = |q: &Relation| q.output_types(&input.schemas);
    let mut left = Translator::new(&input.schemas).with_identity_params(&input.identity_params);
    let l = left.rel(&input.queries[0], 0)?;
    let mut right = Translator::new(&input.schemas).with_identity_params(&input.identity_params);
    let r = right.rel(&input.queries[1], 0)?;
    Ok([
        close_output(l, left.widths, types(&input.queries[0])),
        close_output(r, right.widths, types(&input.queries[1])),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solver::eval::{Db, Env};
    use crate::solver::ir::{Input, Schema};
    use serde_json::json;

    fn one_table(types: Vec<Type>) -> Vec<Schema> {
        vec![Schema { name: "t0".to_string(), types, key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] }]
    }

    #[test]
    fn a_join_right_input_numbers_its_own_columns_from_the_enclosing_base() {
        // `s JOIN (SELECT * FROM t WHERE t.x = 1) AS t ON s.id = t.x`, as the frontend lowers it:
        // the derived table's filter names `t.x` as column 0, from the enclosing base, not as
        // column 2 after `s`; the join condition sees `s ++ t`.
        let schemas = vec![
            Schema { name: "s".to_string(), types: vec![Type::Integer, Type::Integer], key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] },
            Schema { name: "t".to_string(), types: vec![Type::Integer], key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] },
        ];
        let col = |index| Expr::Column { index, ty: Type::Integer };
        let eq = |a, b| Expr::Call { operator: "=".to_string(), ty: Type::Boolean, operand: vec![a, b] };
        let one = Expr::Literal { value: "1".to_string(), ty: Type::Integer };
        let right = Relation::Filter { source: Box::new(Relation::Scan(1)), condition: eq(col(0), one) };
        let join = Relation::Join {
            left: Box::new(Relation::Scan(0)),
            right: Box::new(right),
            kind: JoinKind::Inner,
            condition: eq(col(0), col(2)),
        };
        let joined = Translator::new(&schemas).rel(&join, 0).expect("not correlated");
        assert_eq!(joined.local.len(), 3);
    }

    /// Every var `t` reads as a value (not the tuple vars of table atoms or binders).
    fn value_vars(t: &UTerm, out: &mut Vec<UVar>) {
        match t {
            UTerm::Var(v) => out.push(v.clone()),
            UTerm::Const(_) | UTerm::Table { .. } => {}
            UTerm::Pred { args, .. } | UTerm::Func { args, .. } => args.iter().for_each(|a| value_vars(a, out)),
            UTerm::Add(ts) | UTerm::Mul(ts) => ts.iter().for_each(|c| value_vars(c, out)),
            UTerm::Squash(c) | UTerm::Neg(c) => value_vars(c, out),
            UTerm::Sum { body, .. } => value_vars(body, out),
        }
    }

    #[test]
    fn a_join_right_input_column_past_the_left_width_is_its_own() {
        // `s JOIN (SELECT * FROM t WHERE t.c = 1) AS d ON s.id = t.a` with `s(id)` and `t(a, b, c)`:
        // the filter's `t.c` is column 2 from the enclosing base. Numbering the right input from
        // after `s` would not refuse this one: it would read column 2 as `t.b`.
        let schemas = vec![
            Schema { name: "s".to_string(), types: vec![Type::Integer], key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] },
            Schema { name: "t".to_string(), types: vec![Type::Integer; 3], key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] },
        ];
        let col = |index| Expr::Column { index, ty: Type::Integer };
        let eq = |a, b| Expr::Call { operator: "=".to_string(), ty: Type::Boolean, operand: vec![a, b] };
        let one = Expr::Literal { value: "1".to_string(), ty: Type::Integer };
        let right = Relation::Filter { source: Box::new(Relation::Scan(1)), condition: eq(col(2), one) };
        let join = Relation::Join {
            left: Box::new(Relation::Scan(0)),
            right: Box::new(right),
            kind: JoinKind::Inner,
            condition: eq(col(0), col(1)),
        };
        let joined = Translator::new(&schemas).rel(&join, 0).expect("translates");
        let mut read = Vec::new();
        value_vars(&joined.term, &mut read);
        // The joined row is `s.id, t.a, t.b, t.c`.
        assert!(read.contains(&joined.local[3]), "the filter reads t.c");
        assert!(!read.contains(&joined.local[2]), "nothing reads t.b");
    }

    #[test]
    fn scan_produces_a_table_indicator_over_a_fresh_base_var() {
        let schemas = one_table(vec![Type::Integer, Type::Varchar]);
        let mut t = Translator::new(&schemas);
        let scanned = t.scan(0).unwrap();
        assert!(matches!(scanned.term, UTerm::Table { .. }));
        assert_eq!(scanned.local.len(), 2);
        assert_eq!(scanned.exposed.len(), 1);
    }

    #[test]
    fn scalar_aggregation_forces_group_presence_even_with_no_rows() {
        let schemas = one_table(vec![Type::Integer]);
        let mut t = Translator::new(&schemas);
        let count_star = AggCall { operator: "COUNT".to_string(), ty: Type::Integer, distinct: false, operand: vec![] };
        let grouped = t.group(&Relation::Scan(0), &[], std::slice::from_ref(&count_star), 0).unwrap();
        // The group's overall indicator is `Mul([key_presence, ...agg_eqs])`; with no GROUP BY keys,
        // `key_presence` must be the unconditional `Const(1)` (not a sum-based existence check, which
        // would wrongly vanish over an empty input) so scalar aggregation still yields one row.
        match &grouped.term {
            UTerm::Mul(factors) => assert_eq!(*factors[0], UTerm::Const(UConst::Int(1))),
            other => panic!("expected Mul([key_presence, ...]), got {other:?}"),
        }
    }

    #[test]
    fn is_null_predicate_on_a_column_matches_the_sentinel_equality() {
        let schemas = one_table(vec![Type::Integer]);
        let mut t = Translator::new(&schemas);
        let src = t.scan(0).unwrap();
        let scope = Scope::over(&src, 0, &[]);
        let e = Expr::Call {
            operator: "IS NULL".to_string(),
            ty: Type::Boolean,
            operand: vec![Expr::Column { index: 0, ty: Type::Integer }],
        };
        let got = t.translate_predicate(&e, &scope).unwrap();
        let want = is_null_of(&UTerm::Var(src.local[0].clone()));
        assert_eq!(got, want);
    }

    #[test]
    fn translate_input_round_trips_a_trivial_equivalence_query() {
        let query = json!({ "project": {
            "target": [{ "column": 0, "type": "INTEGER" }],
            "source": { "scan": 0 },
        }});
        let input_json = json!({
            "schemas": [{ "types": ["INTEGER"], "key": [], "nullable": [true] }],
            "queries": [query.clone(), query],
        });
        let input = Input::parse(&input_json).unwrap();
        let [l, r] = translate_input(&input).unwrap();
        assert_eq!(l.term, r.term);
        assert_eq!((l.arity, r.arity), (1, 1));
    }

    fn two_col_schema() -> serde_json::Value {
        json!([{ "types": ["INTEGER", "INTEGER"], "key": [], "nullable": [true, true] }])
    }

    #[test]
    fn a_scan_rooted_side_uses_its_own_var_as_the_output_var() {
        let input = Input::parse(&json!({
            "schemas": two_col_schema(),
            "queries": [{ "scan": 0 }, { "scan": 0 }],
        }))
        .unwrap();
        let [l, _] = translate_input(&input).unwrap();
        assert_eq!(l.term, UTerm::Table { name: "t0".to_string(), var: UVar::Base(OUT_VAR_ID) });
        assert_eq!(l.arity, 2);
    }

    #[test]
    fn a_join_rooted_side_sums_out_its_vars_and_binds_every_column() {
        let join = json!({ "join": {
            "kind": "INNER",
            "left": { "scan": 0 },
            "right": { "scan": 0 },
            "condition": { "operator": "true", "operand": [], "type": "BOOLEAN" },
        }});
        let input = Input::parse(&json!({ "schemas": two_col_schema(), "queries": [join.clone(), join] })).unwrap();
        let [l, _] = translate_input(&input).unwrap();
        assert_eq!(l.arity, 4);
        let UTerm::Sum { vars, body } = &l.term else { panic!("expected a Sum, got {:?}", l.term) };
        assert_eq!(vars, &vec![UVar::Base(0), UVar::Base(1)]);
        // All four output columns are bound, each to exactly one source column.
        let bound: Vec<&UTerm> = match &**body {
            UTerm::Mul(fs) => fs.iter().map(|f| &**f).filter(|f| matches!(f, UTerm::Pred { .. })).collect(),
            other => panic!("expected a Mul body, got {other:?}"),
        };
        for i in 0..4u32 {
            let out_col = UTerm::Var(UVar::proj(i, UVar::Base(OUT_VAR_ID)));
            assert_eq!(bound.iter().filter(|p| matches!(p, UTerm::Pred { args, .. } if args[0] == out_col)).count(), 1);
        }
    }

    /// SQL's own evaluation of the small integer expression language the truth-table test uses:
    /// `None` is NULL for a value and UNKNOWN for a boolean.
    fn sql_value(e: &Expr, row: &[UConst]) -> Option<i64> {
        match e {
            Expr::Column { index, .. } => match &row[*index as usize] {
                UConst::Int(n) => Some(*n),
                _ => None,
            },
            Expr::Literal { value, .. } => value.parse().ok(),
            other => panic!("unexpected value expression {other:?}"),
        }
    }

    fn sql_truth(e: &Expr, row: &[UConst]) -> Option<bool> {
        let Expr::Call { operator, operand, .. } = e else { panic!("unexpected predicate {e:?}") };
        let truths = || operand.iter().map(|o| sql_truth(o, row)).collect::<Vec<_>>();
        match operator.as_str() {
            "AND" if truths().contains(&Some(false)) => Some(false),
            "AND" => truths().iter().all(|t| *t == Some(true)).then_some(true),
            "OR" if truths().contains(&Some(true)) => Some(true),
            "OR" => truths().iter().all(|t| *t == Some(false)).then_some(false),
            "NOT" => sql_truth(&operand[0], row).map(|b| !b),
            "IS NULL" => Some(sql_value(&operand[0], row).is_none()),
            "IS NOT NULL" => Some(sql_value(&operand[0], row).is_some()),
            "IS NOT TRUE" => Some(sql_truth(&operand[0], row) != Some(true)),
            "IS DISTINCT FROM" => Some(sql_value(&operand[0], row) != sql_value(&operand[1], row)),
            op => {
                let (a, b) = (sql_value(&operand[0], row)?, sql_value(&operand[1], row)?);
                Some(match op {
                    "=" => a == b,
                    "<>" => a != b,
                    "<" => a < b,
                    ">" => a > b,
                    other => panic!("unexpected operator {other}"),
                })
            }
        }
    }

    fn call(op: &str, operand: Vec<serde_json::Value>) -> serde_json::Value {
        json!({ "operator": op, "type": "BOOLEAN", "operand": operand })
    }

    fn c(i: u32) -> serde_json::Value {
        json!({ "column": i, "type": "INTEGER" })
    }

    fn lit(n: i64) -> serde_json::Value {
        json!({ "operator": n.to_string(), "operand": [], "type": "INTEGER" })
    }

    #[test]
    fn predicates_follow_sql_three_valued_logic() {
        let eq01 = call("=", vec![c(0), lit(1)]);
        let eq12 = call("=", vec![c(1), lit(2)]);
        let exprs = [
            call("NOT", vec![eq01.clone()]),
            call("NOT", vec![call("AND", vec![eq01.clone(), eq12.clone()])]),
            call("NOT", vec![call("OR", vec![eq01.clone(), eq12.clone()])]),
            call("NOT", vec![call("NOT", vec![eq01.clone()])]),
            call("OR", vec![eq01.clone(), call("IS NULL", vec![c(1)])]),
            call("NOT", vec![call("IS DISTINCT FROM", vec![c(0), c(1)])]),
            call("IS NOT TRUE", vec![eq01.clone()]),
            call("NOT", vec![call("IS NOT TRUE", vec![call("<", vec![c(0), c(1)])])]),
            call("OR", vec![call("AND", vec![eq01.clone(), call(">", vec![c(1), lit(1)])]), call("NOT", vec![call("<>", vec![c(1), lit(2)])])]),
            call("NOT", vec![call("AND", vec![eq01, call("NOT", vec![call("OR", vec![call("=", vec![c(1), lit(1)]), call("IS NOT NULL", vec![c(0)])])])])]),
        ];
        let schemas = one_table(vec![Type::Integer, Type::Integer]);
        let values = [UConst::Null, UConst::Int(1), UConst::Int(2)];
        for json in &exprs {
            let e = Expr::parse(json, 1).unwrap();
            let mut t = Translator::new(&schemas);
            let src = t.scan(0).unwrap();
            let truth = t.translate_truth(&e, &Scope::over(&src, 0, &[])).unwrap();
            let db = Db::new(Default::default(), values.to_vec(), Default::default());
            for a in &values {
                for b in &values {
                    let row = vec![a.clone(), b.clone()];
                    let mut env = Env::from([(0, row.clone())]);
                    let mut count = |t: &UTerm| db.count(t, &mut env).unwrap();
                    let got = (count(&truth.t), count(&truth.u()), count(&truth.f));
                    let want = match sql_truth(&e, &row) {
                        Some(true) => (1, 0, 0),
                        Some(false) => (0, 0, 1),
                        None => (0, 1, 0),
                    };
                    assert_eq!(got, want, "{json} on row {row:?}");
                }
            }
        }
    }

    #[test]
    fn in_is_unknown_when_only_a_null_could_match() {
        let schemas = vec![
            Schema { name: "t".into(), types: vec![Type::Integer], key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] },
            Schema { name: "s".into(), types: vec![Type::Integer], key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] },
        ];
        let e = Expr::Subquery {
            operator: "IN".into(),
            ty: Type::Boolean,
            operand: vec![Expr::Column { index: 0, ty: Type::Integer }],
            query: Box::new(Relation::Scan(1)),
        };
        let mut t = Translator::new(&schemas);
        let src = t.scan(0).unwrap();
        let truth = t.translate_truth(&e, &Scope::over(&src, 0, &[])).unwrap();
        let widths = t.widths.iter().enumerate().map(|(i, w)| (i as u32, *w)).collect();
        let (n, one, two, three) = (UConst::Null, UConst::Int(1), UConst::Int(2), UConst::Int(3));
        // (contents of s, the operand, expected (TRUE, UNKNOWN))
        let cases = [
            (vec![one.clone(), n.clone()], one.clone(), (1, 0)),
            (vec![one.clone(), n.clone()], two.clone(), (0, 1)),
            (vec![one.clone(), n.clone()], n.clone(), (0, 1)),
            (vec![one.clone(), two.clone()], three.clone(), (0, 0)),
            (vec![one.clone(), two.clone()], n.clone(), (0, 1)),
            (vec![], n.clone(), (0, 0)),
            (vec![n.clone()], one.clone(), (0, 1)),
        ];
        for (s, x, want) in cases {
            let db = Db::new(
                [("s".to_string(), s.iter().map(|v| vec![v.clone()]).collect())].into(),
                vec![n.clone(), one.clone(), two.clone(), three.clone()],
                std::collections::HashMap::clone(&widths),
            );
            let mut env = Env::from([(0, vec![x.clone()])]);
            let mut count = |t: &UTerm| db.count(t, &mut env).unwrap();
            let got = (count(&truth.t), count(&truth.u()), count(&truth.f));
            let want = (want.0, want.1, 1 - want.0 - want.1);
            assert_eq!(got, want, "{x:?} IN {s:?}");
        }
    }

    #[test]
    fn aggregate_output_columns_are_dense() {
        let schemas = one_table(vec![Type::Integer, Type::Integer]);
        let mut t = Translator::new(&schemas);
        let count = |operand: Vec<Expr>| AggCall { operator: "COUNT".to_string(), ty: Type::Integer, distinct: false, operand };
        let keys = [Expr::Column { index: 0, ty: Type::Integer }];
        let col1 = Expr::Column { index: 1, ty: Type::Integer };
        let grouped = t.group(&Relation::Scan(0), &keys, &[count(vec![]), count(vec![col1]), count(vec![])], 0).unwrap();
        let out = grouped.exposed[0].clone();
        let want: Vec<UVar> = (0..4).map(|i| UVar::proj(i, out.clone())).collect();
        assert_eq!(grouped.local, want);
    }

    #[test]
    fn union_requires_matching_column_counts() {
        let schemas = one_table(vec![Type::Integer, Type::Varchar]);
        let mut t = Translator::new(&schemas);
        let wide = Relation::Scan(0);
        let narrow = Relation::Project { source: Box::new(Relation::Scan(0)), target: vec![Expr::Column { index: 0, ty: Type::Integer }] };
        let sides = [Box::new(wide), Box::new(narrow)];
        let err = t.set_op(SetOpKind::Union, &sides, 0).unwrap_err();
        assert_eq!(err, TranslateError::MalformedShape("set-op branches have different column counts".into()));
    }

    /// A scalar subquery's value is NULL when it has no row or its row holds NULL: checked on
    /// concrete databases, against what Postgres answers.
    mod scalar_subquery_nullness {
        use super::*;

        /// `t(id)`, `s(k, y)`, and the truth of `cond` on `t`'s one row `(1)` for each content of
        /// `s`: (TRUE, UNKNOWN).
        fn truths(cond: serde_json::Value, contents: &[Vec<UConst>]) -> Vec<(i64, i64)> {
            let schemas = vec![
                Schema { name: "t".into(), types: vec![Type::Integer], key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] },
                Schema { name: "s".into(), types: vec![Type::Integer, Type::Integer], key: vec![], nullable: vec![], opaque_identity: vec![], violations: vec![], references: vec![], unique: vec![], left_out: vec![], limits: vec![] },
            ];
            let e = Expr::parse(&cond, 2).unwrap();
            let mut t = Translator::new(&schemas);
            let src = t.scan(0).unwrap();
            let truth = t.translate_truth(&e, &Scope::over(&src, 0, &[])).unwrap();
            let widths: std::collections::HashMap<u32, usize> = t.widths.iter().enumerate().map(|(i, w)| (i as u32, *w)).collect();
            let universe = vec![UConst::Null, UConst::Int(0), UConst::Int(1), UConst::Int(2), UConst::Int(5)];
            contents
                .iter()
                .map(|rows| {
                    let s = rows.chunks(2).map(|r| r.to_vec()).collect();
                    let db = Db::new([("s".to_string(), s)].into(), universe.clone(), widths.clone());
                    let mut env = Env::from([(0, vec![UConst::Int(1)])]);
                    let mut count = |t: &UTerm| db.count(t, &mut env).unwrap();
                    (count(&truth.t), count(&truth.u()))
                })
                .collect()
        }

        fn scalar(query: serde_json::Value) -> serde_json::Value {
            json!({ "operator": "$SCALAR_QUERY", "type": "INTEGER", "operand": [], "query": query })
        }

        /// `SELECT y FROM s WHERE k = 1`.
        fn y_where_k_is_1() -> serde_json::Value {
            json!({ "project": { "source": { "filter": { "source": { "scan": 1 }, "condition": call("=", vec![c(1), lit(1)]) } },
                                 "target": [c(2)] } })
        }

        /// `SELECT sum(y) FROM s`.
        fn sum_y() -> serde_json::Value {
            json!({ "group": { "keys": [], "source": { "project": { "source": { "scan": 1 }, "target": [c(2)] } },
                               "function": [{ "operator": "SUM", "type": "INTEGER", "operand": [c(1)] }] } })
        }

        #[test]
        fn is_null_holds_for_no_row_and_for_a_row_holding_null() {
            let (n, one, two, five) = (UConst::Null, UConst::Int(1), UConst::Int(2), UConst::Int(5));
            let contents = [vec![], vec![one.clone(), n.clone()], vec![one.clone(), five.clone()], vec![two.clone(), five.clone()]];
            let got = truths(call("IS NULL", vec![scalar(y_where_k_is_1())]), &contents);
            assert_eq!(got, [(1, 0), (1, 0), (0, 0), (1, 0)]);
            // sum over no rows, or over only NULLs, is NULL.
            let got = truths(call("IS NULL", vec![scalar(sum_y())]), &contents[..3]);
            assert_eq!(got, [(1, 0), (1, 0), (0, 0)]);
        }

        #[test]
        fn a_comparison_with_a_null_subquery_is_unknown_and_stays_so_under_not() {
            let (n, one, five) = (UConst::Null, UConst::Int(1), UConst::Int(5));
            let contents = [vec![], vec![one.clone(), n.clone()], vec![one.clone(), five.clone()], vec![one.clone(), one.clone()]];
            let eq = call("=", vec![c(0), scalar(sum_y())]);
            assert_eq!(truths(eq.clone(), &contents), [(0, 1), (0, 1), (0, 0), (1, 0)]);
            assert_eq!(truths(call("NOT", vec![eq]), &contents), [(0, 1), (0, 1), (1, 0), (0, 0)]);
        }
    }
}
