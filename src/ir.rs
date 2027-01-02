// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Typed IR mirroring the `Input` JSON wire shape, re-derived directly from three sources:
//! `IrToRel.java` (read in full), `src/lib.rs`'s `emit()` (the emitting side's top-level
//! constructor), and `src/verify.rs`'s `check_levels` (a second, independent reader of the same
//! shape). All three agree.
//!
//! `IrToRel.java` and `IrDriver.java` were this repository's bridge to the original SQLSolver, a
//! JVM, which sqleq-solver is ported from and was once cross-checked against (`tools/sqlsolver/`,
//! removed with that cross-check; the files are in the repository's history). A note below that
//! names one says where a rule of this port comes from.
//!
//! ## Two-stage design, deliberately
//!
//! `IrToRel.java` does shape validation and scope-dependent column/aggregate resolution in the same
//! recursive walk, because it builds a Calcite `RelNode`/`RexNode` pair where both kinds of check
//! happen to live together. This port skips Calcite entirely, so nothing forces that fusion here,
//! and keeping the stages apart is more testable:
//!
//! - **This module (parse/shape stage)**: is a JSON value shaped like a `Relation`/`Expr` at all --
//!   right tag, right arity, right JSON types? These checks need no context beyond the node itself
//!   (and, for `scan`, the schema count).
//! - **The translation stage** (`translate.rs`): column references
//!   are only correlated/in-range/well-typed *relative to an enclosing scope*, and an aggregate
//!   function name is only supported *relative to what the target prover accepts* -- both of which
//!   need the same `base`/row-type threading `IrToRel.rel()`/`expr()` does. `TranslateError`
//!   carries the variants those checks use (`Correlated`, `ColumnOutOfRange`, `Aggregate`,
//!   `GroupKeyNonRef`, `AggArgNonRef`) so both stages report through one enum, matching
//!   `IrToRel.java`'s single `Refused` exception spanning both jobs.
//!
//! Java also refuses `scan-unknown-table`, when its name-based Calcite catalog fails to resolve a
//! table. We index tables by position straight out of `Input.schemas`, so there is no name lookup
//! to fail, and only `scan-out-of-range` exists here.
//!
//! `Input.help` (a per-query Calcite `explain()` string) and `Schema.guaranteed` (an integrity-
//! constraint list *our* frontend always emits empty, and `IrToRel.java` never reads at all -- see
//! `IrToRel.type()`/`rel()`, neither of which touches either key) are both dead weight from this
//! bridge's perspective and are intentionally not modeled: parsing ignores them rather than
//! round-tripping fields nothing here or on the Java side consumes.

use serde_json::Value;

/// The closed type vocabulary every column and literal is drawn from (`IrToRel.type()`/
/// `literal()`, cross-checked against the emitting side's `types.rs::map_type`): the five builtin
/// types and the four temporal ones. `VARBINARY` is `IrToRel`'s own opaque catch-all, where
/// BINARY/BLOB/BYTEA and every unmodelled type land.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Type {
    Integer,
    Real,
    Boolean,
    Varchar,
    Varbinary,
    /// The temporal types, each an integer in its own unit (days, microseconds since midnight,
    /// microseconds). The frontend never lets two of them meet except through a named conversion
    /// (`q_conv_<from>_<to>`), and emits TIMESTAMPTZ as TIMESTAMP. INTERVAL is opaque: it may
    /// count months, and it only ever reaches arithmetic through uninterpreted `q_arith_*` calls.
    Date,
    Time,
    Timestamp,
    Interval,
}

impl Type {
    pub fn parse(s: &str) -> Result<Type, TranslateError> {
        Ok(match s {
            "INTEGER" => Type::Integer,
            "REAL" => Type::Real,
            "BOOLEAN" => Type::Boolean,
            "VARCHAR" => Type::Varchar,
            "VARBINARY" => Type::Varbinary,
            "DATE" => Type::Date,
            "TIME" => Type::Time,
            "TIMESTAMP" => Type::Timestamp,
            "INTERVAL" => Type::Interval,
            other => return Err(TranslateError::UnknownType(other.to_string())),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Type::Integer => "INTEGER",
            Type::Real => "REAL",
            Type::Boolean => "BOOLEAN",
            Type::Varchar => "VARCHAR",
            Type::Varbinary => "VARBINARY",
            Type::Date => "DATE",
            Type::Time => "TIME",
            Type::Timestamp => "TIMESTAMP",
            Type::Interval => "INTERVAL",
        }
    }
}

/// The refusal taxonomy `IrToRel.java` throws as its one `Refused(String)` exception, one variant
/// per distinct reason string, plus a handful of Rust-only additions noted where they occur.
/// `Display` reproduces the exact strings `IrToRel.java` produces, so the two drivers' refusals can be
/// compared row by row on the same inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslateError {
    RelNotObject,
    ScanOutOfRange,
    DistinctNotARelation,
    /// `rel:<tag>` -- an object relation whose one key isn't one this bridge understands.
    UnknownRelation(String),
    /// `<kind>-arity` -- a `union`/`except`/`intersect` array without exactly two branches.
    SetOpArity(String),
    ValuesNonLiteral,
    CollationShape,
    /// `join-kind:<k>` -- anything but INNER/LEFT/RIGHT/FULL (we never emit SEMI/ANTI).
    JoinKind(String),
    /// `aggregate:<op>` -- `op` already stripped of a `#`-suffix, matching `IrToRel.agg()`'s
    /// `op.split("#")[0]` (our own opaque aggregate carriers, e.g. `DISTINCT_ON#3`, carry one).
    Aggregate(String),
    GroupKeyNonRef,
    AggArgNonRef,
    ExprNotObject,
    /// A column below its scope's base that no enclosing query's row holds. A correlated subquery
    /// reads its enclosing rows (`translate::Scope`), so on the frontend's IR, where those rows
    /// tile every level below a subquery's own, this is a malformed plan rather than a construct.
    Correlated,
    ColumnOutOfRange,
    CastArity,
    /// `subquery:<op>` -- anything but EXISTS/$SCALAR_QUERY/IN under a `query` key.
    Subquery(String),
    /// `literal:<tyName>` -- an INTEGER/REAL literal whose value string isn't numeric.
    Literal(String),
    /// Not part of `IrToRel`'s taxonomy: it silently falls back to `SqlTypeName.ANY` for an
    /// unrecognized type string instead of refusing. Our own frontend emits only the types [`Type`]
    /// names, so this is unreachable on its output; refusing loudly here rather than inventing an
    /// ANY variant matches this codebase's general refuse-rather-than-silently-misinterpret posture.
    UnknownType(String),
    /// Not part of `IrToRel`'s taxonomy: Java NPEs on a field that's absent where it expects one
    /// (missing `source`, a non-array `collation`, etc.) since it never checks before dereferencing.
    /// Rust has no such fallback, so a shape defect Java would crash on is reported here instead --
    /// harmless on real input (which is always well-formed), and strictly safer than a panic.
    MalformedShape(String),
    /// Translation-stage-only, not part of `IrToRel`'s taxonomy: a `Sort` with an `offset`/`limit`
    /// that changes which rows it keeps. Bare `ORDER BY` (no offset/limit) is a no-op under bag
    /// semantics and passes through, and so do `OFFSET 0`, `LIMIT 0` (no rows), and a literal
    /// `LIMIT` of one or more over a source with at most one row (see `card`). Any other slice is
    /// translated only where the same slice of an equal source stands on the other side (see
    /// `opaque`); real LIMIT/OFFSET semantics (SQLSolver's `OrderbySupport`) is not ported.
    UnsupportedSort,
    /// `INTERSECT ALL` or `EXCEPT ALL`, which a prover over sets cannot state.
    UnsupportedBagSetOp,
    /// Translation-stage-only: an aggregate call with `distinct: true` other than `COUNT`, `MAX`
    /// and `MIN`. `COUNT(DISTINCT x)` is SQLSolver's nested existential sum, and a `MAX`/`MIN`
    /// ignores `DISTINCT`; `SUM`/`AVG(DISTINCT)` would need a sum over values, which is refused.
    DistinctAggregateUnsupported,
    /// Translation-stage-only: a scalar subquery (`$SCALAR_QUERY`) whose inner relation doesn't have
    /// exactly one output column.
    ScalarSubqueryArity,
    /// Translation-stage-only: `dedup-not-identity:<type>` -- a `DISTINCT`, `GROUP BY` key,
    /// `UNION`, `INTERSECT` or `EXCEPT` over a column whose `=` is not identity of the values (see
    /// `translate::eq_is_identity`). Postgres keeps one row per class of `=`-equal values, and which
    /// of them it keeps is not modelled; `unresolved` names a set-operation column whose two branches
    /// have different IR types.
    DedupNotIdentity(String),
    /// Translation-stage-only: `extremum-not-identity:<type>` -- a `MAX` or `MIN` over a column
    /// whose `=` is not identity of the values (see `translate::eq_is_identity`). Postgres returns
    /// one of the inputs that `=` calls equal to the extremum, and which one is not modelled.
    ExtremumNotIdentity(String),
    /// Not part of `IrToRel`'s taxonomy: a plan nested deeper than [`MAX_DEPTH`]. Every stage
    /// recurses over the plan, so a bound is what keeps a deep plan a refusal instead of a stack
    /// overflow, which aborts the whole process.
    TooDeep,
    /// Not part of `IrToRel`'s taxonomy: `unknown-dialect:<name>` -- a plan whose `dialect` field
    /// names a dialect this build has no reading of (see [`dialect`]). Its operators may mean what
    /// they do not mean here, so nothing is said about it.
    UnknownDialect(String),
    /// Not part of `IrToRel`'s taxonomy: `unknown-binding:<name>` -- a plan whose `binding` field
    /// names a relation between the two sides' parameters this build has no name for (see
    /// [`binding`]). What a proof of it would say of the pair is then not known, so nothing is
    /// said about it.
    UnknownBinding(String),
    /// Not part of `IrToRel`'s taxonomy: `goals:<why>` -- a plan whose `goals` field is not a list
    /// this build reads in full (see [`goals`]). A reader that knows the field decides the pair by
    /// it, so a list it cannot read leaves the pair unanswered.
    Goals(String),
}

impl std::fmt::Display for TranslateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TranslateError::RelNotObject => write!(f, "rel-not-object"),
            TranslateError::ScanOutOfRange => write!(f, "scan-out-of-range"),
            TranslateError::DistinctNotARelation => write!(f, "distinct-not-a-relation"),
            TranslateError::UnknownRelation(tag) => write!(f, "rel:{tag}"),
            TranslateError::SetOpArity(kind) => write!(f, "{kind}-arity"),
            TranslateError::ValuesNonLiteral => write!(f, "values-nonliteral"),
            TranslateError::CollationShape => write!(f, "collation-shape"),
            TranslateError::JoinKind(k) => write!(f, "join-kind:{k}"),
            TranslateError::Aggregate(op) => write!(f, "aggregate:{}", op.split('#').next().unwrap_or(op)),
            TranslateError::GroupKeyNonRef => write!(f, "group-key-nonref"),
            TranslateError::AggArgNonRef => write!(f, "agg-arg-nonref"),
            TranslateError::ExprNotObject => write!(f, "expr-not-object"),
            TranslateError::Correlated => write!(f, "correlated"),
            TranslateError::ColumnOutOfRange => write!(f, "column-out-of-range"),
            TranslateError::CastArity => write!(f, "cast-arity"),
            TranslateError::Subquery(op) => write!(f, "subquery:{op}"),
            TranslateError::Literal(ty) => write!(f, "literal:{ty}"),
            TranslateError::UnknownType(t) => write!(f, "unknown-type:{t}"),
            TranslateError::MalformedShape(msg) => write!(f, "malformed-shape:{msg}"),
            TranslateError::UnsupportedSort => write!(f, "unsupported-sort"),
            TranslateError::UnsupportedBagSetOp => write!(f, "unsupported-bag-set-operation"),
            TranslateError::DistinctAggregateUnsupported => write!(f, "aggregate-distinct-unsupported"),
            TranslateError::ScalarSubqueryArity => write!(f, "scalar-subquery-arity"),
            TranslateError::DedupNotIdentity(ty) => write!(f, "dedup-not-identity:{ty}"),
            TranslateError::ExtremumNotIdentity(ty) => write!(f, "extremum-not-identity:{ty}"),
            TranslateError::TooDeep => write!(f, "nesting-too-deep"),
            TranslateError::UnknownDialect(name) => write!(f, "unknown-dialect:{name}"),
            TranslateError::UnknownBinding(name) => write!(f, "unknown-binding:{name}"),
            TranslateError::Goals(why) => write!(f, "goals:{why}"),
        }
    }
}

impl std::error::Error for TranslateError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
}

impl JoinKind {
    fn parse(k: &str) -> Result<JoinKind, TranslateError> {
        Ok(match k {
            "INNER" => JoinKind::Inner,
            "LEFT" => JoinKind::Left,
            "RIGHT" => JoinKind::Right,
            "FULL" => JoinKind::Full,
            // SEMI/ANTI are the two SQLSolver's own translator doesn't accept either; we never emit
            // them, so this is a real refusal path but not one our own frontend's output reaches.
            other => return Err(TranslateError::JoinKind(other.to_string())),
        })
    }
}

/// Checks one `[columnIndex, type, "ASCENDING NULLS LAST"]` sort key's shape. Translation erases a
/// sort's order (bag semantics); the keys are read only to tell whether two slices are the same
/// slice (see `opaque`).
fn check_collation(v: &Value) -> Result<(), TranslateError> {
    let arr = v.as_array().filter(|a| a.len() >= 3).ok_or(TranslateError::CollationShape)?;
    arr[0].as_u64().ok_or(TranslateError::CollationShape)?;
    Type::parse(arr[1].as_str().ok_or(TranslateError::CollationShape)?)?;
    arr[2].as_str().ok_or(TranslateError::CollationShape)?;
    Ok(())
}

/// One key of an `ORDER BY`: the column, whether it sorts descending, and whether nulls come first,
/// read off a `collation` entry `[column, type, "ASCENDING NULLS LAST"]` (see `check_collation`).
/// The column is a position in the sort's own source, not a level: the frontend's `sort_sandwich`
/// widens that source with any key the query does not output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    pub column: u32,
    pub descending: bool,
    pub nulls_first: bool,
}

impl SortKey {
    fn parse(v: &Value) -> Result<SortKey, TranslateError> {
        let arr = v.as_array().filter(|a| a.len() >= 3).ok_or(TranslateError::CollationShape)?;
        let column = arr[0].as_u64().ok_or(TranslateError::CollationShape)? as u32;
        let spec = arr[2].as_str().ok_or(TranslateError::CollationShape)?;
        Ok(SortKey { column, descending: spec.starts_with("DESC"), nulls_first: spec.ends_with("FIRST") })
    }
}

/// One `GROUP BY`/global aggregate function call. `distinct` and `operand` are both optional on the
/// wire (`f.path("distinct")`/`f.has("operand")` in `IrToRel.agg()`), defaulting to `false`/`[]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AggCall {
    pub operator: String,
    pub ty: Type,
    pub distinct: bool,
    pub operand: Vec<Expr>,
}

impl AggCall {
    fn parse(v: &Value, schema_count: usize) -> Result<AggCall, TranslateError> {
        let operator = field(v, "operator")?
            .as_str()
            .ok_or_else(|| TranslateError::MalformedShape("aggregate call operator not a string".into()))?
            .to_string();
        let ty = Type::parse(v.get("type").and_then(Value::as_str).unwrap_or(""))?;
        let distinct = v.get("distinct").and_then(Value::as_bool).unwrap_or(false);
        let operand = match v.get("operand").and_then(Value::as_array) {
            None => Vec::new(),
            Some(a) => a.iter().map(|e| Expr::parse(e, schema_count)).collect::<Result<_, _>>()?,
        };
        Ok(AggCall { operator, ty, distinct, operand })
    }
}

/// A relation node: the 11 tags `IrToRel.rel()` dispatches on (`scan`/`distinct`/`filter`/
/// `project`/`join`/`group`/`sort`/`values`/`union`/`except`/`intersect`). The bare `"singleton"`
/// string the frontend lowers a `FROM`-less query over is read as what it stands for, a `values`
/// of one row and no columns. `IrToRel.rel()` refused it (`rel-not-object`, since it required
/// `r.isObject()`); this port reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relation {
    Scan(usize),
    Distinct(Box<Relation>),
    Filter { source: Box<Relation>, condition: Expr },
    Project { source: Box<Relation>, target: Vec<Expr> },
    Join { left: Box<Relation>, right: Box<Relation>, kind: JoinKind, condition: Expr },
    Group { source: Box<Relation>, keys: Vec<Expr>, function: Vec<AggCall> },
    /// A sort's keys are checked when parsed (see `check_collation`) and kept, in clause order, for a
    /// prover that compares row slices.
    Sort { source: Box<Relation>, offset: Option<Expr>, limit: Option<Expr>, keys: Vec<SortKey> },
    Values { schema: Vec<Type>, content: Vec<Vec<Expr>> },
    Union([Box<Relation>; 2]),
    Except([Box<Relation>; 2]),
    Intersect([Box<Relation>; 2]),
    /// `INTERSECT ALL`: each row as many times as the branch with fewer copies has it.
    IntersectAll([Box<Relation>; 2]),
    /// `EXCEPT ALL`: each row as many times as the first branch has it more than the second.
    ExceptAll([Box<Relation>; 2]),
}

impl Relation {
    /// `schema_count` is `Input.schemas.len()`, the only context a `scan` needs at this stage --
    /// everything scope-dependent (`correlated`, aggregate-name support, ordinal resolution of group
    /// keys/agg args) is the translation stage's job, not this one's (see the module doc).
    pub fn parse(v: &Value, schema_count: usize) -> Result<Relation, TranslateError> {
        if v.as_str() == Some("singleton") {
            return Ok(Relation::Values { schema: Vec::new(), content: vec![Vec::new()] });
        }
        let o = v.as_object().ok_or(TranslateError::RelNotObject)?;

        if let Some(x) = o.get("scan") {
            let i = x.as_u64().ok_or(TranslateError::ScanOutOfRange)? as usize;
            if i >= schema_count {
                return Err(TranslateError::ScanOutOfRange);
            }
            return Ok(Relation::Scan(i));
        }
        if let Some(x) = o.get("distinct") {
            if !x.is_object() {
                return Err(TranslateError::DistinctNotARelation);
            }
            let source = Relation::parse(x, schema_count)?;
            return Ok(Relation::Distinct(Box::new(source)));
        }
        if let Some(x) = o.get("filter") {
            let source = Relation::parse(field(x, "source")?, schema_count)?;
            let condition = Expr::parse(field(x, "condition")?, schema_count)?;
            return Ok(Relation::Filter { source: Box::new(source), condition });
        }
        if let Some(x) = o.get("project") {
            let source = Relation::parse(field(x, "source")?, schema_count)?;
            let target = array(field(x, "target")?)?
                .iter()
                .map(|e| Expr::parse(e, schema_count))
                .collect::<Result<_, _>>()?;
            return Ok(Relation::Project { source: Box::new(source), target });
        }
        if let Some(x) = o.get("join") {
            let left = Relation::parse(field(x, "left")?, schema_count)?;
            let right = Relation::parse(field(x, "right")?, schema_count)?;
            let kind = JoinKind::parse(field(x, "kind")?.as_str().unwrap_or(""))?;
            let condition = Expr::parse(field(x, "condition")?, schema_count)?;
            return Ok(Relation::Join { left: Box::new(left), right: Box::new(right), kind, condition });
        }
        if let Some(x) = o.get("group") {
            let source = Relation::parse(field(x, "source")?, schema_count)?;
            let keys = array(field(x, "keys")?)?
                .iter()
                .map(|e| Expr::parse(e, schema_count))
                .collect::<Result<_, _>>()?;
            let function = array(field(x, "function")?)?
                .iter()
                .map(|f| AggCall::parse(f, schema_count))
                .collect::<Result<_, _>>()?;
            return Ok(Relation::Group { source: Box::new(source), keys, function });
        }
        if let Some(x) = o.get("sort") {
            let source = Relation::parse(field(x, "source")?, schema_count)?;
            let collation = array(field(x, "collation")?)?;
            collation.iter().try_for_each(check_collation)?;
            let keys = collation.iter().map(SortKey::parse).collect::<Result<_, _>>()?;
            let offset = opt_expr(x, "offset", schema_count)?;
            let limit = opt_expr(x, "limit", schema_count)?;
            return Ok(Relation::Sort { source: Box::new(source), offset, limit, keys });
        }
        if let Some(x) = o.get("values") {
            let schema = array(field(x, "schema")?)?
                .iter()
                .map(|t| {
                    t.as_str()
                        .ok_or_else(|| TranslateError::MalformedShape("values schema entry not a string".into()))
                        .and_then(Type::parse)
                })
                .collect::<Result<_, _>>()?;
            let content = array(field(x, "content")?)?
                .iter()
                .map(|row| {
                    array(row)?
                        .iter()
                        .map(|cell| match Expr::parse(cell, schema_count)? {
                            // `LogicalValues` holds literals only (`IrToRel.values()`), but the
                            // frontend also writes a parameter, a cast or a call into a cell (a
                            // `VALUES` row, a closed `FROM`-less `SELECT`), which translation reads
                            // as the value it computes. A subquery cell is still refused.
                            Expr::Subquery { .. } => Err(TranslateError::ValuesNonLiteral),
                            cell => Ok(cell),
                        })
                        .collect::<Result<_, _>>()
                })
                .collect::<Result<_, _>>()?;
            return Ok(Relation::Values { schema, content });
        }
        if let Some(x) = o.get("union") {
            return set_op(x, schema_count, "union").map(Relation::Union);
        }
        if let Some(x) = o.get("except") {
            return set_op(x, schema_count, "except").map(Relation::Except);
        }
        if let Some(x) = o.get("intersect") {
            return set_op(x, schema_count, "intersect").map(Relation::Intersect);
        }
        if let Some(x) = o.get("intersectAll") {
            return set_op(x, schema_count, "intersectAll").map(Relation::IntersectAll);
        }
        if let Some(x) = o.get("exceptAll") {
            return set_op(x, schema_count, "exceptAll").map(Relation::ExceptAll);
        }

        let tag = o.keys().next().cloned().unwrap_or_default();
        Err(TranslateError::UnknownRelation(tag))
    }

    /// The IR type of each output column, `schemas` giving the scanned tables'. A set operation
    /// whose two branches disagree on a column's type leaves that column `None`: Postgres resolves
    /// such a column to a common type the IR does not record.
    pub fn output_types(&self, schemas: &[Schema]) -> Vec<Option<Type>> {
        match self {
            Relation::Scan(i) => schemas.get(*i).map(|s| s.types.iter().copied().map(Some).collect()).unwrap_or_default(),
            Relation::Distinct(source) | Relation::Filter { source, .. } | Relation::Sort { source, .. } => {
                source.output_types(schemas)
            }
            Relation::Project { target, .. } => target.iter().map(|e| Some(e.ty())).collect(),
            Relation::Join { left, right, .. } => {
                let mut types = left.output_types(schemas);
                types.extend(right.output_types(schemas));
                types
            }
            Relation::Group { keys, function, .. } => {
                keys.iter().map(|k| Some(k.ty())).chain(function.iter().map(|f| Some(f.ty))).collect()
            }
            Relation::Values { schema, .. } => schema.iter().copied().map(Some).collect(),
            Relation::Union(sides)
            | Relation::Except(sides)
            | Relation::Intersect(sides)
            | Relation::IntersectAll(sides)
            | Relation::ExceptAll(sides) => {
                let (l, r) = (sides[0].output_types(schemas), sides[1].output_types(schemas));
                l.iter().zip(r.iter()).map(|(a, b)| if a == b { *a } else { None }).collect()
            }
        }
    }

    /// Per output column, whether it is never NULL ([`Relation::never_null`]).
    pub fn never_null_columns(&self, base: usize, schemas: &[Schema]) -> Vec<bool> {
        (0..self.output_types(schemas).len()).map(|c| self.never_null(c, base, schemas)).collect()
    }

    /// Whether output column `c` is never NULL: a NOT NULL column of a table, carried through the
    /// operators that copy it (not the padded side of an outer join), a literal other than NULL,
    /// or a `COUNT`. `base` is the number of the relation's first column in the numbering its
    /// expressions use (an enclosing query's columns come first in a subquery). Conservative:
    /// anything else may be NULL. Read by `sqleq-cvc5`'s translation and by `sqleq-solver` for the
    /// table that stands for a slice.
    pub fn never_null(&self, c: usize, base: usize, schemas: &[Schema]) -> bool {
        fn expr_never_null(e: &Expr, source: &Relation, base: usize, schemas: &[Schema]) -> bool {
            match e {
                Expr::Column { index, .. } => {
                    (*index as usize).checked_sub(base).is_some_and(|i| source.never_null(i, base, schemas))
                }
                Expr::Literal { value, .. } => value != "NULL",
                Expr::Cast { operand, .. } => expr_never_null(operand, source, base, schemas),
                Expr::Call { operator, operand, .. } if operator == "CAST" && operand.len() == 1 => {
                    expr_never_null(&operand[0], source, base, schemas)
                }
                // `CASE WHEN TRUE THEN x ..`, which Calcite writes for a column it marks nullable
                Expr::Call { operator, operand, .. } if operator == "CASE" && operand.len() >= 3 && operand.len() % 2 == 1 => {
                    let always = matches!(&operand[0], Expr::Literal { value, ty: Type::Boolean } if value.eq_ignore_ascii_case("true"));
                    always && expr_never_null(&operand[1], source, base, schemas)
                }
                _ => false,
            }
        }
        match self {
            Relation::Scan(i) => schemas.get(*i).and_then(|s| s.nullable.get(c)).is_some_and(|n| !*n),
            Relation::Filter { source, .. } | Relation::Sort { source, .. } | Relation::Distinct(source) => {
                source.never_null(c, base, schemas)
            }
            Relation::Project { source, target } => target.get(c).is_some_and(|e| expr_never_null(e, source, base, schemas)),
            Relation::Join { left, right, kind, .. } => {
                let w = left.output_types(schemas).len();
                if c < w {
                    matches!(kind, JoinKind::Inner | JoinKind::Left) && left.never_null(c, base, schemas)
                } else {
                    matches!(kind, JoinKind::Inner | JoinKind::Right) && right.never_null(c - w, base, schemas)
                }
            }
            Relation::Group { source, keys, function } => {
                if c < keys.len() {
                    expr_never_null(&keys[c], source, base, schemas)
                } else {
                    function.get(c - keys.len()).is_some_and(|f| f.operator == "COUNT")
                }
            }
            Relation::Values { content, .. } => content
                .iter()
                .all(|row| row.get(c).is_some_and(|e| matches!(e, Expr::Literal { value, .. } if value != "NULL"))),
            Relation::Union(sides) | Relation::Intersect(sides) | Relation::IntersectAll(sides) => {
                sides[0].never_null(c, base, schemas) && sides[1].never_null(c, base, schemas)
            }
            Relation::Except(sides) | Relation::ExceptAll(sides) => sides[0].never_null(c, base, schemas),
        }
    }
}

fn set_op(v: &Value, schema_count: usize, kind: &str) -> Result<[Box<Relation>; 2], TranslateError> {
    let arr = v.as_array().filter(|a| a.len() == 2).ok_or_else(|| TranslateError::SetOpArity(kind.to_string()))?;
    let a = Relation::parse(&arr[0], schema_count)?;
    let b = Relation::parse(&arr[1], schema_count)?;
    Ok([Box::new(a), Box::new(b)])
}

/// An expression node: either `{"column": n, "type": T}`, a subquery (`{"operator", "type", "query",
/// "operand"?}`), a literal (an operator call with no operands -- the operator string *is* the
/// value, per `IrToRel.literal()`), a `CAST`, or a general call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Column { index: u32, ty: Type },
    /// The operator string doubles as the literal's value; `"NULL"` is the typed null constant.
    /// Relabeling the type on a null (rather than wrapping it in a `Cast`) is what this crate must
    /// preserve going forward -- a real `Cast` node would make it a *computed* value no longer
    /// recognized as null by null-skipping semantics downstream.
    Literal { value: String, ty: Type },
    Call { operator: String, ty: Type, operand: Vec<Expr> },
    Cast { ty: Type, operand: Box<Expr> },
    /// `operand` is only ever non-empty for `IN` (the left-hand tuple); EXISTS/$SCALAR_QUERY carry
    /// none.
    Subquery { operator: String, ty: Type, operand: Vec<Expr>, query: Box<Relation> },
}

impl Expr {
    /// The type this expression evaluates to.
    pub fn ty(&self) -> Type {
        match self {
            Expr::Column { ty, .. }
            | Expr::Literal { ty, .. }
            | Expr::Call { ty, .. }
            | Expr::Cast { ty, .. }
            | Expr::Subquery { ty, .. } => *ty,
        }
    }

    pub fn parse(v: &Value, schema_count: usize) -> Result<Expr, TranslateError> {
        let o = v.as_object().ok_or(TranslateError::ExprNotObject)?;

        if let Some(c) = o.get("column") {
            let index = c
                .as_u64()
                .ok_or_else(|| TranslateError::MalformedShape("column index not a number".into()))? as u32;
            let ty = Type::parse(o.get("type").and_then(Value::as_str).unwrap_or(""))?;
            return Ok(Expr::Column { index, ty });
        }

        let op = o.get("operator").and_then(Value::as_str).unwrap_or("").to_string();
        let ty_str = o.get("type").and_then(Value::as_str).unwrap_or("");
        let ty = Type::parse(ty_str)?;

        if o.contains_key("query") {
            return Self::parse_subquery(v, &op, ty, schema_count);
        }

        let operand: &[Value] = o.get("operand").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
        if operand.is_empty() {
            return Self::literal(op, ty_str, ty);
        }

        let args = operand.iter().map(|a| Expr::parse(a, schema_count)).collect::<Result<Vec<_>, _>>()?;

        if op == "CAST" {
            if args.len() != 1 {
                return Err(TranslateError::CastArity);
            }
            let operand = args.into_iter().next().expect("checked len == 1 above");
            return Ok(Expr::Cast { ty, operand: Box::new(operand) });
        }

        Ok(Expr::Call { operator: op, ty, operand: args })
    }

    fn literal(value: String, ty_str: &str, ty: Type) -> Result<Expr, TranslateError> {
        // `IrToRel.literal()` parses INTEGER/REAL values through `new BigDecimal(value)` and refuses
        // on `NumberFormatException`; BOOLEAN/VARCHAR/VARBINARY never fail to parse on their side.
        // `"NULL"` short-circuits before any type-specific parsing on both sides.
        if value != "NULL" && matches!(ty, Type::Integer | Type::Real) && value.parse::<f64>().is_err() {
            return Err(TranslateError::Literal(ty_str.to_string()));
        }
        // The frontend never emits a temporal literal (a literal cast arrives as a `q_conv_varchar_*`
        // call over a VARCHAR literal). Read as a string, one would make `'2020-01-01'` and
        // `'2020-1-1'` distinct constants although they are the same day, so a stray one is refused.
        if value != "NULL" && matches!(ty, Type::Date | Type::Time | Type::Timestamp | Type::Interval) {
            return Err(TranslateError::Literal(ty_str.to_string()));
        }
        Ok(Expr::Literal { value, ty })
    }

    fn parse_subquery(v: &Value, op: &str, ty: Type, schema_count: usize) -> Result<Expr, TranslateError> {
        let query = Relation::parse(field(v, "query")?, schema_count)?;
        match op {
            "EXISTS" | "$SCALAR_QUERY" => {
                Ok(Expr::Subquery { operator: op.to_string(), ty, operand: Vec::new(), query: Box::new(query) })
            }
            "IN" => {
                let operand = match v.get("operand").and_then(Value::as_array) {
                    None => Vec::new(),
                    Some(a) => a.iter().map(|e| Expr::parse(e, schema_count)).collect::<Result<_, _>>()?,
                };
                Ok(Expr::Subquery { operator: "IN".to_string(), ty, operand, query: Box::new(query) })
            }
            other => Err(TranslateError::Subquery(other.to_string())),
        }
    }
}

fn opt_expr(v: &Value, key: &str, schema_count: usize) -> Result<Option<Expr>, TranslateError> {
    match v.get(key) {
        None => Ok(None),
        Some(x) if x.is_null() => Ok(None),
        Some(x) => Ok(Some(Expr::parse(x, schema_count)?)),
    }
}

fn field<'v>(v: &'v Value, key: &str) -> Result<&'v Value, TranslateError> {
    v.get(key).ok_or_else(|| TranslateError::MalformedShape(format!("missing field `{key}`")))
}

fn array(v: &Value) -> Result<&Vec<Value>, TranslateError> {
    v.as_array().ok_or_else(|| TranslateError::MalformedShape("expected a JSON array".into()))
}

/// One table's schema: `{"name"?, "types", "key"?, "nullable"?, "guaranteed"?}`. `name` falls back
/// to `"t{index}"` -- the exact spelling `IrToRel.build()` uses for a nameless schema, and the
/// spelling `sqlsolver::ddl_from_ir` mints on the emitting side, so the two agree without a name
/// ever needing to travel on the wire. `key`/`nullable` default to empty (`IrToRel.java` never reads
/// either, but this port's integrity-constraint rewriting, `ic.rs`, does), and so does
/// `opaque_identity`, which only this port reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schema {
    pub name: String,
    pub types: Vec<Type>,
    pub key: Vec<Vec<usize>>,
    pub nullable: Vec<bool>,
    /// Parallel to `types`: `true` where the column is VARBINARY and the frontend vouches that the
    /// Postgres type behind it has an `=` that is identity (`bytea`, `uuid`, an array of integers;
    /// the frontend's `types::opaque_identity` lists them), so that two values `=` calls equal are
    /// the same value. Absent, short, or on any other type it means `false`: VARBINARY also stands
    /// for `double precision`, `jsonb` and `numeric[]`, whose `=` is not identity.
    pub opaque_identity: Vec<bool>,
    /// Conditions over the table's columns that no row meets: each the frontend's lowering of
    /// `NOT (c)` for a `CHECK (c)` Postgres holds every row to, so a row meeting one is a row Postgres
    /// refused (`lib::attach_constraints`). Read by `sqleq-cvc5` alone. Absent means none; one this
    /// reader cannot read is left out, which only widens the instances a proof quantifies over.
    pub violations: Vec<Expr>,
    /// The table's `FOREIGN KEY`s, read by `sqleq-cvc5` alone. Absent means none; one naming a table
    /// or a column the input does not have is left out.
    pub references: Vec<Reference>,
    /// The table's `UNIQUE` column sets that are not keys because a column of them may be NULL:
    /// no two rows agree on one where none of its columns is NULL, and any number of rows may hold
    /// a NULL in it. Read by `sqleq-cvc5` alone; `key` stays the keys every prover may read
    /// (`enforced_keys`). Absent means none; one naming a column the table does not have is left
    /// out.
    pub unique: Vec<Vec<usize>>,
    /// What the DDL says of the table's rows that the plan does not carry (`"left_out"`, #462): a
    /// `CHECK` that did not lower, a `FOREIGN KEY` whose columns are not of one identity type, a
    /// unique index over part of the table. Also every entry of `violations`, `references` and
    /// `unique` that did not read here. No proof reads it, since a constraint left out only widens
    /// the databases a proof is about. `sqleq-cvc5` does: a model that holds [`LeftOut::rows`] rows
    /// of the table, or more, may break the constraint, and is then a candidate, not a database of
    /// the pair.
    pub left_out: Vec<LeftOut>,
    /// Parallel to `types`, or shorter: what the column's declared type holds of the values its
    /// type here has (`"limits"`, #470). `None`, or past the end, is a column held to nothing.
    /// Read by `sqleq-cvc5` alone: it claims no model with a value outside one, and may hold
    /// every row to them, which every database of the pair meets, but for the `NaN` a PostgreSQL
    /// `numeric` holds above its numbers: no proof rests on a precision there. An entry that
    /// does not read, or is not of its column's type, is in `left_out` instead.
    pub limits: Vec<Option<Limit>>,
}

/// What a column's declared type holds, in the plan as one entry of a schema's `"limits"`:
/// `{"column": k, "numeric": [precision, scale]}` of a REAL, `{"column": k, "length": n}` of a
/// VARCHAR, `{"column": k, "bits": b}` of an INTEGER (the frontend's `types::Limit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// A whole multiple of `10^-scale`, below `10^(precision - scale)` in absolute value: the
    /// numbers of the column. PostgreSQL's holds `NaN` beside them, MySQL's nothing else.
    Numeric { precision: u32, scale: i32 },
    /// A string of at most so many characters.
    Length(u64),
    /// A two's complement integer of so many bits.
    Bits(u32),
}

impl Limit {
    /// The limit `e` states for a column of type `ty`, or `None` for an entry that states none
    /// this reader knows, or one of another type's.
    fn parse(e: &Value, ty: Type) -> Option<Limit> {
        if let Some(numeric) = e.get("numeric") {
            let [precision, scale] = numeric.as_array()?.as_slice() else { return None };
            let precision = u32::try_from(precision.as_u64()?).ok().filter(|p| (1..=1000).contains(p))?;
            let scale = i32::try_from(scale.as_i64()?).ok().filter(|s| (-1000..=1000).contains(s))?;
            return (ty == Type::Real).then_some(Limit::Numeric { precision, scale });
        }
        if let Some(length) = e.get("length") {
            let length = length.as_u64().filter(|n| *n >= 1)?;
            return (ty == Type::Varchar).then_some(Limit::Length(length));
        }
        let bits = u32::try_from(e.get("bits")?.as_u64()?).ok().filter(|b| matches!(b, 8 | 16 | 24 | 32 | 64))?;
        (ty == Type::Integer).then_some(Limit::Bits(bits))
    }
}

/// A constraint the plan does not carry: what it is, in words for a reader, and the fewest rows of
/// the table that can break it -- one for a `CHECK` or a `FOREIGN KEY`, two for a uniqueness, and
/// none for what ties the table to something else the plan values, which an empty table breaks
/// as well as a full one: the rows of an array a parameter is given (`unnest`, in SOUNDNESS.md).
/// `{"what": "..", "rows": n}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub what: String,
    pub rows: u64,
}

/// A `FOREIGN KEY` of a table: a row whose `columns` are all non-NULL has, in the schema at index
/// `table`, a row whose `to` columns hold the same values. `{"columns": [..], "table": i, "to": [..]}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub columns: Vec<usize>,
    pub table: usize,
    pub to: Vec<usize>,
}

impl Schema {
    fn parse(v: &Value, index: usize, schema_count: usize) -> Result<Schema, TranslateError> {
        let name = v.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("t{index}"));
        let types: Vec<Type> = array(field(v, "types")?)?
            .iter()
            .map(|t| {
                t.as_str()
                    .ok_or_else(|| TranslateError::MalformedShape("schema type entry not a string".into()))
                    .and_then(Type::parse)
            })
            .collect::<Result<_, _>>()?;
        let key = v
            .get("key")
            .and_then(Value::as_array)
            .map(|groups| {
                groups
                    .iter()
                    .filter_map(Value::as_array)
                    .map(|group| group.iter().filter_map(|i| i.as_u64().map(|n| n as usize)).collect())
                    .collect()
            })
            .unwrap_or_default();
        let nullable = v
            .get("nullable")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|b| b.as_bool().unwrap_or(false)).collect())
            .unwrap_or_default();
        let opaque_identity = v
            .get("opaque_identity")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|b| b.as_bool().unwrap_or(false)).collect())
            .unwrap_or_default();
        let width = types.len();
        // What the frontend left out, then what does not read here: each entry of the three fields
        // below is a constraint of the table, and one that is passed over is one the plan lacks.
        let mut left_out: Vec<LeftOut> = v
            .get("left_out")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|e| LeftOut {
                        what: e.get("what").and_then(Value::as_str).unwrap_or("a constraint").to_string(),
                        // An entry that does not say takes the fewest a constraint takes: any
                        // row may break it. One that says none is not a constraint on the rows
                        // alone, and no number of them escapes it.
                        rows: e.get("rows").and_then(Value::as_u64).unwrap_or(1),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut unread = |what: &str, rows: u64| left_out.push(LeftOut { what: what.to_string(), rows });
        let violations = v
            .get("violations")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|e| {
                        let read = Expr::parse(e, schema_count).ok();
                        if read.is_none() {
                            unread("a CHECK whose condition is not read", 1);
                        }
                        read
                    })
                    .collect()
            })
            .unwrap_or_default();
        let indices = |v: Option<&Value>| -> Option<Vec<usize>> {
            v?.as_array()?.iter().map(|i| i.as_u64().and_then(|n| usize::try_from(n).ok())).collect()
        };
        let references = v
            .get("references")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        let read = (|| {
                            let columns = indices(r.get("columns"))?;
                            let to = indices(r.get("to"))?;
                            let table = usize::try_from(r.get("table")?.as_u64()?).ok()?;
                            let ok = !columns.is_empty()
                                && columns.len() == to.len()
                                && table < schema_count
                                && columns.iter().all(|&c| c < width);
                            ok.then_some(Reference { columns, table, to })
                        })();
                        if read.is_none() {
                            unread("a FOREIGN KEY that is not read", 1);
                        }
                        read
                    })
                    .collect()
            })
            .unwrap_or_default();
        let unique = v
            .get("unique")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|u| {
                        let read = indices(Some(u)).filter(|u| !u.is_empty() && u.iter().all(|&c| c < width));
                        if read.is_none() {
                            unread("a UNIQUE that is not read", 2);
                        }
                        read
                    })
                    .collect()
            })
            .unwrap_or_default();
        // A limit said twice of one column is read as neither: which of the two the engine
        // holds the column to is not known here.
        let mut limits: Vec<Option<Limit>> = vec![None; width];
        let mut said = vec![false; width];
        for e in v.get("limits").and_then(Value::as_array).into_iter().flatten() {
            let column = e.get("column").and_then(Value::as_u64).and_then(|c| usize::try_from(c).ok()).filter(|c| *c < width);
            match column.and_then(|c| Limit::parse(e, types[c]).map(|l| (c, l))) {
                Some((c, limit)) if !said[c] => {
                    limits[c] = Some(limit);
                    said[c] = true;
                }
                Some((c, _)) => {
                    limits[c] = None;
                    unread("what a column's declared type holds, which is said twice", 1);
                }
                None => unread("what a column's declared type holds, which is not read", 1),
            }
        }
        Ok(Schema { name, types, key, nullable, opaque_identity, violations, references, unique, left_out, limits })
    }

    /// The key groups Postgres enforces on every row: non-empty, with every column NOT NULL. A
    /// unique key over a nullable column admits any number of rows holding NULL in it, so it is
    /// dropped (the frontend emits only these already; `ic` and `card` both read them here).
    pub fn enforced_keys(&self) -> impl Iterator<Item = &Vec<usize>> {
        let not_null = |c: &usize| self.nullable.get(*c) == Some(&false);
        self.key.iter().filter(move |k| !k.is_empty() && k.iter().all(not_null))
    }
}

/// The top-level `Input`: `{"schemas": [...], "queries": [Relation, Relation], "help": [String,
/// String]}`, with an optional `"identity_params"` and `"left_out"`. `help` is dropped entirely (see
/// the module doc) rather than modeled and ignored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub schemas: Vec<Schema>,
    pub queries: [Relation; 2],
    /// The parameter carriers (`QP<n>`) whose `=` is identity, as [`Schema::opaque_identity`] is a
    /// column's: the frontend lists a parameter that the pair compares only with columns of one
    /// opaque type whose `=` is identity, a `uuid` or a `bytea` (its `param_types::identity_params`).
    /// Postgres types such a parameter as that column's type, so it holds a value of it. Absent
    /// means none.
    pub identity_params: std::collections::BTreeSet<String>,
    /// What the pair's statements do that the two queries do not carry (`"left_out"`), as
    /// [`Schema::left_out`] is what the DDL says of a table: the `ON CONFLICT` clause of two
    /// `INSERT`s, whose rows alone the plan compares. The queries then ask more than the pair does.
    /// No proof reads it. `sqleq-cvc5` does: every model of the plan is a candidate. Absent means
    /// the frontend names nothing.
    pub left_out: Vec<String>,
    /// The dialect the plan was lowered under ([`dialect`]). It changes no operator; a reader takes
    /// from it what the engine's values are: `sqleq-cvc5` the characters a string may hold.
    pub dialect: crate::Dialect,
}

/// The deepest an `Input` may nest, counting every JSON object and array. Real plans stay far below
/// it -- the frontend writes `AND`/`OR` chains flat -- and the binary runs each row on a thread
/// whose stack takes every stage through a plan this deep.
pub const MAX_DEPTH: usize = 2_000;

/// The nesting depth of `v` (objects and arrays), walked without recursion so that measuring a
/// pathological value cannot overflow the stack it is meant to protect. Stops counting past
/// `cap`.
pub fn depth(v: &Value, cap: usize) -> usize {
    let mut deepest = 0;
    let mut stack: Vec<(&Value, usize)> = vec![(v, 1)];
    while let Some((v, d)) = stack.pop() {
        let children: Box<dyn Iterator<Item = &Value>> = match v {
            Value::Array(a) => Box::new(a.iter()),
            Value::Object(o) => Box::new(o.values()),
            _ => continue,
        };
        deepest = deepest.max(d);
        if deepest > cap {
            return deepest;
        }
        stack.extend(children.map(|c| (c, d + 1)));
    }
    deepest
}

/// The dialect the plan `v` was lowered under: what its `dialect` field names, and PostgreSQL where
/// it has none, which is every plan written before the field was.
///
/// The field does not change what an operator means: the frontend gives a plan node the name of a
/// PostgreSQL operation only where the pair's dialect means the same by it ([`crate::mysql`]). So a
/// reader of the plan has nothing to do differently under a dialect it knows. What the field is for
/// is the other case, a name this build has never heard of, which is refused (`unknown-dialect`),
/// and the answer: a prover echoes the dialect it read, so that whoever asked can tell an answer
/// about the pair as MySQL reads it from one about the pair as PostgreSQL does.
pub fn dialect(v: &Value) -> Result<crate::Dialect, TranslateError> {
    match v.get("dialect") {
        None => Ok(crate::Dialect::Postgres),
        Some(name) => name
            .as_str()
            .and_then(crate::Dialect::parse)
            .ok_or_else(|| TranslateError::UnknownDialect(name.as_str().map_or_else(|| name.to_string(), str::to_string))),
    }
}

/// How the plan relates the parameters of the pair's two statements ([`binding`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Binding {
    /// `$N` in one statement is `$N` in the other. Every plan that names no binding.
    #[default]
    Index,
    /// The gather rule ([`crate::gather`]): the pair is an `INSERT … VALUES` against an `INSERT`
    /// over `unnest` of parameters, and the plan is of the pair in which each array is a column of
    /// the `VALUES` rows.
    Gather,
}

impl Binding {
    /// The name a plan's `binding` field has for it, where it has one: a plan under
    /// [`Binding::Index`] has no such field.
    pub fn name(self) -> Option<&'static str> {
        match self {
            Binding::Index => None,
            Binding::Gather => Some(crate::gather::NAME),
        }
    }
}

/// The binding the plan `v` was lowered under: what its `binding` field names, and `$N` bound
/// alike where it has none, which is every plan the frontend writes unasked.
///
/// The field changes nothing a prover does: the plan is of two queries over one set of
/// parameters, as every plan is. It changes what a proof of the plan says of the *pair*. Under
/// the gather rule the second statement's arrays are not the caller's own but the first
/// statement's rows, so `EQ` is not "the pair is equivalent with `$N` bound alike". A prover
/// therefore echoes the binding it read, so that whoever asked can tell the two answers apart, and
/// refuses a name it has never heard of (`unknown-binding`).
pub fn binding(v: &Value) -> Result<Binding, TranslateError> {
    match v.get("binding") {
        None => Ok(Binding::Index),
        Some(name) if name.as_str() == Some(crate::gather::NAME) => Ok(Binding::Gather),
        Some(name) => {
            Err(TranslateError::UnknownBinding(name.as_str().map_or_else(|| name.to_string(), str::to_string)))
        }
    }
}

impl Input {
    /// Refuses a plan nested deeper than [`MAX_DEPTH`] (`nesting-too-deep`) before reading it, and
    /// one lowered under a dialect or a binding this build does not know ([`dialect`],
    /// [`binding`]).
    pub fn parse(v: &Value) -> Result<Input, TranslateError> {
        if depth(v, MAX_DEPTH) > MAX_DEPTH {
            return Err(TranslateError::TooDeep);
        }
        let dialect = dialect(v)?;
        binding(v)?;
        let raw = v.get("schemas").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
        let mut schemas: Vec<Schema> =
            raw.iter().enumerate().map(|(i, s)| Schema::parse(s, i, raw.len())).collect::<Result<_, _>>()?;
        // A reference's parent columns are read against the parent, once every schema is.
        let widths: Vec<usize> = schemas.iter().map(|s| s.types.len()).collect();
        for s in &mut schemas {
            s.references.retain(|r| r.to.iter().all(|&c| c < widths[r.table]));
        }
        let n = schemas.len();

        let queries = array(field(v, "queries")?)?;
        if queries.len() != 2 {
            return Err(TranslateError::MalformedShape(format!("expected 2 queries, found {}", queries.len())));
        }
        let q0 = Relation::parse(&queries[0], n)?;
        let q1 = Relation::parse(&queries[1], n)?;
        let identity_params = v
            .get("identity_params")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        // An entry this reader cannot read is one all the same.
        let left_out = match v.get("left_out") {
            None => Vec::new(),
            Some(Value::Array(a)) => {
                a.iter().map(|e| e.as_str().map_or_else(|| e.to_string(), str::to_string)).collect()
            }
            Some(other) => vec![other.to_string()],
        };
        Ok(Input { schemas, queries: [q0, q1], identity_params, left_out, dialect })
    }
}

/// Tier 0: whether the two queries of an `ir` value are the same JSON tree. Run on the raw JSON
/// before anything is parsed, exactly as `IrDriver.java:128-136` does, so an identical pair is
/// answered even when its shape would be refused.
pub fn identical_sides(ir: &serde_json::Value) -> bool {
    matches!(ir.get("queries").and_then(|q| q.as_array()).map(Vec::as_slice), Some([a, b]) if a == b)
}

/// One goal of a pair that states more than one ([`goals`]): its name, what its two queries are
/// to the pair ([`Role`]), and its plan, an `Input` of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Goal {
    pub name: String,
    pub role: Role,
    pub plan: Value,
}

/// What a goal's two queries are to the pair that lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A part of what the pair claims: the two statements agree on it where the goal's two
    /// queries are equivalent. A database that tells the two queries apart tells the pair's two
    /// statements apart, if the two queries of every [`Role::Assumption`] of the list are equal
    /// on it; on any other the goal's plan does not state the pair.
    Claim,
    /// Something the other goals' plans take for granted about one of the pair's statements, for
    /// instance that an `UPDATE … FROM` matches no row of its target twice. Its two queries are
    /// two readings of that one statement, equivalent where the assumption holds. The pair is
    /// proved only where it is proved with the claims; a database that tells its two queries
    /// apart is one on which the claims' plans do not state the pair, and is not thereby one on
    /// which the pair's two statements differ.
    Assumption,
}

impl Role {
    /// The role as a plan writes it.
    pub fn name(self) -> &'static str {
        match self {
            Role::Claim => "claim",
            Role::Assumption => "assumption",
        }
    }
}

/// How many levels a goal's plan sits below the plan that lists it: the list, the goal, and the
/// plan under the goal's `plan` key.
pub const GOAL_NESTING: usize = 3;

/// The goals of the plan `v`, where it lists them, and `None` where it does not.
///
/// A pair may ask more than one question: an `UPDATE … RETURNING` is equivalent to another where
/// the two leave the same table *and* return the same rows. The plan's two `queries` state the
/// whole pair, as they always do, and a reader that knows nothing of this field answers it from
/// them. The `goals` field states the same pair as a list of plans, each a complete `Input` of two
/// queries, one for each question: `[{"name": "rows", "role": "claim", "plan": {…}}, …]`. The
/// plan's two queries are equivalent exactly where every goal's two queries are: that is what the
/// frontend lists, and a list is no weaker and no stronger a claim than the plan it sits in. A
/// prover that reads the list answers each goal as a problem of its own, which is often easier
/// than their conjunction in one query: the plan is proved where every goal is, and a database
/// that tells one goal's two queries apart tells the plan's apart.
///
/// A goal is a `claim` or an `assumption` ([`Role`]). The plan is proved where every goal of
/// either role is. They part on what a database that tells a goal's two queries apart says of the
/// pair's two statements: for a claim, that they differ on it, provided every assumption of the
/// list holds on it; for an assumption, nothing.
///
/// The list is read in full or not at all. One that is not a list of at least one goal, a goal
/// without a name or a plan, a role this build does not know, a goal lowered under another
/// dialect or another binding than the plan's own, and a goal whose `left_out` is not the plan's
/// ([`Input::left_out`]) are each refused (`goals:<why>`): a reader that skipped what it did not
/// understand would call a pair proved on the goals it happened to read.
pub fn goals(v: &Value) -> Result<Option<Vec<Goal>>, TranslateError> {
    let Some(list) = v.get("goals") else { return Ok(None) };
    let refused = |why: String| TranslateError::Goals(why);
    let list = list
        .as_array()
        .filter(|l| !l.is_empty())
        .ok_or_else(|| refused("not a list of one goal or more".into()))?;
    let own = dialect(v)?;
    let bound = binding(v)?;
    list.iter()
        .map(|g| {
            let name = g.get("name").and_then(Value::as_str).ok_or_else(|| refused("a goal without a name".into()))?;
            let role = match g.get("role").and_then(Value::as_str) {
                Some("claim") => Role::Claim,
                Some("assumption") => Role::Assumption,
                Some(role) => return Err(refused(format!("{name} has the role {role}, which this build does not read"))),
                None => return Err(refused(format!("{name} has no role"))),
            };
            let plan = g.get("plan").filter(|p| p.is_object()).ok_or_else(|| refused(format!("{name} has no plan")))?;
            if dialect(plan)? != own {
                return Err(refused(format!("{name} is lowered under another dialect than the plan")));
            }
            if binding(plan)? != bound {
                return Err(refused(format!("{name} is lowered under another binding than the plan")));
            }
            if plan.get("left_out") != v.get("left_out") {
                return Err(refused(format!("{name} has another left_out than the plan")));
            }
            Ok(Goal { name: name.to_string(), role, plan: plan.clone() })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The same fixture `src/verify.rs`'s own tests use: one two-column table, a query that projects
    /// its second column, with the interesting numbering inside a subquery in the filter condition
    /// (whose own row starts at column 2). Reused here to prove this crate parses what that module
    /// already accepts as well-formed.
    fn sample_input(inner_key: Value) -> Value {
        let query = json!({ "project": {
            "target": [{ "column": 0, "type": "INTEGER" }],
            "source": { "filter": {
                "condition": {
                    "operator": "IN", "type": "BOOLEAN",
                    "operand": [{ "column": 1, "type": "VARCHAR" }],
                    "query": { "group": {
                        "keys": [inner_key], "function": [],
                        "source": { "project": {
                            "target": [{ "column": 3, "type": "VARCHAR" }],
                            "source": { "scan": 0 },
                        }},
                    }},
                },
                "source": { "scan": 0 },
            }},
        }});
        json!({
            "schemas": [{ "types": ["INTEGER", "VARCHAR"], "key": [], "nullable": [true, true], "guaranteed": [] }],
            // `Input.queries` is always a pair on the real wire (the two sides of an equivalence
            // check); reusing the same relation twice keeps this fixture faithful to that shape
            // rather than testing a one-query `Input` the real bridge never produces.
            "queries": [query.clone(), query],
            "help": ["", ""],
        })
    }

    #[test]
    fn parses_a_well_formed_query() {
        let input = sample_input(json!({ "column": 2, "type": "VARCHAR" }));
        let parsed = Input::parse(&input).expect("well-formed input must parse");
        assert_eq!(parsed.schemas.len(), 1);
        assert_eq!(parsed.schemas[0].types, vec![Type::Integer, Type::Varchar]);
        assert!(matches!(parsed.queries[0], Relation::Project { .. }));
        assert!(matches!(parsed.queries[1], Relation::Project { .. }));
    }

    #[test]
    fn refuses_a_non_object_relation() {
        let err = Relation::parse(&json!("elsewhere"), 1).unwrap_err();
        assert_eq!(err.to_string(), "rel-not-object");
    }

    #[test]
    fn reads_the_singleton_relation_as_one_empty_row() {
        // A FROM-less query is lowered over the bare string `"singleton"`.
        let r = Relation::parse(&json!("singleton"), 0).unwrap();
        assert_eq!(r, Relation::Values { schema: vec![], content: vec![vec![]] });
    }

    #[test]
    fn refuses_scan_out_of_range() {
        let err = Relation::parse(&json!({ "scan": 5 }), 1).unwrap_err();
        assert_eq!(err.to_string(), "scan-out-of-range");
    }

    #[test]
    fn refuses_an_unknown_relation_tag() {
        // `IrToRel.rel()` has no `aggregate` case (only `group`) -- confirmed by grep, not assumed.
        let err = Relation::parse(&json!({ "aggregate": {} }), 1).unwrap_err();
        assert_eq!(err.to_string(), "rel:aggregate");
    }

    #[test]
    fn refuses_wrong_set_op_arity() {
        let err = Relation::parse(&json!({ "union": [{ "scan": 0 }] }), 1).unwrap_err();
        assert_eq!(err.to_string(), "union-arity");
    }

    #[test]
    fn refuses_malformed_collation() {
        let err = Relation::parse(
            &json!({ "sort": {
                "source": { "scan": 0 },
                "collation": [[0, "INTEGER"]],
            }}),
            1,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "collation-shape");
    }

    #[test]
    fn treats_a_zero_operand_call_as_a_literal() {
        let e = Expr::parse(&json!({ "operator": "NULL", "type": "INTEGER" }), 0).unwrap();
        assert!(matches!(e, Expr::Literal { ty: Type::Integer, .. }));
    }

    #[test]
    fn refuses_a_non_numeric_integer_literal() {
        let err = Expr::parse(&json!({ "operator": "abc", "type": "INTEGER" }), 0).unwrap_err();
        assert_eq!(err.to_string(), "literal:INTEGER");
    }

    #[test]
    fn reads_the_temporal_types_and_refuses_what_the_frontend_never_emits() {
        for t in ["DATE", "TIME", "TIMESTAMP", "INTERVAL"] {
            assert_eq!(Type::parse(t).unwrap().name(), t);
        }
        // TIMESTAMPTZ leaves the frontend as TIMESTAMP, so the name itself is unknown here.
        assert_eq!(Type::parse("TIMESTAMPTZ").unwrap_err().to_string(), "unknown-type:TIMESTAMPTZ");
        // A temporal literal is never emitted; read as a string it would be spelling-sensitive.
        let err = Expr::parse(&json!({ "operator": "2020-01-01", "type": "DATE" }), 0).unwrap_err();
        assert_eq!(err.to_string(), "literal:DATE");
        let null = Expr::parse(&json!({ "operator": "NULL", "type": "TIMESTAMP" }), 0).unwrap();
        assert!(matches!(null, Expr::Literal { ty: Type::Timestamp, .. }));
    }

    #[test]
    fn refuses_cast_with_wrong_arity() {
        let err = Expr::parse(
            &json!({
                "operator": "CAST", "type": "VARCHAR",
                "operand": [
                    {"operator": "1", "type": "INTEGER"},
                    {"operator": "2", "type": "INTEGER"},
                ],
            }),
            0,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "cast-arity");
    }

    #[test]
    fn refuses_an_unsupported_subquery_operator() {
        let err = Expr::parse(&json!({ "operator": "ANY", "type": "BOOLEAN", "query": { "scan": 0 } }), 1)
            .unwrap_err();
        assert_eq!(err.to_string(), "subquery:ANY");
    }

    #[test]
    fn reads_a_computed_values_cell_and_refuses_a_subquery_cell() {
        let computed = json!({ "values": {
            "schema": ["INTEGER"],
            "content": [[{ "operator": "ABS", "type": "INTEGER", "operand": [{ "operator": "1", "type": "INTEGER" }] }]],
        }});
        assert!(matches!(Relation::parse(&computed, 0), Ok(Relation::Values { .. })));
        let subquery = json!({ "values": {
            "schema": ["BOOLEAN"],
            "content": [[{ "operator": "EXISTS", "type": "BOOLEAN", "operand": [], "query": { "scan": 0 } }]],
        }});
        assert_eq!(Relation::parse(&subquery, 1).unwrap_err().to_string(), "values-nonliteral");
    }

    #[test]
    fn keeps_a_sorts_keys_in_clause_order() {
        let r = Relation::parse(
            &json!({ "sort": {
                "source": { "scan": 0 },
                "collation": [[1, "INTEGER", "DESCENDING NULLS FIRST"], [0, "INTEGER", "ASCENDING NULLS LAST"]],
                "limit": { "operator": "1", "operand": [], "type": "INTEGER" },
            }}),
            1,
        )
        .unwrap();
        let Relation::Sort { keys, limit, offset, .. } = r else { panic!("not a sort") };
        assert_eq!(
            keys,
            vec![
                SortKey { column: 1, descending: true, nulls_first: true },
                SortKey { column: 0, descending: false, nulls_first: false },
            ]
        );
        assert!(limit.is_some() && offset.is_none());
    }
}
