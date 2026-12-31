// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Equivalence-preserving rewrites applied to the parsed tree before anything reads it.
//!
//! Two kinds live here, and the distinction matters for how each is justified:
//!
//! * [`fix_precedence`] guards against a **parser bug**: it refuses the trees where what sqlparser
//!   built is not what Postgres would, because lowering those is the unsound option.
//! * [`strip_in_exists_distinct`] and [`unnest_in_to_any`] are **normalizations**. The tree is
//!   correct and the rewrite changes it anyway, to a form the prover has an easier time with. Their
//!   justification has to be an equivalence argument, and every precondition of that argument has to
//!   be a guard in the code — because the prover then proves a theorem about the *rewritten* pair
//!   and the verdict is reported for the original. An unsound normalization is therefore invisible:
//!   it does not fail, it lies.
//!
//! ## The parser bugs
//!
//! There are two, they have the same shape — a right operand that swallows everything to its right —
//! and they are fixed in two different places, which is worth stating up front.
//!
//! The second one is not repaired here at all: sqlparser's `GenericDialect` gives the Postgres JSON
//! operators no precedence, so `payload ->> 'k' = 'v'` parses as `payload ->> ('k' = 'v')`. That is
//! fixed by parsing with the right dialect (see [`DIALECT`][crate::DIALECT]) rather than by rewriting,
//! because unlike the one below it is not present in every dialect. [`demote_operators`] is what would
//! have carried the mis-parse into the IR, so the pinning test lives beside it.
//!
//! ### The one this module guards
//!
//! sqlparser 0.62 parsed the right operand of `IS [NOT] DISTINCT FROM` at precedence 0, so it
//! swallowed everything to its right:
//!
//! ```text
//! a IS DISTINCT FROM 1 AND b = 2
//!   0.62 parsed   IsDistinctFrom(a, And(1, Eq(b, 2)))     -- a IS DISTINCT FROM (1 AND b = 2)
//!   meaning       And(IsDistinctFrom(a, 1), Eq(b, 2))
//! ```
//!
//! 0.63 parses it at the `IS` family's own precedence, and this pass used to splice the first tree
//! back into the second. It now only refuses: a rewrite that no parser output exercises any more is
//! an untested rewrite of a soundness-relevant tree, and an honest refusal is worth more. This
//! matters beyond a wrong answer: [`lower`][crate::lower] lowers `IsDistinctFrom` faithfully, so a
//! mis-parse hands the prover a *different predicate* than the query states, and two
//! genuinely-inequivalent queries can lower to two equivalent IRs. That is the one way to get a false
//! proof out of a sound prover, so this runs before the catalog is built.
//!
//! Three shapes are refused:
//!
//! * `IS [NOT] DISTINCT FROM` over a bare `AND`/`OR` — the 0.62 mis-parse, should it ever come back.
//! * One `IS` operator directly over another, in either order. PostgreSQL declares the family
//!   non-associative (`%nonassoc IS` in its grammar), so `a IS DISTINCT FROM b IS NULL` is a syntax
//!   error there, whichever way sqlparser happens to nest it.
//! * `IS [NOT] DISTINCT FROM NOT x`, which was never rewritten and is still not.
//!
//! Explicit parentheses are safe: sqlparser keeps them as [`Expr::Nested`], so
//! `a IS DISTINCT FROM (1 AND b)` and `(a IS DISTINCT FROM b) IS NULL` are left alone.
//!
//! ### The regular-expression operators
//!
//! PostgreSQL gives `~`, `~*`, `!~`, `!~*` and the symbol forms of `LIKE` (`~~` and its three
//! siblings) the precedence of "any other operator": the level of `||` and the JSON operators,
//! above `LIKE`, `BETWEEN` and `IN`, which are above the comparisons. sqlparser's Postgres dialect
//! lists that level's operators and leaves these eight out, so they fall to its default, the
//! comparisons' level, two below (#325). Both associate to the left, so the two readings part
//! wherever one of these stands beside an operator of a level in between:
//!
//! ```text
//! s ~ r || 'a'      sqlparser  s ~ (r || 'a')        Postgres  (s ~ r) || 'a'
//! a ~ b LIKE c      sqlparser  a ~ (b LIKE c)        Postgres  (a ~ b) LIKE c
//! a = b ~ c         sqlparser  (a = b) ~ c           Postgres  a = (b ~ c)
//! a LIKE b ~ c      sqlparser  (a LIKE b) ~ c        Postgres  a LIKE (b ~ c)
//! ```
//!
//! The first is a text to Postgres, `true` or `false` with an `a` appended, and both readings
//! type-check, so the bare spelling and the parenthesised one were one plan. [`fix_precedence`]
//! refuses each of these shapes: one of the eight whose right operand is, without parentheses, an
//! operator of the levels between, or whose left operand is a comparison or a pattern match. The
//! operands both parsers group alike stay: `a || b ~ c`, `a ~ b = c`, `a ~ b + c`, `NOT a ~ b`.
//!
//! ### An operator written by name
//!
//! `a OPERATOR(pg_catalog.=) b` names the operator a bare `a = b` finds, and PostgreSQL gives every
//! `OPERATOR(..)` the precedence of any other operator, whichever operator it names: `=` written so
//! binds as `||` does. sqlparser gives the form the level of `LIKE` and `BETWEEN`, one below. The
//! two readings part where the form stands beside an operator of the level PostgreSQL gives it, or
//! after a test of the level sqlparser gives it:
//!
//! ```text
//! a OPERATOR(pg_catalog.=) b || c       sqlparser  a = (b || c)       Postgres  (a = b) || c
//! x LIKE a OPERATOR(pg_catalog.||) b    sqlparser  (x LIKE a) || b    Postgres  x LIKE (a || b)
//! ```
//!
//! [`fix_precedence`] refuses those: an operator [`named_builtin`] reads whose right operand is,
//! without parentheses, an operator other than the arithmetic ones, or whose left operand is a
//! pattern match or a `BETWEEN`. Everywhere else the two group alike, and [`desugar_special_forms`]
//! then writes the operator as the bare one, in parentheses, which is where the grouping of a name
//! differs from the bare operator's own: `a OPERATOR(pg_catalog.+) b OPERATOR(pg_catalog.*) c` is
//! `(a + b) * c`.

use core::ops::ControlFlow;

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use sqlparser::ast::{
    AccessExpr, ArrayElemTypeDef, BinaryOperator, CastKind, CeilFloorKind, Cte, DataType, DateTimeField, Distinct,
    Expr, InTarget, Function, FunctionArg, FunctionArgExpr, FunctionArgumentList, FunctionArguments, GroupByExpr,
    Ident, Interval,
    JoinConstraint, JoinOperator, ObjectName, ObjectNamePart, OrderByKind, Query, SelectItem, SetExpr,
    SetOperator, SetQuantifier, Statement, TableAlias, TableFactor, TableWithJoins, TypedString, UnaryOperator,
    Value, Visit, VisitMut, Visitor, VisitorMut,
};

use crate::ByDialect;
use crate::error::{unsupported, FrontendError, Result};
use crate::catalog::FnDecl;
use crate::lower::{drops_subquery_order, reads_a_query_level, sees_row_order};

/// Refuse, anywhere in `statements`, the precedence shapes listed in the module documentation.
pub fn fix_precedence(statements: &mut [Statement]) -> Result<()> {
    for st in statements.iter() {
        if let ControlFlow::Break(e) = st.visit(&mut PrecedenceGuard) {
            return Err(e);
        }
    }
    Ok(())
}

struct PrecedenceGuard;

const CHAINED_IS: &str = "one IS operator directly over another (PostgreSQL's IS family is \
                          non-associative, so this does not parse there)";

impl Visitor for PrecedenceGuard {
    type Break = FrontendError;

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<Self::Break> {
        let reason = match e {
            Expr::IsDistinctFrom(l, r) | Expr::IsNotDistinctFrom(l, r) => {
                if matches!(**r, Expr::BinaryOp { op: BinaryOperator::And | BinaryOperator::Or, .. })
                {
                    Some("IS [NOT] DISTINCT FROM over a bare AND/OR (the sqlparser 0.62 mis-parse)")
                } else if is_is_operator(l) || is_is_operator(r) {
                    Some(CHAINED_IS)
                } else if matches!(**r, Expr::UnaryOp { op: UnaryOperator::Not, .. }) {
                    Some("IS [NOT] DISTINCT FROM NOT ... (this shape is not rewritten)")
                } else {
                    None
                }
            }
            Expr::IsNull(x)
            | Expr::IsNotNull(x)
            | Expr::IsTrue(x)
            | Expr::IsNotTrue(x)
            | Expr::IsFalse(x)
            | Expr::IsNotFalse(x)
            | Expr::IsUnknown(x)
            | Expr::IsNotUnknown(x) => is_is_operator(x).then_some(CHAINED_IS),
            Expr::BinaryOp { left, op, right } if is_tilde_operator(op) => {
                (binds_between_on_the_right(right) || binds_between_on_the_left(left)).then_some(TILDE)
            }
            Expr::BinaryOp { left, op: BinaryOperator::PGCustomBinaryOperator(name), right }
                if named_builtin(name).is_some() =>
            {
                (is_pattern_or_range_test(left) || binds_between_on_the_right(right)).then_some(NAMED)
            }
            // `a = b ~ ANY(xs)` is `(a = b) ~ ANY(xs)` to sqlparser, in the same way.
            Expr::AnyOp { left, compare_op, .. } | Expr::AllOp { left, compare_op, .. }
                if is_tilde_operator(compare_op) =>
            {
                binds_between_on_the_left(left).then_some(TILDE)
            }
            _ => None,
        };
        match reason {
            Some(r) => ControlFlow::Break(unsupported(r)),
            None => ControlFlow::Continue(()),
        }
    }
}

const TILDE: &str = "a regular-expression operator (`~`, `~*`, `!~`, `!~*`) beside an operator it groups \
                     with differently in Postgres, where it binds as tightly as `||` and tighter than LIKE and \
                     the comparisons; the frontend's parser gives it the comparisons' precedence (parenthesise \
                     the operand)";

const NAMED: &str = "an operator written OPERATOR(..) beside an operator it groups with differently in \
                     Postgres, where it binds as tightly as `||` whichever operator it names; the frontend's \
                     parser gives it the precedence of LIKE and BETWEEN (parenthesise the operand)";

/// The built-in operator `OPERATOR(..)` names, where the frontend reads it as that operator written
/// bare: `OPERATOR(pg_catalog.=)` is `=`.
///
/// `name` is the form's name as sqlparser keeps it, one string a part, each as the text spells it.
/// Read are a comparison, an arithmetic operator and `||`, named in `pg_catalog` or in no schema.
/// In `pg_catalog` the name finds the built-in operator of the operands' types and nothing else,
/// and a bare operator is read as that one throughout the frontend. With no schema the name is
/// looked up as the bare operator is. A name in another schema is an operator of the user's, and
/// stays the operator the lowering does not know.
///
/// The schema is compared as Postgres folds it: unquoted in any case, quoted as written.
pub(crate) fn named_builtin(name: &[String]) -> Option<BinaryOperator> {
    let symbol = match name {
        [symbol] => symbol,
        [schema, symbol] if schema.eq_ignore_ascii_case("pg_catalog") || schema == "\"pg_catalog\"" => symbol,
        _ => return None,
    };
    Some(match symbol.as_str() {
        "=" => BinaryOperator::Eq,
        "<>" | "!=" => BinaryOperator::NotEq,
        "<" => BinaryOperator::Lt,
        "<=" => BinaryOperator::LtEq,
        ">" => BinaryOperator::Gt,
        ">=" => BinaryOperator::GtEq,
        "+" => BinaryOperator::Plus,
        "-" => BinaryOperator::Minus,
        "*" => BinaryOperator::Multiply,
        "/" => BinaryOperator::Divide,
        "%" => BinaryOperator::Modulo,
        "||" => BinaryOperator::StringConcat,
        _ => return None,
    })
}

/// `e` as an operand that keeps its grouping however the operator over it is spelled: in
/// parentheses, unless it is written as one unit already.
fn grouped(e: Expr) -> Expr {
    match e {
        Expr::Identifier(_)
        | Expr::CompoundIdentifier(_)
        | Expr::Value(_)
        | Expr::Nested(_)
        | Expr::Function(_)
        | Expr::Cast { .. }
        | Expr::Subquery(_)
        | Expr::Tuple(_)
        | Expr::Array(_)
        | Expr::Case { .. } => e,
        other => Expr::Nested(Box::new(other)),
    }
}

/// The operators PostgreSQL parses at the level of any other operator and sqlparser's Postgres
/// dialect at the comparisons': the regular-expression matches and the symbol forms of `LIKE`.
fn is_tilde_operator(op: &BinaryOperator) -> bool {
    matches!(
        op,
        BinaryOperator::PGRegexMatch
            | BinaryOperator::PGRegexIMatch
            | BinaryOperator::PGRegexNotMatch
            | BinaryOperator::PGRegexNotIMatch
            | BinaryOperator::PGLikeMatch
            | BinaryOperator::PGILikeMatch
            | BinaryOperator::PGNotLikeMatch
            | BinaryOperator::PGNotILikeMatch
    )
}

/// Whether `right`, the unparenthesised right operand of one of the [`is_tilde_operator`]s, is
/// something sqlparser bound into the operand and PostgreSQL applies to the match: an operator of
/// PostgreSQL's any-other-operator level, or a `LIKE`, `BETWEEN` or `IN`.
///
/// Written by what is safe and not by what is not. The arithmetic operators bind tighter than a
/// match to both parsers, and every other operator sqlparser can put here it puts at a level it
/// ranks above the match and PostgreSQL does not. A binary operator a later sqlparser adds is
/// refused until it is listed.
fn binds_between_on_the_right(right: &Expr) -> bool {
    match right {
        Expr::BinaryOp { op, .. } => !matches!(
            op,
            BinaryOperator::Plus
                | BinaryOperator::Minus
                | BinaryOperator::Multiply
                | BinaryOperator::Divide
                | BinaryOperator::Modulo
                | BinaryOperator::PGExp
        ),
        Expr::UnaryOp { op: UnaryOperator::PGPostfixFactorial, .. } => true,
        other => is_pattern_or_range_test(other) || matches!(other, Expr::In { .. } | Expr::MemberOf(_)),
    }
}

/// Whether `left`, the unparenthesised left operand of one of the [`is_tilde_operator`]s, is
/// something sqlparser closed before the match and PostgreSQL does not: a comparison, which
/// PostgreSQL ranks below the match, or a `LIKE` or `BETWEEN`, whose last operand takes the match
/// into it. (`a IN (..) ~ b` ends in a parenthesis, and both read the match over the `IN`.)
fn binds_between_on_the_left(left: &Expr) -> bool {
    match left {
        Expr::BinaryOp { op, .. } => matches!(
            op,
            BinaryOperator::Eq
                | BinaryOperator::NotEq
                | BinaryOperator::Lt
                | BinaryOperator::LtEq
                | BinaryOperator::Gt
                | BinaryOperator::GtEq
                | BinaryOperator::Spaceship
        ),
        other => is_pattern_or_range_test(other),
    }
}

/// `LIKE`, `ILIKE`, `SIMILAR TO`, `RLIKE` and `BETWEEN`: the tests PostgreSQL parses one level
/// below the regular-expression operators, and sqlparser one above.
fn is_pattern_or_range_test(e: &Expr) -> bool {
    matches!(
        e,
        Expr::Like { .. } | Expr::ILike { .. } | Expr::SimilarTo { .. } | Expr::RLike { .. } | Expr::Between { .. }
    )
}

/// Whether `e` is, unparenthesised, one of the operators PostgreSQL parses at `IS` precedence.
fn is_is_operator(e: &Expr) -> bool {
    matches!(
        e,
        Expr::IsNull(_)
            | Expr::IsNotNull(_)
            | Expr::IsTrue(_)
            | Expr::IsNotTrue(_)
            | Expr::IsFalse(_)
            | Expr::IsNotFalse(_)
            | Expr::IsUnknown(_)
            | Expr::IsNotUnknown(_)
            | Expr::IsDistinctFrom(..)
            | Expr::IsNotDistinctFrom(..)
    )
}

/// Rewrite the parser's special forms as the general forms they mean, so that two spellings of one
/// thing lower alike and the lowering needs no arm of its own for either:
///
/// * a typed literal as a cast: `DATE '2024-01-01'` as `CAST('2024-01-01' AS DATE)`, and
///   `INTERVAL '1 day'` as `CAST('1 day' AS INTERVAL)`. Postgres hands a typed literal's string to
///   the type's input function, which is what a cast of the untyped literal does. A statement captured
///   with its constants replaced by placeholders spells the same literal `DATE $1`, and there the
///   rewrite is also what puts the placeholder in an expression position: inside a typed literal it
///   is invisible to the passes that number and type parameters. A typmod (`TIMESTAMP(0) '..'`) stays
///   on the cast, where it is kept;
/// * `CEIL(x)` and `FLOOR(x)`, which sqlparser parses into nodes of their own, as the calls
///   `ceil(x)` and `floor(x)`, and `ceiling(x)` as `ceil(x)`, which Postgres defines it to be;
/// * `POSITION(a IN b)`, another node of sqlparser's own, as the call `strpos(b, a)`, and the quoted
///   call `"position"(b, a)` as `strpos(b, a)` too (#528). Postgres's grammar reads the keyword form
///   as the function `position(b, a)`, and over text that function and `strpos` are one: `pg_proc`
///   gives both the `prosrc` `textpos`. Like the `ceiling` above, this takes an unqualified call of a
///   built-in's name for the built-in. Over `bytea` and `bit` there is a `position` and no `strpos`,
///   so a `strpos` there is no statement Postgres runs, and sharing the symbol equates nothing.
///   Unquoted, `position(b, a)` is not Postgres, and `pg_catalog.position(b, a)` keeps the symbol
///   its qualified name gives it;
/// * `t.a[1]`, which sqlparser parses as a field `a` selected out of `t` and then subscripted, as
///   the column `t.a` subscripted. Postgres reads an unparenthesised `t.a` as a qualified column,
///   always; a field of a composite value is spelled `(t).a`;
/// * a built-in operator written by name, `a OPERATOR(pg_catalog.=) b`, as the bare operator in
///   parentheses, `(a = b)`, each operand that is not one unit in parentheses of its own
///   ([`named_builtin`]). The tree is the one Postgres builds ([`fix_precedence`] has refused the
///   rest), and the parentheses keep it that tree for a reader of the bare operator's precedence:
///   `a OPERATOR(pg_catalog.*) b + c` is `(a * (b + c))`. (Before `ANY` and `ALL` the parser
///   reads no operator written so, and the pair is refused as text it does not read.)
///
/// Left alone, and so refused downstream:
/// * an `INTERVAL` with a field qualifier (`INTERVAL '1' DAY`). The qualifier changes how the string
///   is read (`INTERVAL '1'` is one second), and over a placeholder it would be dropped silently;
/// * a typed literal whose value is not a string literal or a placeholder, which is not Postgres, and
///   the ODBC `{d '..'}` spelling, which is not either;
/// * `CEIL(x TO DAY)` and `FLOOR(x, 2)`, neither of which Postgres has.
pub fn desugar_special_forms(statements: &mut [Statement]) {
    for st in statements {
        let _ = st.visit(&mut Desugar);
    }
}

struct Desugar;

impl VisitorMut for Desugar {
    type Break = ();

    /// Before the fields of a `ROW(..)` are visited and the call becomes a tuple: a row that is
    /// the operand of a cast stays a call, under a name of the frontend's own ([`ROW_UNDER_CAST`]).
    fn pre_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        if let Expr::Cast { expr, .. } = e {
            let mut operand = &mut **expr;
            while let Expr::Nested(inner) = operand {
                operand = &mut **inner;
            }
            if let Expr::Function(f) = operand {
                if row_fields(f).is_some() {
                    f.name = ObjectName(vec![ObjectNamePart::Identifier(Ident::new(ROW_UNDER_CAST))]);
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn post_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        let literal = |v: &Value| matches!(v, Value::SingleQuotedString(_) | Value::Placeholder(_));
        let plain = |k: &CeilFloorKind| matches!(k, CeilFloorKind::DateTimeField(DateTimeField::NoDateTime));
        let new = match e {
            Expr::TypedString(TypedString { data_type, value, uses_odbc_syntax: false }) if literal(&value.value) => {
                Some(cast(Expr::Value(value.clone()), data_type.clone()))
            }
            Expr::Interval(Interval {
                value,
                leading_field: None,
                leading_precision: None,
                last_field: None,
                fractional_seconds_precision: None,
            }) if matches!(&**value, Expr::Value(v) if literal(&v.value)) => {
                Some(cast((**value).clone(), DataType::Interval { fields: None, precision: None }))
            }
            Expr::Ceil { expr, field } if plain(field) => Some(call1("ceil", (**expr).clone())),
            Expr::Floor { expr, field } if plain(field) => Some(call1("floor", (**expr).clone())),
            // The operands swap: `POSITION(a IN b)` is `position(b, a)`.
            Expr::Position { expr, r#in } => Some(call2("strpos", (**r#in).clone(), (**expr).clone())),
            Expr::CompoundFieldAccess { root, access_chain } => {
                if let Expr::Identifier(r) = &**root {
                    let quals: Vec<Ident> = access_chain
                        .iter()
                        .map_while(|a| match a {
                            AccessExpr::Dot(Expr::Identifier(i)) => Some(i.clone()),
                            _ => None,
                        })
                        .collect();
                    if !quals.is_empty() && matches!(access_chain.get(quals.len()), Some(AccessExpr::Subscript(_))) {
                        let name: Vec<Ident> = std::iter::once(r.clone()).chain(quals.iter().cloned()).collect();
                        access_chain.drain(..quals.len());
                        **root = Expr::CompoundIdentifier(name);
                    }
                }
                None
            }
            Expr::BinaryOp { left, op: BinaryOperator::PGCustomBinaryOperator(name), right } => {
                named_builtin(name).map(|op| {
                    let left = Box::new(grouped(std::mem::replace(&mut **left, placeholder())));
                    let right = Box::new(grouped(std::mem::replace(&mut **right, placeholder())));
                    Expr::Nested(Box::new(Expr::BinaryOp { left, op, right }))
                })
            }
            Expr::Function(f) => {
                let two_arguments = matches!(&f.args, FunctionArguments::List(l) if l.args.len() == 2);
                if let [ObjectNamePart::Identifier(id)] = f.name.0.as_mut_slice() {
                    if id.quote_style.is_none() && id.value.eq_ignore_ascii_case("ceiling") {
                        *id = Ident::new("ceil");
                    } else if id.quote_style == Some('"') && id.value == "position" && two_arguments {
                        *id = Ident::new("strpos");
                    }
                }
                row_fields(f).map(Expr::Tuple)
            }
            _ => None,
        };
        if let Some(new) = new {
            *e = new;
        }
        ControlFlow::Continue(())
    }
}

/// The fields of `f` where it is the row constructor `ROW(e1, .., en)` with two fields or more:
/// the keyword unquoted and unqualified, and plain expressions for arguments.
///
/// `ROW(a, b)` is the row `(a, b)` is, by Postgres's grammar, and sqlparser reads the first as a
/// call of a function named `ROW` and the second as a tuple. A call nobody declared is lowered as
/// an uninterpreted scalar, and a row is no scalar: `ROW(a, b) IS NULL` holds where every field is
/// NULL and `IS NOT NULL` where none is, so over `(1, NULL)` both are false, and the provers proved
/// one the negation of the other (#323). As a tuple the row takes the arms the lowering has for
/// one, `=`, `<>` and `IN` field by field, and is refused everywhere else, a null test included.
///
/// Not `ROW(a)` or `ROW()`: a tuple of one is a parenthesised expression to every reader of the
/// tree. Nor `ROW(t.*)`, nor a quoted `"row"(..)`, which is a function of the schema's. Each stays
/// a call, which `lower` refuses by its name.
///
/// And not a `ROW(..)` that is the operand of a cast, `md5(ROW(a, b)::text)`: see
/// [`ROW_UNDER_CAST`].
fn row_fields(f: &Function) -> Option<Vec<Expr>> {
    let [ObjectNamePart::Identifier(id)] = f.name.0.as_slice() else { return None };
    if id.quote_style.is_some() || !id.value.eq_ignore_ascii_case("row") {
        return None;
    }
    if f.uses_odbc_syntax
        || f.filter.is_some()
        || f.over.is_some()
        || f.null_treatment.is_some()
        || !f.within_group.is_empty()
        || !matches!(f.parameters, FunctionArguments::None)
    {
        return None;
    }
    let FunctionArguments::List(FunctionArgumentList { duplicate_treatment: None, args, clauses }) = &f.args else {
        return None;
    };
    if !clauses.is_empty() || args.len() < 2 {
        return None;
    }
    args.iter()
        .map(|a| match a {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(e)) => Some(e.clone()),
            _ => None,
        })
        .collect()
}

/// The name a `ROW(e1, .., en)` is given where it is the operand of a cast, `ROW(a, b)::text`.
///
/// Nothing reads such a row as a row. The cast takes it whole and gives a value of its own type,
/// and what the row adds to that is a function of its fields: equal fields, equal text. So it is
/// lowered as the uninterpreted function of its fields a `ROW(..)` call always was, and the cast
/// over it as any cast over a value of a type the frontend does not know, which
/// [`crate::equality`] lets through only where it can say nothing two equal values would differ
/// by. A null test of the cast's result is a text's: `ROW(a, b)::text` is never the row.
///
/// The name begins with the prefix the frontend reserves for itself, so no call of the input's
/// can be taken for it (`lower::refuse_reserved_identifiers`). A cast to a row type of the DDL's
/// is refused whatever its operand (`lower::row_typed_cast`).
const ROW_UNDER_CAST: &str = "__sqleq_row";

/// `expr::data_type`, in the spelling Postgres users write, so a desugared literal renders like the
/// cast a hand-written side would have.
fn cast(expr: Expr, data_type: DataType) -> Expr {
    Expr::Cast { kind: CastKind::DoubleColon, expr: Box::new(expr), data_type, format: None }
}

/// A throwaway value to leave behind while a node is being moved out. Every one written is
/// overwritten before the function returns.
fn placeholder() -> Expr {
    Expr::Identifier(Ident::new(""))
}

/// Rewrite the constructs the prover has no meaning for into uninterpreted function calls.
///
/// ```text
/// payload ->> 'id'      becomes   q_str_jsonx(payload, 'id')
/// tags @> ARRAY['x']    becomes   q_bool_contains(tags, ARRAY['x'])
/// name !~ '^a'          becomes   NOT q_bool_rematch(name, '^a')
/// ts AT TIME ZONE 'utc' becomes   q_op_attz(ts, 'utc')
/// now()                 becomes   q_op_now(0)
/// ```
///
/// Three kinds of thing end up here, and they arrive by three different routes rather than because
/// they have anything in common: infix operators ([`demoted`]), a keyword-spelled binary function
/// (`AT TIME ZONE`), and the nullary clocks ([`CLOCKS`]). What they share is the treatment.
///
/// The prover's IR has no JSON type and no regex engine, so these operators cannot be modelled
/// concretely at all. What can be modelled is *less* than the operator: a function symbol with no
/// axioms beyond `equal arguments give equal results`. That is the classic abstraction, and it is
/// sound in one direction only — which happens to be the direction that matters. If the two IRs are
/// equivalent under **every** interpretation of the new symbol, they are equivalent under the real
/// one too, so a proof still transfers to the original pair. What is lost is proofs that need the
/// operator's actual behaviour, and a lost proof is a refusal rather than a wrong answer.
///
/// The name is what carries the return type downstream: [`infer`][crate::infer] reads the `q_int_` /
/// `q_str_` / `q_bool_` / `q_op_` prefix off it and [`casts`][crate::casts] synthesizes the matching
/// declaration. So this rewrite is also the only place that decides what type `->>` has, and the
/// answer is Postgres's: `text`.
///
/// # Preconditions
///
/// **The construct has to be a function of its arguments.** Every operator below is: they read their
/// operands and nothing else — no clock, no sequence, no session state. The one group here that does
/// read outside its arguments is [`CLOCKS`], which carries the extra argument this precondition would
/// otherwise deny it: a statement-stable clock has no arguments to be a function *of*, so what makes
/// it demotable is that it holds one value for the whole execution. The per-call-varying ones have no
/// such argument available and are refused outright in [`lower`][crate::lower] rather than demoted.
///
/// **The two sides of the pair have to get the same symbol for the same operator.** They do — the
/// mapping is a constant table keyed on the operator, not on anything about the query. Were it
/// query-dependent, two spellings of the same operator would become two unrelated symbols and the
/// abstraction would stop being conservative in the safe direction. The one input the mapping reads
/// besides the operator is a literal path under `#>` and `#>>` (below), and what it reads there is
/// the value Postgres reads, so one path gets one term whichever side spells it.
///
/// # Three places where the mapping says more than the minimum
///
/// **`<@` is `@>` with its arguments swapped.** They are the same containment relation read in the two
/// directions, so giving them one symbol lets the prover see `a @> b` and `b <@ a` as the same thing
/// rather than as two opaque calls. Likewise `!~` becomes a negated `~` instead of a symbol of its
/// own: in Postgres `x !~ p` *is* `NOT (x ~ p)`, nulls included, since both sides are `NULL` when
/// either operand is and `NOT NULL` is `NULL`.
///
/// **`#>` over a literal path is the extraction function, written as an operator.** Postgres
/// implements `j #> p` as `jsonb_extract_path(j, VARIADIC p)`, and `#>>` as
/// `jsonb_extract_path_text` (on `json`, as the `json_` forms, which share their symbols). So where
/// the path is a literal whose elements [`path_elements`] can read, the operator becomes the call
/// the function's spelling becomes: `j #> '{a,b}'` and `jsonb_extract_path(j, 'a', 'b')` are one
/// term, `q_op_jsonpath_elems(j, 'a', 'b')`. Every other path keeps `#>`'s own symbol, which costs
/// the proof and nothing else.
///
/// **`|`, `#`, `<<` and the rest of the bitwise family are left refused.** `|` is bitwise-or on
/// integers, union on `tsquery`, and something else again on `inet`; a single symbol for it would be
/// fine, but the return type the prefix has to commit to would be a guess, and there are 3 such rows.
pub fn demote_operators(statements: &mut [Statement]) {
    let mut demote = Demote;
    for st in statements {
        let _ = st.visit(&mut demote);
    }
}

/// The uninterpreted call an operator becomes: its name, whether the operands are swapped, and
/// whether the result is negated. `None` for every operator lowered natively or left refused.
fn demoted(op: &BinaryOperator) -> Option<(&'static str, bool, bool)> {
    use BinaryOperator::*;
    Some(match op {
        // `->` and `#>` yield json/jsonb, which has no counterpart in the prover's five types, so
        // the opaque sort it is; `->>` and `#>>` yield text. `->` looks up one key (or one array
        // index) and `#>` follows a path, so they are two operations with two symbols: over
        // `{"a": "x"}`, `j ->> '{a}'` looks for the key `{a}` and finds nothing, while `j #>> '{a}'`
        // follows the path `[a]` to `x`. A `#>` or `#>>` whose path [`literal_path`] reads is
        // rewritten before this table is asked, so these two are the symbols of every other path.
        Arrow => ("q_op_jsonx", false, false),
        LongArrow => ("q_str_jsonx", false, false),
        HashArrow => ("q_op_jsonpath", false, false),
        HashLongArrow => ("q_str_jsonpath", false, false),
        // Containment, in both directions off one symbol.
        AtArrow => ("q_bool_contains", false, false),
        ArrowAt => ("q_bool_contains", true, false),
        // `@@` is the text-search match and the jsonpath predicate check; both are boolean.
        AtAt => ("q_bool_atat", false, false),
        // `&&` is overlap, on arrays and on ranges alike.
        PGOverlap => ("q_bool_overlap", false, false),
        PGRegexMatch => ("q_bool_rematch", false, false),
        PGRegexNotMatch => ("q_bool_rematch", false, true),
        PGRegexIMatch => ("q_bool_reimatch", false, false),
        PGRegexNotIMatch => ("q_bool_reimatch", false, true),
        _ => return None,
    })
}

/// The clocks that hold still for the duration of one query, and the symbol each becomes.
///
/// The precondition is stability *within a single execution*, not across statements: the prover asks
/// whether two queries agree for every database state, the clock is part of that state, and a
/// constant symbol shared by both sides asks exactly that. `clock_timestamp()` and `random()` fail the
/// test — they move during one query — and stay refused by [`lower`][crate::lower]'s
/// `VOLATILE_FUNCTIONS`, which is why they are absent here.
///
/// Spellings share a symbol only where Postgres makes them the same value. `now()`,
/// `current_timestamp` and `transaction_timestamp()` are one value under three names and are unified;
/// everything else gets its own. That is not fussiness: the preprocessor folds `current_date` into the
/// same `q_int_now` as `current_timestamp`, which asserts that a date equals a timestamp, so a pair
/// rewriting one into the other would come out provably equivalent. A distinct symbol can only ever
/// cost a proof; a shared one can manufacture one.
///
/// The type is opaque rather than the preprocessor's `q_int_`. Calling a timestamp an integer hands
/// the prover integer arithmetic and a total order over it — the assumption [`lower`][crate::lower]'s
/// `UNDECLARED_RET` documents at length and declines.
const CLOCKS: [(&str, &str); 7] = [
    ("NOW", "q_op_now"),
    ("CURRENT_TIMESTAMP", "q_op_now"),
    ("TRANSACTION_TIMESTAMP", "q_op_now"),
    ("STATEMENT_TIMESTAMP", "q_op_stmt_ts"),
    ("LOCALTIMESTAMP", "q_op_localts"),
    ("CURRENT_DATE", "q_op_curdate"),
    ("CURRENT_TIME", "q_op_curtime"),
];

/// The JSON extraction *functions*, and the symbol each becomes.
///
/// `json_extract_path(p, 'a', 'b')` follows the path `[a, b]`, as `p #> '{a,b}'` does, and the
/// `_text` forms do the same and yield `text`. Each gets a symbol of its own, `q_op_jsonpath_elems`
/// or `q_str_jsonpath_elems`, apart from both operators':
///
/// * not `->`'s, though with one path element the two agree on an object: over the array `[5]`,
///   `jsonb_extract_path(j, '0')` follows the path to `5` and `j -> '0'` looks for a key and finds
///   NULL;
/// * not `#>`'s, though they are one operation, because their arguments are spelled differently:
///   `#>` takes the path as one array, the function as one text argument per element. With one
///   symbol, `j #> '{a}'` and `jsonb_extract_path(j, '{a}')` would be one term, and the first follows
///   `[a]` while the second follows `["{a}"]`. The two spellings meet only where `#>`'s path is a
///   literal [`literal_path`] reads: it is then passed as its elements, one argument each, and
///   `j #> '{a}'` becomes the term `jsonb_extract_path(j, 'a')` becomes.
///
/// The return type follows Postgres, so the split is the same one the operators make: the `_text`
/// forms yield `text` and take `q_str_`, the rest yield `json`/`jsonb` and take `q_op_`.
///
/// Only Postgres's own names are here. A `json_extract` or a `json_extract_scalar` is another
/// dialect's function, which reads a JSONPath string, and Postgres has no function of that name; it
/// lowers as any other function nobody declared.
const JSON_FNS: [(&str, &str); 4] = [
    ("JSON_EXTRACT_PATH", "q_op_jsonpath_elems"),
    ("JSONB_EXTRACT_PATH", "q_op_jsonpath_elems"),
    ("JSON_EXTRACT_PATH_TEXT", "q_str_jsonpath_elems"),
    ("JSONB_EXTRACT_PATH_TEXT", "q_str_jsonpath_elems"),
];

/// The symbol a JSON extraction call becomes, if `f` is one.
///
/// Matched on the bare, unqualified name, as [`clock_symbol`] is and for the same reason: a qualified
/// `myschema.json_extract_path` is somebody's own function and means nothing to us. Every modifier a call
/// can carry disqualifies it too — `OVER`, `FILTER`, `DISTINCT`, an `ORDER BY`, a named or wildcard
/// argument. None of them is meaningful on these functions, so one appearing means the call is not
/// what the name suggests, and leaving it alone costs a proof where rewriting it would risk a wrong
/// one.
fn json_fn_symbol(f: &Function) -> Option<&'static str> {
    let [part] = &f.name.0[..] else { return None };
    let name = part.as_ident()?.value.to_uppercase();
    if f.over.is_some() || f.filter.is_some() || f.null_treatment.is_some() {
        return None;
    }
    let FunctionArguments::List(l) = &f.args else { return None };
    // At least two: these all read a document and one or more path elements, and the path is variadic
    // (`json_extract_path(p, 'a', 'b')`), so the arity is preserved rather than fixed at two.
    if l.args.len() < 2 || !l.clauses.is_empty() || l.duplicate_treatment.is_some() {
        return None;
    }
    if !l.args.iter().all(|a| matches!(a, FunctionArg::Unnamed(FunctionArgExpr::Expr(_)))) {
        return None;
    }
    JSON_FNS.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

/// The symbol `#>` or `#>>` becomes over a literal path: the one [`JSON_FNS`] gives the function
/// Postgres implements the operator with (`pg_operator.oprcode`), `jsonb_extract_path` for `#>` and
/// `jsonb_extract_path_text` for `#>>`. On `json` the operators are the `json_` functions, which
/// share those symbols. `None` for every other operator, `->` and `->>` included: they look up one
/// key or one array index, not a path.
fn path_operator_symbol(op: &BinaryOperator) -> Option<&'static str> {
    let name = match op {
        BinaryOperator::HashArrow => "JSONB_EXTRACT_PATH",
        BinaryOperator::HashLongArrow => "JSONB_EXTRACT_PATH_TEXT",
        _ => return None,
    };
    JSON_FNS.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

/// The elements of a path operand, as the string literals the function's spelling passes them as, if
/// the operand is a plain string literal [`path_elements`] reads. Parentheses are looked through,
/// since they change nothing. Every other path keeps the operator's own symbol: a parameter or a
/// column, whose value is not known here; a cast or an `ARRAY[..]`, which are paths too but are not
/// read here; and a string spelled other than `'..'` (`E'..'`, `U&'..'`, `$$..$$`), which sqlparser
/// keeps apart and which is not read here either.
fn literal_path(e: &Expr) -> Option<Vec<Expr>> {
    let mut e = e;
    while let Expr::Nested(inner) = e {
        e = inner;
    }
    let Expr::Value(v) = e else { return None };
    let Value::SingleQuotedString(s) = &v.value else { return None };
    let elements = path_elements(s)?;
    Some(elements.into_iter().map(|x| Expr::Value(Value::SingleQuotedString(x).into())).collect())
}

/// The elements of a `text[]` literal, as Postgres's `array_in` reads them, if the literal is in the
/// one grammar read here; `None` otherwise.
///
/// ```text
/// path     = '{' element (',' element)* '}'
/// element  = [A-Za-z0-9_-]+        unquoted, and not NULL in any case
///          | '"' [^"\]* '"'        quoted, with no backslash
/// ```
///
/// Within it, `array_in` reads each element as exactly its characters: an unquoted element has
/// nothing in it to trim, unescape or read as NULL, and a quoted one is the characters between its
/// quotes, a `,`, a brace or a space included (`'{"a,b"}'` is the one element `a,b`). So the elements
/// returned are the array's, in order, and `j #> '{a,"b c"}'` is `jsonb_extract_path(j, 'a', 'b c')`
/// on every document, a NULL one included: the operator calls that function with that array.
///
/// Everything outside the grammar is left alone, which costs the proof between the two spellings and
/// nothing else. Reading these right would take more of `array_in` than the grammar models, and
/// reading them as their characters would be wrong:
///
/// * an unquoted `NULL`, in any case, is the SQL NULL element, not the string: `'{a,NULL}'` makes
///   the result NULL, where `jsonb_extract_path(j, 'a', 'NULL')` looks up the key `NULL`. A quoted
///   `"NULL"` is the string, and is read;
/// * a backslash escapes the character after it, inside quotes and out (`'{a\,b}'` is the one element
///   `a,b`). It is also what the string lexer would read first under
///   `standard_conforming_strings = off`, so a literal without one means the same under either;
/// * `'{}'` is the empty path, which yields the document itself and has no spelling as a call
///   (`jsonb_extract_path(j)` does not resolve);
/// * a nested `{` makes an array of more than one dimension, which the function reads flattened, a
///   leading `[1:2]=` gives it bounds, and the whitespace around an element is trimmed. Postgres reads
///   each as the elements one would guess, and none of them is needed to meet the call;
/// * an empty element, a stray quote or brace, or an unquoted character outside the class, which
///   Postgres rejects or reads by rules the grammar does not model.
fn path_elements(literal: &str) -> Option<Vec<String>> {
    let unquoted = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let mut rest = literal.strip_prefix('{')?.strip_suffix('}')?;
    let mut elements = Vec::new();
    loop {
        let (element, after) = match rest.strip_prefix('"') {
            Some(quoted) => {
                let end = quoted.find(['"', '\\'])?;
                if !quoted[end..].starts_with('"') {
                    return None;
                }
                (&quoted[..end], &quoted[end + 1..])
            }
            None => {
                let end = rest.find(|c: char| !unquoted(c)).unwrap_or(rest.len());
                let word = &rest[..end];
                if word.is_empty() || word.eq_ignore_ascii_case("null") {
                    return None;
                }
                (word, &rest[end..])
            }
        };
        elements.push(element.to_string());
        if after.is_empty() {
            return Some(elements);
        }
        rest = after.strip_prefix(',')?;
    }
}

/// Move the positional arguments out of a call, leaving placeholders behind.
///
/// Only ever called after [`json_fn_symbol`] has established that every argument is positional, so
/// the filter drops nothing.
fn take_positional_args(f: &mut Function) -> Vec<Expr> {
    let FunctionArguments::List(l) = &mut f.args else { return Vec::new() };
    l.args
        .iter_mut()
        .filter_map(|a| match a {
            FunctionArg::Unnamed(FunctionArgExpr::Expr(x)) => {
                Some(core::mem::replace(x, placeholder()))
            }
            _ => None,
        })
        .collect()
}

/// The symbol a nullary clock call becomes, if `f` is one.
///
/// Matched on the bare, unqualified name with no arguments: `now(x)` is somebody's own function, and
/// a qualified `myschema.now()` may be too.
fn clock_symbol(f: &Function) -> Option<&'static str> {
    let [part] = &f.name.0[..] else { return None };
    let name = part.as_ident()?.value.to_uppercase();
    // Both spellings reach here: `CURRENT_TIMESTAMP` parses with no argument list at all, `now()`
    // with an empty one. Anything carrying real arguments, a `FILTER` or an `OVER` is not the
    // constant.
    let nullary = match &f.args {
        FunctionArguments::None => true,
        FunctionArguments::List(l) => l.args.is_empty() && l.clauses.is_empty(),
        FunctionArguments::Subquery(_) => false,
    };
    if !nullary || f.over.is_some() || f.filter.is_some() {
        return None;
    }
    CLOCKS.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
}

struct Demote;

impl VisitorMut for Demote {
    type Break = ();

    /// Post-order, so an operator nested in another operator's operand is already a call by the time
    /// the outer one is rewritten.
    fn post_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        // `x AT TIME ZONE z` is an ordinary deterministic function of both operands; the only reason
        // it is not already a call is that the grammar gives it a keyword spelling.
        if let Expr::AtTimeZone { timestamp, time_zone } = e {
            let a = core::mem::replace(&mut **timestamp, placeholder());
            let b = core::mem::replace(&mut **time_zone, placeholder());
            *e = call2("q_op_attz", a, b);
            return ControlFlow::Continue(());
        }
        // A clock is nullary and the prover's declaration DSL has no zero-argument form, so it becomes
        // a call on a filler literal. Collapsing every occurrence onto one constant is the point
        // rather than a cost: within one query these really are one value.
        if let Expr::Function(f) = e {
            if let Some(sym) = clock_symbol(f) {
                *e = call1(sym, Expr::Value(number_zero()));
                return ControlFlow::Continue(());
            }
            // The call spelling of an extraction operator, onto the symbol the operator gets over a
            // literal path. Arity is carried through: the path argument is variadic.
            if let Some(sym) = json_fn_symbol(f) {
                let args = take_positional_args(f);
                *e = calln(sym, args);
                return ControlFlow::Continue(());
            }
        }
        let Expr::BinaryOp { left, op, right } = e else {
            return ControlFlow::Continue(());
        };
        // The operator spelling of an extraction over a literal path, as the call it is: the document,
        // then one text argument per element, as the function's spelling passes them.
        if let (Some(sym), Some(elements)) = (path_operator_symbol(op), literal_path(right)) {
            let doc = core::mem::replace(&mut **left, placeholder());
            *e = calln(sym, std::iter::once(doc).chain(elements).collect());
            return ControlFlow::Continue(());
        }
        let Some((name, swap, negate)) = demoted(op) else {
            return ControlFlow::Continue(());
        };
        let mut a = core::mem::replace(&mut **left, placeholder());
        let mut b = core::mem::replace(&mut **right, placeholder());
        if swap {
            core::mem::swap(&mut a, &mut b);
        }
        let call = call2(name, a, b);
        *e = if negate {
            Expr::UnaryOp { op: UnaryOperator::Not, expr: Box::new(call) }
        } else {
            call
        };
        ControlFlow::Continue(())
    }
}

/// `name(a, b)`, in the shape sqlparser would have parsed such a call into.
fn call2(name: &str, a: Expr, b: Expr) -> Expr {
    calln(name, vec![a, b])
}

/// `name(a)` — the shape a nullary construct takes once it has been given its filler argument.
fn call1(name: &str, a: Expr) -> Expr {
    calln(name, vec![a])
}

/// The integer `0`, which is only ever a placeholder: it stands in the argument list of a symbol that
/// really takes none, because the prover's declaration DSL cannot spell a zero-argument function.
fn number_zero() -> sqlparser::ast::ValueWithSpan {
    sqlparser::ast::Value::Number("0".into(), false).into()
}

fn calln(name: &str, args: Vec<Expr>) -> Expr {
    Expr::Function(Function {
        name: ObjectName(vec![ObjectNamePart::Identifier(Ident::new(name))]),
        uses_odbc_syntax: false,
        parameters: FunctionArguments::None,
        args: FunctionArguments::List(FunctionArgumentList {
            duplicate_treatment: None,
            args: args
                .into_iter()
                .map(|x| FunctionArg::Unnamed(FunctionArgExpr::Expr(x)))
                .collect(),
            clauses: Vec::new(),
        }),
        filter: None,
        null_treatment: None,
        over: None,
        within_group: Vec::new(),
    })
}

/// Drop the `DISTINCT` from the top `SELECT` of an `IN` or `EXISTS` subquery.
///
/// `x IN (SELECT DISTINCT e …)` ≡ `x IN (SELECT e …)`, and likewise for `EXISTS`: membership and
/// existence are questions about a *set*, so the duplicates the `DISTINCT` removes were never
/// visible to the answer. Removing it shrinks the relation the prover has to reason about, which is
/// the point — a `DISTINCT` is a grouping in the IR, and one fewer grouping is one fewer thing to
/// discharge.
///
/// Only that position. A top-level `DISTINCT`, or one on a derived table, is observable and is left
/// alone.
///
/// # Preconditions
///
/// Two, and each has a counterexample rather than a caveat.
///
/// **No row slice on the subquery.** `LIMIT`/`OFFSET`/`FETCH` is applied *after* the `DISTINCT`, so
/// it does see the multiplicity that was removed. Over `t = {1, 1, 2}`:
///
/// ```text
/// IN (SELECT DISTINCT e FROM t ORDER BY e LIMIT 2)   -- {1, 2}
/// IN (SELECT e FROM t ORDER BY e LIMIT 2)            -- {1}
/// ```
///
/// **Not `DISTINCT ON`.** It is spelled like a modifier of `DISTINCT` and is a different operator:
/// it keeps one row per key and drops the rest, so it removes *values*, not copies of them. Over
/// `t = {(1,10), (1,20)}`, `20 IN (SELECT DISTINCT ON (a) b FROM t ORDER BY a, b)` is false while
/// `20 IN (SELECT b FROM t)` is true.
///
/// Both guards are uniform over `IN` and `EXISTS`, though under `EXISTS` both are provably harmless
/// — non-emptiness survives de-duplication, and `DISTINCT ON` of a non-empty relation is non-empty.
/// A bare `OFFSET` under `EXISTS` is *not* harmless, so the carve-out would have to be partial, and
/// half an exemption is worth less than a rule that reads in one line.
///
/// Both guards are also per-subquery: one blocked subquery does not freeze its siblings. That is
/// safe in a way the `ORDER BY` strip is not — a slice nested deeper runs *before* anything at this
/// level, so it cannot see the multiplicity removed here.
pub fn strip_in_exists_distinct(statements: &mut [Statement]) {
    let mut strip = Strip;
    for st in statements {
        let _ = st.visit(&mut strip);
    }
}

struct Strip;

impl VisitorMut for Strip {
    type Break = ();

    fn post_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        let subquery = match e {
            Expr::In { target: InTarget::Subquery(subquery), .. } | Expr::Exists { subquery, .. } => &mut **subquery,
            _ => return ControlFlow::Continue(()),
        };
        // The slice lives on the `Query`, not on the `SELECT`, and `FETCH FIRST n ROWS ONLY` is a
        // third field rather than a spelling of `LIMIT` — so all three have to be checked.
        if subquery.limit_clause.is_some() || subquery.fetch.is_some() {
            return ControlFlow::Continue(());
        }
        if let SetExpr::Select(select) = &mut *subquery.body {
            // `Distinct::On` is the one that drops rows; `Distinct::All` is an explicit `ALL`, which
            // is not a `DISTINCT` to remove in the first place.
            if matches!(select.distinct, Some(Distinct::Distinct)) {
                select.distinct = None;
            }
        }
        ControlFlow::Continue(())
    }
}

/// `x IN (SELECT unnest(A))` -> `x = ANY(A)`, in filter position only.
///
/// The two are the same optimization written two ways, and it turns up in the wild as exactly that
/// pair: one side spells `col = ANY($1)`, the other `col IN (SELECT unnest($1))`. The first lowers
/// today ([`lower_quantified`][crate::lower]'s uninterpreted arm); the second refuses, because
/// `unnest` is set-returning and lowering it as a scalar would understate the cardinality. Neither
/// side can be proved against a refusal, so every such pair was undecided for a syntactic reason.
///
/// # Why this needs a polarity guard
///
/// After the rewrite both spellings lower to the *same* uninterpreted boolean symbol `= ANY`. That is
/// an assertion that they denote the same function, and strictly they do not:
///
/// ```text
/// x = ANY(NULL::int[])                  -- NULL
/// x IN (SELECT unnest(NULL::int[]))     -- FALSE: unnest of NULL yields zero rows
/// ```
///
/// (Only a NULL *array* diverges. NULL array *elements* agree — both give NULL or TRUE — and a
/// multidimensional array agrees too, since `unnest` flattens and `= ANY` searches all elements.)
///
/// NULL and FALSE are indistinguishable wherever the only question asked is "is this TRUE", which is
/// exactly what a filter asks. So the rewrite is confined to `WHERE`, `HAVING` and join `ON`, and
/// within one of those it descends only through `AND`, `OR` and parentheses. The claim, for `E` built
/// from a hole using only those three:
///
/// > `E[NULL]` is TRUE iff `E[FALSE]` is TRUE.
///
/// Induction on `E`. For the bare hole, neither NULL nor FALSE is TRUE. `A AND B` is TRUE iff both
/// operands are and `A OR B` iff either is; the operand not containing the hole is unchanged, so the
/// hypothesis carries. A join `ON` counts as a filter even on an outer join: a row whose `ON` is not
/// TRUE is null-extended, and NULL and FALSE are both not TRUE.
///
/// Every excluded context is excluded because it breaks that step. `NOT FALSE` is TRUE while
/// `NOT NULL` is not; `FALSE IS NULL` is FALSE while `NULL IS NULL` is TRUE; a projection, a
/// `CASE` result and a boolean aggregate all report the value itself rather than testing it.
///
/// Two conditions an expression itself tests are such positions too, by the same argument and
/// wherever the expression stands: the condition of a `WHEN` in a `CASE` with no operand, since
/// NULL and FALSE both leave the branch untaken, and the `FILTER (WHERE ..)` of an aggregate, since
/// a row is given to the aggregate only where the condition is TRUE. Both are read
/// ([`each_tested_leaf`]). The first is what [`dml::reduce`][crate::dml] turns an `UPDATE`'s
/// `WHERE` into, and an `UPDATE`'s predicate is a filter as a `DELETE`'s is. Every such position
/// is walked by one function ([`each_truth_leaf`]), which [`crate::unnest`] walks them with as
/// well.
///
/// Runs after [`strip_in_exists_distinct`], which will already have removed a bare `DISTINCT` from
/// the subquery. `Distinct::Distinct` is accepted here anyway so the two passes are order-independent
/// -- de-duplicating a bag before `IN` is invisible, and the only case the earlier pass declines is a
/// subquery with a row slice, which this one rejects outright.
///
/// `x = ANY (SELECT unnest(A))` is `x IN (SELECT unnest(A))` under another spelling, and is rewritten
/// in the same positions by the same argument.
///
/// # Everywhere else: the rows as one array (#315)
///
/// What the filter rewrite leaves, and every quantified comparison over the other element functions
/// ([`ELEMENT_FUNCTIONS`]), is read exactly, in any position:
///
/// ```text
/// x IN (SELECT jsonb_array_elements(j) ->> $1)       x = ANY(q_op_srf_jsonb_array_elements_jsonx_text(j, $1))
/// x NOT IN (SELECT unnest(a))                        NOT x = ANY(q_op_srf_unnest(a))
/// x <> ALL (SELECT unnest(a))                        NOT x = ANY(q_op_srf_unnest(a))
/// x = ANY (SELECT jsonb_array_elements_text(j))      x = ANY(q_op_srf_jsonb_array_elements_text(j))
/// ```
///
/// The symbol stands for `ARRAY(SELECT ..)` of the same subquery, and the two are one predicate, all
/// three truth values included: `IN (subquery)` is `= ANY (subquery)`, and quantifying over the rows
/// of a one-column subquery is quantifying over the elements of the array `ARRAY(subquery)`
/// collects them into. The two negative spellings are that comparison under a `NOT`: Postgres reads
/// `x NOT IN (..)` as `NOT (x = ANY (..))`, and `x <> ALL (..)`, true where every `x <> e` is, is
/// the same value, `<>` being the negation of `=`. Written as one term, `x NOT IN (..)`,
/// `NOT x IN (..)` and `x <> ALL (..)` over one subquery are one plan.
///
/// That array is never NULL (no rows give `{}`), so no polarity is involved, and its elements are
/// scalars, so `ANY` ranges over them and not over the leaves of something nested.
///
/// `ARRAY(SELECT f(A))` is a function of `A`: the subquery has no `FROM`, so it reads nothing else,
/// and every function on the list is immutable. The operator a projection applies to the call
/// (`->`, `->>`, as [`demote_operators`] has named it by now) is part of the symbol's name, and its
/// other operand a second argument, so two spellings share a symbol exactly where they are one
/// expression. The symbol is uninterpreted: the provers take it for any function of its arguments,
/// the real one among them. It is not `= ANY(A)`'s operand, so `x IN (SELECT unnest(A))` outside a
/// filter and `x = ANY(A)` stay two terms, as they are two values over a NULL `A`.
///
/// Not read: a subquery with a `FROM` (the function runs once per row of it), `EXISTS`, which asks
/// whether the function returned a row and not what it returned, and a projection that is anything
/// but the call or one `->`/`->>` over it.
///
/// # What leaves the subquery must be the same expression outside it
///
/// Both readings discard the subquery and keep `A` (and the operand of `->`/`->>`), which from then
/// on stands in the query around it. A column, a parameter and a subquery read the same there. An
/// aggregate and a window function do not: with no column of an enclosing query in its arguments,
/// Postgres computes one over the rows of the query it is written in, and here that is the one row
/// of a `SELECT` with no `FROM`. An `A` that holds either is left where it is, and the pair keeps
/// its refusal ([`stays_what_it_is_outside`]). `fns` is the input's declared functions, for the
/// aggregates among them.
pub fn unnest_in_to_any(statements: &mut [Statement], fns: &HashMap<String, FnDecl>) {
    let mut v = UnnestInToAny { fns };
    for st in statements {
        let _ = st.visit(&mut v);
    }
}

/// The functions the input declared: [`stays_what_it_is_outside`] asks which are aggregates.
struct UnnestInToAny<'a> {
    fns: &'a HashMap<String, FnDecl>,
}

impl VisitorMut for UnnestInToAny<'_> {
    type Break = ();

    /// The visitor is used only to *reach* every [`Query`] in the tree, including those nested in
    /// expressions. The descent into filter positions is hand-written below, because the derived
    /// walk visits every expression regardless of the polarity it sits in.
    fn pre_visit_query(&mut self, q: &mut Query) -> ControlFlow<Self::Break> {
        rewrite_filters(&mut q.body, self.fns);
        ControlFlow::Continue(())
    }

    /// The exact reading, wherever the expression stands. A query's filters were rewritten when the
    /// walk entered it, before it reached any expression of that query, so what arrives here is
    /// what that rewrite left.
    fn pre_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        // The conditions `e` tests first, as a query's filters are: the walk reaches a
        // condition's own expressions after this, with what the filter reading left.
        each_tested_leaf(e, &mut |leaf| rewrite_truth_leaf(leaf, self.fns));
        rewrite_quantified_srf(e, self.fns);
        ControlFlow::Continue(())
    }
}

/// The set-returning functions whose rows are the elements of their one argument, in order: what
/// [`rewrite_quantified_srf`] reads as an array. All five are immutable.
const ELEMENT_FUNCTIONS: [&str; 5] =
    ["unnest", "jsonb_array_elements", "jsonb_array_elements_text", "json_array_elements", "json_array_elements_text"];

/// `x IN (SELECT f(A))` and `x = ANY (SELECT f(A))` as `= ANY` over the array of the subquery's
/// rows, and their negations `NOT IN` and `<> ALL` as that under a `NOT`. See [`unnest_in_to_any`].
fn rewrite_quantified_srf(e: &mut Expr, fns: &HashMap<String, FnDecl>) {
    let (left, subquery, negated) = match e {
        Expr::In { expr, target: InTarget::Subquery(q), negated, global: false } => (expr, &**q, *negated),
        Expr::AnyOp { left, compare_op: BinaryOperator::Eq, right, .. } => match subquery_operand(right) {
            Some(q) => (left, q, false),
            None => return,
        },
        Expr::AllOp { left, compare_op: BinaryOperator::NotEq, right } => match subquery_operand(right) {
            Some(q) => (left, q, true),
            None => return,
        },
        _ => return,
    };
    // One column on the right, so one value on the left.
    if matches!(unnested(left), Expr::Tuple(_)) {
        return;
    }
    let Some(array) = srf_array(subquery, fns) else { return };
    let (left, right) = (left.clone(), Box::new(array));
    let any = Expr::AnyOp { left, compare_op: BinaryOperator::Eq, right, is_some: false };
    *e = if negated { Expr::UnaryOp { op: UnaryOperator::Not, expr: Box::new(any) } } else { any };
}

/// `e` without the parentheses around it.
fn unnested(e: &Expr) -> &Expr {
    let mut e = e;
    while let Expr::Nested(inner) = e {
        e = inner;
    }
    e
}

/// The subquery a quantified comparison ranges over, if its operand is one.
fn subquery_operand(e: &Expr) -> Option<&Query> {
    match unnested(e) {
        Expr::Subquery(q) => Some(q),
        _ => None,
    }
}

/// The array of the rows of a subquery that is exactly `SELECT [DISTINCT] f(A)`, or one `->` or
/// `->>` over `f(A)`, for `f` one of the [`ELEMENT_FUNCTIONS`]: a call of a symbol named after `f`
/// and the operator, over `A` and the operator's other operand.
fn srf_array(q: &Query, fns: &HashMap<String, FnDecl>) -> Option<Expr> {
    let element = |e: &Expr| -> Option<(String, Expr)> {
        let Expr::Function(f) = unnested(e) else { return None };
        let name = f.name.0.last()?.as_ident()?.value.to_lowercase();
        if !ELEMENT_FUNCTIONS.contains(&name.as_str()) {
            return None;
        }
        let arg = sole_plain_arg(f)?;
        stays_what_it_is_outside(arg, fns).then(|| (name, arg.clone()))
    };
    let proj = unnested(sole_projection(q)?);
    if let Some((name, arg)) = element(proj) {
        return Some(calln(&format!("q_op_srf_{name}"), vec![arg]));
    }
    // `f(A) -> k` and `f(A) ->> k`, which `demote_operators` has spelled as calls.
    let Expr::Function(w) = proj else { return None };
    let op = match w.name.to_string().as_str() {
        "q_op_jsonx" => "jsonx",
        "q_str_jsonx" => "jsonx_text",
        _ => return None,
    };
    let FunctionArguments::List(list) = &w.args else { return None };
    let [FunctionArg::Unnamed(FunctionArgExpr::Expr(of)), FunctionArg::Unnamed(FunctionArgExpr::Expr(key))] =
        list.args.as_slice()
    else {
        return None;
    };
    let (name, arg) = element(of)?;
    if !stays_what_it_is_outside(key, fns) {
        return None;
    }
    Some(calln(&format!("q_op_srf_{name}_{op}"), vec![arg, key.clone()]))
}

/// Apply the rewrite to every filter this set expression owns directly.
fn rewrite_filters(body: &mut SetExpr, fns: &HashMap<String, FnDecl>) {
    each_filter_leaf(body, &mut |leaf| rewrite_truth_leaf(leaf, fns));
}

/// Call `f` on each expression of the filters `body` owns directly that stands where only whether
/// it is TRUE is read ([`each_truth_leaf`]): of the `WHERE`, the `HAVING` and every join's `ON` of
/// each `SELECT` of `body`, through its set operations.
pub(crate) fn each_filter_leaf(body: &mut SetExpr, f: &mut dyn FnMut(&mut Expr)) {
    match body {
        SetExpr::Select(select) => {
            for e in [select.selection.as_mut(), select.having.as_mut()].into_iter().flatten() {
                each_truth_leaf(e, f);
            }
            select.from.iter_mut().for_each(|twj| each_join_filter_leaf(twj, f));
        }
        SetExpr::SetOperation { left, right, .. } => {
            each_filter_leaf(left, f);
            each_filter_leaf(right, f);
        }
        // `SetExpr::Query` is a `Query` and is reached by `pre_visit_query` in its own right, so
        // descending here would process it twice. Everything else owns no filter of its own.
        _ => {}
    }
}

/// The `ON` conditions of one FROM item, those of its parenthesized joins included.
fn each_join_filter_leaf(twj: &mut TableWithJoins, f: &mut dyn FnMut(&mut Expr)) {
    if let TableFactor::NestedJoin { table_with_joins, .. } = &mut twj.relation {
        each_join_filter_leaf(table_with_joins, f);
    }
    for join in &mut twj.joins {
        if let TableFactor::NestedJoin { table_with_joins, .. } = &mut join.relation {
            each_join_filter_leaf(table_with_joins, f);
        }
        if let Some(e) = join_on_mut(&mut join.join_operator) {
            each_truth_leaf(e, f);
        }
    }
}

/// The `ON` expression of a join, for the operators [`lower`][crate::lower] actually lowers.
///
/// Deliberately the same list as `join_op` there: a rewrite inside an operator that is refused later
/// is dead code, and if that list widens, this one being narrow costs a refusal and not a proof.
fn join_on_mut(op: &mut JoinOperator) -> Option<&mut Expr> {
    use JoinOperator::*;
    let c = match op {
        Join(c) | Inner(c) | Left(c) | LeftOuter(c) | Right(c) | RightOuter(c) | FullOuter(c)
        | CrossJoin(c) => c,
        _ => return None,
    };
    match c {
        JoinConstraint::On(e) => Some(e),
        _ => None,
    }
}

/// Call `f` on each expression that stands, as `e` does, where only whether a value is TRUE is
/// read: `e` itself, or the operands of its `AND`s and `OR`s, through parentheses. An `AND` is
/// TRUE exactly where both operands are and an `OR` where one is, so what an operand is where it
/// is not TRUE, FALSE or NULL, does not show above it. Anything else ends the descent: under a
/// `NOT` or an `IS NULL` the two show.
pub(crate) fn each_truth_leaf(e: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    match e {
        Expr::BinaryOp { op: BinaryOperator::And | BinaryOperator::Or, left, right } => {
            each_truth_leaf(left, f);
            each_truth_leaf(right, f);
        }
        Expr::Nested(inner) => each_truth_leaf(inner, f),
        leaf => f(leaf),
    }
}

/// [`each_truth_leaf`] over the conditions `e` itself tests, wherever `e` stands:
///
/// * the condition of each `WHEN`, where `e` is a `CASE` with no operand: a branch is taken where
///   its condition is TRUE and passed over where it is FALSE or NULL. With an operand a `WHEN`
///   holds a value to compare, and no condition;
/// * the `FILTER (WHERE ..)` of a call: the aggregate is given the rows whose condition is TRUE,
///   and neither those where it is FALSE nor those where it is NULL.
pub(crate) fn each_tested_leaf(e: &mut Expr, f: &mut dyn FnMut(&mut Expr)) {
    match e {
        Expr::Case { operand: None, conditions, .. } => {
            for when in conditions {
                each_truth_leaf(&mut when.condition, f);
            }
        }
        Expr::Function(call) => {
            if let Some(filter) = call.filter.as_mut() {
                each_truth_leaf(filter, f);
            }
        }
        _ => {}
    }
}

/// What the filter reading does to one expression that stands where only whether it is TRUE is
/// read ([`each_truth_leaf`]). See [`unnest_in_to_any`].
fn rewrite_truth_leaf(e: &mut Expr, fns: &HashMap<String, FnDecl>) {
    match e {
        Expr::In { expr, target: InTarget::Subquery(subquery), negated: false, global: false } => {
            if let Some(arg) = sole_unnest_arg(subquery, fns) {
                *e = Expr::AnyOp {
                    left: expr.clone(),
                    compare_op: BinaryOperator::Eq,
                    right: Box::new(arg.clone()),
                    is_some: false,
                };
            }
        }
        // `x = ANY (SELECT unnest(A))` is the same predicate as the `IN` above.
        Expr::AnyOp { compare_op: BinaryOperator::Eq, right, .. } => {
            if let Some(arg) = subquery_operand(right).and_then(|q| sole_unnest_arg(q, fns)) {
                **right = arg.clone();
            }
        }
        // Anything else either breaks the induction above or cannot contain a filter.
        _ => {}
    }
}

/// The argument of `X` in a subquery that is *exactly* `SELECT [DISTINCT] unnest(X)`.
///
/// Every clause is checked rather than the few that look dangerous: the rewrite discards the whole
/// query and keeps only this one expression, so any clause left unexamined is a clause silently
/// dropped. A `FROM` is the clearest case -- `IN (SELECT unnest(a) FROM t)` unnests once per row of
/// `t` -- but `WHERE`, `LIMIT`, `GROUP BY` and a set operation are each just as observable.
///
/// And the expression kept must be the same expression outside the subquery
/// ([`stays_what_it_is_outside`]).
fn sole_unnest_arg<'a>(q: &'a Query, fns: &HashMap<String, FnDecl>) -> Option<&'a Expr> {
    let Expr::Function(f) = sole_projection(q)? else { return None };
    // The *bare* name, as `lower`'s `SET_RETURNING_FUNCTIONS` check does it: `pg_catalog.unnest(x)`
    // is still unnest, and the refusal this replaces was keyed the same way.
    if !f.name.0.last()?.as_ident()?.value.eq_ignore_ascii_case("unnest") {
        return None;
    }
    sole_plain_arg(f).filter(|arg| stays_what_it_is_outside(arg, fns))
}

/// Whether `e`, written in a subquery with no `FROM`, is the same expression in the query around
/// that subquery: it holds no aggregate and no window function
/// ([`reads_a_query_level`][crate::lower]).
///
/// A column it names is one of an enclosing query either way, the subquery having no table of its
/// own, and so is a subquery it holds. An aggregate is not: Postgres computes one whose arguments
/// name no enclosing column over the rows of the query it is written in, which here is the
/// subquery's one row.
///
/// ```text
/// SELECT g FROM t GROUP BY g HAVING g IN (SELECT unnest(ARRAY[count(*)]))   -- g IN (1)
/// SELECT g FROM t GROUP BY g HAVING g = ANY (ARRAY[count(*)])               -- g = the group's count
/// ```
///
/// One whose arguments do name an enclosing column belongs to that query already and would move
/// unchanged; telling the two apart needs name resolution, which this pass has not, and nothing
/// asks for it. A call anywhere in `e` counts, one inside a subquery of its own included, where it
/// could only block more.
fn stays_what_it_is_outside(e: &Expr, fns: &HashMap<String, FnDecl>) -> bool {
    struct FindsLevelCall<'a>(&'a HashMap<String, FnDecl>);
    impl Visitor for FindsLevelCall<'_> {
        type Break = ();
        fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<Self::Break> {
            match e {
                Expr::Function(f) if reads_a_query_level(self.0, f) => ControlFlow::Break(()),
                _ => ControlFlow::Continue(()),
            }
        }
    }
    e.visit(&mut FindsLevelCall(fns)).is_continue()
}

/// The one expression a subquery projects, if the subquery is *exactly* `SELECT [DISTINCT] e`: no
/// `FROM`, no filter, no slice, nothing else. See [`sole_unnest_arg`] for why every clause is asked.
fn sole_projection(q: &Query) -> Option<&Expr> {
    if q.with.is_some()
        || q.order_by.is_some()
        || q.limit_clause.is_some()
        || q.fetch.is_some()
        || q.for_clause.is_some()
        || q.settings.is_some()
        || q.format_clause.is_some()
        || !q.locks.is_empty()
        || !q.pipe_operators.is_empty()
    {
        return None;
    }
    let SetExpr::Select(s) = &*q.body else { return None };
    // `Distinct::On` drops rows and `Distinct::All` is not a `DISTINCT`; see `strip_in_exists_distinct`.
    if !matches!(s.distinct, None | Some(Distinct::Distinct)) {
        return None;
    }
    if s.top.is_some()
        || s.into.is_some()
        || s.prewhere.is_some()
        || s.selection.is_some()
        || s.having.is_some()
        || s.qualify.is_some()
        || s.exclude.is_some()
        || s.select_modifiers.is_some()
        || s.value_table_mode.is_some()
        || !s.from.is_empty()
        || !s.lateral_views.is_empty()
        || !s.connect_by.is_empty()
        || !s.cluster_by.is_empty()
        || !s.distribute_by.is_empty()
        || !s.sort_by.is_empty()
        || !s.named_window.is_empty()
        || !s.optimizer_hints.is_empty()
    {
        return None;
    }
    match &s.group_by {
        GroupByExpr::Expressions(es, mods) if es.is_empty() && mods.is_empty() => {}
        _ => return None,
    }
    let [item] = s.projection.as_slice() else { return None };
    // An alias is not observable through `IN`, which reads the bag and not the column name.
    let (SelectItem::UnnamedExpr(proj) | SelectItem::ExprWithAlias { expr: proj, .. }) = item
    else {
        return None;
    };
    Some(proj)
}

/// The argument of a call that is nothing but a function applied to one positional argument.
pub(crate) fn sole_plain_arg(f: &Function) -> Option<&Expr> {
    if f.uses_odbc_syntax
        || f.filter.is_some()
        || f.over.is_some()
        || f.null_treatment.is_some()
        || !f.within_group.is_empty()
        || !matches!(f.parameters, FunctionArguments::None)
    {
        return None;
    }
    let FunctionArguments::List(list) = &f.args else { return None };
    if list.duplicate_treatment.is_some() || !list.clauses.is_empty() {
        return None;
    }
    // Exactly one positional argument. `unnest(a, b)` is the multi-array form, which produces a row
    // per position across both arrays and has no `= ANY` equivalent.
    let [FunctionArg::Unnamed(FunctionArgExpr::Expr(arg))] = list.args.as_slice() else {
        return None;
    };
    Some(arg)
}

/// Does this query carry a row slice of its own?
fn has_row_slice(q: &Query) -> bool {
    q.limit_clause.is_some() || q.fetch.is_some()
}

/// Whether a query's own body applies `DISTINCT ON`, which — like a row slice — makes the enclosing
/// `ORDER BY` observable rather than dead.
///
/// Recurses through set operations because a `DISTINCT ON` there is still governed by this query's
/// clause. A nested [`Query`] is *not* recursed into: it carries its own `ORDER BY` and the walkers
/// here visit it in its own right.
fn body_has_distinct_on(body: &SetExpr) -> bool {
    match body {
        SetExpr::Select(s) => matches!(s.distinct, Some(Distinct::On(_))),
        SetExpr::SetOperation { left, right, .. } => {
            body_has_distinct_on(left) || body_has_distinct_on(right)
        }
        _ => false,
    }
}

/// Push a cast over an array *literal* down onto the literal's elements.
///
/// ```text
/// ARRAY[e1, …, en]::T[]   ->   ARRAY[e1::T, …, en::T]
/// ```
///
/// ## Why this is an equivalence
///
/// A Postgres array cast is defined element-wise: `ARRAY[a,b]::bigint[]` casts `a` and `b` to
/// `bigint` and builds a `bigint[]` from the results, which is what the right-hand side spells
/// out. Array-ness is preserved (the target *is* an array type — see the guard), the element
/// order and count are untouched, and a cast that would error or yield NULL on an element does
/// the same thing on either side.
///
/// ## Why it is worth doing
///
/// [`casts`][crate::casts] refuses a cast over an `Expr::Array` on purpose, and correctly:
/// wrapping it in a `qcast` would cost the exact OR-expansion [`lower_quantified`][crate::lower]
/// gives a bare array literal under `= ANY` / `<> ALL`. The fix is not to weaken that refusal but
/// to make the shape not arise: after this rewrite there is no cast over an array anywhere, and
/// each element cast is an ordinary scalar cast that
/// `casts`'s rules already handle — `$1::bigint` hits rule 1 and hoists, so inference types the
/// placeholder from the element type.
///
/// This runs **before** [`crate::infer`] for that last reason, and after [`unnest_in_to_any`],
/// which is what turns `IN (SELECT unnest(ARRAY[$1]::t[]))` into `= ANY(ARRAY[$1]::t[])` — that
/// is how several of the rows this reaches acquire the shape at all.
///
/// ## Two guards
///
/// **The target must be an array type.** `ARRAY[a,b]::text` is not an element-wise cast — it is a
/// cast of the whole array to a scalar, and distributing it would assert something the query does
/// not say. Only `T[]`, `T[k]` and the `T ARRAY` / `ARRAY<T>` spellings qualify, and
/// [`ArrayElemTypeDef::None`] (a bare `ARRAY` with no element type) does not: there is no `T` to
/// push down.
///
/// **The literal must be non-empty.** `ARRAY[]::T[]` has nowhere to put `T`, so distributing it
/// would silently discard the only statement of the element type. It keeps its refusal, which
/// costs nothing measurable — the empty-array occurrences are all in `COALESCE` position, where
/// lowering cannot use them either way.
///
/// Nesting needs no special case. The visitor is post-order, so `ARRAY[ARRAY[a]::t[]]::t[][]`
/// has its inner cast distributed first; the outer then distributes `t[]` onto an element that is
/// already an `Expr::Array`, producing a cast over an array one level down that the next
/// post-order visit does not revisit. That residue is a cast over an array literal, so it stays
/// refused — half-rewritten is not reachable, because the refusal is on the shape and not on this
/// pass having touched it.
pub fn distribute_array_casts(statements: &mut [Statement]) {
    let mut d = DistributeArrayCast;
    for st in statements {
        let _ = st.visit(&mut d);
    }
}

struct DistributeArrayCast;

impl VisitorMut for DistributeArrayCast {
    type Break = ();

    /// Post-order, so an array cast nested inside another one is distributed from the inside out.
    fn post_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        let Expr::Cast { expr, data_type, kind, format } = e else {
            return ControlFlow::Continue(());
        };
        // `CAST(x AS t FORMAT f)` is not Postgres, and its meaning over an array would be a guess.
        // The `T ARRAY` spelling is declined by `array_elem_type` itself.
        if format.is_some() {
            return ControlFlow::Continue(());
        }
        let Some(elem) = array_elem_type(data_type) else {
            return ControlFlow::Continue(());
        };
        let Expr::Array(arr) = &mut **expr else {
            return ControlFlow::Continue(());
        };
        if arr.elem.is_empty() {
            return ControlFlow::Continue(());
        }
        let kind = kind.clone();
        let items = core::mem::take(&mut arr.elem);
        *e = Expr::Array(sqlparser::ast::Array {
            elem: items
                .into_iter()
                .map(|it| Expr::Cast {
                    kind: kind.clone(),
                    expr: Box::new(it),
                    data_type: elem.clone(),
                    format: None,
                })
                .collect(),
            named: arr.named,
        });
        ControlFlow::Continue(())
    }
}

/// The element type of an array target, or `None` if the target is not an array type — or is an
/// array with no element type to push down.
///
/// `SquareBracket`'s size is dropped deliberately: `T[3]` constrains the array, not the element, so
/// the element cast is `::T` either way. Postgres does not enforce declared array sizes at all.
pub(crate) fn array_elem_type(dt: &DataType) -> Option<DataType> {
    match dt {
        DataType::Array(def) => match def {
            ArrayElemTypeDef::AngleBracket(t)
            | ArrayElemTypeDef::SquareBracket(t, _)
            | ArrayElemTypeDef::Parenthesis(t) => Some((**t).clone()),
            // A bare `ARRAY` with no element type: nothing to distribute.
            ArrayElemTypeDef::None => None,
            // `ARRAY(T NOT NULL)` is not Postgres's spelling of any array type.
            ArrayElemTypeDef::ParenthesisNotNull(_) => None,
            // The SQL-standard `T ARRAY` / `T ARRAY[n]`. Postgres reads it as `T[]`, but it is left
            // undistributed, as `CAST(x AS T ARRAY)` always was, rather than grow what can be proved
            // on a parser upgrade.
            ArrayElemTypeDef::Qualified(..) => None,
        },
        _ => None,
    }
}

/// Drop the outer of two casts to one type: `CAST(CAST(e AS T) AS T)`, in any spelling, is
/// `CAST(e AS T)`.
///
/// **Why it is sound.** In Postgres a cast to the type its operand already has is the identity. A
/// type modifier's coercion (`varchar(10)`, `numeric(10,2)`) leaves a value it has already coerced
/// as it is. A domain's checks pass again on the value they have just passed. Every other cast from a
/// type to itself is a no-op. So the outer cast can only return what the inner one did.
///
/// **Why it is needed.** The inner cast and the outer one are not lowered alike. Over a parameter,
/// the inner is dropped as the parameter's own type (`casts`, rule 1), and the outer is then a cast
/// over a value the frontend reads through `q_exact_<type>` (`equality`). So `$1::uuid::uuid`, which
/// an ORM writes, and `$1::uuid` lowered to two different plans.
///
/// **The guards.**
/// - **One type.** The two targets must be the same `DataType`, modifiers included. `varchar(10)`
///   inside `varchar(5)` truncates, so it is no repeat. Two spellings of one type that sqlparser keeps
///   apart (`int4` and `integer`, a quoted `"uuid"` and `uuid`) are left as they are, which costs only
///   proofs.
/// - **Postgres's own casts.** Only `CAST(.. AS ..)` and `::`, with no `FORMAT`. `TRY_CAST` and
///   `SAFE_CAST` are other functions, with a failure mode of their own.
/// - **Parentheses.** They are seen through: `($1::uuid)::uuid` is the same repeat.
///
/// The inner cast is the one kept, with its spelling. `casts::decide` keys a `qcast` symbol on the
/// rendered operand, so re-spelling a cast would split symbols that should be one. The visitor is
/// post-order, so a chain of three collapses from the inside out.
pub fn collapse_repeated_casts(statements: &mut [Statement]) {
    let mut c = CollapseRepeatedCast;
    for st in statements {
        let _ = st.visit(&mut c);
    }
}

struct CollapseRepeatedCast;

impl VisitorMut for CollapseRepeatedCast {
    type Break = ();

    fn post_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        let postgres_cast = |k: &CastKind| matches!(k, CastKind::Cast | CastKind::DoubleColon);
        let Expr::Cast { expr, data_type, kind, format: None } = e else {
            return ControlFlow::Continue(());
        };
        if !postgres_cast(kind) {
            return ControlFlow::Continue(());
        }
        let mut inner = &mut **expr;
        while let Expr::Nested(n) = inner {
            inner = &mut **n;
        }
        let repeat = matches!(
            inner,
            Expr::Cast { data_type: t, kind: k, format: None, .. } if t == data_type && postgres_cast(k)
        );
        if repeat {
            let inner = core::mem::replace(inner, placeholder());
            *e = inner;
        }
        ControlFlow::Continue(())
    }
}

/// Drop every `ORDER BY` that nothing can observe.
///
/// The prover compares relations as bags, in which row order is not part of the value, so an
/// `ORDER BY` with nothing to consume it is dead. Two kinds of construct consume one.
///
/// The first kind reads the ordering of its own query level, and one of these anywhere blocks the
/// strip for the whole tree:
///
/// - a **row slice**, which is the opposite of dead — it is what *chooses* the rows the slice keeps;
/// - **`DISTINCT ON`**, which chooses the surviving row of each key group. It is the subtler of the
///   two because it leaves no `Sort` behind: `lower::distinct_on` encodes the ordering into
///   the name of an opaque operator instead, so stripping the clause here would make
///   `DISTINCT ON (k) … ORDER BY k, t` and `… ORDER BY k, t DESC` mint the *same* symbol and prove
///   equal. Any lowering that reads a clause this pass can delete has to be listed here.
///
/// Tree-wide, unlike [`strip_in_exists_distinct`]'s per-node guards, and deliberately so: this
/// clears orderings at every level at once, including ones above a slice, so "somewhere else" is
/// exactly the case that has to stop it. A slice also reads the ordering of a subquery below it, as
/// the second kind does.
///
/// The second kind reads the order in which a subquery hands it its rows, which Postgres keeps from
/// the subquery's `ORDER BY`: `string_agg` over `(SELECT x FROM t ORDER BY x)` concatenates in that
/// order, `DISTINCT` and `GROUP BY` keep the first of two values `=` calls equal (`2.0` and `2.00`)
/// and `max` the last, and `row_number() OVER ()` numbers the rows in it. One of these anywhere
/// keeps every `ORDER BY` but the outermost query's own:
///
/// - an aggregate whose result that order can change ([`sees_row_order`]): an order-sensitive one,
///   one that adds in floating point, `min`, `max`;
/// - `DISTINCT`, `GROUP BY`, and a set operation other than `UNION ALL`, which keep one member of
///   each class of equal values;
/// - a window function, and a function over a subquery (`ARRAY(SELECT …)`).
///
/// This pass has no types, so it cannot tell a `max` over integers, where the member kept is the
/// only one there is, from one over `numeric`, and takes every one of them to observe the order. The
/// outermost query's own `ORDER BY` has nothing above it, and each of these acts on its level's rows
/// before that level's `ORDER BY` sorts them, so it is dead unless the first kind is present: no row
/// of the result depends on it. That is the one the lowering leaves out of the plan too
/// (`lower::apply_pagination`). The order it puts the rows in is another matter, which neither
/// path decides here: the two clauses are taken aside first and compared (`crate::order`).
///
/// Only query-level orderings. `ORDER BY` inside a window spec or an ordered-set aggregate is part
/// of that operator's value and lives on a different node.
pub fn strip_dead_order_by(queries: &mut [Query]) {
    let mut find = FindConsumer(Consumer::None);
    for q in queries.iter() {
        if q.visit(&mut find).is_break() {
            return;
        }
    }
    if find.0 == Consumer::OfRows {
        for q in queries {
            q.order_by = None;
        }
        return;
    }
    let mut strip = StripOrder;
    for q in queries {
        let _ = q.visit(&mut strip);
    }
}

/// The strongest consumer of an ordering [`FindConsumer`] has seen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Consumer {
    None,
    /// One that reads the order a subquery hands it its rows: [`strip_dead_order_by`]'s second kind.
    OfRows,
}

/// Breaks on a consumer of [`strip_dead_order_by`]'s first kind, and records one of its second.
struct FindConsumer(Consumer);

impl Visitor for FindConsumer {
    type Break = ();

    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<Self::Break> {
        if has_row_slice(q) || body_has_distinct_on(q.body.as_ref()) {
            return ControlFlow::Break(());
        }
        if body_keeps_one_of_equals(q.body.as_ref()) {
            self.0 = Consumer::OfRows;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<Self::Break> {
        if let Expr::Function(f) = e {
            // A qualified name is matched on its last part: `pg_catalog.max` is `max`, and a
            // function of some other schema that is not an aggregate only blocks more.
            let bare = f.name.0.last().and_then(|p| p.as_ident()).map(|id| id.value.to_uppercase());
            if f.over.is_some()
                || matches!(f.args, FunctionArguments::Subquery(_))
                || bare.is_none_or(|b| sees_row_order(&b))
            {
                self.0 = Consumer::OfRows;
            }
        }
        ControlFlow::Continue(())
    }
}

/// Whether a query's own body keeps one member of each class of values `=` calls equal: a `DISTINCT`
/// or a `GROUP BY` of a select, or a set operation other than `UNION ALL`. Through set operations,
/// and not into a nested [`Query`], which the walk visits in its own right.
fn body_keeps_one_of_equals(body: &SetExpr) -> bool {
    match body {
        SetExpr::Select(s) => {
            matches!(s.distinct, Some(Distinct::Distinct))
                || !matches!(&s.group_by, GroupByExpr::Expressions(v, _) if v.is_empty())
        }
        SetExpr::SetOperation { op, set_quantifier, left, right } => {
            let union_all = matches!(op, SetOperator::Union)
                && matches!(set_quantifier, SetQuantifier::All | SetQuantifier::AllByName);
            !union_all || body_keeps_one_of_equals(left) || body_keeps_one_of_equals(right)
        }
        _ => false,
    }
}

struct StripOrder;

impl VisitorMut for StripOrder {
    type Break = ();

    fn pre_visit_query(&mut self, q: &mut Query) -> ControlFlow<Self::Break> {
        q.order_by = None;
        ControlFlow::Continue(())
    }
}

/// Strip a top-level `ORDER BY … LIMIT … OFFSET …` that is **identical on both sides** of the pair.
///
/// With the same pagination applied to both, the pair reduces to its inner queries: if those return
/// the same bag then the same ordering over the same bag yields the same page. The prover's IR has
/// no `LIMIT` of its own: `lower::apply_pagination` lowers one to a `sort` node over its source, and
/// stripping an identical one hands the provers the inner queries without that node.
///
/// # Why "identical" is load-bearing, and why it is not sufficient
///
/// An `ORDER BY` that does not totally order the bag leaves the page under-determined; the query
/// then denotes a *set* of legal answers rather than one answer. That is fine for this rewrite —
/// equal bags give the two sides the same set of legal answers — but only when the bag is enough to
/// determine that set. It is not, if the ordering reads something the projection threw away:
///
/// ```text
/// A: SELECT a FROM t ORDER BY b LIMIT 1     t = {(1,1), (2,2)}   -- yields 1
/// B: SELECT a FROM u ORDER BY b LIMIT 1     u = {(1,2), (2,1)}   -- yields 2
/// ```
///
/// `SELECT a FROM t` and `SELECT a FROM u` are both the bag `{1, 2}`, so the prover would prove the
/// stripped pair and the verdict would be reported for a pair that returns different rows. So every
/// `ORDER BY` key must be **determined by the projection**: an ordinal, an output column name, or an
/// expression the `SELECT` list already computes. Anything else, and the pagination stays on and the
/// pair is refused downstream.
///
/// Ties *within* the projected output are not a problem: both sides have the same output bag, so
/// they have the same set of legal pages, which is all equivalence can mean for a query that does
/// not pin one. Unless a subquery's `ORDER BY` settles them. Postgres hands the page its input rows
/// in the order that `ORDER BY` sorted them, so the ties go to the rows it puts first, and those are
/// not the same rows for two equal bags sorted two ways:
///
/// ```text
/// A: SELECT id FROM (SELECT id FROM t ORDER BY id)      AS s LIMIT 1   -- yields min(id)
/// B: SELECT id FROM (SELECT id FROM t ORDER BY id DESC) AS s LIMIT 1   -- yields max(id)
/// ```
///
/// So the pagination stays wherever lowering would drop a subquery's `ORDER BY` on either side
/// ([`drops_subquery_order`]), and lowering decides whether the page is settled without it
/// (`lower::apply_pagination`).
///
/// # The condition is asked of both sides
///
/// Identical clause text pins the `ORDER BY` *spelling*, not what that spelling resolves to, so the
/// condition is not symmetric and holding on one side says nothing about the other. Each side names
/// its own key against its own projection, and both readings have to be determined:
///
/// ```text
/// A: SELECT y FROM (SELECT a AS y FROM t) AS v        ORDER BY y LIMIT 1   -- yields min(a)
/// B: SELECT x FROM (SELECT a AS x, b AS y FROM t) AS v ORDER BY y LIMIT 1  -- yields a of min(b)
/// ```
///
/// Both read `ORDER BY y LIMIT 1`. Both return the bag of `t.a`, so the stripped pair is provable.
/// But A's `y` *is* its output while B's `y` is `t.b`, which B does not project — so over
/// `t = {(a=1, b=2), (a=2, b=1)}` A yields `1` and B yields `2`. Checking A alone would strip and
/// report a verdict for a pair whose two sides return different rows.
///
/// # And it names the same column on both
///
/// Determined on each side is still not enough, because the two sides can determine it by different
/// columns:
///
/// ```text
/// A: SELECT a AS b, b AS a FROM t ORDER BY a LIMIT 1    -- sorts by its 2nd column, t.b
/// B: SELECT a, b FROM t ORDER BY a LIMIT 1              -- sorts by its 1st column, t.a
/// ```
///
/// Both return the bag of `(t.a, t.b)`, so the stripped pair is provable, but over
/// `t = {(a=1, b=2), (a=2, b=1)}` A yields `(2, 1)` and B yields `(1, 2)`. Equal bags give equal sets
/// of pages only under one ordering of them, so each key is resolved to a position in its side's
/// select list, and the clause is stripped only when the positions agree.
pub fn strip_identical_pagination(queries: &mut [Query]) {
    let [a, b] = queries else { return };
    if !(has_row_slice(a) || has_row_slice(b)) {
        return;
    }
    // A top-level `DISTINCT ON` reads this `ORDER BY` to pick its rows, so it is not just the page's
    // ordering and cannot be dropped along with the page. See [`strip_dead_order_by`].
    if body_has_distinct_on(a.body.as_ref()) || body_has_distinct_on(b.body.as_ref()) {
        return;
    }
    // A subquery's `ORDER BY` decides the ties of this page: see above.
    if drops_subquery_order(a) || drops_subquery_order(b) {
        return;
    }
    let clauses = |q: &Query| {
        (
            q.order_by.as_ref().map(ToString::to_string),
            q.limit_clause.as_ref().map(ToString::to_string),
            q.fetch.as_ref().map(ToString::to_string),
        )
    };
    if clauses(a) != clauses(b) {
        return;
    }
    // Both sides: each names its key against its own projection, and identical clause text does not
    // make one reading stand in for the other. Each key has to be a column the side returns, and the
    // same column, by position, on both.
    let (Some(pa), Some(pb)) = (order_positions(a), order_positions(b)) else { return };
    if pa != pb {
        return;
    }
    for q in [a, b] {
        q.order_by = None;
        q.limit_clause = None;
        q.fetch = None;
    }
}

/// Drop the row-locking clauses (`FOR UPDATE`, `FOR SHARE`, with `SKIP LOCKED` or `NOWAIT`) when both
/// sides carry exactly the same ones in the same places; otherwise leave every one in place, for
/// lowering to refuse.
///
/// The prover evaluates one query against one database state, with no other transaction running. In
/// that model no row is ever locked by anyone else, so `FOR UPDATE SKIP LOCKED` returns what the bare
/// query returns and `NOWAIT` never fails: every lock clause is inert, which is why lowering used to
/// ignore them. Under concurrency they are not inert: `SKIP LOCKED` changes which rows come back and
/// `NOWAIT` turns a wait into an error. So a lock clause on one side only, or two different ones, is a
/// difference the prover cannot see, and ignoring it would prove the pair.
///
/// "The same places" is the pre-order position of the query node that carries each clause, which is
/// what survives [`inline_ctes`]: the usual queue shape, `WITH c AS (SELECT .. FOR UPDATE SKIP LOCKED)
/// UPDATE ..`, has its clause on a derived table by the time this runs. Taking identical clauses in
/// identical positions to lock the same way is the same kind of assumption
/// [`strip_identical_pagination`] makes about a shared page.
pub fn strip_identical_locks(queries: &mut [Query]) {
    let [a, b] = queries else { return };
    let sites = lock_sites(a);
    if sites.is_empty() || sites != lock_sites(b) {
        return;
    }
    for q in [a, b] {
        let _ = q.visit(&mut ClearLocks);
    }
}

/// Drop the row-locking clauses of a pair whose two sides lock the same subqueries in different
/// places (#211): the queue shape written once with the locked subquery under `IN` and once as a
/// derived table the statement joins.
///
/// ```text
/// DELETE FROM q WHERE id IN (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED)
/// DELETE FROM q USING (SELECT id FROM q WHERE state = $1 ORDER BY id LIMIT $2 FOR UPDATE SKIP LOCKED) v
///  WHERE q.id = v.id
/// ```
///
/// [`strip_identical_locks`] leaves these: the clause is on the second query node of one side and
/// on another of the other. Here "the same subquery" stands in for "the same place". A subquery is
/// compared by what the lowering makes of it **on its own**, with its lock clause set aside and
/// nothing around it ([`locked_subqueries`]): two that lower to one plan are one query to every
/// prover, whatever their aliases are called and however their names are qualified, and one that
/// lowers on its own reads nothing of the statement around it, so where it sits does not change
/// what it returns. The pair is then taken to lock, and to skip, the same rows on both sides, which
/// is what [`strip_identical_locks`] already takes of two clauses in one place over queries it
/// does not compare at all.
///
/// Left in place, for lowering to refuse:
///
/// * a clause on the statement's own query (`SELECT .. FOR UPDATE`), which locks what its `FROM`
///   reads and is no subquery of anything;
/// * a clause with an `OF` list: it names an alias, and two subqueries of one plan may give the
///   name to two tables;
/// * `NOWAIT`: whether the statement raises depends on whether the subquery is run at all, which
///   an `IN` over no row and a join are free to answer differently;
/// * a subquery that reads the statement around it, that holds another locked subquery, or that
///   the lowering refuses;
/// * two sides whose locked subqueries, each with its clauses, are not the same ones, as many
///   times.
///
/// The select list of an `EXISTS` is not part of what is compared ([`forget_exists_lists`]).
///
/// Run last, on the trees the lowering reads, against the catalog it reads them with.
pub fn strip_locks_on_equal_subqueries(
    queries: &mut [Query],
    cat: &crate::catalog::Catalog,
    fns: &HashMap<String, crate::catalog::FnDecl>,
) {
    let [a, b] = queries else { return };
    let (Some(left), Some(right)) = (locked_subqueries(a, cat, fns), locked_subqueries(b, cat, fns)) else {
        return;
    };
    if left.is_empty() || left != right {
        return;
    }
    for q in [a, b] {
        let _ = q.visit(&mut ClearLocks);
    }
}

/// Each subquery of `q` that carries a lock clause, as its clauses and the plan it lowers to on
/// its own. `None` when a clause is somewhere [`strip_locks_on_equal_subqueries`] does not read
/// one, or on a subquery that has no plan of its own.
fn locked_subqueries(
    q: &Query,
    cat: &crate::catalog::Catalog,
    fns: &HashMap<String, crate::catalog::FnDecl>,
) -> Option<Vec<(String, String)>> {
    struct Locked(Vec<Query>);
    impl Visitor for Locked {
        type Break = ();
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<Self::Break> {
            if !q.locks.is_empty() {
                self.0.push(q.clone());
            }
            ControlFlow::Continue(())
        }
    }
    if !q.locks.is_empty() {
        return None;
    }
    let mut found = Locked(Vec::new());
    let _ = q.visit(&mut found);
    found
        .0
        .into_iter()
        .map(|mut sub| {
            let mut clauses = Vec::with_capacity(sub.locks.len());
            for l in std::mem::take(&mut sub.locks) {
                if l.of.is_some() || matches!(l.nonblock, Some(sqlparser::ast::NonBlock::Nowait)) {
                    return None;
                }
                clauses.push(l.to_string());
            }
            clauses.sort();
            // With no binding around it: a name the subquery takes from the statement does not
            // resolve, and a lock clause left inside it is refused, so neither has a plan.
            let (mut plan, types) = crate::lower::lower_query(cat, fns, &sub).ok()?;
            forget_exists_lists(&mut plan);
            // The plans are compared as text, in which a cast the query wrote is the unwritten one.
            crate::types::forget_written(&mut plan);
            Some((clauses.join(" "), serde_json::json!([plan, types]).to_string()))
        })
        .collect::<Option<Vec<_>>>()
        .map(|mut subs| {
            subs.sort();
            subs
        })
}

/// Empty the select list of every `EXISTS` subquery of a lowered plan, for comparing two plans:
/// `EXISTS (SELECT $1 FROM ..)` and `EXISTS (SELECT 1 FROM ..)` ask the same thing. A projection
/// returns one row for each row of its source whatever it computes, and Postgres does not evaluate
/// the select list of an `EXISTS`, so nothing in it can fail either. Only a projection is emptied:
/// an aggregate under the `EXISTS` decides how many rows there are.
fn forget_exists_lists(plan: &mut serde_json::Value) {
    use serde_json::Value;
    match plan {
        Value::Object(node) => {
            if node.get("operator").and_then(Value::as_str) == Some("EXISTS") {
                if let Some(target) = node.get_mut("query").and_then(|q| q.get_mut("project")).and_then(|p| p.get_mut("target"))
                {
                    *target = Value::Array(Vec::new());
                }
            }
            node.values_mut().for_each(forget_exists_lists);
        }
        Value::Array(items) => items.iter_mut().for_each(forget_exists_lists),
        _ => {}
    }
}

/// Every lock clause in `q`, with the pre-order position of the query node that carries it.
fn lock_sites(q: &Query) -> Vec<(usize, String)> {
    let mut sites = LockSites { seen: 0, out: Vec::new() };
    let _ = q.visit(&mut sites);
    sites.out
}

struct LockSites {
    seen: usize,
    out: Vec<(usize, String)>,
}

impl Visitor for LockSites {
    type Break = ();

    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<Self::Break> {
        self.out.extend(q.locks.iter().map(|l| (self.seen, l.to_string())));
        self.seen += 1;
        ControlFlow::Continue(())
    }
}

struct ClearLocks;

impl VisitorMut for ClearLocks {
    type Break = ();

    fn pre_visit_query(&mut self, q: &mut Query) -> ControlFlow<Self::Break> {
        q.locks.clear();
        ControlFlow::Continue(())
    }
}

/// Replace every `WITH` binding with a derived table at each of its uses, innermost first.
///
/// ```text
/// WITH c AS (SELECT a FROM t) SELECT * FROM c
///   becomes   SELECT * FROM (SELECT a FROM t) AS c
/// ```
///
/// A `WITH` binding *is* a derived table that has been given a name and hoisted, so substituting the
/// definition back into each use returns it to the form it is sugar for. The prover's IR has no
/// binding construct at all — lowering refuses a query that still carries a `WITH`, at any level —
/// so without this every CTE-bearing pair is unlowerable — which on real rewrite pairs is the largest
/// single refusal bucket there is.
///
/// # Preconditions
///
/// **`RECURSIVE` is refused.** A recursive CTE denotes a fixpoint, and no finite substitution of its
/// body for its name computes one. The flag is on the `WITH` rather than the individual binding, so
/// `WITH RECURSIVE` blocks the whole clause even when nothing in it actually self-references — the
/// conservative direction, and the flag is what a reader of the query has to go on too.
///
/// **A data-modifying binding is refused.** `WITH x AS (INSERT … RETURNING …)` has an effect as well
/// as a value; duplicating it at N uses would duplicate the effect. sqlparser parses these as
/// [`SetExpr::Insert`]/[`Update`][SetExpr::Update]/[`Delete`][SetExpr::Delete]/[`Merge`][SetExpr::Merge],
/// so the check is on the body's shape and not on a keyword.
///
/// **Only a bare, unqualified, single-part name is a use.** `s.c` is a table in schema `s`, never a
/// reference to CTE `c`, and `c(1, 2)` is a table-function call that happens to share a name. This is
/// also why this rewrite has to run *before* [`strip_schema`]: strip the qualifier off `part_16.c`
/// first and it becomes indistinguishable from a use of a CTE named `c`, which would substitute a
/// definition for a reference to a real table.
///
/// **A use names the binding under Postgres's folding.** An unquoted name folds to lower case and a
/// quoted one keeps its case, so `c`, `C` and `"c"` all use `WITH c`, while `t` does not use
/// `WITH "T"`: there it is still the base table `t`, and substituting the binding would read a
/// different relation.
///
/// # What is not a precondition, and why
///
/// **Multiple uses.** Inlining a binding used N times evaluates its body N times, and that is the
/// same value each time: [`lower`][crate::lower] refuses every function whose result can differ
/// between two calls with equal arguments (`random`, `nextval`, `clock_timestamp` — see
/// [`VOLATILE_FUNCTIONS`][crate::VOLATILE_FUNCTIONS]). With those gone, "how many times" is not an
/// observable. [`reflexive`][crate::reflexive] compares trees without lowering them, so it declines
/// a pair where this would duplicate such a call.
///
/// **`MATERIALIZED`.** Same argument. The hint controls whether the planner evaluates the body once
/// into a temporary or folds it into each use; for a body whose value is a function of the input
/// tables, both compute the same relation. It is a performance annotation, and this frontend has no
/// performance to annotate.
///
/// **A column-alias list.** `WITH c(x, y) AS (SELECT a, b FROM t)` renames the output, and the rename
/// is carried onto the derived table's alias, where [`lower`][crate::lower] applies it. Dropping it
/// instead would be a silent wrong answer rather than a refusal, because the underlying names are
/// still there to resolve against: over `WITH c(b, a) AS (SELECT a, b FROM t) SELECT a FROM c`, the
/// query returns `t.b` and the naively-inlined form returns `t.a`.
///
/// # A note on what this does to a rewrite corpus
///
/// Some real pairs *are* a CTE against its inlined form — that is a real optimization and
/// one of the things worth proving. Inlining both sides makes such a pair reflexive, and the proof
/// that follows is a proof about a query against itself. It is still a correct verdict for the pair;
/// it is just not evidence that the prover can reason about `WITH`. So a run reporting how much it
/// proved should split that by whether the two sides survived normalization distinct, or the figure
/// flatters the prover.
pub fn inline_ctes(queries: &mut [Query]) {
    for q in queries {
        let _ = q.visit(&mut InlineCtes);
    }
}

struct InlineCtes;

impl VisitorMut for InlineCtes {
    type Break = ();

    /// Post-order, so a nested `WITH` is already gone by the time its enclosing one is inlined. That
    /// is what keeps shadowing right — an inner binding of the same name has consumed its own uses
    /// before the outer definition goes looking for them — and it is also why no fixpoint is needed:
    /// a definition is only ever copied after its own bindings have been substituted away.
    fn post_visit_query(&mut self, q: &mut Query) -> ControlFlow<Self::Break> {
        let Some(with) = q.with.take() else {
            return ControlFlow::Continue(());
        };
        if with.recursive || !with.cte_tables.iter().all(inlinable) {
            // Put it back and stop: a surviving `WITH` is refused downstream, which is the outcome
            // wanted here. Anything already inlined deeper in the tree stays inlined and is harmless,
            // since this one binding is enough to refuse the query.
            q.with = Some(with);
            return ControlFlow::Break(());
        }
        let mut defs: HashMap<String, Cte> = HashMap::new();
        for mut cte in with.cte_tables {
            // A binding may use the ones before it in the same `WITH`, so each definition is closed
            // over its predecessors before being recorded as one itself.
            let _ = VisitMut::visit(&mut *cte.query, &mut ReplaceCteRefs(&defs));
            defs.insert(crate::dml::fold_ident(&cte.alias.name), cte);
        }
        let _ = q.visit(&mut ReplaceCteRefs(&defs));
        ControlFlow::Continue(())
    }
}

/// Can this binding be replaced by its definition at all?
fn inlinable(cte: &Cte) -> bool {
    // `WITH x AS (...) FROM y` — a ClickHouse form whose scoping is not the one argued above.
    if cte.from.is_some() {
        return false;
    }
    // A binding that writes. Duplicating a value is free; duplicating an effect is not.
    !matches!(
        &*cte.query.body,
        SetExpr::Insert(_) | SetExpr::Update(_) | SetExpr::Delete(_) | SetExpr::Merge(_)
    )
}

struct ReplaceCteRefs<'a>(&'a HashMap<String, Cte>);

impl VisitorMut for ReplaceCteRefs<'_> {
    type Break = ();

    /// Post-order again, and here it is load-bearing rather than tidy: the walker descends into a
    /// factor *before* this fires, so it never re-enters the definition just substituted in. A use
    /// inside a definition of the same name refers to something else and has to survive —
    /// `WITH a AS (SELECT * FROM a)` reads the base table `a`, since a non-recursive binding is not in
    /// scope within itself. Re-descending would substitute that away, and would not terminate.
    fn post_visit_table_factor(&mut self, tf: &mut TableFactor) -> ControlFlow<Self::Break> {
        let TableFactor::Table { name, alias, args, sample, .. } = tf else {
            return ControlFlow::Continue(());
        };
        // `c(...)` is a table-function call, and `c TABLESAMPLE ...` samples a real table. Neither is
        // a plain reference, whatever the name says.
        if args.is_some() || sample.is_some() {
            return ControlFlow::Continue(());
        }
        let [part] = &name.0[..] else {
            return ControlFlow::Continue(());
        };
        let Some(ident) = part.as_ident() else {
            return ControlFlow::Continue(());
        };
        // Postgres's identity for the name, not its lower-cased text: `"T"` and `t` are two names,
        // so a binding `WITH "T"` must not capture the base table `t`, which the statement still
        // reads (and which a `DELETE`'s target names, past `dml`'s shadowing check).
        let Some(cte) = self.0.get(&crate::dml::fold_ident(ident)) else {
            return ControlFlow::Continue(());
        };
        // `AS b AT i` is a PartiQL index alias over a nested array, which is not what a `WITH` binding
        // is being used as. Leave it and let the unknown table be refused.
        if alias.as_ref().is_some_and(|a| a.at.is_some()) {
            return ControlFlow::Continue(());
        }
        // The use's own alias wins over the binding's name, and its own column list -- if it has one
        // -- over the binding's, exactly as a second `AS c(x, y)` on a derived table would.
        let alias = match alias.take() {
            Some(mut a) => {
                if a.columns.is_empty() {
                    a.columns = cte.alias.columns.clone();
                }
                a
            }
            None => TableAlias {
                explicit: true,
                name: ident.clone(),
                columns: cte.alias.columns.clone(),
                at: None,
            },
        };
        *tf = TableFactor::Derived {
            lateral: false,
            subquery: cte.query.clone(),
            alias: Some(alias),
            sample: None,
        };
        ControlFlow::Continue(())
    }
}

/// Read a `LATERAL` subquery that only filters one table as the join on its filter (#316).
///
/// ```text
/// [LEFT] JOIN LATERAL (SELECT L FROM T a WHERE p) x ON q
///     is
/// [LEFT] JOIN (SELECT L FROM T a) x ON p' AND q
/// ```
///
/// where `p'` is `p` with each column of `a` written as the column of `x` that carries it. For one
/// row of the left side the `LATERAL` item returns the rows of `T` on which `p` is true, and the
/// join keeps those of them on which `q` is; the join on `p' AND q` keeps the rows of `T` on which
/// both are, which are the same rows, and a `LEFT JOIN` pads the same left rows. Nothing else in
/// the subquery could make its rows depend on each other, which is what the conditions below
/// say.
///
/// The derived table stays, and only `LATERAL` and the filter leave it: `x` shows the columns `L`
/// lists under the names it gives them and no other, so a reference to a column `L` leaves out is
/// still the error it was, and a bare name elsewhere in the query resolves as it did. A column
/// `p` reads and `L` leaves out is added to the list under a name of the frontend's own
/// (`__sqleq_lateral_N`), which nothing in the input can spell ([`crate::lower::RESERVED_PREFIX`]);
/// that is not done where the query reads `x` whole (`*`, `x.*`, a bare `x`), which would show it,
/// nor beside a DDL that has a column under that prefix itself.
///
/// Left in place, and so refused by the lowering as every `LATERAL` was, unless all of this holds:
///
/// * the item is the right side of an `INNER`, `LEFT` or `CROSS JOIN` written with `ON` or with no
///   condition, and has an alias with no column list. A comma item, a `USING` or `NATURAL` join
///   and an item inside a parenthesized join are left;
/// * the subquery is one `SELECT` over one plain table, with no `DISTINCT`, `GROUP BY`, `HAVING`,
///   window, `ORDER BY`, `LIMIT`, `OFFSET`, `FETCH`, lock, `WITH` or set operation. The table is
///   not a system relation, nor a name a `WITH` of the pair still binds;
/// * its list is a lone `*` (or `a.*`), or columns of the table, each under its own name or an
///   alias, no two under one name;
/// * its filter holds no subquery, and each name in it is a column of the table or is qualified
///   by an item earlier in the same join chain, which is what the `ON` it moves to can name. A
///   bare name is the table's where the catalog says the table has that column, as Postgres
///   resolves it in the innermost query; any other bare name leaves the item in place.
pub fn lateral_filters_to_joins(queries: &mut [Query], cat: &crate::catalog::Catalog) {
    let mut bound = CollectCteNames(Vec::new());
    for q in queries.iter() {
        let _ = Visit::visit(q, &mut bound);
    }
    // A DDL read from a file of its own is not held to the reserved prefix, so a column of its
    // tables may be spelled like the ones this adds. No column is added beside such a DDL.
    let taken = cat
        .tables
        .iter()
        .any(|t| t.cols.iter().any(|c| c.0.to_ascii_lowercase().starts_with(crate::lower::RESERVED_PREFIX)));
    for q in queries {
        // Numbered within a query, so that the same item on the two sides of a pair is rewritten
        // to the same text.
        let _ = q.visit(&mut LateralFilters { cat, bound: &bound.0, taken, next: 0 });
    }
}

struct LateralFilters<'a> {
    cat: &'a crate::catalog::Catalog,
    /// The names a `WITH` still binds: a subquery over one reads the binding, whose columns the
    /// catalog does not say.
    bound: &'a [String],
    /// Whether the DDL has a column spelled like the ones this adds.
    taken: bool,
    /// Numbers the columns added to a derived table for its filter to read.
    next: usize,
}

impl VisitorMut for LateralFilters<'_> {
    type Break = ();

    /// Post-order, so a query is read with the ones inside it already rewritten.
    fn post_visit_query(&mut self, q: &mut Query) -> ControlFlow<Self::Break> {
        // Read before anything in `q` is rewritten: the names it reads whole.
        let mut whole = ReadWhole(Vec::new());
        let _ = Visit::visit(q, &mut whole);
        self.set_expr(&mut q.body, &whole.0);
        ControlFlow::Continue(())
    }
}

impl LateralFilters<'_> {
    fn set_expr(&mut self, body: &mut SetExpr, whole: &[String]) {
        match body {
            SetExpr::Select(s) => {
                let star = s.projection.iter().any(|i| matches!(i, SelectItem::Wildcard(_)));
                for twj in &mut s.from {
                    // The items an `ON` of this chain may name, each by the name a qualifier
                    // reaches it by.
                    let Some(first) = factor_name(&twj.relation) else { continue };
                    let mut before = vec![first];
                    for join in &mut twj.joins {
                        self.join(join, &before, star, whole);
                        match factor_name(&join.relation) {
                            Some(name) => before.push(name),
                            None => break,
                        }
                    }
                }
            }
            SetExpr::SetOperation { left, right, .. } => {
                self.set_expr(left, whole);
                self.set_expr(right, whole);
            }
            // A parenthesized query is a query of its own, and was visited as one.
            _ => {}
        }
    }

    /// Rewrite `join` if its right side is a `LATERAL` subquery of the form above. Every check is
    /// made before anything is changed.
    fn join(&mut self, join: &mut sqlparser::ast::Join, before: &[String], star: bool, whole: &[String]) {
        use JoinOperator::*;
        let on = match &join.join_operator {
            Join(JoinConstraint::On(e)) | Inner(JoinConstraint::On(e)) | Left(JoinConstraint::On(e))
            | LeftOuter(JoinConstraint::On(e)) => Some(e),
            CrossJoin(JoinConstraint::None) => None,
            _ => return,
        };
        let TableFactor::Derived { lateral: true, subquery, alias: Some(alias), sample: None } = &join.relation else {
            return;
        };
        if !alias.columns.is_empty() || alias.at.is_some() {
            return;
        }
        let x = crate::dml::fold_ident(&alias.name);
        let Some((select, table, inner)) = plain_filter(subquery) else { return };
        if system_relation(table) {
            return;
        }
        if let [bare] = table.0.as_slice() {
            if bare.as_ident().is_some_and(|b| self.bound.contains(&crate::dml::fold_ident(b))) {
                return;
            }
        }
        // The table's columns, where the catalog reads it: what a bare name is looked up in.
        let cat = self.cat;
        let columns: Option<Vec<&str>> =
            cat.resolve(table).map(|i| cat.tables[i].cols.iter().map(|c| c.0.as_str()).collect());
        let ctx = LateralTable { name: &inner, columns: columns.as_deref() };
        let Some(list) = lateral_list(&select.projection, &ctx) else { return };
        let mut moved = MoveFilter {
            ctx,
            x: &x,
            alias: &alias.name,
            before,
            list: &list,
            // A column the list leaves out can be added only where nothing reads `x` whole.
            may_add: !self.taken && !star && !whole.contains(&x),
            added: Vec::new(),
            next: self.next,
            refused: false,
        };
        let filter = select.selection.clone().map(|mut p| {
            let _ = VisitMut::visit(&mut p, &mut moved);
            p
        });
        if moved.refused {
            return;
        }
        let (added, next) = (moved.added, moved.next);
        let on = match (filter, on) {
            (None, _) => None,
            (Some(p), None) => Some(p),
            (Some(p), Some(q)) if is_true(q) => Some(p),
            (Some(p), Some(q)) => Some(Expr::BinaryOp {
                left: Box::new(and_operand(p)),
                op: BinaryOperator::And,
                right: Box::new(and_operand(q.clone())),
            }),
        };
        // Checked. From here on the join is rewritten.
        self.next = next;
        let TableFactor::Derived { lateral, subquery, .. } = &mut join.relation else { return };
        *lateral = false;
        if let SetExpr::Select(s) = &mut *subquery.body {
            s.selection = None;
            s.projection.extend(added.into_iter().map(|(_, expr, alias)| SelectItem::ExprWithAlias { expr, alias }));
        }
        if let Some(on) = on {
            match &mut join.join_operator {
                Join(c) | Inner(c) | Left(c) | LeftOuter(c) => *c = JoinConstraint::On(on),
                op => *op = Inner(JoinConstraint::On(on)),
            }
        }
    }
}

/// The name a qualifier reaches a `FROM` item by, folded: its alias, else a table's own last name.
/// Nothing for an item no qualifier names, or one that holds more than one (a parenthesized join).
fn factor_name(tf: &TableFactor) -> Option<String> {
    let alias = match tf {
        TableFactor::Table { name, alias, .. } => {
            return match alias {
                Some(a) => Some(crate::dml::fold_ident(&a.name)),
                None => name.0.last().and_then(|p| p.as_ident()).map(crate::dml::fold_ident),
            };
        }
        TableFactor::Derived { alias, .. }
        | TableFactor::Function { alias, .. }
        | TableFactor::UNNEST { alias, .. }
        | TableFactor::TableFunction { alias, .. } => alias,
        _ => return None,
    };
    alias.as_ref().map(|a| crate::dml::fold_ident(&a.name))
}

/// The `SELECT` of a subquery that only filters one plain table, with that table's name and the
/// name its columns are qualified by (its alias, else its own last name), folded.
fn plain_filter(q: &Query) -> Option<(&sqlparser::ast::Select, &ObjectName, String)> {
    if q.with.is_some()
        || q.order_by.is_some()
        || q.limit_clause.is_some()
        || q.fetch.is_some()
        || q.for_clause.is_some()
        || q.settings.is_some()
        || q.format_clause.is_some()
        || !q.locks.is_empty()
        || !q.pipe_operators.is_empty()
    {
        return None;
    }
    let SetExpr::Select(s) = &*q.body else { return None };
    if s.distinct.is_some()
        || s.top.is_some()
        || s.into.is_some()
        || s.prewhere.is_some()
        || s.having.is_some()
        || s.qualify.is_some()
        || s.exclude.is_some()
        || s.select_modifiers.is_some()
        || s.value_table_mode.is_some()
        || !s.lateral_views.is_empty()
        || !s.connect_by.is_empty()
        || !s.cluster_by.is_empty()
        || !s.distribute_by.is_empty()
        || !s.sort_by.is_empty()
        || !s.named_window.is_empty()
        || !s.optimizer_hints.is_empty()
        || !matches!(s.flavor, sqlparser::ast::SelectFlavor::Standard)
    {
        return None;
    }
    match &s.group_by {
        GroupByExpr::Expressions(es, mods) if es.is_empty() && mods.is_empty() => {}
        _ => return None,
    }
    let [TableWithJoins { relation, joins }] = s.from.as_slice() else { return None };
    if !joins.is_empty() {
        return None;
    }
    let TableFactor::Table {
        name,
        alias,
        args: None,
        with_hints,
        version: None,
        with_ordinality: false,
        partitions,
        json_path: None,
        sample: None,
        index_directives,
        inheritance: None,
    } = relation
    else {
        return None;
    };
    if !with_hints.is_empty() || !partitions.is_empty() || !index_directives.is_empty() {
        return None;
    }
    let inner = match alias {
        Some(a) if a.columns.is_empty() && a.at.is_none() => crate::dml::fold_ident(&a.name),
        Some(_) => return None,
        None => crate::dml::fold_ident(name.0.last()?.as_ident()?),
    };
    Some((s, name, inner))
}

/// The one table of a `LATERAL` subquery, as its names are read.
#[derive(Clone, Copy)]
struct LateralTable<'a> {
    /// What qualifies its columns, folded.
    name: &'a str,
    /// Its columns, folded, where the catalog reads the table.
    columns: Option<&'a [&'a str]>,
}

impl LateralTable<'_> {
    /// The column of the table `e` names, if it is nothing but one: `a.c`, or a bare `c` the
    /// catalog says the table has.
    fn column<'e>(&self, e: &'e Expr) -> Option<&'e Ident> {
        match e {
            Expr::Identifier(c) => {
                self.columns.is_some_and(|cs| cs.contains(&crate::dml::fold_ident(c).as_str())).then_some(c)
            }
            Expr::CompoundIdentifier(parts) => match parts.as_slice() {
                [q, c] if crate::dml::fold_ident(q) == self.name => Some(c),
                _ => None,
            },
            _ => None,
        }
    }
}

/// The select list of a `LATERAL` subquery: every column of its table under its own name, or the
/// listed ones, each as (the column, folded; the name `x` shows it under).
enum LateralList {
    Star,
    Columns(Vec<(String, Ident)>),
}

fn lateral_list(projection: &[SelectItem], inner: &LateralTable) -> Option<LateralList> {
    let plain = |o: &sqlparser::ast::WildcardAdditionalOptions| {
        o.opt_ilike.is_none()
            && o.opt_exclude.is_none()
            && o.opt_except.is_none()
            && o.opt_replace.is_none()
            && o.opt_rename.is_none()
            && o.opt_alias.is_none()
    };
    match projection {
        [SelectItem::Wildcard(o)] if plain(o) => return Some(LateralList::Star),
        [SelectItem::QualifiedWildcard(sqlparser::ast::SelectItemQualifiedWildcardKind::ObjectName(n), o)]
            if plain(o) =>
        {
            let [part] = n.0.as_slice() else { return None };
            return (crate::dml::fold_ident(part.as_ident()?) == inner.name).then_some(LateralList::Star);
        }
        _ => {}
    }
    let mut columns: Vec<(String, Ident)> = Vec::new();
    for item in projection {
        let (expr, alias) = match item {
            SelectItem::UnnamedExpr(e) => (e, None),
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias)),
            _ => return None,
        };
        let column = inner.column(expr)?;
        let shown = alias.unwrap_or(column);
        // Two columns under one name: a reference to it through `x` is ambiguous.
        if columns.iter().any(|(_, n)| crate::dml::fold_ident(n) == crate::dml::fold_ident(shown)) {
            return None;
        }
        columns.push((crate::dml::fold_ident(column), shown.clone()));
    }
    Some(LateralList::Columns(columns))
}

/// Rewrites the filter of a `LATERAL` subquery to stand in the join's `ON`: each column of the
/// subquery's table becomes the column of `x` that carries it. `refused` where the filter holds a
/// name the `ON` would read otherwise, or a subquery.
struct MoveFilter<'a> {
    ctx: LateralTable<'a>,
    /// The item's alias, folded and as written.
    x: &'a str,
    alias: &'a Ident,
    /// The items earlier in the join chain.
    before: &'a [String],
    list: &'a LateralList,
    may_add: bool,
    /// The columns added to the list: the column, folded; how the filter wrote it; its new name.
    added: Vec<(String, Expr, Ident)>,
    next: usize,
    refused: bool,
}

impl VisitorMut for MoveFilter<'_> {
    type Break = ();

    /// A subquery has names of its own, which this does not follow.
    fn pre_visit_query(&mut self, _: &mut Query) -> ControlFlow<Self::Break> {
        self.refused = true;
        ControlFlow::Break(())
    }

    fn pre_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        let shown = match &*e {
            Expr::Identifier(_) | Expr::CompoundIdentifier(_) => match self.ctx.column(e) {
                Some(column) => self.shown(column.clone(), e),
                None => {
                    // Not the table's. In the `ON` it names what it named in the subquery only if
                    // an earlier item of the chain qualifies it: a bare name, a longer path, the
                    // item's own alias (which the subquery could not see) and a name from outside
                    // the chain do not.
                    let earlier = match &*e {
                        Expr::CompoundIdentifier(parts) => match parts.as_slice() {
                            [q, _] => {
                                let q = crate::dml::fold_ident(q);
                                q != self.x && self.before.contains(&q)
                            }
                            _ => false,
                        },
                        _ => false,
                    };
                    if earlier {
                        return ControlFlow::Continue(());
                    }
                    None
                }
            },
            Expr::Wildcard(_) | Expr::QualifiedWildcard(..) => None,
            // `f(a.*)` reads the table's row, which `x` does not carry whole.
            Expr::Function(f) if !wildcard_arguments(f).is_empty() => None,
            _ => return ControlFlow::Continue(()),
        };
        match shown {
            Some(name) => {
                *e = Expr::CompoundIdentifier(vec![self.alias.clone(), name]);
                ControlFlow::Continue(())
            }
            None => {
                self.refused = true;
                ControlFlow::Break(())
            }
        }
    }
}

impl MoveFilter<'_> {
    /// The name `x` shows `column` under, adding it to the list where the list leaves it out and
    /// that is allowed. `written` is the reference as the filter wrote it.
    fn shown(&mut self, column: Ident, written: &Expr) -> Option<Ident> {
        let folded = crate::dml::fold_ident(&column);
        let LateralList::Columns(columns) = self.list else {
            // `*` shows every column but the system ones, which `x` then does not have.
            return (!crate::catalog::SYSTEM_COLUMNS.contains(&folded.as_str())).then_some(column);
        };
        if let Some((_, name)) = columns.iter().find(|(c, _)| *c == folded) {
            return Some(name.clone());
        }
        if let Some((_, _, name)) = self.added.iter().find(|(c, _, _)| *c == folded) {
            return Some(name.clone());
        }
        if !self.may_add {
            return None;
        }
        let name = Ident::new(format!("{}lateral_{}", crate::lower::RESERVED_PREFIX, self.next));
        self.next += 1;
        self.added.push((folded, written.clone(), name.clone()));
        Some(name)
    }
}

/// The names a query reads as whole rows, folded: a bare identifier (which is a row where it is a
/// `FROM` item's name) and the qualifier of a `q.*`, in a select list or an expression, at any depth.
struct ReadWhole(Vec<String>);

impl ReadWhole {
    fn items(&mut self, body: &SetExpr) {
        match body {
            SetExpr::Select(s) => {
                for item in &s.projection {
                    if let SelectItem::QualifiedWildcard(kind, _) = item {
                        match kind {
                            sqlparser::ast::SelectItemQualifiedWildcardKind::ObjectName(n) => self.name(n),
                            // `(expr).*`: the expression is visited as one.
                            sqlparser::ast::SelectItemQualifiedWildcardKind::Expr(_) => {}
                        }
                    }
                }
            }
            SetExpr::SetOperation { left, right, .. } => {
                self.items(left);
                self.items(right);
            }
            _ => {}
        }
    }

    fn name(&mut self, n: &ObjectName) {
        if let Some(last) = n.0.last().and_then(|p| p.as_ident()) {
            self.0.push(crate::dml::fold_ident(last));
        }
    }
}

impl Visitor for ReadWhole {
    type Break = ();

    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<Self::Break> {
        self.items(&q.body);
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &Expr) -> ControlFlow<Self::Break> {
        match e {
            Expr::Identifier(id) => self.0.push(crate::dml::fold_ident(id)),
            Expr::QualifiedWildcard(n, _) => self.name(n),
            Expr::Function(f) => wildcard_arguments(f).into_iter().flatten().for_each(|n| self.name(n)),
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

/// The wildcards among a call's arguments: the qualifier of each `q.*`, and nothing for a `*`.
fn wildcard_arguments(f: &Function) -> Vec<Option<&ObjectName>> {
    let FunctionArguments::List(list) = &f.args else { return Vec::new() };
    list.args
        .iter()
        .filter_map(|a| match a {
            FunctionArg::Unnamed(arg) | FunctionArg::Named { arg, .. } | FunctionArg::ExprNamed { arg, .. } => {
                match arg {
                    FunctionArgExpr::QualifiedWildcard(n) => Some(Some(n)),
                    FunctionArgExpr::Wildcard | FunctionArgExpr::WildcardWithOptions(_) => Some(None),
                    FunctionArgExpr::Expr(_) => None,
                }
            }
        })
        .collect()
}

/// Whether `e` is the literal `TRUE`.
fn is_true(e: &Expr) -> bool {
    matches!(e, Expr::Value(v) if matches!(v.value, Value::Boolean(true)))
}

/// `e` as an operand of `AND`: in parentheses where it is an `OR`, which binds looser.
fn and_operand(e: Expr) -> Expr {
    match e {
        Expr::BinaryOp { op: BinaryOperator::Or, .. } => Expr::Nested(Box::new(e)),
        e => e,
    }
}

/// Whether a schema is the server's rather than the user's: `information_schema`, or any name under
/// the `pg_` prefix, which Postgres reserves for its own schemas (`CREATE SCHEMA pg_x` is an error).
/// That is `pg_catalog`, `pg_toast`, the session's `pg_temp` and every `pg_temp_N` and
/// `pg_toast_temp_N`. A table under one of these is not the table the DDL declares, even if the bare
/// names collide.
///
/// Over-approximated, which only refuses more: compared lower-cased, though a quoted `"PG_CATALOG"`
/// is a schema a user may create, and `information_schema` as a whole, though a superuser may add a
/// table of their own to it.
pub(crate) fn system_schema(schema: &str) -> bool {
    let s = schema.to_lowercase();
    s.starts_with("pg_") || s == "information_schema"
}

/// Whether a relation reference names a relation Postgres reads from a system schema, whatever the
/// DDL declares under that name:
///
/// * **A bare `pg_*` name.** Postgres searches `pg_catalog` before the search path unless the path
///   names it, so `FROM pg_attribute` reads `pg_catalog.pg_attribute` even after a `CREATE TABLE
///   pg_attribute` has put a table of that name in `public`. Postgres documents that its system
///   relations keep the `pg_` prefix so that they cannot collide with user tables that avoid it, so
///   the prefix is the rule, not a list of one major's catalog: a list that misses a relation a newer
///   major adds would lower that relation against the DDL. A user table named `pg_*` is read
///   through its schema (`public.pg_x`), which this does not refuse.
/// * **Any qualifier that is a system schema** (`system_schema`): `information_schema`, or any name
///   under the `pg_` prefix Postgres reserves. `pg_catalog.pg_attribute` is the catalog's even
///   when the DDL "declares" it, since Postgres would not run that `CREATE TABLE`.
///
/// Lower-cased, as `safe_to_strip` keys a bare name, so `"PG_X"` (not `pg_x` to Postgres) is
/// refused too; that costs only a refusal. A part that is not an identifier counts as no name.
pub fn system_relation(name: &ObjectName) -> bool {
    let parts: Vec<String> =
        name.0.iter().map(|p| p.as_ident().map(|id| id.value.to_lowercase()).unwrap_or_default()).collect();
    system_path(&parts)
}

/// [`system_relation`] over a table's label (`catalog::Table::name`), its dotted, lower-cased name.
/// Lower-cased and split at every `.`, as `system_relation` over-approximates: a quoted
/// `"PG_CATALOG".t`, or a one-part `"pg_catalog.t"`, is refused too, which costs only a refusal.
pub(crate) fn system_key(key: &str) -> bool {
    system_path(&key.split('.').map(str::to_string).collect::<Vec<_>>())
}

fn system_path(parts: &[String]) -> bool {
    match parts.split_last() {
        Some((bare, [])) => bare.starts_with("pg_"),
        Some((_, qualifier)) => qualifier.iter().any(|q| system_schema(q)),
        None => false,
    }
}

/// Drop the schema/database qualifier from table references: `part_16.orders` -> `orders`.
///
/// The corpus's queries name their tables through a shard or tenant schema while the DDL collected
/// alongside them declares the bare name. Nothing then resolves, and the pair is refused for having
/// no base tables at all — so this is a *naming* fix, not a semantic rewrite: it makes two spellings
/// of the same table agree.
///
/// It is still a rewrite that can be wrong, in one specific way, so it is all-or-nothing **for the
/// pair**: the guards read every table reference of both queries, and either both are stripped or
/// neither is.
///
/// * **A system schema anywhere stops it.** `pg_catalog.x` is not the user's `x`, and folding one
///   into the other would silently answer a question about the wrong table. An unresolved reference
///   downstream is a refusal; a silent rename is not.
/// * **A bare name reached through two different qualifiers stops it.** `a.orders` and `b.orders`
///   are two tables, and stripping would merge them into one — turning a join between two relations
///   into a self-join, which changes the answer rather than the spelling. That holds across the
///   pair as much as within a query: `SELECT a FROM s1.t` against `SELECT a FROM s2.t` reads two
///   tables, and stripping each side on its own would make them one query. Qualifiers are compared
///   under Postgres's folding, so `"S1".t` and `s1.t` are two schemas too.
///
/// Column qualifiers are left as they are. A three-part `part_16.orders.id` resolves on its last
/// two parts, so once the table is bare the column already matches it.
pub fn strip_schema(queries: &mut [Query]) {
    let mut names = CollectTableNames(Vec::new());
    for q in queries.iter() {
        // The read-only `Visit`, not `VisitMut`: the guards have to see every table reference of
        // the pair before the first one is rewritten.
        let _ = Visit::visit(q, &mut names);
    }
    if !safe_to_strip(&names.0) {
        return;
    }
    for q in queries {
        let _ = q.visit(&mut StripQualifier);
    }
}

/// Resolve each table reference of the pair against the declared catalog, where [`strip_schema`]
/// strips qualifiers without one.
///
/// A reference the catalog declares as written is that table, qualifier and all: with both `t` and
/// `s.t` declared, `FROM s.t` is `s.t`, and stripping it would read the other table, whose keys and
/// columns are not `s.t`'s. Any other reference is stripped under [`strip_schema`]'s pair-wide guards
/// and resolves as a bare name: to a table declared bare, else to `public`'s, else to the one table of
/// that name in any schema the catalog declares. That last step takes the input's DDL as the tables
/// its queries read, as the raw-DDL reader always has: `create table s.t` with `FROM t` on both sides
/// assumes the session's search path finds `s.t`. A bare name two schemas declare, and no bare or
/// `public` one, stays unresolved, and lowering refuses it. A reference the guards keep qualified is
/// left as written, so a bare `t` against `s.t` reads two tables or is refused.
///
/// One case of a bare name beside its qualified form is not a collision here: the DDL declares the
/// table bare, declares no other relation of that name, and itself names the table through that
/// qualifier (`CREATE INDEX … ON s.t`; [`Catalog::also_named`][crate::catalog::Catalog::also_named]).
/// The pair is then stripped as any other and both spellings resolve to the one table (#91). A
/// qualifier only the queries write keeps the pair refused: which schema a bare name lands in is
/// the session's search path, which no input states.
pub fn resolve_tables(queries: &mut [Query], cat: &crate::catalog::Catalog) {
    let mut names = CollectTableNames(Vec::new());
    let mut bound = CollectCteNames(Vec::new());
    for q in queries.iter() {
        let _ = Visit::visit(q, &mut names);
        let _ = Visit::visit(q, &mut bound);
    }
    let strip = safe_to_strip_where(&names.0, &|bare, qualifier| cat.also_named(bare, qualifier));
    for q in queries {
        let _ = q.visit(&mut ResolveTable { cat, strip, bound: &bound.0 });
    }
}

/// The names a `WITH` still binds: a reference to one is the binding, never a table to resolve.
struct CollectCteNames(Vec<String>);

impl Visitor for CollectCteNames {
    type Break = ();

    fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<Self::Break> {
        if let Some(w) = &q.with {
            // Folded, as `inline_ctes` binds a use to its binding: `WITH "T"` binds no `t`.
            self.0.extend(w.cte_tables.iter().map(|c| crate::dml::fold_ident(&c.alias.name)));
        }
        ControlFlow::Continue(())
    }
}

struct ResolveTable<'a> {
    cat: &'a crate::catalog::Catalog,
    strip: bool,
    bound: &'a [String],
}

impl VisitorMut for ResolveTable<'_> {
    type Break = ();

    fn pre_visit_relation(&mut self, name: &mut ObjectName) -> ControlFlow<Self::Break> {
        let cat = self.cat;
        if !self.strip || cat.declares(name) {
            return ControlFlow::Continue(());
        }
        if name.0.len() > 1 {
            name.0.drain(..name.0.len() - 1);
        }
        // Folded, as the catalog compares it: a bare `"T"` is no declared `t`.
        let Some(bare) = name.0.last().and_then(|p| p.as_ident()).map(crate::dml::fold_ident) else {
            return ControlFlow::Continue(());
        };
        if self.bound.contains(&bare) {
            return ControlFlow::Continue(());
        }
        if let Some(i) = cat.resolve_bare(&bare) {
            // Spelled so that lowering, folding it again, finds exactly this path: a part that is
            // not already lower case is quoted.
            let path = &cat.tables[i].path;
            *name = ObjectName(path.iter().map(|p| ObjectNamePart::Identifier(crate::dml::spelled(p))).collect());
        }
        ControlFlow::Continue(())
    }
}

struct CollectTableNames(Vec<ObjectName>);

impl Visitor for CollectTableNames {
    type Break = ();

    fn pre_visit_relation(&mut self, name: &ObjectName) -> ControlFlow<Self::Break> {
        self.0.push(name.clone());
        ControlFlow::Continue(())
    }
}

struct StripQualifier;

impl VisitorMut for StripQualifier {
    type Break = ();

    fn pre_visit_relation(&mut self, name: &mut ObjectName) -> ControlFlow<Self::Break> {
        if name.0.len() > 1 {
            name.0.drain(..name.0.len() - 1);
        }
        ControlFlow::Continue(())
    }
}

/// The two guards, checked over every table reference of the pair before any of them is touched.
///
/// The bare name and the qualifier are both compared under Postgres's folding, an unquoted part
/// lower-cased and a quoted one as written. The bare name, because that is how the catalog and
/// lowering will look it up: `s1."T"` and `s2.t` end up at two tables there (`"T"` finds no `t`), so
/// they are two bare names here. The qualifier, because nothing downstream sees it once it is
/// stripped: `"S1"` and `s1` are two schemas, and only this check can keep them apart.
pub(crate) fn safe_to_strip(names: &[ObjectName]) -> bool {
    safe_to_strip_where(names, &|_, _| false)
}

/// [`safe_to_strip`], but for a bare name written bare and through one qualifier where `one_table`
/// says the two are one table. It is given the folded bare name and the qualifier's folded parts.
fn safe_to_strip_where(names: &[ObjectName], one_table: &dyn Fn(&str, &[String]) -> bool) -> bool {
    // Per bare name, the qualifiers it was written with, each once.
    let mut seen: HashMap<String, Vec<Vec<String>>> = HashMap::new();
    for n in names {
        let Some(bare) = n.0.last().and_then(|p| p.as_ident()).map(crate::dml::fold_ident) else {
            return false;
        };
        // Lower-cased, as `system_relation` reads a name: a quoted `"PG_X"` is no system relation,
        // but stopping on it costs only a refusal.
        if bare.to_lowercase().starts_with("pg_") {
            return false;
        }
        let qualifier = n.0[..n.0.len() - 1]
            .iter()
            .map(|p| p.as_ident().map(crate::dml::fold_ident).unwrap_or_default())
            .collect::<Vec<_>>();
        // The system schemas, as `system_relation` reads them, and `sys`, which is no Postgres schema
        // but names a catalog elsewhere. Every `pg_` schema counts: `pg_toast.t` or `pg_temp_3.t`
        // stripped to `t` would read the DDL's `t`, which neither is.
        if qualifier.iter().any(|q| system_schema(q) || q.eq_ignore_ascii_case("sys")) {
            return false;
        }
        let spellings = seen.entry(bare).or_default();
        if !spellings.contains(&qualifier) {
            spellings.push(qualifier);
        }
    }
    // Two spellings of one bare name are two tables until proven otherwise.
    seen.iter().all(|(bare, spellings)| match spellings.as_slice() {
        [_] => true,
        [a, b] => {
            let (bare_one, qualified) = if a.is_empty() { (a, b) } else { (b, a) };
            bare_one.is_empty() && one_table(bare, qualified)
        }
        _ => false,
    })
}

/// The output column each `ORDER BY` key of this query sorts by, as a position in its select list,
/// or `None` when some key is not one of the columns the query returns.
///
/// A key is resolved as Postgres resolves it: an integer constant is a position, as the lowering
/// reads one in the dialect, and another constant no column; a bare name is the output
/// column of that name, and only when no output column has it, an expression over the input; and
/// anything else is an expression over the input. An expression is a returned column only when the
/// select list computes it, spelled the same way, and in the MySQL dialect holds no query, which
/// MySQL matches with no item, and is spelled as no other item, which MySQL may sort by in its
/// place. Conservative by construction: it answers only for
/// keys it can match, so an ordering it cannot analyse blocks the strip rather than being assumed
/// harmless.
fn order_positions(q: &Query) -> Option<Vec<usize>> {
    order_key_positions(q)?.into_iter().collect()
}

/// [`order_positions`] key by key: for each `ORDER BY` key of this query, the position in its
/// select list of the column it sorts by, or `None` of a key that is not one of the columns the
/// query returns, as far as the text says. `None` for the whole clause where the text places no
/// key at all: the body is no plain select, or its select list has a `*`.
pub(crate) fn order_key_positions(q: &Query) -> Option<Vec<Option<usize>>> {
    let Some(order_by) = &q.order_by else { return Some(Vec::new()) };
    let OrderByKind::Expressions(keys) = &order_by.kind else { return None };
    let SetExpr::Select(select) = &*q.body else { return None };

    // Each item as its output name, where this can tell it, and its expression as text. The text keeps
    // its quoting, so a key spelled the same way is the same value. The name is under Postgres's
    // folding (an unquoted name lower-cased, a quoted one as written), and is taken only from an
    // alias or a column; an expression's name is Postgres's choice (`CAST(a AS TEXT)` is named `a`,
    // `count(*)` is `count`), and is left unknown. Matching an alias by its text instead would let
    // the unquoted key `A`, which is the input column `a`, meet the alias `"A"`, and the key `t.a`
    // meet an alias `"t.a"`.
    let mut items: Vec<(Option<String>, String)> = Vec::new();
    for item in &select.projection {
        items.push(match item {
            // A star projects everything the sources have, but working out *which* columns, and at
            // which positions, is name resolution, which has not run yet. Refuse rather than guess.
            SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(..) => return None,
            SelectItem::UnnamedExpr(e) => {
                let name = match e {
                    Expr::Identifier(id) => Some(crate::dml::fold_ident(id)),
                    Expr::CompoundIdentifier(parts) => parts.last().map(crate::dml::fold_ident),
                    _ => None,
                };
                (name, e.to_string())
            }
            SelectItem::ExprWithAlias { expr, alias } => (Some(crate::dml::fold_ident(alias)), expr.to_string()),
            // A Spark multi-alias projection expands one expression into several output columns;
            // which key maps to which is not something this needs to work out to refuse.
            SelectItem::ExprWithAliases { .. } => return None,
        });
    }

    let position = |key: &sqlparser::ast::OrderByExpr| -> Option<usize> {
        {
            // `ORDER BY 2` is the second output column, and so is a position as the lowering reads
            // one (`lower::key_position`): `ORDER BY (2)`, and in PostgreSQL `ORDER BY -(-2)`. A
            // constant that is no position, and a key the lowering rejects or refuses, leave the
            // clause to the lowering.
            match crate::lower::key_position(&key.expr, "ORDER BY") {
                Ok(Some(n)) => {
                    return usize::try_from(n).ok().filter(|i| (1..=items.len()).contains(i)).map(|i| i - 1);
                }
                Ok(None) if !matches!(crate::casts::unwrap_nested(&key.expr), Expr::Value(_)) => {}
                _ => return None,
            }
            if let Expr::Identifier(id) = &key.expr {
                let name = crate::dml::fold_ident(id);
                let named: Vec<usize> = (0..items.len()).filter(|&i| items[i].0.as_ref() == Some(&name)).collect();
                if let Some(&first) = named.first() {
                    // Two output columns of one name: Postgres sorts by them only if they are the
                    // same expression, which then sorts the same either way.
                    return named.iter().all(|&i| items[i].1 == items[first].1).then_some(first);
                }
                // No output column has the name as far as this can tell, but an expression's name
                // could be it, and then Postgres sorts by that column, not by the input.
                if items.iter().any(|(n, _)| n.is_none()) {
                    return None;
                }
            }
            // MySQL takes a key that holds a query for no select item written alike, and reads it on
            // its own (`lower::holds_query`): it rejects `SELECT DISTINCT (SELECT …) AS m … ORDER BY
            // (SELECT …) LIMIT 2` where the subquery reads a column the select list does not hold
            // (ERROR 3065). Left in place, the clause is read by the lowering, which says so.
            let mysql = crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false });
            if mysql && crate::lower::holds_query(&key.expr) {
                return None;
            }
            let text = key.expr.to_string();
            let found = items.iter().position(|(_, e)| *e == text);
            // MySQL sorts by the first select item it takes the key for (`Item::eq`), which may be
            // another than the one written as the key, of another value: `CASE WHEN b THEN c ELSE a
            // END` before `CASE a WHEN b THEN c END` (`lower::mysql_key_items_agree`). Where another
            // item is spelled as the key, the clause is left to the lowering.
            if found.is_some() && crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false }) {
                let spelled = crate::lower::mysql_spelling(&key.expr);
                let another = select.projection.iter().any(|item| match item {
                    SelectItem::UnnamedExpr(x) | SelectItem::ExprWithAlias { expr: x, .. } => {
                        x.to_string() != text && crate::lower::mysql_spelling(x) == spelled
                    }
                    _ => false,
                });
                if another {
                    return None;
                }
            }
            found
        }
    };
    // MySQL keeps more digits of a quotient of `/` or `AVG` than it shows (`mysql::holds_quotient`),
    // and a sort reads it. MySQL 8.4.13 sorted by the shown digits on every path probed, which
    // nothing here proves it does on all, so a key whose item spells a quotient is no output
    // column to the strip: left in place, the clause reaches the plan, where `mysql::check_plan`
    // refuses a sort by one.
    let quotient = |i: usize| {
        crate::dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false })
            && match select.projection.get(i) {
                Some(SelectItem::UnnamedExpr(x) | SelectItem::ExprWithAlias { expr: x, .. }) => {
                    crate::mysql::holds_quotient(x)
                }
                _ => true,
            }
    };
    Some(keys.iter().map(|key| position(key).filter(|&i| !quotient(i))).collect())
}

#[cfg(test)]
mod tests {

    use super::*;

    /// Parse one expression, fix it, and render it back with explicit parentheses implied by shape.
    fn fixed(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, &format!("SELECT 1 WHERE {sql}"))
            .expect("parses");
        fix_precedence(&mut st).expect("no refusal");
        shape(selection(&st))
    }

    fn err(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, &format!("SELECT 1 WHERE {sql}"))
            .expect("parses");
        match fix_precedence(&mut st) {
            Err(e) => e.to_string(),
            Ok(()) => panic!("should refuse: {sql}"),
        }
    }

    fn selection(st: &[Statement]) -> &Expr {
        let Statement::Query(q) = &st[0] else { panic!("query") };
        let sqlparser::ast::SetExpr::Select(s) = &*q.body else { panic!("select") };
        s.selection.as_ref().expect("where")
    }

    /// Fully-parenthesised rendering, so the assertions are about tree shape and not about how
    /// `Display` chooses to print it.
    fn shape(e: &Expr) -> String {
        match e {
            Expr::BinaryOp { left, op, right } => {
                format!("({} {op} {})", shape(left), shape(right))
            }
            Expr::IsDistinctFrom(a, b) => format!("({} IDF {})", shape(a), shape(b)),
            Expr::IsNotDistinctFrom(a, b) => format!("({} INDF {})", shape(a), shape(b)),
            Expr::Nested(x) => format!("[{}]", shape(x)),
            other => other.to_string(),
        }
    }

    // The next three pin the parser: these are the inputs sqlparser 0.62 mis-parsed. Should a
    // release bring the bug back, the guard refuses them and `fixed` panics here.

    #[test]
    fn conjunction_stays_outside_the_comparison() {
        assert_eq!(fixed("a IS DISTINCT FROM 1 AND b = 2"), "((a IDF 1) AND (b = 2))");
        assert_eq!(fixed("a IS NOT DISTINCT FROM 1 OR b = 2"), "((a INDF 1) OR (b = 2))");
    }

    #[test]
    fn and_or_precedence_is_kept_around_the_comparison() {
        assert_eq!(fixed("a IS DISTINCT FROM 1 OR b AND c"), "((a IDF 1) OR (b AND c))");
        assert_eq!(fixed("a IS DISTINCT FROM 1 AND b OR c"), "(((a IDF 1) AND b) OR c)");
    }

    #[test]
    fn nested_comparisons_parse_as_a_left_associative_conjunction() {
        assert_eq!(
            fixed("a IS DISTINCT FROM 1 AND b IS DISTINCT FROM 2 AND c"),
            "(((a IDF 1) AND (b IDF 2)) AND c)"
        );
    }

    #[test]
    fn parentheses_are_left_alone() {
        assert_eq!(fixed("a IS DISTINCT FROM (1 AND b)"), "(a IDF [(1 AND b)])");
    }

    #[test]
    fn already_correct_trees_are_untouched() {
        assert_eq!(fixed("a IS DISTINCT FROM 1"), "(a IDF 1)");
        assert_eq!(fixed("a = 1 AND b IS DISTINCT FROM 2"), "((a = 1) AND (b IDF 2))");
        assert_eq!(fixed("a IS DISTINCT FROM b + 1"), "(a IDF (b + 1))");
    }

    #[test]
    fn chained_is_operators_are_refused_in_either_nesting() {
        assert!(err("a IS DISTINCT FROM b IS NULL").contains("non-associative"));
        assert!(err("a IS NULL IS DISTINCT FROM b").contains("non-associative"));
        assert!(err("a IS DISTINCT FROM b IS NOT DISTINCT FROM c").contains("non-associative"));
        assert_eq!(fixed("(a IS DISTINCT FROM b) IS NULL"), "(a IS DISTINCT FROM b) IS NULL");
    }

    #[test]
    fn a_not_operand_is_refused() {
        assert!(err("a IS DISTINCT FROM NOT b").contains("NOT"));
    }

    /// #325: sqlparser ranks the regular-expression operators with the comparisons, Postgres with
    /// `||`. Every shape where the two readings part is refused, on either side of the operator.
    #[test]
    fn a_regex_operator_beside_an_operator_postgres_groups_otherwise_is_refused() {
        for sql in [
            // An operator of Postgres's any-other-operator level on the right.
            "s ~ r || 'a'",
            "s !~ r || 'a'",
            "s ~* r || 'a'",
            "s !~* r || 'a'",
            "s ~ r || 'a' || 'b'",
            "s ~ j ->> 'k'",
            "s ~ j -> 'k'",
            "s ~ x @> y",
            "s ~ x && y",
            "s ~ x | y",
            "s ~ x & y",
            "s ~ x << 1",
            // A test of the level between, on the right.
            "s ~ r LIKE 'a'",
            "s ~ r NOT ILIKE 'a'",
            "s ~ r SIMILAR TO 'a'",
            "s ~ r BETWEEN 'a' AND 'b'",
            "s ~ r IN ('a')",
            // A comparison, or such a test, on the left.
            "p = s ~ r",
            "p <> s ~ r",
            "p < s ~* r",
            "p >= s !~ r",
            "p LIKE s ~ r",
            "p BETWEEN 'a' AND s ~ r",
            "p = s ~ ANY(xs)",
            "p LIKE s ~ ALL(xs)",
        ] {
            assert!(err(sql).contains("regular-expression operator"), "{sql}");
        }
        // Inside a larger tree, and in a select list.
        assert!(err("a = 1 AND s ~ r || 'a'").contains("regular-expression operator"));
        let mut st = crate::parse::sql(&crate::DIALECT, "SELECT s ~ r || 'a' FROM t").expect("parses");
        assert!(fix_precedence(&mut st).is_err());
    }

    /// [`fixed`], and then the special forms desugared.
    fn desugared(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, &format!("SELECT 1 WHERE {sql}")).expect("parses");
        fix_precedence(&mut st).expect("no refusal");
        desugar_special_forms(&mut st);
        shape(selection(&st))
    }

    /// An operator written `OPERATOR(..)` binds as `||` does to Postgres, whichever operator it
    /// names, and as `LIKE` does to sqlparser. Every shape where the two readings part is refused.
    #[test]
    fn a_named_operator_beside_an_operator_postgres_groups_otherwise_is_refused() {
        for sql in [
            // An operator of Postgres's any-other-operator level on the right, which Postgres
            // applies to the named operator's result.
            "a OPERATOR(pg_catalog.=) b || c",
            "a OPERATOR(pg_catalog.=) j ->> 'k'",
            "a OPERATOR(pg_catalog.<>) x & y",
            "a OPERATOR(pg_catalog.||) b || c",
            "a OPERATOR(=) b || c",
            // A pattern match or a range test on the left, whose last operand Postgres gives the
            // named operator.
            "x LIKE a OPERATOR(pg_catalog.||) b",
            "x NOT ILIKE a OPERATOR(pg_catalog.||) b",
            "x SIMILAR TO a OPERATOR(pg_catalog.||) b",
            "x BETWEEN l AND h OPERATOR(pg_catalog.=) c",
        ] {
            assert!(err(sql).contains("OPERATOR(..)"), "{sql}");
        }
        // As the operand of a regular-expression operator it is refused by that one's rule.
        assert!(err("s ~ a OPERATOR(pg_catalog.=) b").contains("regular-expression operator"));
        // Inside a larger tree, and in a select list.
        assert!(err("p = 1 AND a OPERATOR(pg_catalog.=) b || c").contains("OPERATOR(..)"));
        let in_a_list = "SELECT a OPERATOR(pg_catalog.=) b || c FROM t";
        let mut st = crate::parse::sql(&crate::DIALECT, in_a_list).expect("parses");
        assert!(fix_precedence(&mut st).is_err());
        // An operator the frontend does not read by its name is not looked at: it is refused where
        // it is lowered.
        assert_eq!(fixed("a OPERATOR(public.=) b || c"), "(a OPERATOR(public.=) (b || c))");
    }

    /// Where both parsers group it alike, a built-in operator written by name is the bare operator
    /// in parentheses, and each operand that is not one unit is in parentheses of its own: the
    /// tree is kept for a reader of the bare operator's precedence.
    #[test]
    fn a_named_operator_is_the_bare_operator_in_parentheses() {
        assert_eq!(desugared("a OPERATOR(pg_catalog.=) b"), "[(a = b)]");
        assert_eq!(desugared("$1 OPERATOR(pg_catalog.=) a"), "[($1 = a)]");
        // Every `OPERATOR(..)` has one precedence and groups from the left.
        assert_eq!(desugared("a OPERATOR(pg_catalog.+) b OPERATOR(pg_catalog.*) c"), "[([(a + b)] * c)]");
        assert_eq!(desugared("a OPERATOR(pg_catalog.-) b OPERATOR(pg_catalog.-) c"), "[([(a - b)] - c)]");
        // The arithmetic operators bind tighter, on either side.
        assert_eq!(desugared("a OPERATOR(pg_catalog.*) b + c"), "[(a * [(b + c)])]");
        assert_eq!(desugared("a + b OPERATOR(pg_catalog.*) c"), "[([(a + b)] * c)]");
        // An operator of its own level on the left groups first.
        assert_eq!(desugared("x || a OPERATOR(pg_catalog.=) b"), "[([(x || a)] = b)]");
        // The comparisons, `IS`, `NOT`, `AND` bind looser.
        assert_eq!(desugared("x < a OPERATOR(pg_catalog.=) b"), "(x < [(a = b)])");
        assert_eq!(desugared("a OPERATOR(pg_catalog.=) b < c"), "([(a = b)] < c)");
        assert_eq!(desugared("NOT a OPERATOR(pg_catalog.=) b"), "NOT (a = b)");
        assert_eq!(desugared("a OPERATOR(pg_catalog.=) b IS NULL"), "(a = b) IS NULL");
        assert_eq!(desugared("a OPERATOR(pg_catalog.=) b IN (true)"), "(a = b) IN (true)");
        assert_eq!(
            desugared("a OPERATOR(pg_catalog.=) b AND c OPERATOR(pg_catalog.<>) d"),
            "([(a = b)] AND [(c <> d)])"
        );
        // An operand in parentheses, a cast and a call are each one unit.
        assert_eq!(desugared("a OPERATOR(pg_catalog.=) (b || c)"), "[(a = [(b || c)])]");
        assert_eq!(desugared("a::int OPERATOR(pg_catalog.=) f(b)"), "[(a::INT = f(b))]");
        // The names: `pg_catalog` as Postgres folds it, or no schema; `!=` is `<>`.
        assert_eq!(desugared("a OPERATOR(PG_CATALOG.<=) b"), "[(a <= b)]");
        assert_eq!(desugared("a OPERATOR(\"pg_catalog\".>=) b"), "[(a >= b)]");
        assert_eq!(desugared("a OPERATOR(pg_catalog.!=) b"), "[(a <> b)]");
        assert_eq!(desugared("a OPERATOR(pg_catalog.<) b"), "[(a < b)]");
        assert_eq!(desugared("a OPERATOR(pg_catalog.>) b"), "[(a > b)]");
        assert_eq!(desugared("a OPERATOR(pg_catalog./) b"), "[(a / b)]");
        assert_eq!(desugared("a OPERATOR(pg_catalog.%) b"), "[(a % b)]");
        assert_eq!(desugared("a OPERATOR(pg_catalog.||) b"), "[(a || b)]");
        assert_eq!(desugared("a OPERATOR(=) b"), "[(a = b)]");
    }

    /// An operator named in a schema of the user's, or one the frontend reads no bare form of by
    /// name, stays the operator the lowering refuses.
    #[test]
    fn an_operator_named_elsewhere_is_left_as_written() {
        for sql in [
            "a OPERATOR(public.=) b",
            "a OPERATOR(\"PG_CATALOG\".=) b",
            "a OPERATOR(s.pg_catalog.=) b",
            "a OPERATOR(pg_catalog.~) b",
            "a OPERATOR(pg_catalog.@>) b",
            "a OPERATOR(pg_catalog.^) b",
        ] {
            let mut st = crate::parse::sql(&crate::DIALECT, &format!("SELECT 1 WHERE {sql}")).expect("parses");
            fix_precedence(&mut st).expect("no refusal");
            desugar_special_forms(&mut st);
            let named = matches!(selection(&st), Expr::BinaryOp { op: BinaryOperator::PGCustomBinaryOperator(_), .. });
            assert!(named, "{sql}");
        }
    }

    /// The shapes both parsers group alike are not refused, and neither is one in parentheses.
    #[test]
    fn a_regex_operator_grouped_as_postgres_groups_it_is_left_alone() {
        assert_eq!(fixed("s || 'x' ~ r"), "((s || 'x') ~ r)");
        assert_eq!(fixed("s ~ r = p"), "((s ~ r) = p)");
        assert_eq!(fixed("s ~ r + 1"), "(s ~ (r + 1))");
        assert_eq!(fixed("s ~ r * 2 - 1"), "(s ~ ((r * 2) - 1))");
        assert_eq!(fixed("s ~ r ~ 'a'"), "((s ~ r) ~ 'a')");
        assert_eq!(fixed("a = 1 AND s ~ r"), "((a = 1) AND (s ~ r))");
        assert_eq!(fixed("NOT s ~ r"), "NOT s ~ r");
        assert_eq!(fixed("s ~ r IS NULL"), "s ~ r IS NULL");
        assert_eq!(fixed("s ~ (r || 'a')"), "(s ~ [(r || 'a')])");
        assert_eq!(fixed("(s ~ r) || 'a'"), "([(s ~ r)] || 'a')");
        assert_eq!(fixed("p = (s ~ r)"), "(p = [(s ~ r)])");
        assert_eq!(fixed("s ~ r::text"), "(s ~ r::TEXT)");
        assert_eq!(fixed("s IN ('a') ~ r"), "(s IN ('a') ~ r)");
        assert_eq!(fixed("s ~ ANY(xs)"), "s ~ ANY(xs)");
    }

    /// The 0.62 tree, built by hand because no parser in use produces it any more: without this the
    /// guard's first branch would have no test that can fail.
    #[test]
    fn the_old_mis_parse_tree_is_refused() {
        let mut st =
            crate::parse::sql(&crate::DIALECT, "SELECT 1 WHERE a IS DISTINCT FROM (1 AND b)")
                .expect("parses");
        let Statement::Query(q) = &mut st[0] else { panic!("query") };
        let sqlparser::ast::SetExpr::Select(s) = &mut *q.body else { panic!("select") };
        let Some(Expr::IsDistinctFrom(_, r)) = s.selection.as_mut() else { panic!("idf") };
        let Expr::Nested(inner) = std::mem::replace(&mut **r, placeholder()) else {
            panic!("nested")
        };
        **r = *inner;
        let e = fix_precedence(&mut st).expect_err("the bare AND/OR shape must be refused");
        assert!(e.to_string().contains("0.62 mis-parse"), "{e}");
    }

    /// Round-trip one statement through the strip. The cases below are this rewrite's
    /// specification.
    fn stripped(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
        strip_in_exists_distinct(&mut st);
        st[0].to_string()
    }

    /// Unchanged means the guard held. Spelled as its own helper so the negative cases read as
    /// "this is not rewritten" rather than as a string comparison against themselves.
    fn unchanged(sql: &str) {
        assert_eq!(stripped(sql), sql, "should not be rewritten");
    }

    #[test]
    fn strips_distinct_in_the_two_subquery_positions() {
        assert_eq!(
            stripped("SELECT x FROM a WHERE x IN (SELECT DISTINCT e FROM t)"),
            "SELECT x FROM a WHERE x IN (SELECT e FROM t)"
        );
        assert_eq!(
            stripped("SELECT x FROM a WHERE EXISTS (SELECT DISTINCT e FROM t)"),
            "SELECT x FROM a WHERE EXISTS (SELECT e FROM t)"
        );
        assert_eq!(
            stripped("SELECT x FROM a WHERE x NOT IN (SELECT DISTINCT e FROM t)"),
            "SELECT x FROM a WHERE x NOT IN (SELECT e FROM t)"
        );
    }

    /// A `DISTINCT` anywhere else is observable and stays: only the `IN`/`EXISTS` position is one
    /// where multiplicity cannot be seen.
    #[test]
    fn leaves_distinct_alone_outside_those_positions() {
        unchanged("SELECT DISTINCT x FROM a WHERE x IN (SELECT e FROM t)");
        unchanged("SELECT x FROM (SELECT DISTINCT e AS x FROM t) s");
    }

    /// t = {1, 1, 2}: `DISTINCT … LIMIT 2` is {1, 2}, `LIMIT 2` alone is {1}. `FETCH FIRST` is a
    /// separate field on the query and has to be checked separately from `LIMIT`.
    #[test]
    fn keeps_distinct_under_a_row_slice() {
        unchanged("SELECT x FROM a WHERE x IN (SELECT DISTINCT e FROM t ORDER BY e LIMIT 2)");
        unchanged("SELECT x FROM a WHERE x IN (SELECT DISTINCT e FROM t ORDER BY e OFFSET 1)");
        unchanged("SELECT x FROM a WHERE x IN (SELECT DISTINCT e FROM t LIMIT 2 OFFSET 1)");
        unchanged(
            "SELECT x FROM a WHERE x IN (SELECT DISTINCT e FROM t FETCH FIRST 2 ROWS ONLY)",
        );
        // Uniform over EXISTS, where a bare LIMIT would in fact be harmless.
        unchanged("SELECT x FROM a WHERE EXISTS (SELECT DISTINCT e FROM t OFFSET 2)");
        unchanged("SELECT x FROM a WHERE EXISTS (SELECT DISTINCT e FROM t LIMIT 1)");
    }

    /// t = {(1,10), (1,20)}: `DISTINCT ON (k)` yields {10}, no modifier yields {10, 20}. It is a
    /// row-dropping operator wearing the same keyword.
    #[test]
    fn keeps_distinct_on() {
        unchanged("SELECT x FROM a WHERE x IN (SELECT DISTINCT ON (t.k) t.e FROM t ORDER BY t.k)");
        unchanged("SELECT x FROM a WHERE EXISTS (SELECT DISTINCT ON (t.k) t.e FROM t)");
    }

    /// Both guards are per-subquery. A blocked one does not freeze its siblings — a slice nested
    /// deeper runs before anything at this level and cannot see what is removed here.
    #[test]
    fn guards_are_per_subquery() {
        assert_eq!(
            stripped(
                "SELECT x FROM a WHERE x IN (SELECT DISTINCT e FROM t LIMIT 2) \
                 AND x IN (SELECT DISTINCT e FROM u)"
            ),
            "SELECT x FROM a WHERE x IN (SELECT DISTINCT e FROM t LIMIT 2) \
             AND x IN (SELECT e FROM u)"
        );
        assert_eq!(
            stripped(
                "SELECT x FROM a WHERE x IN \
                 (SELECT DISTINCT e FROM (SELECT v AS e FROM t LIMIT 3) s)"
            ),
            "SELECT x FROM a WHERE x IN (SELECT e FROM (SELECT v AS e FROM t LIMIT 3) s)"
        );
    }

    /// An explicit `ALL` is not a `DISTINCT` and there is nothing to remove; touching it would be a
    /// rendering change with no equivalence argument behind it.
    #[test]
    fn explicit_all_is_left_alone() {
        unchanged("SELECT x FROM a WHERE x IN (SELECT ALL e FROM t)");
    }

    // -----------------------------------------------------------------------
    // unnest_in_to_any
    // -----------------------------------------------------------------------

    /// Round-trip one statement through the `IN (SELECT unnest(A))` -> `= ANY(A)` rewrite.
    fn anyed(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
        unnest_in_to_any(&mut st, &HashMap::new());
        st[0].to_string()
    }

    /// The negative form: the guard held and the statement is untouched.
    fn not_anyed(sql: &str) {
        assert_eq!(anyed(sql), sql, "should not be rewritten");
    }

    #[test]
    fn rewrites_in_the_three_filter_positions() {
        assert_eq!(
            anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1))"),
            "SELECT x FROM a WHERE x = ANY($1)"
        );
        assert_eq!(
            anyed("SELECT k FROM a GROUP BY k HAVING max(x) IN (SELECT unnest($1))"),
            "SELECT k FROM a GROUP BY k HAVING max(x) = ANY($1)"
        );
        assert_eq!(
            anyed("SELECT x FROM a JOIN b ON b.id IN (SELECT unnest($1))"),
            "SELECT x FROM a JOIN b ON b.id = ANY($1)"
        );
        // An outer join's ON is still a filter for this purpose: a row whose ON is not TRUE is
        // null-extended, and NULL and FALSE are both not TRUE.
        assert_eq!(
            anyed("SELECT x FROM a LEFT JOIN b ON b.id IN (SELECT unnest($1))"),
            "SELECT x FROM a LEFT JOIN b ON b.id = ANY($1)"
        );
    }

    /// `= ANY (SELECT unnest(A))` is the `IN`, so it is rewritten where the `IN` is.
    #[test]
    fn any_over_an_unnest_subquery_is_rewritten_as_the_in_is() {
        assert_eq!(anyed("SELECT x FROM a WHERE x = ANY (SELECT unnest($1))"), "SELECT x FROM a WHERE x = ANY($1)");
        assert_eq!(
            anyed("SELECT x FROM a WHERE y > 0 AND (x = ANY ((SELECT DISTINCT UNNEST($1::int[]))))"),
            "SELECT x FROM a WHERE y > 0 AND (x = ANY($1::INT[]))"
        );
        // Not under a NOT, where NULL and FALSE part ways: there it is read as an array of its own.
        assert_eq!(
            anyed("SELECT x FROM a WHERE NOT (x = ANY (SELECT unnest($1)))"),
            "SELECT x FROM a WHERE NOT (x = ANY(q_op_srf_unnest($1)))"
        );
    }

    /// The pipeline's order: the operators are calls by the time the pass runs.
    fn arrayed(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
        demote_operators(&mut st);
        unnest_in_to_any(&mut st, &HashMap::new());
        st[0].to_string()
    }

    #[test]
    fn a_quantified_comparison_over_an_element_function_reads_its_rows_as_an_array() {
        for (sql, want) in [
            // `->>` and `->` over the call are part of the symbol, their other operand an argument.
            (
                "SELECT x FROM a WHERE x IN (SELECT jsonb_array_elements(j) ->> $1)",
                "SELECT x FROM a WHERE x = ANY(q_op_srf_jsonb_array_elements_jsonx_text(j, $1))",
            ),
            (
                "SELECT x FROM a WHERE x IN (SELECT DISTINCT (jsonb_array_elements(a.j)) -> 'k' AS e)",
                "SELECT x FROM a WHERE x = ANY(q_op_srf_jsonb_array_elements_jsonx(a.j, 'k'))",
            ),
            // The call alone, under each of the four spellings.
            (
                "SELECT x FROM a WHERE x = ANY (SELECT jsonb_array_elements_text(j -> $1))",
                "SELECT x FROM a WHERE x = ANY(q_op_srf_jsonb_array_elements_text(q_op_jsonx(j, $1)))",
            ),
            (
                "SELECT x FROM a WHERE x = SOME (SELECT json_array_elements_text(j))",
                "SELECT x FROM a WHERE x = ANY(q_op_srf_json_array_elements_text(j))",
            ),
            (
                "SELECT x FROM a WHERE x <> ALL (SELECT jsonb_array_elements_text(j))",
                "SELECT x FROM a WHERE NOT x = ANY(q_op_srf_jsonb_array_elements_text(j))",
            ),
            (
                "SELECT x FROM a WHERE x NOT IN (SELECT pg_catalog.unnest(tags))",
                "SELECT x FROM a WHERE NOT x = ANY(q_op_srf_unnest(tags))",
            ),
            // `NOT x IN (..)` is the tree `x NOT IN (..)` becomes.
            (
                "SELECT x FROM a WHERE NOT x IN (SELECT DISTINCT unnest(tags))",
                "SELECT x FROM a WHERE NOT x = ANY(q_op_srf_unnest(tags))",
            ),
            // In any position: the reading is exact, so it needs no filter around it.
            (
                "SELECT x IN (SELECT unnest(tags)) FROM a",
                "SELECT x = ANY(q_op_srf_unnest(tags)) FROM a",
            ),
            (
                "SELECT x FROM a WHERE (x IN (SELECT json_array_elements(j) ->> 'k')) IS NOT TRUE",
                "SELECT x FROM a WHERE (x = ANY(q_op_srf_json_array_elements_jsonx_text(j, 'k'))) IS NOT TRUE",
            ),
            // In a filter, `unnest` keeps the reading it had, which `= ANY(A)` on the other side meets.
            ("SELECT x FROM a WHERE x IN (SELECT unnest(tags))", "SELECT x FROM a WHERE x = ANY(tags)"),
        ] {
            assert_eq!(arrayed(sql), want);
        }
    }

    #[test]
    fn what_is_not_the_rows_of_one_element_function_is_left_alone() {
        for sql in [
            // A FROM: the function runs once for each of its rows.
            "SELECT x FROM a WHERE x IN (SELECT jsonb_array_elements(t.j) FROM t)",
            "SELECT x FROM a WHERE x = ANY(SELECT unnest(t.tags) FROM t WHERE t.k = $1)",
            // EXISTS asks whether there is a row, not what it holds.
            "SELECT x FROM a WHERE EXISTS (SELECT jsonb_array_elements(j))",
            // A slice, a second column, a row on the left.
            "SELECT x FROM a WHERE x IN (SELECT jsonb_array_elements_text(j) LIMIT 1)",
            "SELECT x FROM a WHERE (x, y) IN (SELECT unnest(p), unnest(q))",
            "SELECT x FROM a WHERE (x, y) NOT IN (SELECT jsonb_array_elements(j))",
            // A projection that is more than the call or one `->`/`->>` over it.
            "SELECT x FROM a WHERE x NOT IN (SELECT jsonb_array_elements_text(j)::INT)",
            "SELECT x FROM a WHERE x NOT IN (SELECT lower(jsonb_array_elements_text(j)))",
            "SELECT x FROM a WHERE x NOT IN (SELECT q_str_jsonx(j, jsonb_array_elements_text(k)))",
            // Not an element function, and not one argument.
            "SELECT x FROM a WHERE x NOT IN (SELECT generate_series(1, 3))",
            "SELECT x FROM a WHERE x NOT IN (SELECT unnest(p, q))",
            "SELECT x FROM a WHERE x NOT IN (SELECT jsonb_array_elements(j) WITHIN GROUP (ORDER BY 1))",
            // Another comparison.
            "SELECT x FROM a WHERE x < ANY(SELECT unnest(tags))",
            "SELECT x FROM a WHERE x = ALL(SELECT unnest(tags))",
        ] {
            assert_eq!(arrayed(sql), sql, "should not be rewritten");
        }
    }

    /// `count(*)` in `(SELECT unnest(ARRAY[count(*)]))` counts the one row of that subquery; out of
    /// it, the rows of a group of the query around it. So neither reading takes it out.
    #[test]
    fn an_aggregate_or_a_window_function_in_the_argument_stays_in_its_subquery() {
        for sql in [
            "SELECT g FROM t GROUP BY g HAVING g IN (SELECT unnest(ARRAY[count(*)]))",
            "SELECT g FROM t GROUP BY g HAVING g = ANY(SELECT unnest(ARRAY[count(*)]))",
            "SELECT g FROM t GROUP BY g HAVING g NOT IN (SELECT unnest(ARRAY[sum(1)]))",
            "SELECT g, g IN (SELECT unnest(ARRAY[count(*)])) FROM t",
            "SELECT g, g IN (SELECT unnest(ARRAY[row_number() OVER ()])) FROM t",
            "SELECT g FROM t WHERE g IN (SELECT unnest(array_agg(1)))",
            "SELECT g FROM t WHERE g IN (SELECT unnest(ARRAY[(SELECT count(*))]))",
            "SELECT g FROM t WHERE g IN (SELECT unnest(ARRAY[pg_catalog.count(*)]))",
            "SELECT g FROM t WHERE g IN (SELECT unnest(ARRAY[f(1) FILTER (WHERE true)]))",
            // The operand of `->>` leaves the subquery with the call.
            "SELECT g FROM t GROUP BY g HAVING g IN (SELECT q_str_jsonx(jsonb_array_elements($1), count(*)))",
            "SELECT g FROM t GROUP BY g HAVING g <> ALL(SELECT q_str_jsonx(jsonb_array_elements(max(j)), $1))",
        ] {
            assert_eq!(arrayed(sql), sql, "should not be rewritten");
        }
        // An aggregate the input declared is one too, and a scalar of the same shape is not.
        let declared = |aggregate| {
            let fns = HashMap::from([("TOTAL".to_string(), FnDecl { ret: "INTEGER".into(), aggregate })]);
            let sql = "SELECT g FROM t WHERE g IN (SELECT unnest(ARRAY[total(1)]))";
            let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
            unnest_in_to_any(&mut st, &fns);
            st[0].to_string()
        };
        assert_eq!(declared(true), "SELECT g FROM t WHERE g IN (SELECT unnest(ARRAY[total(1)]))");
        assert_eq!(declared(false), "SELECT g FROM t WHERE g = ANY(ARRAY[total(1)])");
    }

    /// The connectives the induction covers, and only those.
    #[test]
    fn rewrites_inside_a_parenthesized_join() {
        assert_eq!(
            anyed("SELECT x FROM a JOIN (b JOIN c ON c.id IN (SELECT unnest($1))) ON a.id = b.id"),
            "SELECT x FROM a JOIN (b JOIN c ON c.id = ANY($1)) ON a.id = b.id"
        );
    }

    #[test]
    fn descends_through_and_or_and_parens() {
        assert_eq!(
            anyed("SELECT x FROM a WHERE y = 1 AND (x IN (SELECT unnest($1)) OR z = 2)"),
            "SELECT x FROM a WHERE y = 1 AND (x = ANY($1) OR z = 2)"
        );
    }

    /// Every context where NULL and FALSE are told apart. Each of these would be a false proof
    /// against the `= ANY` spelling if it became `= ANY($1)`: `x = ANY(NULL::int[])` is NULL while
    /// `x IN (SELECT unnest(NULL::int[]))` is FALSE. So there the subquery's rows are an array of
    /// their own, `q_op_srf_unnest($1)`, which is `{}` over a NULL `$1`, and never `$1` itself.
    #[test]
    fn outside_a_positive_filter_the_rows_are_an_array_of_their_own() {
        for (sql, want) in [
            ("SELECT x FROM a WHERE NOT (x IN (SELECT unnest($1)))", "SELECT x FROM a WHERE NOT (x = ANY(q_op_srf_unnest($1)))"),
            (
                "SELECT x FROM a WHERE (x IN (SELECT unnest($1))) IS NULL",
                "SELECT x FROM a WHERE (x = ANY(q_op_srf_unnest($1))) IS NULL",
            ),
            (
                "SELECT x FROM a WHERE (x IN (SELECT unnest($1))) IS NOT NULL",
                "SELECT x FROM a WHERE (x = ANY(q_op_srf_unnest($1))) IS NOT NULL",
            ),
            ("SELECT x IN (SELECT unnest($1)) FROM a", "SELECT x = ANY(q_op_srf_unnest($1)) FROM a"),
            // What a `CASE` compares or returns is a value: its operand, the `WHEN` of an operand
            // and a result.
            (
                "SELECT CASE x IN (SELECT unnest($1)) WHEN true THEN 1 ELSE 2 END FROM a",
                "SELECT CASE x = ANY(q_op_srf_unnest($1)) WHEN true THEN 1 ELSE 2 END FROM a",
            ),
            (
                "SELECT CASE true WHEN x IN (SELECT unnest($1)) THEN 1 ELSE 2 END FROM a",
                "SELECT CASE true WHEN x = ANY(q_op_srf_unnest($1)) THEN 1 ELSE 2 END FROM a",
            ),
            (
                "SELECT CASE WHEN y > 0 THEN x IN (SELECT unnest($1)) ELSE x IN (SELECT unnest($2)) END FROM a",
                "SELECT CASE WHEN y > 0 THEN x = ANY(q_op_srf_unnest($1)) ELSE x = ANY(q_op_srf_unnest($2)) END FROM a",
            ),
            (
                "SELECT x FROM a WHERE coalesce(x IN (SELECT unnest($1)), false)",
                "SELECT x FROM a WHERE coalesce(x = ANY(q_op_srf_unnest($1)), false)",
            ),
            ("SELECT bool_and(x IN (SELECT unnest($1))) FROM a", "SELECT bool_and(x = ANY(q_op_srf_unnest($1))) FROM a"),
        ] {
            assert_eq!(anyed(sql), want);
        }
    }

    /// The condition of a `WHEN` is read as a filter is, wherever its `CASE` stands: a branch is
    /// taken where its condition is TRUE, and NULL and FALSE both pass it over. An `UPDATE`'s
    /// `WHERE` is such a condition by the time the pass runs. So is an aggregate's `FILTER`.
    #[test]
    fn rewrites_in_the_conditions_an_expression_tests() {
        for (sql, want) in [
            (
                "SELECT CASE WHEN x IN (SELECT unnest($1)) THEN 1 ELSE 2 END FROM a",
                "SELECT CASE WHEN x = ANY($1) THEN 1 ELSE 2 END FROM a",
            ),
            (
                "SELECT x FROM a WHERE CASE WHEN x IN (SELECT unnest($1)) THEN 1 ELSE 2 END = 1",
                "SELECT x FROM a WHERE CASE WHEN x = ANY($1) THEN 1 ELSE 2 END = 1",
            ),
            // Every `WHEN`, through the connectives a filter is read through.
            (
                "SELECT CASE WHEN y > 0 AND (x = ANY (SELECT unnest($1)) OR z = 2) THEN 1 WHEN x IN (SELECT unnest($2)) THEN 2 END FROM a",
                "SELECT CASE WHEN y > 0 AND (x = ANY($1) OR z = 2) THEN 1 WHEN x = ANY($2) THEN 2 END FROM a",
            ),
            // A `CASE` in a result is a `CASE` of its own.
            (
                "SELECT CASE WHEN y > 0 THEN CASE WHEN x IN (SELECT unnest($1)) THEN 1 END END FROM a",
                "SELECT CASE WHEN y > 0 THEN CASE WHEN x = ANY($1) THEN 1 END END FROM a",
            ),
            // An aggregate's `FILTER` is a condition of the same kind.
            (
                "SELECT count(*) FILTER (WHERE x IN (SELECT unnest($1)) AND y > 0) FROM a",
                "SELECT count(*) FILTER (WHERE x = ANY($1) AND y > 0) FROM a",
            ),
            (
                "SELECT sum(y) FILTER (WHERE NOT (x IN (SELECT unnest($1)))) FROM a",
                "SELECT sum(y) FILTER (WHERE NOT (x = ANY(q_op_srf_unnest($1)))) FROM a",
            ),
            // Not under a NOT, nor where the condition's own value is read.
            (
                "SELECT CASE WHEN NOT (x IN (SELECT unnest($1))) THEN 1 END FROM a",
                "SELECT CASE WHEN NOT (x = ANY(q_op_srf_unnest($1))) THEN 1 END FROM a",
            ),
            (
                "SELECT CASE WHEN (x IN (SELECT unnest($1))) IS NULL THEN 1 END FROM a",
                "SELECT CASE WHEN (x = ANY(q_op_srf_unnest($1))) IS NULL THEN 1 END FROM a",
            ),
        ] {
            assert_eq!(anyed(sql), want);
        }
    }

    /// `NOT IN` is the negation and inverts which of NULL/FALSE passes the filter, so it is never
    /// `<> ALL($1)`: it is the negation of `= ANY` over the array of the subquery's rows.
    #[test]
    fn not_in_is_the_negation_over_the_array_of_the_rows() {
        assert_eq!(
            anyed("SELECT x FROM a WHERE x NOT IN (SELECT unnest($1))"),
            "SELECT x FROM a WHERE NOT x = ANY(q_op_srf_unnest($1))"
        );
    }

    /// The subquery has to be *exactly* `SELECT [DISTINCT] unnest(X)`. The rewrite discards the
    /// query and keeps the one argument, so any surviving clause would be a clause dropped.
    #[test]
    fn refuses_anything_but_a_bare_unnest_projection() {
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest(t.c) FROM t)");
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1) WHERE $2)");
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1) LIMIT 1)");
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1) OFFSET 1)");
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1) FETCH FIRST 1 ROWS ONLY)");
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1) ORDER BY 1)");
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1), 1)");
        not_anyed("SELECT x FROM a WHERE x IN (WITH c AS (SELECT 1) SELECT unnest($1))");
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1) UNION SELECT unnest($2))");
        not_anyed("SELECT x FROM a WHERE x IN (SELECT DISTINCT ON (1) unnest($1))");
        // The multi-array form pairs elements by position and has no `= ANY` equivalent.
        not_anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1, $2))");
        // Another set-returning function is not unnest, and its refusal in `lower` stands.
        not_anyed("SELECT x FROM a WHERE x IN (SELECT generate_series(1, $1))");
    }

    /// `strip_in_exists_distinct` normally removes this first; accepting it makes the two passes
    /// order-independent. De-duplicating a bag before `IN` is not observable.
    #[test]
    fn accepts_a_bare_distinct_for_order_independence() {
        assert_eq!(
            anyed("SELECT x FROM a WHERE x IN (SELECT DISTINCT unnest($1))"),
            "SELECT x FROM a WHERE x = ANY($1)"
        );
    }

    /// An alias is not observable through `IN`, and a qualified name is still unnest — matched on
    /// the bare name, as `lower`'s own `SET_RETURNING_FUNCTIONS` guard is.
    #[test]
    fn alias_and_qualification_do_not_block_it() {
        assert_eq!(
            anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1) AS e)"),
            "SELECT x FROM a WHERE x = ANY($1)"
        );
        assert_eq!(
            anyed("SELECT x FROM a WHERE x IN (SELECT pg_catalog.unnest($1))"),
            "SELECT x FROM a WHERE x = ANY($1)"
        );
    }

    /// Reached wherever a query is, not just at the top: inside a CTE, a derived table, a set
    /// operation and a correlated subquery's own filter.
    #[test]
    fn reaches_nested_queries() {
        assert_eq!(
            anyed("WITH c AS (SELECT x FROM a WHERE x IN (SELECT unnest($1))) SELECT * FROM c"),
            "WITH c AS (SELECT x FROM a WHERE x = ANY($1)) SELECT * FROM c"
        );
        assert_eq!(
            anyed("SELECT * FROM (SELECT x FROM a WHERE x IN (SELECT unnest($1))) s"),
            "SELECT * FROM (SELECT x FROM a WHERE x = ANY($1)) s"
        );
        assert_eq!(
            anyed(
                "SELECT x FROM a WHERE x IN (SELECT unnest($1)) \
                 UNION SELECT y FROM b WHERE y IN (SELECT unnest($2))"
            ),
            "SELECT x FROM a WHERE x = ANY($1) UNION SELECT y FROM b WHERE y = ANY($2)"
        );
        assert_eq!(
            anyed(
                "SELECT x FROM a WHERE EXISTS \
                 (SELECT 1 FROM b WHERE b.id IN (SELECT unnest($1)))"
            ),
            "SELECT x FROM a WHERE EXISTS (SELECT 1 FROM b WHERE b.id = ANY($1))"
        );
    }

    /// The cast and array-literal spellings the corpus actually contains, carried across verbatim.
    #[test]
    fn carries_the_argument_across_unchanged() {
        assert_eq!(
            anyed("SELECT x FROM a WHERE x IN (SELECT unnest($1::uuid[]))"),
            "SELECT x FROM a WHERE x = ANY($1::UUID[])"
        );
        assert_eq!(
            anyed("SELECT x FROM a WHERE x IN (SELECT unnest(ARRAY[$1]::bigint[]))"),
            "SELECT x FROM a WHERE x = ANY(ARRAY[$1]::BIGINT[])"
        );
        assert_eq!(
            anyed("SELECT x FROM a WHERE x IN (SELECT unnest(t.ids))"),
            "SELECT x FROM a WHERE x = ANY(t.ids)"
        );
    }

    fn parse_queries(a: &str, b: &str) -> Vec<Query> {
        [a, b]
            .iter()
            .map(|sql| {
                let st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
                match st.into_iter().next().expect("one statement") {
                    Statement::Query(q) => *q,
                    other => panic!("not a query: {other}"),
                }
            })
            .collect()
    }

    /// Run the pair-level strip and render both sides back.
    fn paginated(a: &str, b: &str) -> (String, String) {
        let mut qs = parse_queries(a, b);
        strip_identical_pagination(&mut qs);
        (qs[0].to_string(), qs[1].to_string())
    }

    /// The strip did not fire: both sides came back as they went in.
    fn pagination_kept(a: &str, b: &str) {
        assert_eq!(paginated(a, b), (a.to_string(), b.to_string()), "should not be rewritten");
    }

    #[test]
    fn strips_pagination_identical_on_both_sides() {
        assert_eq!(
            paginated(
                "SELECT a FROM t WHERE x = 1 ORDER BY a LIMIT 10 OFFSET 5",
                "SELECT a FROM t WHERE 1 = x ORDER BY a LIMIT 10 OFFSET 5",
            ),
            ("SELECT a FROM t WHERE x = 1".into(), "SELECT a FROM t WHERE 1 = x".into())
        );
    }

    /// Differing pagination is a real difference between the two queries, not noise to normalize
    /// away — it stays, and each side is lowered with its own slice.
    #[test]
    fn keeps_pagination_that_differs() {
        pagination_kept("SELECT a FROM t ORDER BY a LIMIT 10", "SELECT a FROM t ORDER BY a LIMIT 20");
        pagination_kept("SELECT a FROM t ORDER BY a LIMIT 10", "SELECT a FROM t ORDER BY b LIMIT 10");
        pagination_kept(
            "SELECT a FROM t ORDER BY a LIMIT 10 OFFSET 1",
            "SELECT a FROM t ORDER BY a LIMIT 10",
        );
    }

    /// No slice means nothing is paginating: the `ORDER BY` is dead and belongs to the other strip,
    /// which is tree-wide rather than pair-level.
    #[test]
    fn pagination_strip_needs_a_slice() {
        pagination_kept("SELECT a FROM t ORDER BY a", "SELECT a FROM t ORDER BY a");
    }

    /// The counterexample from the doc comment. `SELECT a FROM t` and `SELECT a FROM u` can be the
    /// same bag while the two pages differ, because `b` is not in the output.
    #[test]
    fn keeps_pagination_ordered_by_a_column_the_projection_drops() {
        pagination_kept("SELECT a FROM t ORDER BY b LIMIT 1", "SELECT a FROM t ORDER BY b LIMIT 1");
        pagination_kept(
            "SELECT a FROM t ORDER BY a, b LIMIT 1",
            "SELECT a FROM t ORDER BY a, b LIMIT 1",
        );
    }

    /// Ordinals, aliases and repeated expressions all name something the output carries, so the bag
    /// determines the page.
    #[test]
    fn accepts_order_keys_the_projection_determines() {
        let (a, _) = paginated(
            "SELECT a, b FROM t ORDER BY 2, a LIMIT 3",
            "SELECT a, b FROM t ORDER BY 2, a LIMIT 3",
        );
        assert_eq!(a, "SELECT a, b FROM t");
        let (a, _) = paginated(
            "SELECT lower(n) AS k FROM t ORDER BY k LIMIT 3",
            "SELECT lower(n) AS k FROM t ORDER BY k LIMIT 3",
        );
        assert_eq!(a, "SELECT lower(n) AS k FROM t");
        let (a, _) = paginated(
            "SELECT lower(n) AS k FROM t ORDER BY lower(n) LIMIT 3",
            "SELECT lower(n) AS k FROM t ORDER BY lower(n) LIMIT 3",
        );
        assert_eq!(a, "SELECT lower(n) AS k FROM t");
    }

    /// The condition is a question about one query's own projection, so it gets asked of both sides.
    /// Identical clause text fixes the key's *spelling* and not its referent: here `ORDER BY y` is
    /// the output of A and the unprojected `t.b` of B, the stripped pair is provable because both
    /// return the bag of `t.a`, and over `t = {(a=1,b=2), (a=2,b=1)}` A yields 1 while B yields 2.
    /// Checking only side A stripped this pair.
    #[test]
    fn keeps_pagination_when_only_one_sides_order_is_determined() {
        let a = "SELECT y FROM (SELECT a AS y FROM t) AS v ORDER BY y LIMIT 1";
        let b = "SELECT x FROM (SELECT a AS x, b AS y FROM t) AS v ORDER BY y LIMIT 1";
        pagination_kept(a, b);
        // Neither position is privileged: the same pair with the sides swapped is also kept.
        pagination_kept(b, a);
    }

    /// An out-of-range ordinal is not a column of the output; and `SELECT *` needs name resolution
    /// to know what the output even is, which has not run yet.
    #[test]
    fn refuses_order_keys_it_cannot_match() {
        pagination_kept("SELECT a FROM t ORDER BY 2 LIMIT 1", "SELECT a FROM t ORDER BY 2 LIMIT 1");
        pagination_kept("SELECT * FROM t ORDER BY b LIMIT 1", "SELECT * FROM t ORDER BY b LIMIT 1");
    }

    fn ordered(sql: &str) -> String {
        let mut qs = parse_queries(sql, sql);
        strip_dead_order_by(&mut qs);
        qs[0].to_string()
    }

    #[test]
    fn drops_order_by_with_no_slice_downstream() {
        assert_eq!(ordered("SELECT a FROM t ORDER BY a"), "SELECT a FROM t");
        assert_eq!(
            ordered("SELECT a FROM (SELECT a FROM t ORDER BY a) s ORDER BY a"),
            "SELECT a FROM (SELECT a FROM t) s"
        );
    }

    /// Tree-wide: one slice anywhere is enough, because the strip would otherwise clear the very
    /// ordering that chooses the rows that slice keeps.
    #[test]
    fn keeps_every_order_by_when_a_slice_survives_anywhere() {
        let sql = "SELECT a FROM (SELECT a FROM t ORDER BY a LIMIT 5) s ORDER BY a";
        assert_eq!(ordered(sql), sql);
    }

    /// `DISTINCT ON` consumes an ordering without leaving a `Sort` behind: the clause is encoded
    /// into the name of an opaque operator instead (`lower::distinct_on`). Stripping it here would
    /// make "largest `t` per key" and "smallest `t` per key" the same operator.
    #[test]
    fn keeps_every_order_by_when_a_distinct_on_survives_anywhere() {
        for sql in [
            "SELECT DISTINCT ON (k) k, v FROM ev ORDER BY k, t DESC",
            "SELECT a FROM (SELECT DISTINCT ON (k) k FROM ev ORDER BY k, t) s ORDER BY a",
            "SELECT DISTINCT ON (k) k FROM ev UNION SELECT k FROM ev ORDER BY k",
        ] {
            assert_eq!(ordered(sql), sql, "the ordering a DISTINCT ON reads must survive");
        }
    }

    /// The same clause is also not the page's ordering alone, so the identical-pagination strip has
    /// to leave it: a `LIMIT` on top does not make the row *choice* immaterial.
    #[test]
    fn keeps_identical_pagination_over_a_distinct_on() {
        let q = "SELECT DISTINCT ON (k) k, v FROM ev ORDER BY k, t DESC LIMIT 5";
        pagination_kept(q, q);
    }

    /// A window's `ORDER BY` is part of the window function's value, not a query-level ordering.
    #[test]
    fn leaves_window_ordering_alone() {
        assert_eq!(
            ordered("SELECT row_number() OVER (ORDER BY a) FROM t ORDER BY a"),
            "SELECT row_number() OVER (ORDER BY a) FROM t"
        );
    }

    fn unschemad(sql: &str) -> String {
        let mut qs = parse_queries(sql, sql);
        strip_schema(&mut qs);
        qs[0].to_string()
    }

    #[test]
    fn strips_the_schema_qualifier_everywhere_in_a_query() {
        assert_eq!(
            unschemad(
                "SELECT part_16.orders.id FROM part_16.orders \
                 JOIN part_16.lines ON part_16.lines.oid = part_16.orders.id"
            ),
            "SELECT part_16.orders.id FROM orders JOIN lines ON part_16.lines.oid = part_16.orders.id"
        );
        // Three-part table names lose both leading parts.
        assert_eq!(unschemad("SELECT a FROM db.public.t"), "SELECT a FROM t");
    }

    /// `pg_catalog.x` is not the user's `x`. Folding them together would answer a question about a
    /// different table, so a single system reference stops the strip for the whole query.
    #[test]
    fn refuses_when_a_system_schema_is_referenced() {
        for sql in [
            "SELECT a FROM part_1.t JOIN pg_catalog.pg_class c ON c.oid = part_1.t.oid",
            "SELECT a FROM part_1.t JOIN information_schema.columns c ON c.x = part_1.t.y",
            "SELECT a FROM part_1.t JOIN pg_class c ON c.oid = part_1.t.oid",
            // Every `pg_` schema is the server's, not only the ones a list names (#202).
            "SELECT a FROM pg_toast.t",
            "SELECT a FROM pg_temp_3.t",
            "SELECT a FROM pg_toast_temp_3.t",
        ] {
            assert_eq!(unschemad(sql), sql, "should not be rewritten");
        }
    }

    /// The relations Postgres reads from a system schema whatever the DDL says (#202): a bare `pg_*`
    /// name, which `pg_catalog` holds ahead of the search path, and any name under a system schema.
    /// A `pg_*` name in a user's schema is the user's table.
    #[test]
    fn system_relations_are_bare_pg_names_and_system_schemas() {
        let name = |sql: &str| {
            let q = parse_queries(sql, sql).remove(0);
            let mut names = CollectTableNames(Vec::new());
            let _ = Visit::visit(&q, &mut names);
            names.0.remove(0)
        };
        for sql in [
            "SELECT 1 FROM pg_attribute",
            r#"SELECT 1 FROM "pg_attribute""#,
            "SELECT 1 FROM PG_CLASS",
            "SELECT 1 FROM pg_catalog.pg_attribute",
            "SELECT 1 FROM pg_catalog.t",
            "SELECT 1 FROM information_schema.tables",
            "SELECT 1 FROM pg_toast.t",
            "SELECT 1 FROM pg_temp.t",
            "SELECT 1 FROM db.pg_catalog.t",
        ] {
            assert!(system_relation(&name(sql)), "{sql}");
        }
        for sql in [
            "SELECT 1 FROM t",
            "SELECT 1 FROM public.pg_attribute",
            "SELECT 1 FROM s.pg_x",
            "SELECT 1 FROM catalog.t",
            "SELECT 1 FROM pgx",
        ] {
            assert!(!system_relation(&name(sql)), "{sql}");
        }
        assert!(system_key("pg_attribute") && system_key("pg_catalog.t") && !system_key("public.pg_attribute"));
    }

    /// `a.orders` and `b.orders` are two tables. Stripping would merge them, turning a join between
    /// two relations into a self-join — a different query, not a different spelling.
    #[test]
    fn refuses_when_one_bare_name_has_two_qualifiers() {
        let sql = "SELECT x FROM a.orders JOIN b.orders ON a.orders.id = b.orders.id";
        assert_eq!(unschemad(sql), sql);
    }

    /// The same across the pair: `SELECT x FROM a.orders` against `SELECT x FROM b.orders` reads two
    /// tables, so neither side is stripped, though each qualifies its one table consistently.
    #[test]
    fn refuses_when_the_two_queries_qualify_one_bare_name_differently() {
        let (a, b) = ("SELECT x FROM a.orders", "SELECT x FROM b.orders");
        let mut qs = parse_queries(a, b);
        strip_schema(&mut qs);
        assert_eq!((qs[0].to_string(), qs[1].to_string()), (a.to_string(), b.to_string()));
    }

    /// The bare name is compared under folding, as the catalog finds it: `s1."T"` and `s2.t` are two
    /// tables there, so two bare names here, and stripping keeps them two (#203). A quoted
    /// qualifier is another schema, as before.
    #[test]
    fn bare_names_are_compared_folded() {
        let mut qs = parse_queries(r#"SELECT x FROM s1."T""#, "SELECT x FROM s2.t");
        strip_schema(&mut qs);
        assert_eq!((qs[0].to_string(), qs[1].to_string()), (r#"SELECT x FROM "T""#.into(), "SELECT x FROM t".into()));
        let (a, b) = (r#"SELECT x FROM "S".t"#, "SELECT x FROM s.t");
        let mut qs = parse_queries(a, b);
        strip_schema(&mut qs);
        assert_eq!((qs[0].to_string(), qs[1].to_string()), (a.to_string(), b.to_string()));
    }

    /// `resolve_tables` reads a reference by its folded parts (#203): an undeclared `"S".t` beside a
    /// declared `s.t` keeps its qualifier, a bare `"T"` is not resolved to a declared `t`, and a bare
    /// name resolved to a quoted declaration is spelled so that lowering finds that path.
    #[test]
    fn resolution_compares_folded_parts() {
        let resolved = |ddl: &str, a: &str, b: &str| {
            let cat = crate::pgddl::parse_provided_schema(ddl);
            let mut qs = parse_queries(a, b);
            resolve_tables(&mut qs, &cat);
            (qs[0].to_string(), qs[1].to_string())
        };
        let (a, b) = (r#"SELECT a FROM "S"."t""#, r#"SELECT a FROM "s"."t""#);
        assert_eq!(resolved(r#"create table "s"."t" (a int);"#, a, b), (a.into(), b.into()));
        let t = "create table t (a int);";
        assert_eq!(resolved(t, r#"SELECT a FROM "T""#, "SELECT a FROM t").0, r#"SELECT a FROM "T""#);
        let st = r#"create table s."T" (a int);"#;
        assert_eq!(resolved(st, r#"SELECT a FROM "T""#, r#"SELECT a FROM "T""#).0, r#"SELECT a FROM s."T""#);
        assert_eq!(resolved(st, "SELECT a FROM t", "SELECT a FROM t").0, "SELECT a FROM t");
    }

    /// A bare name beside the qualified form the DDL itself wrote for that table is one table
    /// (#91): the DDL declares `t` bare and indexes, alters or references `s.t`, which runs only
    /// where a bare name lands in `s`. Without that statement, through any other qualifier, or
    /// with another relation of the name, the two spellings stay two.
    #[test]
    fn a_bare_name_beside_the_qualified_form_the_ddl_wrote_is_one_table() {
        let resolved = |ddl: &str, a: &str, b: &str| {
            let cat = crate::pgddl::parse_provided_schema(ddl);
            let mut qs = parse_queries(a, b);
            resolve_tables(&mut qs, &cat);
            (qs[0].to_string(), qs[1].to_string())
        };
        let (bare, qualified) = ("SELECT a FROM t", "SELECT a FROM s.t");
        let one = (bare.to_string(), bare.to_string());
        for ddl in [
            "create table t (a int); create index i on s.t (a);",
            "create table t (a int); create unique index i on s.t (a) where a > 0;",
            "create table t (a int); create index i on S.T (a);",
            "create table t (a int); create index i on only s.t using btree (a);",
            "create table t (a int not null); alter table s.t add primary key (a);",
            "create table t (a int primary key); create table u (b int references s.t (a));",
        ] {
            assert_eq!(resolved(ddl, bare, qualified), one, "{ddl}");
            assert_eq!(resolved(ddl, qualified, bare), one, "{ddl}");
            // One side may write both.
            let both = "SELECT x.a FROM t AS x JOIN s.t AS y ON x.a = y.a";
            assert_eq!(resolved(ddl, both, bare).0, "SELECT x.a FROM t AS x JOIN t AS y ON x.a = y.a", "{ddl}");
        }
        let two = (bare.to_string(), qualified.to_string());
        for ddl in [
            // Nothing in the DDL names the table through a schema.
            "create table t (a int); create index i on t (a);",
            // It names it through another schema, or through one spelled another way.
            "create table t (a int); create index i on other.t (a);",
            r#"create table t (a int); create index i on "S".t (a);"#,
            // The qualified name is a table of its own.
            "create table t (a int); create table s.t (a int); create index i on s.t (a);",
            // Another relation has the bare name: a table in a third schema, a view.
            "create table t (a int); create index i on s.t (a); create table x.t (a int);",
            "create table t (a int); create index i on s.t (a); create view x.t as select 1 as a;",
            // A search path, set before or after, decides what both names mean.
            "create table t (a int); set search_path = s; create index i on s.t (a);",
            "create table t (a int); create index i on s.t (a); set search_path = other;",
        ] {
            assert_eq!(resolved(ddl, bare, qualified), two, "{ddl}");
        }
        // The DDL's word is for one qualifier: a second one in the pair is a second table.
        let ddl = "create table t (a int); create index i on s.t (a);";
        let (three_a, three_b) = ("SELECT x.a FROM t AS x, s.t AS y", "SELECT a FROM s2.t");
        assert_eq!(resolved(ddl, three_a, three_b), (three_a.into(), three_b.into()));
        assert_eq!(resolved(ddl, qualified, three_b), (qualified.into(), three_b.into()));
        // Without a catalog nothing vouches for the qualifier.
        let pair = "SELECT a FROM t WHERE a IN (SELECT a FROM s.t)";
        assert_eq!(unschemad(pair), pair);
    }

    const LATERAL_DDL: &str = "create table s (id int primary key, k int, arr int[]); \
                               create table c (sid int, chunk_id int, data text, k int);";

    /// The first query of `sql` after [`lateral_filters_to_joins`], over [`LATERAL_DDL`].
    fn lateral(sql: &str) -> String {
        let cat = crate::pgddl::parse_provided_schema(LATERAL_DDL);
        let mut qs = parse_queries(sql, sql);
        lateral_filters_to_joins(&mut qs, &cat);
        qs[0].to_string()
    }

    /// `sql` as the parser prints it back, which is what an item left in place reads as.
    fn printed(sql: &str) -> String {
        parse_queries(sql, sql)[0].to_string()
    }

    /// #316: the filter moves to the `ON`, each column of the table written as the column of `x`
    /// that carries it, and the derived table stays.
    #[test]
    fn a_lateral_subquery_that_only_filters_one_table_becomes_the_join_on_its_filter() {
        for (sql, want) in [
            (
                "SELECT s.id, x.data FROM s LEFT JOIN LATERAL (SELECT c.sid, c.chunk_id, c.data FROM c \
                 WHERE c.sid = s.id AND c.chunk_id = ANY(s.arr)) x ON true",
                "SELECT s.id, x.data FROM s LEFT JOIN (SELECT c.sid, c.chunk_id, c.data FROM c) x \
                 ON x.sid = s.id AND x.chunk_id = ANY(s.arr)",
            ),
            // A lone `*` shows every column under its own name, to this query's `*` as before.
            (
                "SELECT x.data FROM s JOIN LATERAL (SELECT * FROM c WHERE c.sid = s.id) x ON true",
                "SELECT x.data FROM s JOIN (SELECT * FROM c) x ON x.sid = s.id",
            ),
            (
                "SELECT * FROM s JOIN LATERAL (SELECT a.* FROM c a WHERE a.sid = s.id) x ON true",
                "SELECT * FROM s JOIN (SELECT a.* FROM c a) x ON x.sid = s.id",
            ),
            // A renamed column is read under the name `x` shows it by.
            (
                "SELECT x.a FROM s JOIN LATERAL (SELECT c.sid AS a FROM c WHERE c.sid = s.id) x ON true",
                "SELECT x.a FROM s JOIN (SELECT c.sid AS a FROM c) x ON x.a = s.id",
            ),
            // A `CROSS JOIN` has no `ON` to take the filter, and is the inner join on it.
            (
                "SELECT x.sid FROM s CROSS JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x",
                "SELECT x.sid FROM s INNER JOIN (SELECT c.sid FROM c) x ON x.sid = s.id",
            ),
            // With no filter only `LATERAL` goes.
            (
                "SELECT x.sid FROM s CROSS JOIN LATERAL (SELECT c.sid FROM c) x",
                "SELECT x.sid FROM s CROSS JOIN (SELECT c.sid FROM c) x",
            ),
            (
                "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c) x ON x.sid = s.id",
                "SELECT x.sid FROM s JOIN (SELECT c.sid FROM c) x ON x.sid = s.id",
            ),
            // The join's own condition stays, after the filter, as the two were read in order; an
            // `OR` keeps its operands.
            (
                "SELECT x.sid FROM s LEFT JOIN LATERAL (SELECT c.sid, c.k FROM c \
                 WHERE c.sid = s.id OR c.k = s.k) x ON x.k > 0 OR $1",
                "SELECT x.sid FROM s LEFT JOIN (SELECT c.sid, c.k FROM c) x \
                 ON (x.sid = s.id OR x.k = s.k) AND (x.k > 0 OR $1)",
            ),
            // A filter that reads only the left side is still what decides the padding.
            (
                "SELECT x.sid FROM s LEFT OUTER JOIN LATERAL (SELECT c.sid FROM c WHERE s.k > 0) x ON true",
                "SELECT x.sid FROM s LEFT OUTER JOIN (SELECT c.sid FROM c) x ON s.k > 0",
            ),
            // Inside a subquery, and over a qualified table, whose last name qualifies its columns.
            (
                "SELECT 1 FROM s WHERE EXISTS (SELECT 1 FROM s s2 JOIN LATERAL \
                 (SELECT c.sid FROM c WHERE c.sid = s2.id) x ON true)",
                "SELECT 1 FROM s WHERE EXISTS (SELECT 1 FROM s s2 JOIN (SELECT c.sid FROM c) x ON x.sid = s2.id)",
            ),
            (
                "SELECT x.sid FROM s1.s JOIN LATERAL (SELECT c.sid FROM s1.c WHERE c.sid = s.id) x ON true",
                "SELECT x.sid FROM s1.s JOIN (SELECT c.sid FROM s1.c) x ON x.sid = s.id",
            ),
            // Reading `x` whole is no obstacle where the list already carries what the filter reads.
            (
                "SELECT x.* FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x ON true",
                "SELECT x.* FROM s JOIN (SELECT c.sid FROM c) x ON x.sid = s.id",
            ),
        ] {
            assert_eq!(lateral(sql), want, "{sql}");
        }
    }

    /// A column the filter reads and the list leaves out is carried under a name no input can
    /// spell, numbered within the query. The table's own name wins over an earlier item's, as in
    /// the subquery, and a bare name is the table's where the catalog says so.
    #[test]
    fn a_column_the_lateral_filter_reads_and_the_list_omits_is_carried_under_a_reserved_name() {
        for (sql, want) in [
            (
                "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k AND c.k > 0) x ON true",
                "SELECT x.sid FROM s JOIN (SELECT c.sid, c.k AS __sqleq_lateral_0 FROM c) x \
                 ON x.__sqleq_lateral_0 = s.k AND x.__sqleq_lateral_0 > 0",
            ),
            (
                "SELECT x.sid FROM s JOIN LATERAL (SELECT sid FROM c WHERE chunk_id = s.id) x ON true",
                "SELECT x.sid FROM s JOIN (SELECT sid, chunk_id AS __sqleq_lateral_0 FROM c) x \
                 ON x.__sqleq_lateral_0 = s.id",
            ),
            (
                "SELECT x.sid FROM c JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = 1) x ON true",
                "SELECT x.sid FROM c JOIN (SELECT c.sid, c.k AS __sqleq_lateral_0 FROM c) x ON x.__sqleq_lateral_0 = 1",
            ),
            (
                "SELECT x.sid FROM s JOIN LATERAL (SELECT x.sid FROM c x WHERE x.k = s.k) x ON true",
                "SELECT x.sid FROM s JOIN (SELECT x.sid, x.k AS __sqleq_lateral_0 FROM c x) x \
                 ON x.__sqleq_lateral_0 = s.k",
            ),
            // Two items of one chain: the second may name the first, and each gets its own number.
            (
                "SELECT x.sid, y.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k) x ON true \
                 JOIN LATERAL (SELECT c.sid FROM c WHERE c.chunk_id = x.sid) y ON true",
                "SELECT x.sid, y.sid FROM s JOIN (SELECT c.sid, c.k AS __sqleq_lateral_0 FROM c) x \
                 ON x.__sqleq_lateral_0 = s.k JOIN (SELECT c.sid, c.chunk_id AS __sqleq_lateral_1 FROM c) y \
                 ON y.__sqleq_lateral_1 = x.sid",
            ),
            (
                "SELECT y.sid FROM s JOIN c c1 ON c1.sid = s.id JOIN LATERAL \
                 (SELECT c.sid FROM c WHERE c.sid = c1.sid AND c.k = s.k) y ON $1",
                "SELECT y.sid FROM s JOIN c c1 ON c1.sid = s.id JOIN (SELECT c.sid, c.k AS __sqleq_lateral_0 FROM c) y \
                 ON y.sid = c1.sid AND y.__sqleq_lateral_0 = s.k AND $1",
            ),
        ] {
            assert_eq!(lateral(sql), want, "{sql}");
        }
        // Not where the query reads `x` whole, which would show the added column.
        for sql in [
            "SELECT * FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k) x ON true",
            "SELECT x.* FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k) x ON true",
            "SELECT count(x.*) FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k) x ON true",
            "SELECT to_json(x) FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k) x ON true",
            "SELECT (SELECT x.*) FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k) x ON true",
            "SELECT s.id FROM s LEFT JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k) x ON true WHERE x IS NULL",
            // Nor a system column under `*`, which does not show it.
            "SELECT x.sid FROM s JOIN LATERAL (SELECT * FROM c WHERE c.ctid = s.id) x ON true",
        ] {
            assert_eq!(lateral(sql), printed(sql), "{sql}");
        }
    }

    /// A DDL that has a column under the reserved prefix (one read from its own file may) gets no
    /// column added beside it; an item that needs none is still the join.
    #[test]
    fn no_column_is_added_beside_a_ddl_that_spells_the_reserved_prefix() {
        let cat = crate::pgddl::parse_provided_schema(
            "create table s (id int primary key, k int); \
             create table c (sid int, k int, __sqleq_lateral_0 int);",
        );
        let over = |sql: &str| {
            let mut qs = parse_queries(sql, sql);
            lateral_filters_to_joins(&mut qs, &cat);
            qs[0].to_string()
        };
        let adds = "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k) x ON true";
        assert_eq!(over(adds), printed(adds));
        assert_eq!(
            over("SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x ON true"),
            "SELECT x.sid FROM s JOIN (SELECT c.sid FROM c) x ON x.sid = s.id"
        );
    }

    /// Everything else is left as written, for the lowering to refuse: a subquery whose rows
    /// depend on each other, a list that computes, and a filter with a name the `ON` would read
    /// otherwise.
    #[test]
    fn a_lateral_subquery_that_does_more_than_filter_one_table_is_left() {
        for sql in [
            // The rows depend on each other.
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k LIMIT 1) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k ORDER BY c.sid) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k OFFSET 1) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT DISTINCT c.sid FROM c WHERE c.k = s.k) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k = s.k GROUP BY c.sid) x ON true",
            "SELECT x.n FROM s JOIN LATERAL (SELECT count(*) AS n FROM c WHERE c.k = s.k) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id FOR UPDATE) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id \
             UNION ALL SELECT c.sid FROM c) x ON true",
            // More than one plain table.
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c JOIN s s2 ON s2.id = c.sid WHERE c.k = s.k) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c, s s2 WHERE c.k = s.k) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM ONLY c WHERE c.sid = s.id) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c TABLESAMPLE BERNOULLI (10) \
             WHERE c.sid = s.id) x ON true",
            "SELECT x.attname FROM s JOIN LATERAL (SELECT pg_attribute.attname FROM pg_attribute \
             WHERE pg_attribute.attnum = s.id) x ON true",
            "WITH c AS (SELECT 1 AS sid) SELECT x.sid FROM s JOIN LATERAL \
             (SELECT c.sid FROM c WHERE c.sid = s.id) x ON true",
            // A list that is not columns of the table, each under one name.
            "SELECT x.n FROM s JOIN LATERAL (SELECT c.sid + 1 AS n FROM c WHERE c.k = s.k) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid, c.k AS sid FROM c WHERE c.sid = s.id) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.*, c.sid AS z FROM c WHERE c.sid = s.id) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c AS a WHERE c.sid = s.id) x ON true",
            // A filter with a subquery, or a name the `ON` would not read as the subquery did: a bare
            // name that is not the table's (or of a table the catalog does not read), a longer path,
            // the item's own alias, an item outside the join chain, the table's whole row.
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.k IN (SELECT s2.k FROM s s2)) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c \
             WHERE EXISTS (SELECT 1 FROM s s2 WHERE s2.k = c.k)) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE sid = id) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = arr[1]) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT u.sid FROM u WHERE sid = s.id) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE v1.c.sid = s.id) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = x.sid) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = o.id) x ON true",
            "SELECT x.sid FROM s, c c1 JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x ON true",
            "SELECT x.sid FROM (s JOIN c c1 ON c1.sid = s.id) JOIN LATERAL \
             (SELECT c.sid FROM c WHERE c.sid = s.id) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c \
             WHERE to_jsonb(c.*) IS NOT NULL AND c.sid = s.id) x ON true",
            // A join that is not an inner or left one on a condition, and an item with no alias, or
            // one that renames its columns.
            "SELECT t.id FROM s t, LATERAL (SELECT c.sid FROM c WHERE c.k = t.k) AS l",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x USING (sid)",
            "SELECT x.sid FROM s NATURAL JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x",
            "SELECT x.sid FROM s RIGHT JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x ON true",
            "SELECT x.sid FROM s FULL JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x ON true",
            "SELECT x.sid FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) ON true",
            "SELECT x.a FROM s JOIN LATERAL (SELECT c.sid FROM c WHERE c.sid = s.id) x(a) ON true",
        ] {
            assert_eq!(lateral(sql), printed(sql), "{sql}");
        }
    }

    /// The same qualifier repeated is one table, not a collision.
    #[test]
    fn repeated_identical_qualifiers_are_not_a_collision() {
        assert_eq!(
            unschemad("SELECT x FROM s.orders JOIN s.orders o2 ON s.orders.id = o2.id"),
            "SELECT x FROM orders JOIN orders o2 ON s.orders.id = o2.id"
        );
    }

    /// Two bare names under one qualifier are two tables, not a collision, and the strip reaches the
    /// ones in a subquery too.
    #[test]
    fn two_tables_under_one_qualifier_strip_everywhere() {
        assert_eq!(
            unschemad("SELECT x FROM s.orders WHERE id IN (SELECT oid FROM s.lines)"),
            "SELECT x FROM orders WHERE id IN (SELECT oid FROM lines)"
        );
    }

    /// A bare name beside its qualified form is a collision: `orders` and `s.orders` are one table only
    /// if the search path reaches `s` first, which nothing here knows, so neither is stripped.
    #[test]
    fn a_bare_name_beside_its_qualified_form_is_a_collision() {
        let sql = "SELECT x FROM orders WHERE id IN (SELECT oid FROM s.orders)";
        assert_eq!(unschemad(sql), sql);
    }

    #[test]
    fn unqualified_queries_are_untouched() {
        assert_eq!(unschemad("SELECT a FROM t JOIN u ON t.i = u.i"), "SELECT a FROM t JOIN u ON t.i = u.i");
    }

    fn inlined(sql: &str) -> String {
        let mut qs = parse_queries(sql, sql);
        inline_ctes(&mut qs);
        qs[0].to_string()
    }

    #[test]
    fn a_binding_becomes_a_derived_table_at_its_use() {
        assert_eq!(
            inlined("WITH c AS (SELECT a FROM t) SELECT * FROM c"),
            "SELECT * FROM (SELECT a FROM t) AS c"
        );
    }

    /// Every use, not the first one. The two copies are the same relation because the frontend has
    /// already refused anything whose value could differ between two evaluations.
    ///
    /// The use's alias also comes through as written, `AS` keyword and all — the rewrite substitutes a
    /// definition, it does not reformat the query around it.
    #[test]
    fn every_use_gets_its_own_copy() {
        assert_eq!(
            inlined("WITH c AS (SELECT a FROM t) SELECT * FROM c x JOIN c y ON x.a = y.a"),
            "SELECT * FROM (SELECT a FROM t) x JOIN (SELECT a FROM t) y ON x.a = y.a"
        );
    }

    /// A use inside a subquery is still a use: the binding is in scope for the whole query.
    #[test]
    fn a_use_in_a_subquery_is_reached() {
        assert_eq!(
            inlined("WITH c AS (SELECT a FROM t) SELECT x FROM u WHERE x IN (SELECT a FROM c)"),
            "SELECT x FROM u WHERE x IN (SELECT a FROM (SELECT a FROM t) AS c)"
        );
    }

    /// A later binding may use an earlier one, so each definition is closed over its predecessors
    /// before it is itself substituted anywhere.
    #[test]
    fn a_binding_that_uses_an_earlier_binding_is_closed_first() {
        assert_eq!(
            inlined("WITH c AS (SELECT a FROM t), d AS (SELECT a FROM c) SELECT * FROM d"),
            "SELECT * FROM (SELECT a FROM (SELECT a FROM t) AS c) AS d"
        );
    }

    /// Innermost first, which is what makes shadowing come out right: the inner binding has consumed
    /// its own use before the outer definition goes looking.
    #[test]
    fn an_inner_binding_shadows_an_outer_one_of_the_same_name() {
        assert_eq!(
            inlined(
                "WITH c AS (SELECT 1 AS z) \
                 SELECT * FROM (WITH c AS (SELECT 2 AS z) SELECT z FROM c) s"
            ),
            "SELECT * FROM (SELECT z FROM (SELECT 2 AS z) AS c) s"
        );
    }

    /// A non-recursive binding is not in scope within its own definition, so `a` there is the base
    /// table and has to survive. This is also the case that would not terminate if the rewrite
    /// re-descended into what it had just substituted in.
    #[test]
    fn a_use_inside_the_definition_of_the_same_name_is_the_base_table() {
        assert_eq!(
            inlined("WITH a AS (SELECT x FROM a) SELECT * FROM a"),
            "SELECT * FROM (SELECT x FROM a) AS a"
        );
    }

    /// The column list renames the output. Dropping it would leave the underlying names to resolve
    /// against, which is a wrong answer rather than a refusal — `WITH c(b, a) AS (SELECT a, b FROM t)`
    /// then makes `SELECT a FROM c` read `t.a` where the query says `t.b`.
    #[test]
    fn a_column_alias_list_is_carried_onto_the_derived_table() {
        assert_eq!(
            inlined("WITH c(b, a) AS (SELECT a, b FROM t) SELECT a FROM c"),
            "SELECT a FROM (SELECT a, b FROM t) AS c (b, a)"
        );
        // A column list at the use site renames again, and wins.
        assert_eq!(
            inlined("WITH c(x, y) AS (SELECT a, b FROM t) SELECT p FROM c AS z (p, q)"),
            "SELECT p FROM (SELECT a, b FROM t) AS z (p, q)"
        );
    }

    /// Unchanged means the guard held, and a surviving `WITH` is what the refusal downstream keys on.
    fn not_inlined(sql: &str) {
        assert_eq!(inlined(sql), sql, "should not be inlined");
    }

    /// A recursive binding denotes a fixpoint, which no finite substitution computes.
    #[test]
    fn recursive_is_left_in_place() {
        not_inlined(
            "WITH RECURSIVE c AS (SELECT a FROM t UNION ALL SELECT a FROM c) SELECT * FROM c",
        );
        // The flag blocks the clause even when nothing in it self-references.
        not_inlined("WITH RECURSIVE c AS (SELECT a FROM t) SELECT * FROM c");
    }

    /// `c(1)` is a table-function call and `s.c` is a table in schema `s`. Neither is a use of the
    /// binding, whatever the name says — the second is why this rewrite runs before [`strip_schema`].
    #[test]
    fn only_a_bare_unqualified_name_is_a_use() {
        assert_eq!(
            inlined("WITH c AS (SELECT a FROM t) SELECT * FROM s.c"),
            "SELECT * FROM s.c"
        );
        assert_eq!(
            inlined("WITH c AS (SELECT a FROM t) SELECT * FROM c(1)"),
            "SELECT * FROM c(1)"
        );
    }

    /// An unused binding just disappears; there is nothing to substitute it into.
    #[test]
    fn an_unused_binding_is_dropped() {
        assert_eq!(inlined("WITH c AS (SELECT a FROM t) SELECT * FROM u"), "SELECT * FROM u");
    }

    fn demoted_sql(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
        demote_operators(&mut st);
        st[0].to_string()
    }

    /// The prefix on the name is not decoration: `infer` reads the return type off it, so `->>`
    /// yielding `text` and `->` yielding `jsonb` have to become differently-prefixed symbols.
    #[test]
    fn json_extraction_carries_its_return_type_in_the_name() {
        assert_eq!(
            demoted_sql("SELECT payload -> 'a' FROM t"),
            "SELECT q_op_jsonx(payload, 'a') FROM t"
        );
        assert_eq!(
            demoted_sql("SELECT payload ->> 'a' FROM t"),
            "SELECT q_str_jsonx(payload, 'a') FROM t"
        );
        assert_eq!(
            demoted_sql("SELECT payload #> path FROM t"),
            "SELECT q_op_jsonpath(payload, path) FROM t"
        );
        assert_eq!(
            demoted_sql("SELECT payload #>> path FROM t"),
            "SELECT q_str_jsonpath(payload, path) FROM t"
        );
        // Over a literal path, the same split, in the symbols of the function spellings.
        assert_eq!(
            demoted_sql("SELECT payload #> '{a,b}' FROM t"),
            "SELECT q_op_jsonpath_elems(payload, 'a', 'b') FROM t"
        );
        assert_eq!(
            demoted_sql("SELECT payload #>> '{a,b}' FROM t"),
            "SELECT q_str_jsonpath_elems(payload, 'a', 'b') FROM t"
        );
    }

    /// `#>` over a literal path is `jsonb_extract_path` with the path's elements as its arguments,
    /// and `#>>` is `jsonb_extract_path_text` (`pg_operator.oprcode`), so the two spellings are one
    /// term. Each case was checked on Postgres 17 against the call, over objects, arrays, scalars and a
    /// NULL document, for `jsonb` and for `json`.
    #[test]
    fn a_literal_path_operator_is_the_extraction_call() {
        for (path, elements) in [
            ("'{a,b}'", "'a', 'b'"),
            ("'{a}'", "'a'"),
            ("'{a,b,c}'", "'a', 'b', 'c'"),
            // Array indexes are path elements like any other, a negative one included.
            ("'{0,1}'", "'0', '1'"),
            ("'{-1,0}'", "'-1', '0'"),
            ("'{a-b_c9,Z}'", "'a-b_c9', 'Z'"),
            // A quoted element is its characters between the quotes, whatever they are.
            ("'{\"a\",\"b\"}'", "'a', 'b'"),
            ("'{\"a\",b}'", "'a', 'b'"),
            ("'{\"a,b\"}'", "'a,b'"),
            ("'{\"a b\",x}'", "'a b', 'x'"),
            ("'{\"{x}\"}'", "'{x}'"),
            ("'{\"}\"}'", "'}'"),
            ("'{\",\",\"\"}'", "',', ''"),
            ("'{\"\"}'", "''"),
            ("'{\"é\"}'", "'é'"),
            // The quote in the SQL string is one character of the element.
            ("'{\"''\"}'", "''''"),
            // Quoted, NULL is the string.
            ("'{\"NULL\"}'", "'NULL'"),
            ("'{\"null\"}'", "'null'"),
            // Only the whole word is NULL.
            ("'{nullx}'", "'nullx'"),
        ] {
            assert_eq!(
                demoted_sql(&format!("SELECT j #> {path} FROM t")),
                demoted_sql(&format!("SELECT jsonb_extract_path(j, {elements}) FROM t")),
                "{path}"
            );
            assert_eq!(
                demoted_sql(&format!("SELECT j #>> {path} FROM t")),
                demoted_sql(&format!("SELECT jsonb_extract_path_text(j, {elements}) FROM t")),
                "{path}"
            );
        }
        // Parentheses change nothing.
        assert_eq!(
            demoted_sql("SELECT j #> ('{a,b}') FROM t"),
            "SELECT q_op_jsonpath_elems(j, 'a', 'b') FROM t"
        );
    }

    /// Every path outside the grammar keeps the operator's own symbol, over the literal as written.
    /// The first group would be read wrong as its characters; the rest Postgres reads as one would
    /// guess, or rejects, and the grammar does not model them.
    #[test]
    fn a_path_outside_the_grammar_keeps_the_operator_symbol() {
        for path in [
            // An unquoted NULL, in any case, is the SQL NULL element, not the string.
            "'{NULL}'",
            "'{a,NULL}'",
            "'{null}'",
            "'{NuLl}'",
            // A backslash escapes the next character: the one element `a,b`, then `a"b`, then `a\b`.
            r"'{a\,b}'",
            r#"'{"a\"b"}'"#,
            r#"'{"a\\b"}'"#,
            // The empty path is the whole document, and no call spells it.
            "'{}'",
            // More than one dimension, explicit bounds, padding.
            "'{{a,b}}'",
            "'[1:2]={a,b}'",
            "'{ a , b }'",
            "' {a,b}'",
            "'{a,b} '",
            "'{\"a\" ,b}'",
            // Not an array literal Postgres accepts.
            "'{a,,b}'",
            "'{a,}'",
            "'{,a}'",
            "'{\"a\"b}'",
            "'{a\"b\"}'",
            "'{\"a\"\"b\"}'",
            "'{\"a}'",
            "'{a}}'",
            "'{a'",
            "'a,b'",
            "''",
            // Unquoted, a character outside the class.
            "'{é}'",
            "'{a.b}'",
            "'{$1}'",
        ] {
            let out = demoted_sql(&format!("SELECT j #> {path} FROM t"));
            assert!(out.starts_with("SELECT q_op_jsonpath(j, "), "{path} -> {out}");
            let out = demoted_sql(&format!("SELECT j #>> {path} FROM t"));
            assert!(out.starts_with("SELECT q_str_jsonpath(j, "), "{path} -> {out}");
        }
        // A path that is not a plain string literal is not read at all.
        for path in [
            "$1",
            "p",
            "'{a,b}'::TEXT[]",
            "ARRAY['a', 'b']",
            r"E'{a,b}'",
            "$${a,b}$$",
            "U&'{a,b}'",
            "NULL",
        ] {
            let out = demoted_sql(&format!("SELECT j #> {path} FROM t"));
            assert!(out.starts_with("SELECT q_op_jsonpath(j, "), "{path} -> {out}");
        }
    }

    /// A backslash is a character of a plain string literal, as it is to Postgres with
    /// `standard_conforming_strings` on, so the path reader sees it and refuses. Were sqlparser to
    /// unescape it, `'{a\,b}'` (the one element `a,b`) would reach the reader as `{a,b}`, two elements.
    #[test]
    fn a_backslash_reaches_the_path_reader() {
        let st = crate::parse::sql(&crate::DIALECT, r"SELECT '{a\,b}'").expect("parses");
        assert!(st[0].to_string().contains(r"'{a\,b}'"), "{}", st[0]);
        assert_eq!(path_elements(r"{a\,b}"), None);
    }

    /// `->` and `->>` look up one key, never a path, so a path-shaped key is left as the key.
    #[test]
    fn a_key_lookup_is_never_read_as_a_path() {
        assert_eq!(demoted_sql("SELECT j -> '{a,b}' FROM t"), "SELECT q_op_jsonx(j, '{a,b}') FROM t");
        assert_eq!(demoted_sql("SELECT j ->> '{a}' FROM t"), "SELECT q_str_jsonx(j, '{a}') FROM t");
    }

    /// The two pairs a careless reading would make one term, and are not: `'{a}'` follows `[a]`
    /// while the function's `'{a}'` is the key `{a}`, and `'{"a,b"}'` is one element.
    #[test]
    fn a_literal_path_meets_only_its_own_elements() {
        assert_ne!(
            demoted_sql("SELECT j #> '{a}' FROM t"),
            demoted_sql("SELECT jsonb_extract_path(j, '{a}') FROM t")
        );
        assert_ne!(
            demoted_sql("SELECT j #> '{\"a,b\"}' FROM t"),
            demoted_sql("SELECT jsonb_extract_path(j, 'a', 'b') FROM t")
        );
        assert_eq!(path_elements("{\"a,b\"}"), Some(vec!["a,b".to_string()]));
    }

    /// The call spellings get symbols of their own, split the same way by return type.
    #[test]
    fn json_extraction_functions_demote_by_return_type() {
        for n in ["json_extract_path", "jsonb_extract_path"] {
            assert_eq!(
                demoted_sql(&format!("SELECT {n}(payload, 'a') FROM t")),
                "SELECT q_op_jsonpath_elems(payload, 'a') FROM t",
                "{n}"
            );
        }
        for n in ["json_extract_path_text", "jsonb_extract_path_text"] {
            assert_eq!(
                demoted_sql(&format!("SELECT {n}(payload, 'a') FROM t")),
                "SELECT q_str_jsonpath_elems(payload, 'a') FROM t",
                "{n}"
            );
        }
    }

    /// The path is variadic, so the arity is carried through rather than fixed at two.
    #[test]
    fn json_extraction_keeps_its_arity() {
        assert_eq!(
            demoted_sql("SELECT json_extract_path(payload, 'a', 'b', 'c') FROM t"),
            "SELECT q_op_jsonpath_elems(payload, 'a', 'b', 'c') FROM t"
        );
    }

    /// Every modifier disqualifies the call, and so does a qualified name: none of them is meaningful
    /// on these functions, so one appearing means the name is somebody else's.
    #[test]
    fn only_a_plain_unqualified_call_is_demoted() {
        for sql in [
            // Somebody's own function that happens to share the name.
            "SELECT myschema.json_extract_path(payload, 'a') FROM t",
            // Not the two-argument extraction.
            "SELECT json_extract_path(payload) FROM t",
            // Modifiers that make it something other than a plain scalar call.
            "SELECT json_extract_path(DISTINCT payload, 'a') FROM t",
            "SELECT json_extract_path(payload, 'a') OVER () FROM t",
        ] {
            let out = demoted_sql(sql);
            assert!(!out.contains("q_op_json"), "should have been left alone: {sql} -> {out}");
        }
    }

    /// Post-order applies across the two spellings too, not just within one.
    #[test]
    fn a_function_extraction_nests_with_an_operator_one() {
        assert_eq!(
            demoted_sql("SELECT json_extract_path_text(payload -> 'a', 'b') FROM t"),
            "SELECT q_str_jsonpath_elems(q_op_jsonx(payload, 'a'), 'b') FROM t"
        );
    }

    /// Bottom-up: an operator inside another operator's operand is a call before the outer one is
    /// rewritten, so a chain collapses in one pass.
    #[test]
    fn a_chain_of_extractions_collapses() {
        assert_eq!(
            demoted_sql("SELECT payload -> 'a' ->> 'b' FROM t"),
            "SELECT q_str_jsonx(q_op_jsonx(payload, 'a'), 'b') FROM t"
        );
    }

    /// The one test here that is about the *parser* rather than about this module: it pins the
    /// precedence [`DIALECT`][crate::DIALECT] buys.
    ///
    /// sqlparser's `GenericDialect` gives the Arrow family no precedence at all — they are absent from
    /// its token table and fall through to `prec_unknown()`, which is 0 — so it reads
    /// `payload ->> 'k' = 'v'` as `payload ->> ('k' = 'v')`, comparing the key to the value and passing
    /// the boolean in as the key. `PostgreSqlDialect` gives them `PG_OTHER_PREC`, above `=`.
    ///
    /// Demotion cannot detect this and would not fail on it: it would faithfully build
    /// `q_str_jsonx(payload, 'k' = 'v')`, the prover would prove something true about that, and the
    /// verdict would be reported for a query nobody wrote. So the guard is here, one level below the
    /// rewrite that depends on it, asserting the operand shape rather than the dialect's name.
    #[test]
    fn extraction_binds_tighter_than_the_comparison_around_it() {
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE payload ->> 'k' = 'v'"),
            "SELECT 1 FROM t WHERE q_str_jsonx(payload, 'k') = 'v'"
        );
        // Both spellings of the path form, since they are separate tokens with separately-missing
        // entries in the table.
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE payload #>> '{a,b}' <> 'v'"),
            "SELECT 1 FROM t WHERE q_str_jsonpath_elems(payload, 'a', 'b') <> 'v'"
        );
        // The jsonb-returning arrows sit above `=` too, and above `IS NULL`.
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE payload -> 'k' IS NULL"),
            "SELECT 1 FROM t WHERE q_op_jsonx(payload, 'k') IS NULL"
        );
        // Above the pattern-match group as well, which is a separate entry in the table from `=`.
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE payload ->> 'k' LIKE 'v%'"),
            "SELECT 1 FROM t WHERE q_str_jsonx(payload, 'k') LIKE 'v%'"
        );
        // Not a precedence case — the parentheses settle the grouping in any dialect — but it pins that
        // demotion rewrites *under* a cast rather than around it, which is what lets `casts` see an
        // operand whose type it can name.
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE (payload ->> 'k')::int > 3"),
            "SELECT 1 FROM t WHERE (q_str_jsonx(payload, 'k'))::INT > 3"
        );
    }

    /// `a @> b` and `b <@ a` are one relation read two ways, so they share a symbol with the operands
    /// swapped — which is what lets the prover see the two spellings as equal rather than as two
    /// unrelated calls.
    #[test]
    fn containment_shares_one_symbol_in_both_directions() {
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE tags @> other"),
            "SELECT 1 FROM t WHERE q_bool_contains(tags, other)"
        );
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE other <@ tags"),
            "SELECT 1 FROM t WHERE q_bool_contains(tags, other)"
        );
    }

    /// `x !~ p` is `NOT (x ~ p)` in Postgres, nulls included, so the negated form gets the same symbol
    /// under a `NOT` rather than a symbol of its own.
    #[test]
    fn a_negated_regex_match_is_the_negation_of_the_match() {
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE name ~ '^a'"),
            "SELECT 1 FROM t WHERE q_bool_rematch(name, '^a')"
        );
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE name !~ '^a'"),
            "SELECT 1 FROM t WHERE NOT q_bool_rematch(name, '^a')"
        );
        // The case-insensitive pair is a second symbol, not a flag on the first: `~` and `~*` are
        // different relations.
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE name !~* '^a'"),
            "SELECT 1 FROM t WHERE NOT q_bool_reimatch(name, '^a')"
        );
    }

    /// `AT TIME ZONE` is a two-argument function wearing keyword clothes.
    #[test]
    fn at_time_zone_becomes_a_two_argument_call() {
        assert_eq!(
            demoted_sql("SELECT ts AT TIME ZONE 'utc' FROM t"),
            "SELECT q_op_attz(ts, 'utc') FROM t"
        );
        // Nested inside another demotion, to check the post-order holds across the two kinds.
        assert_eq!(
            demoted_sql("SELECT 1 FROM t WHERE (payload ->> 'k') AT TIME ZONE z IS NULL"),
            "SELECT 1 FROM t WHERE q_op_attz((q_str_jsonx(payload, 'k')), z) IS NULL"
        );
    }

    /// The three spellings Postgres makes one value share one symbol, so a pair that swaps one for
    /// another still proves.
    #[test]
    fn the_synonymous_clocks_share_a_symbol() {
        for sql in ["SELECT now() FROM t", "SELECT CURRENT_TIMESTAMP FROM t", "SELECT transaction_timestamp() FROM t"] {
            assert_eq!(demoted_sql(sql), "SELECT q_op_now(0) FROM t", "from {sql}");
        }
    }

    /// ...and the ones that are *not* the same value do not, which is where the preprocessor's single
    /// `q_int_now` would assert that a date equals a timestamp.
    #[test]
    fn clocks_that_differ_get_different_symbols() {
        assert_eq!(demoted_sql("SELECT CURRENT_DATE FROM t"), "SELECT q_op_curdate(0) FROM t");
        assert_eq!(demoted_sql("SELECT LOCALTIMESTAMP FROM t"), "SELECT q_op_localts(0) FROM t");
        assert_eq!(
            demoted_sql("SELECT statement_timestamp() FROM t"),
            "SELECT q_op_stmt_ts(0) FROM t"
        );
    }

    /// The clock rule keys on a bare nullary name, so it cannot capture a user function that happens
    /// to be spelled the same.
    #[test]
    fn only_a_bare_nullary_clock_is_the_constant() {
        for sql in [
            // Somebody's own `now`, taking an argument.
            "SELECT now(a) FROM t",
            // ...and somebody's own schema-qualified one.
            "SELECT s.now() FROM t",
        ] {
            assert_eq!(demoted_sql(sql), sql, "should not be demoted");
        }
    }

    /// A moving clock is not demoted here at all — `lower` refuses it, and quietly turning it into a
    /// constant would be the assertion that guard exists to prevent.
    #[test]
    fn a_clock_that_moves_during_the_query_is_not_a_constant() {
        for sql in ["SELECT clock_timestamp() FROM t", "SELECT random() FROM t"] {
            assert_eq!(demoted_sql(sql), sql, "should not be demoted");
        }
    }

    /// Everything the prover models concretely has to stay concrete: demoting `=` or `+` to an opaque
    /// call would throw away the arithmetic the proofs actually run on.
    #[test]
    fn ordinary_operators_are_left_alone() {
        for sql in [
            "SELECT 1 FROM t WHERE a = b",
            "SELECT a + b FROM t",
            "SELECT 1 FROM t WHERE a AND b",
            "SELECT a || b FROM t",
            // Bitwise-or is deliberately still refused: the return type would be a guess.
            "SELECT a | b FROM t",
        ] {
            assert_eq!(demoted_sql(sql), sql, "should not be demoted");
        }
    }

    // -----------------------------------------------------------------------
    // collapse_repeated_casts
    // -----------------------------------------------------------------------

    /// Round-trip one statement through the `CAST(CAST(e AS T) AS T)` -> `CAST(e AS T)` rewrite.
    fn collapsed(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
        collapse_repeated_casts(&mut st);
        st[0].to_string()
    }

    /// The outer cast goes and the inner stays, in its own spelling, whichever spelling the outer
    /// had; parentheses between the two are no obstacle, and a chain collapses to one cast.
    #[test]
    fn a_cast_to_the_type_its_operand_has_is_dropped() {
        assert_eq!(collapsed("SELECT $1::uuid::UUID FROM t"), "SELECT $1::UUID FROM t");
        assert_eq!(collapsed("SELECT ($1::uuid)::uuid FROM t"), "SELECT $1::UUID FROM t");
        assert_eq!(collapsed("SELECT CAST($1::uuid AS uuid) FROM t"), "SELECT $1::UUID FROM t");
        assert_eq!(collapsed("SELECT CAST(CAST(a AS TEXT) AS TEXT) FROM t"), "SELECT CAST(a AS TEXT) FROM t");
        assert_eq!(collapsed("SELECT a::numeric(10,2)::numeric(10,2)::numeric(10,2) FROM t"), "SELECT a::NUMERIC(10,2) FROM t");
        assert_eq!(collapsed("SELECT a::text[]::text[] FROM t"), "SELECT a::TEXT[] FROM t");
    }

    /// Two different targets, two spellings of one type that sqlparser keeps apart, and the casts
    /// that are not Postgres's are left as they are.
    #[test]
    fn a_cast_to_another_type_is_kept() {
        for sql in [
            "SELECT a::VARCHAR(10)::VARCHAR(5) FROM t",
            "SELECT a::NUMERIC(10,2)::NUMERIC FROM t",
            "SELECT a::INT4::INTEGER FROM t",
            "SELECT a::UUID::\"UUID\" FROM t",
            "SELECT a::TEXT::VARCHAR FROM t",
            "SELECT TRY_CAST(TRY_CAST(a AS INT) AS INT) FROM t",
            "SELECT a::TEXT || b::TEXT FROM t",
        ] {
            assert_eq!(collapsed(sql), sql, "should not be rewritten");
        }
    }

    // -----------------------------------------------------------------------
    // distribute_array_casts
    // -----------------------------------------------------------------------

    /// Round-trip one statement through the `ARRAY[..]::T[]` -> `ARRAY[..::T]` rewrite.
    fn distributed(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
        distribute_array_casts(&mut st);
        st[0].to_string()
    }

    /// The negative form: a guard held and the statement is untouched.
    fn not_distributed(sql: &str) {
        assert_eq!(distributed(sql), sql, "should not be rewritten");
    }

    /// The `CastKind` rides along, so a `::` cast distributes into `::` casts and a `CAST(.. AS ..)`
    /// into `CAST`s. That is not cosmetic: `casts::decide` keys a `qcast` symbol on the operand's
    /// rendered text, so a pass that silently re-spelled every cast it touched would split symbols
    /// that should share one.
    #[test]
    fn pushes_an_array_cast_onto_the_elements() {
        assert_eq!(
            distributed("SELECT x FROM t WHERE x = ANY(ARRAY[$1, $2]::BIGINT[])"),
            "SELECT x FROM t WHERE x = ANY(ARRAY[$1::BIGINT, $2::BIGINT])"
        );
        // One element and the `<> ALL` spelling, which lowers off the same arm.
        assert_eq!(
            distributed("SELECT x FROM t WHERE x <> ALL(ARRAY[$1]::TEXT[])"),
            "SELECT x FROM t WHERE x <> ALL(ARRAY[$1::TEXT])"
        );
        // A sized target constrains the array, not the element, so the element cast is the same.
        assert_eq!(
            distributed("SELECT ARRAY[$1]::INT[3] FROM t"),
            "SELECT ARRAY[$1::INT] FROM t"
        );
        // The keyword spelling, and a non-placeholder element: nothing about the rewrite is
        // specific to `$N`.
        assert_eq!(
            distributed("SELECT CAST(ARRAY['a', b] AS TEXT[]) FROM t"),
            "SELECT ARRAY[CAST('a' AS TEXT), CAST(b AS TEXT)] FROM t"
        );
        // `TRY_CAST` distributes as itself: it is the same function with a different failure mode,
        // and that mode is per-element on both sides.
        assert_eq!(
            distributed("SELECT TRY_CAST(ARRAY[$1] AS INT[]) FROM t"),
            "SELECT ARRAY[TRY_CAST($1 AS INT)] FROM t"
        );
    }

    /// A cast to a scalar type is not an element-wise cast, and distributing it would assert
    /// something the query does not say.
    #[test]
    fn a_non_array_target_is_left_alone() {
        not_distributed("SELECT CAST(ARRAY[$1, $2] AS TEXT) FROM t");
    }

    /// `ARRAY[]::T[]` has nowhere to put `T`, so distributing would discard the only statement of
    /// the element type. It keeps `casts`'s refusal instead.
    #[test]
    fn an_empty_literal_is_left_alone() {
        not_distributed("SELECT CAST(ARRAY[] AS TEXT[]) FROM t");
    }

    /// Not an array literal at all: a cast over a *column* of array type is untouched, since there
    /// are no elements in the tree to push onto.
    #[test]
    fn a_cast_over_something_that_is_not_an_array_literal_is_left_alone() {
        not_distributed("SELECT CAST(tags AS TEXT[]) FROM t");
        not_distributed("SELECT CAST($1 AS TEXT[]) FROM t");
    }

    /// The visitor is post-order, so the inner cast distributes first. The outer one then pushes
    /// `INT[]` onto an element that is itself an array — leaving a cast over an array literal one
    /// level down, which `casts` still refuses. Half-rewritten is not reachable: the refusal is on
    /// the shape, not on whether this pass touched the node.
    #[test]
    fn nesting_distributes_from_the_inside_out() {
        assert_eq!(
            distributed("SELECT CAST(ARRAY[CAST(ARRAY[$1] AS INT[])] AS INT[][]) FROM t"),
            "SELECT ARRAY[CAST(ARRAY[CAST($1 AS INT)] AS INT[])] FROM t"
        );
    }

    /// Idempotent, which is what makes the pass safe to run in both copies of the chain
    /// (`parse_input` and `normalized_pair`): applying it twice is applying it once.
    #[test]
    fn distributing_twice_changes_nothing() {
        let once = distributed("SELECT x FROM t WHERE x = ANY(ARRAY[$1, $2]::BIGINT[])");
        assert_eq!(distributed(&once), once);
    }
}

/// Every table alias a query declares renamed to `__sqleq_alias_N`, N counting the aliases in the
/// order they are declared, and every qualifier that names one with it: two queries that differ only
/// in what they call their aliases (`FROM emp AS e` and `FROM emp AS e0`, each read as `e.x` and
/// `e0.x`) become one tree, for [`crate::reflexive`] alone.
///
/// SOUNDNESS GUARD. The renaming is by name, not by scope, so it must be a consistent renaming of the
/// query to keep its meaning: it is skipped for a query that declares one alias name twice, or one
/// that is also a table it reads without an alias (whose implicit qualifier it would rename too), or
/// one that is already of the canonical form. Canonical names are distinct, so the renaming is
/// injective, and two queries renamed to one tree differ by a renaming of their aliases only -- as
/// long as every way the query names an alias was renamed. The renaming reaches a declaration, a
/// qualifier `a.x` and a qualified wildcard `a.*` in a select list, and nothing else that can name
/// one: not a whole-row reference (`row_to_json(e)`, `(e).x`, `e.*` as an argument), not the alias
/// of an `UNNEST`, a function or a parenthesized join (which the collection does not see either, so
/// a duplicate of one escapes the clash check), not a three-part name. Each would leave the name in
/// place while its declaration, or another alias's, was renamed, and two queries Postgres tells
/// apart could become one tree. So a query in whose text an alias's name is still an identifier
/// after the renaming is put back as it was ([`names_remain`]).
pub fn canonical_aliases(queries: &mut [Query]) {
    for q in queries {
        let mut seen = CollectAliases::default();
        let _ = Visit::visit(&*q, &mut seen);
        let mut map: HashMap<String, String> = HashMap::new();
        let mut clash = false;
        for a in &seen.aliases {
            let n = map.len();
            match map.entry(a.clone()) {
                Entry::Occupied(_) => clash = true,
                Entry::Vacant(v) => {
                    v.insert(format!("__sqleq_alias_{n}"));
                }
            }
        }
        clash = clash
            || seen.aliases.iter().any(|a| a.starts_with("__sqleq_alias_"))
            || seen.unaliased.iter().any(|t| map.contains_key(t));
        if map.is_empty() || clash {
            continue;
        }
        let before = q.clone();
        let _ = VisitMut::visit(q, &mut RenameAliases { map: &map });
        if names_remain(q, &map) {
            *q = before;
        }
    }
}

/// Whether an identifier token of `q`'s text, folded as [`crate::dml::fold_ident`] folds one, is a
/// key of `map`: an alias name the renaming left in place. `true` as well when the text does not
/// tokenize, which keeps the renaming out.
fn names_remain(q: &Query, map: &HashMap<String, String>) -> bool {
    use sqlparser::tokenizer::{Token, Tokenizer};
    let Ok(tokens) = Tokenizer::new(&sqlparser::dialect::PostgreSqlDialect {}, &q.to_string()).tokenize() else {
        return true;
    };
    tokens.iter().any(|t| match t {
        Token::Word(w) => map.contains_key(&match w.quote_style {
            Some(_) => w.value.clone(),
            None => w.value.to_ascii_lowercase(),
        }),
        _ => false,
    })
}

/// Whether `e` has a subquery anywhere in it.
pub(crate) fn contains_subquery(e: &Expr) -> bool {
    struct Subquery;
    impl Visitor for Subquery {
        type Break = ();
        fn pre_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
            ControlFlow::Break(())
        }
    }
    Visit::visit(e, &mut Subquery).is_break()
}

/// The aliases a query declares, folded, in order, and the bare names of the tables it reads without
/// one, for [`canonical_aliases`].
#[derive(Default)]
struct CollectAliases {
    aliases: Vec<String>,
    unaliased: Vec<String>,
}

impl Visitor for CollectAliases {
    type Break = ();

    fn pre_visit_table_factor(&mut self, t: &TableFactor) -> ControlFlow<Self::Break> {
        match t {
            TableFactor::Table { name, alias, .. } => match alias {
                Some(a) => self.aliases.push(crate::dml::fold_ident(&a.name)),
                None => {
                    if let Some(id) = name.0.last().and_then(|p| p.as_ident()) {
                        self.unaliased.push(crate::dml::fold_ident(id));
                    }
                }
            },
            TableFactor::Derived { alias: Some(a), .. } => self.aliases.push(crate::dml::fold_ident(&a.name)),
            _ => {}
        }
        ControlFlow::Continue(())
    }
}

struct RenameAliases<'a> {
    map: &'a HashMap<String, String>,
}

impl RenameAliases<'_> {
    fn rename(&self, id: &mut Ident) {
        if let Some(n) = self.map.get(&crate::dml::fold_ident(id)) {
            *id = Ident::new(n.clone());
        }
    }
}

impl VisitorMut for RenameAliases<'_> {
    type Break = ();

    fn pre_visit_table_factor(&mut self, t: &mut TableFactor) -> ControlFlow<Self::Break> {
        match t {
            TableFactor::Table { alias: Some(a), .. } | TableFactor::Derived { alias: Some(a), .. } => {
                self.rename(&mut a.name)
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, e: &mut Expr) -> ControlFlow<Self::Break> {
        if let Expr::CompoundIdentifier(ids) = e {
            if ids.len() >= 2 {
                self.rename(&mut ids[0]);
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, q: &mut Query) -> ControlFlow<Self::Break> {
        // `t.*` is a select item, not an expression
        fn items(body: &mut SetExpr, this: &RenameAliases<'_>) {
            match body {
                SetExpr::Select(s) => {
                    for item in s.projection.iter_mut() {
                        if let SelectItem::QualifiedWildcard(sqlparser::ast::SelectItemQualifiedWildcardKind::ObjectName(n), _) = item {
                            if n.0.len() == 1 {
                                if let ObjectNamePart::Identifier(id) = &mut n.0[0] {
                                    this.rename(id);
                                }
                            }
                        }
                    }
                }
                SetExpr::SetOperation { left, right, .. } => {
                    items(left, this);
                    items(right, this);
                }
                _ => {}
            }
        }
        items(&mut q.body, self);
        ControlFlow::Continue(())
    }
}

/// `RANK() OVER (PARTITION BY p.. ORDER BY o..)` in the select list of a query that reads one table
/// and nothing else, as what it is: one more than the number of the table's rows in the row's
/// partition that sort strictly before it,
///
/// ```sql
/// 1 + (SELECT COUNT(*) FROM t AS __sqleq_window
///      WHERE __sqleq_window.p IS NOT DISTINCT FROM a.p AND <__sqleq_window sorts before a by o..>)
/// ```
///
/// with `a` the table's alias (or its name), each key in its direction and with its nulls where the
/// clause puts them (Postgres's default: last ascending, first descending). Rows that tie on every
/// key are peers and share a rank, which the strict comparison gives them; a frame clause does not
/// change a rank.
///
/// SOUNDNESS GUARD. Only where the window sees exactly the table's rows: one table in `FROM`, with no
/// join, and no `WHERE`, `GROUP BY`, `HAVING`, `DISTINCT`, `QUALIFY` or named window; partition and
/// order keys that are columns of that table; `RANK()` with no argument and no `FILTER`; and only in
/// a select item with no subquery in it, since the walk over an item enters every expression of it,
/// and a `RANK()` inside a subquery is over that subquery's rows, not this table's (the visit of the
/// subquery itself rewrites it against its own table, under the same guard). Any other window
/// call is left alone, and lowering refuses it as before. The alias the rewrite writes,
/// `__sqleq_window`, is a name no input spells ([`crate::lower::refuse_reserved_identifiers`]), so a
/// table the input aliases so cannot be taken for it.
pub fn lower_rank_windows(queries: &mut [Query]) {
    for q in queries {
        let _ = VisitMut::visit(q, &mut RankWindows);
    }
}

struct RankWindows;

impl VisitorMut for RankWindows {
    type Break = ();

    fn pre_visit_query(&mut self, q: &mut Query) -> ControlFlow<Self::Break> {
        if let SetExpr::Select(s) = q.body.as_mut() {
            rank_windows_in(s);
        }
        ControlFlow::Continue(())
    }
}

fn rank_windows_in(s: &mut sqlparser::ast::Select) {
    use sqlparser::ast::{OrderBySort, WindowType};
    if s.from.len() != 1
        || !s.from[0].joins.is_empty()
        || s.selection.is_some()
        || s.having.is_some()
        || s.qualify.is_some()
        || s.distinct.is_some()
        || !s.named_window.is_empty()
        || !matches!(&s.group_by, GroupByExpr::Expressions(v, m) if v.is_empty() && m.is_empty())
    {
        return;
    }
    let TableFactor::Table { name, alias, args: None, .. } = &s.from[0].relation else { return };
    if alias.as_ref().is_some_and(|a| !a.columns.is_empty()) {
        return;
    }
    let Some(outer) = alias.as_ref().map(|a| a.name.clone()).or_else(|| name.0.last().and_then(|p| p.as_ident()).cloned())
    else {
        return;
    };
    let table = name.to_string();
    // a key as a column of the table: `c` or `a.c`
    let column = |e: &Expr| -> Option<Ident> {
        match e {
            Expr::Identifier(id) => Some(id.clone()),
            Expr::CompoundIdentifier(ids) if ids.len() == 2 && crate::dml::fold_ident(&ids[0]) == crate::dml::fold_ident(&outer) => {
                Some(ids[1].clone())
            }
            _ => None,
        }
    };
    let rank = |f: &Function| -> Option<Expr> {
        if !obj_name_is(&f.name, "rank")
            || f.uses_odbc_syntax
            || !matches!(f.parameters, FunctionArguments::None)
            || !matches!(&f.args, FunctionArguments::List(l) if l.args.is_empty() && l.clauses.is_empty() && l.duplicate_treatment.is_none())
            || f.filter.is_some()
            || f.null_treatment.is_some()
            || !f.within_group.is_empty()
        {
            return None;
        }
        let Some(WindowType::WindowSpec(spec)) = &f.over else { return None };
        if spec.window_name.is_some() {
            return None;
        }
        let w = "__sqleq_window";
        let mut conds = Vec::new();
        for p in &spec.partition_by {
            let c = column(p)?;
            conds.push(format!("{w}.{c} IS NOT DISTINCT FROM {outer}.{c}"));
        }
        // w sorts before the row: lexicographically, from the last key
        let mut before = "FALSE".to_string();
        for o in spec.order_by.iter().rev() {
            if o.with_fill.is_some() {
                return None;
            }
            let c = column(&o.expr)?;
            let desc = match &o.options.sort {
                None | Some(OrderBySort::Asc) => false,
                Some(OrderBySort::Desc) => true,
                Some(OrderBySort::Using(_)) => return None,
            };
            let nulls_first = o.options.nulls_first.unwrap_or(desc);
            let (a, b) = (format!("{w}.{c}"), format!("{outer}.{c}"));
            let values = if desc { format!("{a} > {b}") } else { format!("{a} < {b}") };
            let nulls = if nulls_first {
                format!("({a} IS NULL AND {b} IS NOT NULL)")
            } else {
                format!("({b} IS NULL AND {a} IS NOT NULL)")
            };
            before = format!("(({values}) OR {nulls} OR ({a} IS NOT DISTINCT FROM {b} AND {before}))");
        }
        conds.push(before);
        let text = format!("(1 + (SELECT COUNT(*) FROM {table} AS {w} WHERE {}))", conds.join(" AND "));
        sqlparser::parser::Parser::new(&sqlparser::dialect::PostgreSqlDialect {})
            .try_with_sql(&text)
            .ok()?
            .parse_expr()
            .ok()
    };
    for item in s.projection.iter_mut() {
        let e = match item {
            SelectItem::UnnamedExpr(e) | SelectItem::ExprWithAlias { expr: e, .. } => e,
            _ => continue,
        };
        // SOUNDNESS GUARD: see above. A `RANK()` in the item's subquery is that query's own: the
        // visit of it rewrites it against its own table if the guard admits it there, and lowering
        // refuses it otherwise.
        if contains_subquery(e) {
            continue;
        }
        let _ = sqlparser::ast::visit_expressions_mut(e, |x: &mut Expr| {
            if let Expr::Function(f) = x {
                if let Some(r) = rank(f) {
                    *x = r;
                }
            }
            ControlFlow::<()>::Continue(())
        });
    }
}

/// Whether `name` is the unqualified function `want`, folded as Postgres folds an identifier: a
/// quoted `"RANK"` is a function of that name, not `rank`, and Postgres rejects it.
fn obj_name_is(name: &ObjectName, want: &str) -> bool {
    name.0.len() == 1 && name.0[0].as_ident().is_some_and(|id| crate::dml::fold_ident(id) == want)
}

#[cfg(test)]
mod rank_tests {

    use super::*;

    fn ranked(sql: &str) -> String {
        let mut st = crate::parse::sql(&crate::DIALECT, sql).expect("parses");
        let Statement::Query(q) = &mut st[0] else { panic!("query") };
        lower_rank_windows(std::slice::from_mut(&mut **q));
        st[0].to_string()
    }

    /// The text the rewrite writes, pinned: the pins under `tests/pairs/windows` write the other
    /// side independently, so nothing else holds this formula's shape.
    #[test]
    fn a_partitioned_rank_is_one_plus_the_count_of_rows_sorting_before() {
        assert_eq!(
            ranked("SELECT a, RANK() OVER (PARTITION BY a ORDER BY b DESC NULLS LAST) AS r FROM t"),
            "SELECT a, (1 + (SELECT COUNT(*) FROM t AS __sqleq_window WHERE __sqleq_window.a IS NOT DISTINCT FROM t.a \
             AND ((__sqleq_window.b > t.b) OR (t.b IS NULL AND __sqleq_window.b IS NOT NULL) OR \
             (__sqleq_window.b IS NOT DISTINCT FROM t.b AND false)))) AS r FROM t"
        );
    }

    /// A `RANK()` in a subquery ranks the subquery's rows: the outer item is left alone, and the
    /// subquery, visited as a query of its own, counts over `u`, never over the outer `t`.
    #[test]
    fn a_rank_in_a_subquery_is_counted_over_the_subquerys_table() {
        assert_eq!(
            ranked("SELECT (SELECT RANK() OVER (ORDER BY b) FROM u) FROM t"),
            "SELECT (SELECT (1 + (SELECT COUNT(*) FROM u AS __sqleq_window WHERE ((__sqleq_window.b < u.b) OR \
             (u.b IS NULL AND __sqleq_window.b IS NOT NULL) OR (__sqleq_window.b IS NOT DISTINCT FROM u.b AND false)))) \
             FROM u) FROM t"
        );
    }

    #[test]
    fn what_the_guard_refuses_is_left_as_it_was() {
        for sql in [
            "SELECT RANK() OVER (ORDER BY b) FROM t WHERE b > 0",
            "SELECT RANK() OVER (ORDER BY b) FROM t GROUP BY b",
            "SELECT RANK() OVER (ORDER BY b) FROM t JOIN u ON true",
            "SELECT RANK() OVER (ORDER BY b) + (SELECT 1) FROM t",
            "SELECT \"RANK\"() OVER (ORDER BY b) FROM t",
            "SELECT RANK() OVER (ORDER BY b + 1) FROM t",
        ] {
            assert_eq!(ranked(sql), crate::parse::sql(&crate::DIALECT, sql).unwrap()[0].to_string(), "{sql}");
        }
    }
}
