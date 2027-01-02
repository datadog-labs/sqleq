// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! `sqleq` — decide whether two SQL queries are equivalent.
//!
//! The crate root is the frontend, `sqleq-frontend`: read a SQL equivalence pair, and lower it to a
//! prover's input IR. The other axes are modules beside it, each with its binary in `src/bin/`:
//! [`check`], the harness that runs them all; [`ir`], the IR read back; and, behind the cargo
//! features of the same names, `fuzz`, `solver`, `lean` and `cvc5`.
//!
//! The frontend parses a SQL equivalence pair, resolves names and types, and lowers it to the
//! `Relation`/`Expr` JSON the IR-reading provers consume, in the QED prover's `Input` format:
//! `sqleq-solver` (a Rust rewrite of SQLSolver, and the default prover), through the job files
//! [`sqlsolver`] writes, and `sqleq-cvc5`. It replaces the legacy Python preprocessor +
//! Java/Calcite parser with a single Rust frontend (see `docs/DESIGN.md`). The refuting axis,
//! `sqleq-fuzz`, does not read IR at all — it runs the two queries against DuckDB and looks for a
//! counterexample — and the Lean axis reads this crate's parse of the pair, not its IR.
//!
//! ## Soundness
//!
//! The provers are sound: they only prove genuinely-equivalent pairs *given faithful IR*. So the one
//! way to introduce a false positive is to lower SQL unfaithfully. The frontend therefore **refuses**
//! (returns [`FrontendError`]) any construct it cannot lower faithfully — window functions,
//! `LATERAL`, correlated columns it can't resolve, etc. — rather than emitting best-effort IR. It
//! never panics or `exit`s on bad input.
//!
//! It assumes two things it cannot check. That `$N` on one side is the same application value as
//! `$N` on the other (`src/params.rs`); and that a row slice — `LIMIT`/`OFFSET`, or `DISTINCT ON`
//! with no `ORDER BY` — takes the same rows from equal inputs, which is the prover's own reading of
//! its `Sort` node. `docs/SOUNDNESS.md` is the full argument — what is refused and why refusing is
//! the right trade, and what the two assumptions do and do not license.
//!
//! ## Entry point
//!
//! [`lower_sql`] takes the preprocessor `.sql` format (optional `CREATE TABLE`s, optional
//! `declare ... function` lines, then exactly two queries) and returns the prover `Input` JSON. The
//! two may also be a pair of `DELETE`s, of `UPDATE`s or of `INSERT`s, which `dml` reduces to the
//! queries computing their effect before anything else runs.

mod catalog;
mod casts;
mod collation;
/// Public because it is an entry point: the `--csv` mode of the CLI reads a corpus row and lowers it
/// without going through the `.sql` intermediate format at all.
pub mod corpus;
mod depth;
mod dialect;
mod dml;
mod equality;
mod error;
pub mod gather;
/// Selected on the shipping path by [`CatalogSource`], off by default.
mod infer;
mod keywords;
mod lower;
// Public for `mysql::RESERVED`, which `tests/fuzz/mysql_engine.rs` holds against a server's own
// list. What the MySQL dialect reads and what it refuses is the module's own documentation; a doc
// comment here would have rustdoc resolve that documentation's links from this file.
pub mod mysql;
// Public for `sqlite::KEYWORDS` and `sqlite::kind_of`, which `tests/fuzz/sqlite_engine.rs` holds
// against the engine's own, and which the fuzzer's SQLite engine draws its rows by.
pub mod sqlite;
mod normalize;
mod order;
/// Where the parameter assumption is checked: `$N` on one side is `$N` on the other.
mod params;
mod param_types;
mod parse;
/// Public because it is an entry point: it reads raw Postgres DDL -- possibly malformed, since a
/// captured schema is not a schema anyone wrote by hand -- into a `Catalog`, and reports per
/// statement what it could not read rather than dropping it silently.
pub mod pgddl;
mod rejected_ddl;
mod scope;
/// Public because `sqleq-check` cuts a pair file into statements with it, to decide from the text
/// whether its two queries are one: a second splitter there would cut some file differently from
/// this crate's.
pub mod split;
/// Public because it is an entry point: the `--sqlsolver --ir` mode of the CLI turns a lowered plan
/// into a job for `sqleq-solver`.
pub mod sqlsolver;
mod types;
mod unnest;
mod verify;

// The typed reader of the IR this frontend lowers to. sqleq-solver and sqleq-cvc5 both read plans
// through it, so it is behind no feature: the cvc5 axis builds without Z3.
pub mod ir;

// The other axes and the harness, one module each, behind the cargo feature that keeps its heavy
// build opt-in. Each binary in `src/bin/` is a thin `main` over its module. `check` runs the others
// as subprocesses and imports none of them, so it needs no feature.
pub mod check;
// What sqleq-solver and sqleq-cvc5 both ask of a plan beyond reading it: which relations return at
// most one row (`card`), and the congruence for the nodes a prover cannot read (`opaque`).
#[cfg(any(feature = "solver", feature = "cvc5"))]
pub mod card;
#[cfg(feature = "cvc5")]
pub mod cvc5;
#[cfg(feature = "fuzz")]
pub mod fuzz;
#[cfg(feature = "lean")]
pub mod lean;
#[cfg(any(feature = "solver", feature = "cvc5"))]
pub mod opaque;
#[cfg(feature = "solver")]
pub mod solver;

/// Frontend internals, for sqleq's own benchmark harness.
///
/// Not an entry point and not public API: these are implementation details of the lowering
/// pipeline, exposed behind an off-by-default feature so the harness can audit a corpus
/// without carrying a second copy of the frontend. Exempt from semver -- anything here may
/// change or disappear in a patch release. If you are not that harness, do not enable it.
#[cfg(feature = "internals")]
#[doc(hidden)]
pub mod internals {
    pub use crate::catalog::{enforced_per_statement, obj_name, Catalog, UnreadFunction, SYSTEM_COLUMNS};
    pub use crate::infer::{declares, nid};
    pub use crate::normalize::system_relation;

    /// Aliased rather than re-exported: `DIALECT` sits at the crate root, where making it
    /// `pub` would widen the default API even with this feature off.
    pub const DIALECT: sqlparser::dialect::PostgreSqlDialect = crate::DIALECT;

    /// A pair file's statements, parsed, and checked by `normalize::fix_precedence` for the
    /// precedence shapes where sqlparser's tree is not Postgres's (an `Err` names the shape), and
    /// nothing else: no other refusal, no reduction, no rewrite. `declare ... function` lines are
    /// dropped.
    ///
    /// This is the tree *before* `params::check_shape` and `dml::reduce`, which both refuse the
    /// `INSERT ... VALUES` vs `INSERT ... SELECT * FROM unnest(..)` pairs that `sqleq-lean` exists
    /// to decide.
    ///
    /// One refusal of the lowering path's is kept: a table reference written `ONLY t` or `t *`.
    /// The lowering decides those with the catalog; a reader of this tree has no relation for
    /// `ONLY t` but `t`'s, and `DELETE FROM ONLY p` keeps the rows of `p`'s children that
    /// `DELETE FROM p` removes.
    pub fn parse_pair(src: &str) -> crate::Result<Vec<sqlparser::ast::Statement>> {
        let (_, mut statements) = crate::parse_statements(src)?;
        if crate::has_inheritance_marker(&statements) {
            return Err(crate::error::unsupported(
                "ONLY in a table reference (or `*`): this reader models no table inheritance",
            ));
        }
        crate::normalize::fix_precedence(&mut statements)?;
        Ok(statements)
    }
}

use std::collections::{BTreeSet, HashMap};

use serde_json::{json, Value};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;

use catalog::{parse_declare, FnDecl};
pub use dialect::{ByDialect, Dialect};
pub use error::{FrontendError, Result};
pub use gather::{gathering, Gathering};
pub use order::{rows_alone, Order, Orderings, RowsAlone, SortKeys, Unordered};
pub use lower::{is_set_returning, is_volatile, FunctionScope, SET_RETURNING_FUNCTIONS, VOLATILE_FUNCTIONS};

/// The dialect every parse in this crate goes through, named once because the choice is load-bearing
/// rather than a default.
///
/// sqlparser's `GenericDialect` has no precedence for the Postgres JSON operators — `->`, `->>`, `#>`,
/// `#>>` all come back from `prec_unknown()` — so it parses `payload ->> 'k' = 'v'` as
/// `payload ->> ('k' = 'v')`. That is a *different predicate* than the query states, and
/// [`normalize::demote_operators`] would then faithfully lower the wrong tree. `PostgreSqlDialect`
/// assigns them `PG_OTHER_PREC`, above `=`, which is the Postgres grammar.
///
/// This is the same failure mode as the `IS DISTINCT FROM` bug [`normalize`] guards against, and
/// the two are handled differently for a reason: that one was in `parse_infix`, in every dialect,
/// so it is guarded in the tree, while this one *is* the dialect and is fixed by naming the right
/// one.
///
/// `normalize`'s tests parse through this constant so the precedence it buys is pinned by a test
/// rather than assumed.
pub(crate) const DIALECT: PostgreSqlDialect = PostgreSqlDialect {};

/// Where the base-table schema comes from.
///
/// The frontend reads types off a `catalog::Catalog`; this picks which one it gets. Two of the
/// three run inference, and the reason that can be sound at all is worth restating here rather than
/// leaving it in `infer`: an inferred type is applied **identically to both queries of the pair**,
/// and the prover proves equivalence *relative to the schema it is handed*. A wrong guess therefore
/// answers a question about a different schema than the pair came from — it cannot make the prover
/// agree to a false equivalence over the schema it was given. What it can do is make the question
/// uninteresting, which is why inference prefers hard evidence to soft and yields an uninterpreted
/// sort rather than a plausible-looking `INTEGER` when it has none. That argument is about columns.
/// A parameter's type is not part of the schema: Postgres derives it from the statement, at the
/// parameter's first use, so a wrong one changes what the query means. Where the inferred one can be
/// narrower than Postgres's, the pair is refused (`param_types`, and cast rule 1 in `casts`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CatalogSource {
    /// Read the input's `CREATE TABLE`s and nothing else. The default, settled by measuring what
    /// [`CatalogSource::Inferred`] costs: it gains cases, but nearly all of them are pairs whose two
    /// queries are textually identical, and it gives up real proofs in exchange.
    ///
    /// Note what this mode does to `$N`. The substitution that turns a placeholder into the nullary
    /// constant `qpN(0)` runs only under the inference modes (`lower_inner`, inside `infers()`), so
    /// here every parameterized row refuses on `literal Placeholder($N)`. On real rewrite pairs,
    /// where parameters are the norm rather than the exception, that leaves very little lowered — so
    /// a batch run uses `--infer-seeded`, and a figure measured under one mode says nothing at all
    /// about the other.
    #[default]
    Declared,
    /// Infer with the declared types as evidence, then lower against the *declared* catalog.
    ///
    /// Schema emission is identical to [`CatalogSource::Declared`] by construction, so what this
    /// adds is the cast rules and the `DECLARE` synthesis — the stages that decide parameter and
    /// unknown-function types, which no DDL declares. On a corpus whose rows carry DDL this is the
    /// production-shaped mode: declared columns, inferred parameters.
    ///
    /// No catalog is synthesized, so a table the queries read only through `*`, `count(*)`, a
    /// constant or a `USING` list lowers as it does under the declared catalog. Inference and the
    /// stages after it can still refuse for reasons of their own (a type conflict, an ambiguous
    /// column, a call no declaration can be synthesized for), and inference refuses a pair that
    /// names two tables one up to case (`"Orders"` and `orders`), where the declared catalog finds a
    /// declared `orders` for the second only, and refuses the first as an unknown table.
    InferredSeeded,
    /// Infer from the queries alone and lower against the synthesized catalog.
    ///
    /// The synthesized catalog holds only the columns the queries actually read, with no keys and
    /// everything nullable, so it does not line up with a declared one column-for-column, and a
    /// table no column reference is attributed to cannot be synthesized at all: the pair is refused.
    /// This is the mode for input that has no DDL at all.
    Inferred,
}

impl CatalogSource {
    fn infers(self) -> bool {
        self != CatalogSource::Declared
    }

    fn seeds_declared(self) -> bool {
        self != CatalogSource::Inferred
    }
}

/// Lower a two-query input into the prover's `Input` JSON, reading the declared `CREATE TABLE`s.
///
/// The input is the preprocessor `.sql` format: any `CREATE TABLE`s, any
/// `declare {scalar,aggregate} function NAME(args) returns TYPE;` lines (a custom DSL, stripped
/// before SQL parsing), and exactly two statements, the pair to compare: two `SELECT`s, or a pair
/// of `DELETE`s, `UPDATE`s or `INSERT`s.
pub fn lower_sql(src: &str) -> Result<Value> {
    lower_with(src, CatalogSource::Declared)
}

/// Lower a two-query input, choosing where the schema comes from. See [`CatalogSource`].
pub fn lower_with(src: &str, source: CatalogSource) -> Result<Value> {
    lower_inner(src, None, source)
}

/// Lower a two-query input written in `dialect`. See [`Dialect`].
///
/// [`Dialect::Postgres`] is [`lower_with`]. [`Dialect::MySql`] reads the pair as MySQL 8.4 does, as
/// far as [`mysql`] says, against the `CREATE TABLE`s the input states: there is no type inference
/// for it, so any `source` but [`CatalogSource::Declared`] is refused. The plan it returns says
/// `"dialect": "mysql"`.
pub fn lower_with_dialect(src: &str, source: CatalogSource, dialect: Dialect) -> Result<Value> {
    if dialect.pick(ByDialect { postgres: false, mysql: true, sqlite: true }) && source != CatalogSource::Declared {
        let database = dialect.pick(ByDialect { postgres: "PostgreSQL", mysql: "MySQL", sqlite: "SQLite" });
        return Err(error::unsupported(format!(
            "type inference in the {database} dialect: it reads the schema from the pair's CREATE TABLE statements"
        )));
    }
    let _entered = dialect::enter(dialect);
    lower_inner(src, None, source)
}

/// Lower a pair against a catalog read from **raw Postgres DDL**, ignoring any `CREATE TABLE`s in
/// `src`.
///
/// This is the production shape: the schema comes from the DDL the caller actually has, not from a
/// preprocessor's translation of it into the five type names the prover understands. See `pgddl`
/// for what that translation was costing — most visibly every `NOT NULL`, which the preprocessor
/// discards outright.
///
/// A `declared` catalog is still the *declared* catalog for [`CatalogSource`]'s purposes, so all
/// three modes compose with this as they do with [`lower_with`].
pub fn lower_with_ddl(src: &str, ddl: &str, source: CatalogSource) -> Result<Value> {
    lower_inner(src, Some(pgddl::parse_provided_schema(ddl)), source)
}

fn lower_inner(
    src: &str,
    ddl_catalog: Option<catalog::Catalog>,
    source: CatalogSource,
) -> Result<Value> {
    let (mut input, declared, goals) = lower_pair(src, ddl_catalog.clone(), source, dml::Select::Joined)?;
    // 7. The constraints of the tables the plan holds that no prover reads off the keys and
    //    nullability: `CHECK` and `FOREIGN KEY`.
    attach_constraints(&mut input, &declared, source);
    // 8. Where the pair asks more than one question, each as a plan of its own beside the plan of
    //    them all (`dml`, "Each goal as a plan of its own"; [`ir::goals`]). The pair is lowered
    //    again for each goal, through every step above, so a goal's plan is refused wherever the
    //    pair's own would be. Each is a part of a plan that did lower, so each is expected to; if
    //    one does not, the plan lists none, and says what it always said.
    let plans: Result<Vec<Value>> = goals
        .iter()
        .enumerate()
        .map(|(k, name)| {
            // The rows a statement returns beside what it writes are a goal whose two queries are
            // the statements' own, final `ORDER BY` and all. Its plan states the rows alone, as
            // the block of the pair's plan does that it is the same question as: a sort key no
            // returned column holds is a column of neither.
            let _alone = (name == dml::GOAL_RESULT).then(order::rows_alone);
            let (mut plan, declared, _) = lower_pair(src, ddl_catalog.clone(), source, dml::Select::Goal(k))?;
            attach_constraints(&mut plan, &declared, source);
            Ok(json!({ "name": name, "role": dml::role(name), "plan": plan }))
        })
        .collect();
    // A pair whose statements return rows beside what they write (`dml::GOAL_RESULT`): the order
    // those rows come in is the finding of that goal's plan. The plan of the whole pair ends in
    // no `ORDER BY`, and says nothing of it. So here the goals must lower, and what that one
    // found is the pair's finding. No plan of the pair holds a key as a column (above), so an
    // order that would take one to compare is one that was not compared.
    if goals.iter().any(|name| name == dml::GOAL_RESULT) {
        let plans = plans?;
        let found = plans.iter().find(|g| g["name"] == dml::GOAL_RESULT).and_then(|g| order::Orderings::of_plan(&g["plan"]));
        if let Some(mut found) = found {
            if found.order == order::Order::Keys {
                found.order = order::Order::Unordered(order::Unordered::NotCompared);
                found.added = 0;
            }
            input["order"] = found.to_json();
        }
        input["goals"] = json!(plans);
        return Ok(input);
    }
    if let (false, Ok(plans)) = (goals.is_empty(), plans) {
        input["goals"] = json!(plans);
    }
    Ok(input)
}

/// Steps 1-6 of [`lower_inner`]: the plan, the declared catalog it was lowered against, and the
/// names of the pair's goals where it has more than one ([`dml::Reduced::goals`]). `which` is the
/// plan asked for: of the whole pair, or of one of those goals.
fn lower_pair(
    src: &str,
    ddl_catalog: Option<catalog::Catalog>,
    source: CatalogSource,
    which: dml::Select,
) -> Result<(Value, catalog::Catalog, Vec<String>)> {
    // In the SQLite dialect a slice is read only where no tie can change the rows it keeps, which
    // the audit of the plan asks of every slice the plan holds (`sqlite::check_plan`). A slice the
    // two queries end in alike is dropped from both before they are lowered, and the plan holds
    // none. So a pair that writes a `LIMIT` is lowered once with every slice where it is written,
    // for that audit and nothing else: a refusal there is the pair's, and the plan is the one
    // below, of the pair as every dialect reads it. Dropping the shared slice is then sound for
    // what the audit let through: a slice no tie can change is a function of the rows it reads.
    let sliced = || src.to_ascii_uppercase().contains("LIMIT");
    if dialect::current().pick(ByDialect { postgres: false, mysql: false, sqlite: true }) && sliced() {
        sqlite::keeping_slices(|| lower_pair_once(src, ddl_catalog.clone(), source, which))?;
    }
    lower_pair_once(src, ddl_catalog, source, which)
}

/// [`lower_pair`], of the pair as it is read once.
fn lower_pair_once(
    src: &str,
    ddl_catalog: Option<catalog::Catalog>,
    source: CatalogSource,
    which: dml::Select,
) -> Result<(Value, catalog::Catalog, Vec<String>)> {
    // A pair whose two halves want a row value and an array at one `$N` is refused, and, for a
    // caller that asked ([`gathering`]), lowered under the gather rule where the rule binds it:
    // the plan is of the pair the rule makes of it, and says so ([`ir::binding`]). Where it does
    // not lower so, for whatever reason, the pair is refused as it was, with that reason after
    // its own. The rule is stated of Postgres.
    let postgres = dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false });
    if !(gather::asked() && postgres) {
        return lower_pair_under(src, ddl_catalog, source, which, false);
    }
    match lower_pair_under(src, ddl_catalog.clone(), source, which, false) {
        Err(FrontendError::ParameterMisaligned(shape)) if shape.starts_with("shape:") => {
            match lower_pair_under(src, ddl_catalog, source, which, true) {
                Ok((mut input, declared, goals)) => {
                    input["binding"] = json!(gather::NAME);
                    Ok((input, declared, goals))
                }
                Err(why) => {
                    Err(FrontendError::ParameterMisaligned(format!("{shape}; and under the gather rule, {why}")))
                }
            }
        }
        lowered => lowered,
    }
}

/// [`lower_pair_once`], of the pair with `$N` bound alike on both sides, or, where `gathered`, of
/// the pair the gather rule binds it to ([`gather`]).
fn lower_pair_under(
    src: &str,
    ddl_catalog: Option<catalog::Catalog>,
    source: CatalogSource,
    which: dml::Select,
    gathered: bool,
) -> Result<(Value, catalog::Catalog, Vec<String>)> {
    // The functions the pair's DDL creates that are no function of their arguments are named
    // while the pair is read, and no longer (`parse_input`, where the catalog is).
    let _functions = lower::function_scope();
    // 1-2. Split out the `declare ... function` DSL lines, parse, build the declared catalog, reduce
    //      the DML, collect the two queries.
    let (fns, declared, queries, seen, stores, unread, order, goals) =
        parse_input(src, ddl_catalog, source.seeds_declared(), which, gathered)?;
    // 3-5. Infer, apply what inference concluded, and lower.
    let (mut input, misaligned) = pipeline(queries, &fns, &declared, &stores, &order, source, Align::Check(&seen))?;
    // 6. The pair lowers, and the plan may not hold everything the queries compute: a call or an
    //    `ORDER BY` key that changes the rows, in a place the lowering does not read (see
    //    `parse_input`). Raised here, so that a pair refused for something else keeps its reason.
    if let Some(e) = unread {
        return Err(e);
    }
    // 7. Anything left is a statement about the *question* rather than about a
    //    construct: the two queries' `$N` do not correspond, and index binding is not what the caller
    //    means. Raised here so the reason counts only rows nothing else refused.
    if let Some(e) = misaligned {
        return Err(e);
    }
    // 8. Under `ON CONFLICT` the plan asks more than the pair does, and says so: a database that tells
    //    its two queries apart may not tell the statements apart ([`ir::Input::left_out`]).
    if let Some(what) = stores.iter().find_map(dml::Stores::left_out) {
        input["left_out"] = json!([what]);
    }
    Ok((input, declared, goals))
}

/// The `CHECK`, `FOREIGN KEY` and nullable `UNIQUE` constraints of the tables in `input`'s schemas, as
/// three fields of each table's schema (`ir::Schema`), and as a fourth what the DDL says of the
/// table's rows that none of them carries. Only `sqleq-cvc5` reads them. Each field is emitted only
/// where it is not empty, so every other schema is what it always was.
///
/// * `violations`: for each `CHECK (c)` of the table ([`catalog::Table::checks`]), the condition of
///   `SELECT 1 FROM t WHERE NOT (c)` as the frontend lowers it. Postgres refuses a row on which `c` is
///   false, which is a row that query returns, so no row of the table meets the condition. Lowered
///   through the whole pipeline, after the pair's own DDL, so it is read as a query is: every refusal a
///   query's condition meets, it meets (the two queries differ, so none is relaxed for being one
///   plan), and a `WHERE` that a rewrite reads two-valued is still exactly the rows `c` is false on.
///   One that does not lower, or that reads a function Postgres may not evaluate alike on every call
///   ([`immutable_check`]), is left out.
/// * `references`: for each `FOREIGN KEY` ([`catalog::Table::references`]) to a table in the plan, its
///   columns and the parent's, where each pair of columns has one IR type whose `=` is identity under
///   the default collation, as the reference's equality is.
/// * `unique`: each key of the table ([`catalog::Table::keys`]) with a column that may be NULL, which
///   `key` leaves out ([`catalog::Table::not_null_keys`]): Postgres and MySQL let any number of rows
///   hold a NULL in it, and no two agree on it where none does.
///
/// * `left_out`: what the DDL holds the table's rows to ([`catalog::Stated`], and what the MySQL
///   reader left out of its text, [`mysql::left_out`]) less what the three fields above and `key`
///   carry, each as `{"what": .., "rows": n}`: the constraint in words, and the fewest rows of the
///   table that can break it (#462). A `CHECK` that did not lower, a `DEFERRABLE` key, a reference
///   between columns of two types, a unique index over part of the table, all of a table under an
///   inferred catalog. It is worked out by subtraction, so that a constraint dropped anywhere on
///   the way here is found without that place having to say so.
///
/// `violations` and `left_out` go on the tables sqleq-cvc5 declares only: those the queries scan,
/// and every table a reference reaches from them (#414).
///
/// Leaving a constraint out only widens the instances a proof quantifies over. It narrows what a
/// model may claim: a database with a row the constraint refuses is not one of the pair's, so
/// `sqleq-cvc5` calls a model that may hold one a candidate.
fn attach_constraints(input: &mut Value, declared: &catalog::Catalog, source: CatalogSource) {
    let names: Vec<Option<String>> = input["schemas"]
        .as_array()
        .map(|a| a.iter().map(|s| s["name"].as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let at = |name: &str| names.iter().position(|n| n.as_deref() == Some(name));
    let lacks = |what: String, rows: u64| json!({ "what": what, "rows": rows });
    // Under an inferred catalog a schema holds only the columns the queries read, so the declared
    // table's column positions are not the plan's, and nothing the DDL says of it is carried.
    if source == CatalogSource::Inferred {
        // An inferred table is named as the queries name it, with the qualifier the DDL declares
        // it under or without, so the tables are matched by the last part of the name: at worst
        // one more model is a candidate.
        let last = |name: &str| name.rsplit('.').next().unwrap_or(name).to_lowercase();
        // A declared type that holds its values to something is among what the DDL says: the
        // inferred column is not held to it (#470).
        let says = |t: &catalog::Table| {
            t.stated != catalog::Stated::default() || t.nullable.iter().any(|n| !n) || t.limits.iter().any(Option::is_some)
        };
        // A relation whose columns the reader lost, or a view: what the DDL holds its rows to is
        // not known.
        let unread = declared.unread.iter().filter_map(|p| p.last()).map(|p| p.to_lowercase());
        let whole: Vec<String> = declared.tables.iter().filter(|t| says(t)).map(|t| last(&t.name)).chain(unread).collect();
        for (si, name) in names.iter().enumerate() {
            if name.as_deref().is_some_and(|n| whole.contains(&last(n))) {
                let what = "the catalog is inferred from the queries: nothing the DDL says of the table is carried";
                input["schemas"][si]["left_out"] = json!([lacks(what.to_string(), 1)]);
            }
        }
        return;
    }
    // What the dialect's reader left out of the text the catalog was read from, by table.
    let unwritten = match dialect::current() {
        Dialect::Postgres => Vec::new(),
        Dialect::MySql => mysql::left_out(),
        Dialect::Sqlite => sqlite::left_out(),
    };
    // A schema the declared table's columns line up with, one for one.
    let schemas = input["schemas"].clone();
    let aligned = |si: usize, t: &catalog::Table| {
        schemas[si]["types"].as_array().is_some_and(|ts| ts.len() == t.cols.len())
    };
    // Each table's references, by schema index, as (parent's schema index, the reference).
    let mut references: Vec<(usize, Vec<(usize, Value)>)> = Vec::new();
    for t in &declared.tables {
        let Some(si) = at(&t.name).filter(|&si| aligned(si, t)) else { continue };
        let mut carried = Vec::new();
        for r in &t.references {
            let Some(parent) = declared.tables.get(r.table) else { continue };
            let Some(pi) = at(&parent.name).filter(|&pi| aligned(pi, parent)) else { continue };
            // One declared type, and not only one emitted type: a TIMESTAMP column and a
            // TIMESTAMPTZ one are both emitted as TIMESTAMP, and Postgres matches them under the
            // writer's `TimeZone`.
            let identity = r.cols.iter().zip(&r.to).all(|(&c, &p)| {
                let (ct, pt) = (&schemas[si]["types"][c], &schemas[pi]["types"][p]);
                ct == pt
                    && t.cols.get(c).map(|(_, ty)| ty) == parent.cols.get(p).map(|(_, ty)| ty)
                    && matches!(ct.as_str(), Some("INTEGER" | "BOOLEAN" | "DATE" | "TIME" | "TIMESTAMP" | "VARCHAR"))
                    && t.collations.get(c) == Some(&collation::Collation::Default)
                    && parent.collations.get(p) == Some(&collation::Collation::Default)
            });
            if identity {
                carried.push((pi, json!({ "columns": r.cols, "table": pi, "to": r.to })));
            }
        }
        references.push((si, carried));
    }
    // The `CHECK`s of the tables sqleq-cvc5 values only, since lowering each costs a pass of the
    // pipeline: those the two queries scan, and those a reference reaches from them, whose rows
    // a model holds so that its database meets the constraints the plan carries (#414).
    let mut held = BTreeSet::new();
    scans(&input["queries"], &mut held);
    let mut todo: Vec<usize> = held.iter().copied().collect();
    while let Some(si) = todo.pop() {
        for (pi, _) in references.iter().filter(|(s, _)| *s == si).flat_map(|(_, r)| r) {
            if held.insert(*pi) {
                todo.push(*pi);
            }
        }
    }
    // What each table of the model lacks, by schema index.
    let mut left_out: Vec<Vec<Value>> = vec![Vec::new(); names.len()];
    for t in &declared.tables {
        let Some(si) = at(&t.name).filter(|&si| held.contains(&si)) else { continue };
        if !aligned(si, t) {
            // Nor is what its columns' types hold (#470).
            if t.stated != catalog::Stated::default() || t.limits.iter().any(Option::is_some) {
                let what = "the plan's table is not the DDL's, column for column: none of its constraints is carried";
                left_out[si].push(lacks(what.to_string(), 1));
            }
            continue;
        }
        let mut violations: Vec<Value> = Vec::new();
        for c in &t.checks {
            let lowered = match immutable_check(c, t) {
                true => check_violation(t, c, declared, source, &schemas[si]),
                false => Err("it reads something Postgres may not evaluate alike on every call".to_string()),
            };
            match lowered {
                Ok(v) => violations.push(v),
                Err(why) => left_out[si].push(lacks(format!("CHECK ({c}): {why}"), 1)),
            }
        }
        // Stated, and not among the `CHECK`s the catalog kept: `NOT VALID`, on a table another
        // inherits from, or beside a statement the reader does not follow.
        let unkept = t.stated.checks.saturating_sub(t.checks.len());
        if unkept > 0 {
            left_out[si].push(lacks(format!("{unkept} CHECK constraint(s) the reading of the DDL did not keep"), 1));
        }
        if !violations.is_empty() {
            input["schemas"][si]["violations"] = json!(violations);
        }
        let carried = references.iter().find(|(s, _)| *s == si).map_or(0, |(_, r)| r.len());
        let uncarried = t.stated.references.saturating_sub(carried);
        if uncarried > 0 {
            let what = format!(
                "{uncarried} FOREIGN KEY constraint(s) the plan does not carry: deferrable or not valid, to no \
                 key the reading kept, or between columns that are not of one type whose = is identity"
            );
            left_out[si].push(lacks(what, 1));
        }
        // A uniqueness is carried by a key on its columns or on some of them (`key` and `unique`
        // between them hold every one of `Table::keys`).
        let mut seen: Vec<Vec<usize>> = Vec::new();
        for u in &t.stated.unique {
            let mut set = u.clone();
            set.sort_unstable();
            set.dedup();
            if seen.contains(&set) || t.keys.iter().any(|k| !k.is_empty() && k.iter().all(|c| set.contains(c))) {
                continue;
            }
            let cols: Vec<&str> = u.iter().filter_map(|&c| t.cols.get(c)).map(|(n, _)| n.as_str()).collect();
            left_out[si].push(lacks(
                format!("UNIQUE ({}), which is deferrable or not among the keys the reading kept", cols.join(", ")),
                2,
            ));
            seen.push(set);
        }
        left_out[si].extend(t.stated.other.iter().map(|(what, rows)| lacks(what.clone(), *rows)));
        let own = unwritten.iter().filter(|(table, _)| t.path.last() == Some(table));
        left_out[si].extend(own.map(|(_, what)| lacks(what.clone(), 1)));
    }
    for (si, lacking) in left_out.into_iter().enumerate() {
        if !lacking.is_empty() {
            input["schemas"][si]["left_out"] = json!(lacking);
        }
    }
    for (si, carried) in references {
        if !carried.is_empty() {
            input["schemas"][si]["references"] = json!(carried.into_iter().map(|(_, r)| r).collect::<Vec<_>>());
        }
    }
    for t in &declared.tables {
        let Some(si) = at(&t.name).filter(|&si| aligned(si, t)) else { continue };
        let nullable = |c: &usize| t.nullable.get(*c).copied().unwrap_or(true);
        let unique: Vec<&Vec<usize>> = t.keys.iter().filter(|k| !k.is_empty() && k.iter().any(nullable)).collect();
        if !unique.is_empty() {
            input["schemas"][si]["unique"] = json!(unique);
        }
    }
    // What each column's declared type holds of the values its type in the plan has
    // (`types::Limit`, #470), where the plan's type is the one the limit is of, for the tables a
    // model holds. MySQL's integers
    // are all `INT` in the text the catalog read, so their widths are the reader's own, and the
    // catalog's 32 bits are not said of any of them: a limit narrower than the engine's is one a
    // proof could wrongly rest on.
    let mysql = dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false });
    let widths = if mysql { mysql::widths() } else { Vec::new() };
    for t in &declared.tables {
        let Some(si) = at(&t.name).filter(|&si| held.contains(&si) && aligned(si, t)) else { continue };
        // One for each column, or none is read: a limit of another column's is a false one.
        if t.limits.len() != t.cols.len() {
            continue;
        }
        let bytes = widths.iter().find(|(table, _)| t.path.last() == Some(table)).map(|(_, bytes)| bytes);
        let mut limits = Vec::new();
        for k in 0..t.cols.len() {
            use types::Limit;
            let limit = t.limits.get(k).copied().flatten();
            limits.push(match (schemas[si]["types"][k].as_str(), limit) {
                (Some("REAL"), Some(Limit::Numeric { precision, scale })) => {
                    json!({ "column": k, "numeric": [precision, scale] })
                }
                (Some("VARCHAR"), Some(Limit::Length(n))) => json!({ "column": k, "length": n }),
                (Some("INTEGER"), _) if mysql => match bytes.and_then(|b| b.get(k).copied().flatten()) {
                    Some(bytes) => json!({ "column": k, "bits": 8 * u32::from(bytes) }),
                    None => continue,
                },
                (Some("INTEGER"), Some(Limit::Bits(bits))) => json!({ "column": k, "bits": bits }),
                _ => continue,
            });
        }
        if !limits.is_empty() {
            input["schemas"][si]["limits"] = json!(limits);
        }
    }
}

/// Every table index a plan's relations scan, subqueries included.
fn scans(v: &Value, out: &mut BTreeSet<usize>) {
    match v {
        Value::Object(o) => {
            if let Some(i) = o.get("scan").and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()) {
                out.insert(i);
            }
            o.values().for_each(|x| scans(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| scans(x, out)),
        _ => {}
    }
}

/// The lowered condition of `SELECT 1 FROM t WHERE NOT (check)`, against the catalog the pair was
/// lowered against, without reading the DDL again: see [`attach_constraints`]. `Err` says why
/// there is none: it does not lower, the table it scans is not `schema`, the plan's, column for
/// column, or it reads text as a date, a time or a timestamp that is not a plain ISO literal
/// ([`settled_text`]).
fn check_violation(
    t: &catalog::Table,
    check: &sqlparser::ast::Expr,
    declared: &catalog::Catalog,
    source: CatalogSource,
    schema: &Value,
) -> std::result::Result<Value, String> {
    let table = t.path.iter().map(|p| format!("\"{}\"", p.replace('"', "\"\""))).collect::<Vec<_>>().join(".");
    let sql = format!("SELECT 1 FROM {table} WHERE NOT ({check});\nSELECT 2 FROM {table} WHERE NOT ({check});\n");
    // In MySQL the `CHECK` was admitted with its table, and written in PostgreSQL's spelling.
    let _own = dialect::current().pick(ByDialect { postgres: false, mysql: true, sqlite: false }).then(mysql::own_text);
    // The refusal's first line: the rest of it is advice about a query, which this is not.
    let refused = |e: FrontendError| {
        let said = e.to_string();
        format!("its condition is not lowered ({})", said.lines().next().unwrap_or_default())
    };
    let (ir, _, _) = lower_pair(&sql, Some(declared.clone()), source, dml::Select::Joined).map_err(refused)?;
    let filter = (|| ir["queries"][0].get("project")?.get("source")?.get("filter"))();
    let scan = filter
        .and_then(|f| f.get("source")?.get("scan")?.as_u64())
        .and_then(|i| usize::try_from(i).ok())
        .ok_or("its condition lowers to something else than a filter of the table")?;
    let read = &ir["schemas"][scan];
    if read["name"].as_str() != Some(t.name.as_str()) || read["types"] != schema["types"] {
        return Err("its condition is lowered against another table than the plan's".to_string());
    }
    filter
        .and_then(|f| f.get("condition"))
        .filter(|c| settled_text(c))
        .cloned()
        .ok_or_else(|| "it reads text as a date or a time that is not a plain ISO literal".to_string())
}

/// Whether every text a lowered condition reads as a value of another type than a number, a boolean
/// or text is a `DATE`, `TIME` or `TIMESTAMP` literal of the plain ISO form ([`iso_text`]), and no
/// value of such a type is read back as text. Postgres reads a `CHECK`'s literal once, when the
/// constraint is made, under that session's settings: `CHECK (d > 'today')` is stored as the day it
/// was made, `'01/02/2020'` as January or February by its `DateStyle`, and a `timetz` (opaque here)
/// takes its `TimeZone`'s offset. The plan would read the literal at the query, as the same symbol a
/// query's `'today'` is.
fn settled_text(e: &Value) -> bool {
    fn ty(v: &Value) -> Option<&str> {
        v.get("type").and_then(Value::as_str)
    }
    // A literal's value: an operator with no operands, not a column and not a subquery.
    fn text(v: &Value) -> Option<&str> {
        let o = v.as_object()?;
        let operand = o.get("operand").and_then(Value::as_array).map_or(0, Vec::len);
        if operand != 0 || o.contains_key("column") || o.contains_key("query") {
            return None;
        }
        o.get("operator").and_then(Value::as_str)
    }
    // A type whose text Postgres reads the same under every setting.
    let plain = |t: Option<&str>| matches!(t, None | Some("INTEGER" | "REAL" | "BOOLEAN" | "VARCHAR"));
    match e {
        Value::Object(o) => {
            let operand: &[Value] = o.get("operand").and_then(Value::as_array).map_or(&[], Vec::as_slice);
            if let Some(t) = ty(e).filter(|t| !plain(Some(t))) {
                // ISO text read as a date, a time or a timestamp, and nothing else: an empty
                // `iso_text` for a VARBINARY or an INTERVAL
                if text(e).is_some_and(|v| v != "NULL" && !iso_text(v, t)) {
                    return false;
                }
                let read = |x: &Value| text(x).is_some_and(|v| v == "NULL" || iso_text(v, t));
                if operand.iter().any(|x| ty(x) == Some("VARCHAR") && !read(x)) {
                    return false;
                }
            }
            if ty(e) == Some("VARCHAR") && operand.iter().any(|x| !plain(ty(x))) {
                return false;
            }
            o.values().all(settled_text)
        }
        Value::Array(a) => a.iter().all(settled_text),
        _ => true,
    }
}

/// Whether `v` is a `ty` (`DATE`, `TIME` or `TIMESTAMP`) in the ISO form every `DateStyle` reads
/// alike, with no zone and no special word: `2019-07-27`, `10:30` or `10:30:00.5`, and the two
/// joined by a space or a `T`; a `TIMESTAMP` may be a bare date, its midnight.
fn iso_text(v: &str, ty: &str) -> bool {
    let digits = |p: &str, lo: usize, hi: usize| (lo..=hi).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
    let date = |p: &str| {
        let d: Vec<&str> = p.split('-').collect();
        d.len() == 3 && digits(d[0], 4, 4) && digits(d[1], 1, 2) && digits(d[2], 1, 2)
    };
    let time = |p: &str| {
        let (hms, frac) = p.split_once('.').unwrap_or((p, "0"));
        let t: Vec<&str> = hms.split(':').collect();
        (2..=3).contains(&t.len()) && digits(t[0], 1, 2) && t[1..].iter().all(|x| digits(x, 2, 2)) && digits(frac, 1, 9)
            && (t.len() == 3 || !p.contains('.'))
    };
    match ty {
        "DATE" => date(v),
        "TIME" => time(v),
        "TIMESTAMP" => date(v) || v.split_once([' ', 'T']).is_some_and(|(d, t)| date(d) && time(t)),
        _ => false,
    }
}

/// Whether a `CHECK` of `t` reads only what is the same on every call: no subquery (Postgres takes
/// none in a `CHECK`), no function but a short list Postgres marks `IMMUTABLE` (unqualified or in
/// `pg_catalog`), no cast but to a number or a boolean, no `||`, and no column of a type whose
/// conversions read a setting: `timestamptz` and `timetz` (`TimeZone`), and `money`
/// (`lc_monetary`). Postgres checks a row when it is written, under that session's settings; a
/// `CHECK` that reads the clock, casts a date to text under the `DateStyle` of the day, or compares
/// a `timetz` with a `time` under the `TimeZone` of the day can hold of a row then and not at the
/// query: `CHECK (tz > TIME '10:00')` is stored as `tz > ('10:00'::time)::timetz`, a `STABLE` cast.
/// Nor an unquoted `current_role`, `current_schema` or `system_user`, which the parser reads as a
/// column and Postgres as the session's value ([`lower::SESSION_VALUE_KEYWORDS`]).
fn immutable_check(check: &sqlparser::ast::Expr, t: &catalog::Table) -> bool {
    use sqlparser::ast::{visit_expressions, BinaryOperator, Expr, InTarget};
    use std::ops::ControlFlow;
    const IMMUTABLE: [&str; 24] = catalog::IMMUTABLE_FUNCTIONS;
    // The type's name, without its modifiers: `INT` and not `INTERVAL` or `INT4RANGE`.
    let numeric_cast = |t: &sqlparser::ast::DataType| {
        let t = t.to_string().to_ascii_uppercase();
        let name = t.split('(').next().unwrap_or("").trim();
        [
            "INT", "INTEGER", "BIGINT", "SMALLINT", "INT2", "INT4", "INT8", "NUMERIC", "DECIMAL", "DEC", "REAL",
            "DOUBLE PRECISION", "DOUBLE", "FLOAT", "FLOAT4", "FLOAT8", "BOOL", "BOOLEAN",
        ]
        .contains(&name)
    };
    // A text literal read as a date, a time or a timestamp with no zone: `DATE '2020-01-01'`, or
    // `'2020-01-01'::date` as the pair file's route spells it. The literal's form is checked on the
    // lowered condition ([`settled_text`]).
    let unzoned = |t: &sqlparser::ast::DataType| {
        use sqlparser::ast::{DataType, TimezoneInfo};
        let plain = |z: &TimezoneInfo| matches!(z, TimezoneInfo::None | TimezoneInfo::WithoutTimeZone);
        match t {
            DataType::Date => true,
            DataType::Time(_, z) | DataType::Timestamp(_, z) => plain(z),
            _ => false,
        }
    };
    let quoted = |e: &Expr| matches!(e, Expr::Value(v) if matches!(v.value, sqlparser::ast::Value::SingleQuotedString(_)));
    // The type as the DDL spells it: `TIMESTAMPTZ`, `TIME WITH TIME ZONE`, `MONEY`.
    let settled = |declared: &str| {
        let d = declared.to_ascii_uppercase();
        !(d.contains("WITH TIME ZONE") || d.starts_with("TIMETZ") || d.starts_with("TIMESTAMPTZ") || d.starts_with("MONEY"))
    };
    let zoned = |name: &str| {
        t.cols.iter().zip(&t.declared_types).any(|((c, ty), declared)| {
            c.eq_ignore_ascii_case(name) && (ty == "TIMESTAMPTZ" || !settled(declared))
        })
    };
    visit_expressions(check, |e| match e {
        Expr::Subquery(_)
        | Expr::Exists { .. }
        | Expr::In { target: InTarget::Subquery(_) | InTarget::Table { .. }, .. }
        | Expr::BinaryOp { op: BinaryOperator::StringConcat, .. } => ControlFlow::Break(()),
        Expr::Function(f) => {
            // Folded as Postgres folds a name: a quoted `"LOWER"` is a function of the user's.
            let parts: Vec<String> = f.name.0.iter().filter_map(|p| p.as_ident()).map(dml::fold_ident).collect();
            let known = match parts.as_slice() {
                [n] => IMMUTABLE.contains(&n.as_str()),
                [s, n] => s == "pg_catalog" && IMMUTABLE.contains(&n.as_str()),
                _ => false,
            };
            if known && parts.len() == f.name.0.len() {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        }
        Expr::Cast { data_type, expr, .. } if !(numeric_cast(data_type) || (unzoned(data_type) && quoted(expr))) => {
            ControlFlow::Break(())
        }
        Expr::TypedString(ts) if !(numeric_cast(&ts.data_type) || unzoned(&ts.data_type)) => ControlFlow::Break(()),
        Expr::Identifier(i) if zoned(&i.value) => ControlFlow::Break(()),
        // An unquoted session keyword is the session's value, not a column of that name (#372).
        Expr::Identifier(i)
            if i.quote_style.is_none()
                && lower::SESSION_VALUE_KEYWORDS.iter().any(|k| i.value.eq_ignore_ascii_case(k)) =>
        {
            ControlFlow::Break(())
        }
        Expr::CompoundIdentifier(is) if is.last().is_some_and(|i| zoned(&i.value)) => ControlFlow::Break(()),
        _ => ControlFlow::Continue(()),
    })
    .is_continue()
}

/// Whether a run performs the parameter-alignment checks of [`params`].
#[derive(PartialEq, Eq, Clone, Copy)]
enum Align<'a> {
    /// The real run: check, hold the verdict, hand it back for [`lower_inner`] to raise last.
    ///
    /// Carries the `$N` sets [`params::mentioned`] read off the pair **before** the normalizations, which
    /// is the only place they are still the caller's. The variant holds them rather than the pipeline
    /// recomputing them because a stage that deletes a placeholder — `strip_identical_pagination`, in the
    /// shape [`params::mentioned`] documents — otherwise makes the frontend refuse a pair for a
    /// misalignment it created itself.
    Check(&'a [BTreeSet<u32>]),
    /// A counterfactual run from [`lowers_with_split_params`], whose entire question is what the *rest*
    /// of the pipeline does once the two queries' parameters have been pulled apart.
    ///
    /// Checking again would be pointless — a split pair's two `$N` sets are disjoint by construction, so
    /// neither sub-reason can fire — and skipping it bounds the recursion at two runs *structurally*
    /// rather than on that argument. A future `params` that refused disjoint sets as well (the broad rule
    /// its module docs weigh and reject) would otherwise re-enter the counterfactual on its own output
    /// without end.
    Skip,
}

/// Steps 3-5: optionally infer, apply the stages that depend on what inference concluded (the cast
/// rules, the `$N -> qpN(0)` substitution, the `DECLARE` synthesis), then lower both queries.
///
/// Its own function because some pairs run it twice. [`lowers_with_split_params`] re-runs it on the
/// same pair with the two queries' parameters renumbered apart, which is how
/// [`params::root_cause_lowered`] tells a refusal the frontend's index binding *manufactured* from one
/// the pair has on its own.
///
/// The alignment verdict is returned rather than raised, because it is raised last — after lowering has
/// had its say. See [`params::check_arity`].
fn pipeline(
    mut queries: Vec<sqlparser::ast::Query>,
    fns: &HashMap<String, FnDecl>,
    declared: &catalog::Catalog,
    stores: &[dml::Stores; 2],
    order: &order::Aside,
    source: CatalogSource,
    align: Align,
) -> Result<(Value, Option<FrontendError>)> {
    let mut decls = fns.clone();
    let inferred;
    // The parameters whose type inference gave, which [`param_types`] checks against Postgres's: not
    // one the pair casts wherever it appears, which Postgres types by that cast.
    let mut inferred_params = BTreeSet::new();
    // What the cast rewrite knows of the pair's types that the plan does not say.
    let mut written_casts = param_types::Casts::default();
    // Held rather than raised: `params` explains why this one refusal is reported last.
    let mut misaligned = None;
    // Every stage below rewrites `queries` in place, and the counterfactual at the bottom has to start
    // from the tree this run started from — so the tree is copied while it still exists. One copy per
    // pair, only in the modes that can reach a verdict at all, and never in a counterfactual's own run.
    let mut pristine = Vec::new();
    let catalog = if source.infers() {
        let seeds = source.seeds_declared().then_some(declared);
        let arity = if let Align::Check(seen) = align {
            pristine = queries.clone();
            // Syntactic, so it has a verdict even on a pair inference is about to reject — which is
            // the point: identifying `$k` across two queries that number their placeholders
            // differently is itself capable of producing that rejection. See `params::root_cause`.
            params::check_arity(seen).err()
        } else {
            None
        };
        let mut inf = match infer::infer(&queries, seeds) {
            Ok(inf) => inf,
            Err(e) => return Err(params::root_cause(arity, e, &queries, seeds)),
        };
        let cast_typed = casts::cast_everywhere(&queries);
        let mut rw =
            casts::rewrite_casts(&mut queries, &mut inf, &casts::Context { declared: seeds, stores: Some(stores) })?;
        // The only window where both facts hold: rule 1 has hoisted `$N::T` to a bare `$N`, and the
        // substitution below has not yet deleted the attribution the role check reads. `arity` first,
        // the order the two sub-reasons have always had.
        if matches!(align, Align::Check(_)) {
            misaligned = arity.or_else(|| params::check_roles(&queries, &inf).err());
        }
        // A cast over a parameter whose uses state two types, or none: refused, unless the pair is
        // misaligned. Two uses of `$N` in a pair that numbers its parameters differently are two
        // parameters, so there the disagreement is the misalignment's doing and that is what the
        // row reports, as before. A counterfactual run checks no alignment and raises it.
        if let (Some(mistyped), None) = (rw.mistyped.take(), &misaligned) {
            return Err(mistyped);
        }
        casts::substitute_params(&mut queries, &mut inf)?;
        let mut synth = casts::declarations(&queries, &mut inf, &rw)?;
        written_casts = param_types::Casts {
            targets: rw.qcasts.iter().map(|q| (q.name.to_uppercase(), q.target.clone())).collect(),
            over: rw.cast_params.iter().map(|n| format!("QP{n}")).collect(),
        };
        inferred_params = inf
            .params
            .keys()
            .filter(|n| !cast_typed.contains(n))
            .map(|n| format!("QP{n}"))
            .filter(|name| synth.contains_key(name) && !decls.contains_key(name))
            .collect();
        // A `declare` line in the input still wins: it is a statement about the pair that inference
        // is in no position to overrule.
        synth.extend(decls);
        decls = synth;
        if source.seeds_declared() {
            // `infer` synthesized no catalog, as it builds one only when it is given none to seed
            // from: no seeded pair is refused for a catalog that nothing reads.
            declared
        } else {
            inferred = inf
                .catalog
                .ok_or_else(|| error::unsupported("internal: type inference synthesized no catalog"))?;
            &inferred
        }
    } else {
        declared
    };

    // Lock clauses the two sides carry on the same subqueries in different places (#211). Here and
    // not with the other strips, since it asks the lowering what each locked subquery is: the trees
    // are the ones `emit` lowers, parameters typed, and the catalog and declarations are the ones it
    // lowers them with. Postgres's row locks; MySQL's clause stays refused out of place.
    if dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false }) {
        let narrowed = collation::narrow(catalog, &queries);
        normalize::strip_locks_on_equal_subqueries(&mut queries, narrowed.as_ref().unwrap_or(catalog), &decls);
    }
    match emit(catalog, &decls, &queries, stores, order, &inferred_params, &written_casts) {
        Ok(input) => Ok((input, misaligned)),
        // The pair does not lower. A refusal this misalignment could have manufactured yields to it; a
        // refusal it could not have is what the row reports. See `params::root_cause_lowered`.
        Err(e) => Err(params::root_cause_lowered(misaligned, e, || {
            lowers_with_split_params(&pristine, fns, declared, stores, order, source)
        })),
    }
}

/// Steps 4-5: the schemas both queries are lowered against, the two lowered queries, and the check
/// that the result numbers its variables the way the prover reads them. `stores` says where a
/// reduced `UPDATE` or `INSERT` stores each query's outputs ([`dml::reduce`]), and `order` what
/// `ORDER BY` each query ended in before the rewrites dropped it ([`order::aside`]).
fn emit(
    catalog: &catalog::Catalog,
    decls: &HashMap<String, FnDecl>,
    queries: &[sqlparser::ast::Query],
    stores: &[dml::Stores; 2],
    order: &order::Aside,
    inferred_params: &BTreeSet<String>,
    written_casts: &param_types::Casts,
) -> Result<Value> {
    // The collations of tables neither query names cannot reach the pair; see `collation::narrow`.
    let narrowed = collation::narrow(catalog, queries);
    let catalog = narrowed.as_ref().unwrap_or(catalog);
    let schemas: Vec<Value> = catalog
        .tables
        .iter()
        .map(|t| {
            let mut schema = json!({
                // The prover addresses tables positionally -- `{"scan": i}` indexes this array -- so
                // it never reads the name. The SQLSolver bridge does: Calcite's root schema is
                // name-keyed, so `RelBuilder::scan` needs the spelling that `emit_mysql` printed into
                // the DDL. Emitting it here rather than alongside keeps one description of a table.
                //
                // Free of consequence for a QED prover handed the plan: its `Schema` derives a plain
                // `Deserialize` with no `deny_unknown_fields` (checked), so it discards the field
                // without noticing it.
                "name": t.name.clone(),
                "types": t.cols.iter().map(|(_, ty)| ty.clone()).collect::<Vec<_>>(),
                // Only the keys Postgres enforces on every row: see `Table::not_null_keys`.
                "key": t.not_null_keys().cloned().collect::<Vec<_>>(),
                "nullable": t.nullable.clone(),
                "guaranteed": Vec::<Value>::new(),
            });
            // Which opaque columns have an identity `=` (`Table::opaque_identity`), for
            // `sqleq-solver`. Only where there is one, so that every other schema is emitted as it
            // always was; and free for a QED prover handed the plan, which reads no such key.
            if t.opaque_identity.iter().any(|&b| b) {
                schema["opaque_identity"] = json!(t.opaque_identity);
            }
            schema
        })
        .collect();
    let (q0, types0, order0) = lower::lower_query_ordered(catalog, decls, &queries[0], order.sides[0].as_ref())?;
    let (q1, types1, order1) = lower::lower_query_ordered(catalog, decls, &queries[1], order.sides[1].as_ref())?;
    // Whether the two results come in one order, where a query ends in an `ORDER BY`: read here,
    // off the columns the two queries lowered to, and written last, so that no check below reads
    // a plan with a field in it they have never seen.
    let found = order::compare([&order0, &order1], order, collation::varies(catalog));
    let widths = [types0.len(), types1.len()];

    // The plan of two lowered queries, whose columns are of the types `types`, through every check
    // a plan passes before it is one.
    let plan = |q0: Value, q1: Value, types: [Vec<String>; 2]| -> Result<Value> {
        let mut input = json!({ "schemas": schemas, "queries": [q0, q1], "help": ["", ""] });
        // An inferred parameter narrower than the type Postgres gives it at its first use. With no
        // exception for one plan: the order Postgres types a parameter in is the statement's, so two
        // queries that lower to one plan can still type it two ways.
        param_types::refuse_narrowed(&input, inferred_params)?;
        // An inferred parameter under an operation that computes another value for another of the
        // types Postgres may have given it: a division, a function. As above, for one plan too.
        param_types::refuse_order_read(&input, inferred_params, written_casts)?;
        // The marks the second check read, off before anything compares or spells a term.
        types::forget_written(&mut input);
        // Whether the two queries are one plan that Postgres runs alike, which lets the three checks below
        // pass a read they would otherwise refuse: one plan computes one thing however `=` or a collation
        // is read. Not where the lowering dropped a subquery's `ORDER BY`, on either side. Postgres hands
        // the rows on in that order, and a `DISTINCT`, a `GROUP BY`, a set operation, `min` or `max` above
        // keeps whichever of two values `=` calls equal it reads first or last, so two queries that sort
        // a subquery in two orders lower to one plan and can still return `2.0` and `2.00`, which a cast
        // to text tells apart. See `lower::apply_pagination`, and `dml`, which never makes the exception.
        // Unless the two trees lowered are one tree, whose dropped orderings are then the same: that is
        // the claim `reflexive` makes, resting on the same normalizations.
        let one_plan = input["queries"][0] == input["queries"][1]
            && (queries[0] == queries[1] || !queries.iter().any(lower::drops_subquery_order));
        // A column under a collation that may make `=` not identity, and, where a column the pair reads
        // declares a collation, an operation that reads one its symbol does not name. Before the check
        // below, which also sees the first, for the message.
        collation::refuse(catalog, &input, one_plan)?;
        // A `citext` or `char(n)` value has an `=` no prover's equality can stand for, and two `numeric`,
        // float, `interval` or `jsonb` values that `=` calls equal can still print differently. Checked
        // on the lowered queries, so a column that neither query reads costs nothing, and neither does a
        // pair whose two queries are one plan.
        types::refuse_unfaithful(&input, one_plan)?;
        // The same, for a value an `UPDATE` or an `INSERT` stores in a column of another type, through a
        // cast the plan does not spell out. Before the check below, which then finds such a value read
        // by its spelling already.
        dml::refuse_observed_stores(&mut input, stores, &types)?;
        equality::refuse_observed(&mut input, one_plan)?;
        // Nothing downstream re-checks the variable numbering, and getting it wrong yields a proof about
        // the wrong query rather than an error. See [`verify`].
        verify::check_levels(&input)?;
        // The parameters whose `=` is identity, for `sqleq-solver`, read before the declared types the
        // columns carry are erased. Only where there is one, as `opaque_identity` is; free for a QED
        // prover handed the plan, which reads no such key.
        let identity = param_types::identity_params(&input);
        if !identity.is_empty() {
            input["identity_params"] = json!(identity);
        }
        types::rename_emitted_types(&mut input);
        // Last, on the plan as the provers will read it: whether every operation in it is one the
        // pair's database computes as the plan says. See [`mysql`] and [`sqlite`].
        match dialect::current() {
            Dialect::Postgres => {}
            Dialect::MySql => mysql::check_plan(&mut input)?,
            Dialect::Sqlite => sqlite::check_plan(&mut input)?,
        }
        Ok(input)
    };
    // Two orderings that pair off key for key, some of the keys values no returned column holds
    // ([`order::Order::Keys`]): the pair is lowered again with each such key as a column after
    // the query's own, and that is the plan, so that a proof of it covers the keys. Where it
    // does not lower, or a check above refuses it, the plan is the pair's own, as it would have
    // been, and its order was not compared.
    let keyed = found.as_ref().filter(|found| found.order == order::Order::Keys && order::keyed()).and_then(|found| {
        let side = |i: usize, side: &order::Side| {
            let order::Side::Keys(keys) = side else { return None };
            let keys: Vec<&order::Key> = found.add[i].iter().map(|&k| keys.get(k)).collect::<Option<_>>()?;
            lower::lower_query_keyed(catalog, decls, &queries[i], widths[i], &keys).ok()
        };
        let ((k0, t0), (k1, t1)) = (side(0, &order0)?, side(1, &order1)?);
        // Each pair of keys is two columns of one type, as the comparison had it.
        if t0.len() <= widths[0] || t0[widths[0]..] != t1[widths[1]..] {
            return None;
        }
        Some((plan(k0, k1, [t0, t1]).ok()?, found.add[0].len()))
    });
    let ordered = found.map(|found| match found.order {
        order::Order::Keys if keyed.is_none() => order::Order::Unordered(order::Unordered::NotCompared),
        kept => kept,
    });
    let (mut input, added) = match keyed {
        Some((input, added)) => (input, Some(added)),
        None => (plan(q0, q1, [types0, types1])?, None),
    };
    // Only of a pair with a final ordering, so that every other plan is what it always was. No
    // prover reads the field; `sqleq-check` does, for what a proof of this plan says ([`order`]).
    // With it, the returned columns each query sorts by, for a tool that runs the pair and reads
    // the two lists ([`order::Orderings`]), and how many columns each query has after its own,
    // which are its keys (`added`, under [`order::Order::Keys`]).
    if let Some(ordered) = ordered {
        let sorted = [order::SortKeys::of(&order0, widths[0]), order::SortKeys::of(&order1, widths[1])];
        input["order"] = order::Orderings { order: ordered, sorted, added: added.unwrap_or(0) }.to_json();
    }
    Ok(input)
}

/// Would the pair have lowered if the two queries' `$N` were not identified?
///
/// The counterfactual behind [`params::root_cause_lowered`], and the lowering-gate twin of
/// [`infer::infers_with_split_params`]: renumber the second query's parameters clear of the first's and
/// run the same stages again. `true` means every refusal on the way down was one that identification
/// produced — a real re-run, so a construct the frontend cannot lower fires just the same and answers
/// `false`.
///
/// `queries` is the pair as it was *before* [`pipeline`] rewrote anything, so the pair-level
/// normalizations in [`parse_input`] — which ran under the original numbering, and which the split must
/// not be allowed to reconsider — are already baked in.
fn lowers_with_split_params(
    queries: &[sqlparser::ast::Query],
    fns: &HashMap<String, FnDecl>,
    declared: &catalog::Catalog,
    stores: &[dml::Stores; 2],
    order: &order::Aside,
    source: CatalogSource,
) -> bool {
    match infer::split_params(queries) {
        Some(split) => pipeline(split, fns, declared, stores, order, source, Align::Skip).is_ok(),
        None => false,
    }
}

/// What [`parse_input`] hands back: the declared functions, the catalog, the two queries, the `$N`
/// each of them mentioned *before* the normalizations ran, and where a reduced `UPDATE` or `INSERT`
/// stores each query's outputs.
///
/// The last is separate from the queries on purpose — see [`params::mentioned`] — because by the time the
/// pipeline has the trees, a strip may already have deleted a placeholder from one side.
///
/// And what the trees held, before the rewrites erased it, that changes a query's rows from a place
/// the lowering does not read: a set-returning call in an expression, or an `ORDER BY` key that
/// multiplies or collapses the rows (`lower::set_returning_call`, `lower::order_by_changes_rows`).
/// Held as the refusal it is, for [`lower_inner`] to raise once the pair has otherwise lowered.
///
/// And the `ORDER BY` each query ended in, before the rewrites that drop one ran ([`order::aside`]).
///
/// And the names of the pair's goals, where it has more than one ([`dml::Reduced::goals`]).
type ParsedInput = (
    HashMap<String, FnDecl>,
    catalog::Catalog,
    Vec<sqlparser::ast::Query>,
    Vec<BTreeSet<u32>>,
    [dml::Stores; 2],
    Option<FrontendError>,
    order::Aside,
    Vec<String>,
);

/// The head of [`parse_input`]: the `declare ... function` DSL lines split off, the rest parsed.
///
/// Its own function because [`reflexive`] needs exactly this much and nothing below it. Two copies
/// of the split would be two things to keep in step, and the whole point of the reflexivity check is
/// that it sees the same tree the shipping path sees.
fn parse_statements(src: &str) -> Result<(HashMap<String, FnDecl>, Vec<sqlparser::ast::Statement>)> {
    use sqlparser::parser::ParserError;
    use sqlparser::tokenizer::Tokenizer;
    let (fns, sql) = split_declares(src);
    check_number_spellings(&sql)?;
    // The parser's own tokens, so that the two passes below read the text it reads: one that hands
    // it `ISNULL` as the test it is, and one that looks at what stands before an alias.
    let tokens = Tokenizer::new(&DIALECT, &sql)
        .tokenize_with_location()
        .map(read_isnull)
        .map_err(|e| FrontendError::Parse(ParserError::from(e).to_string()))?;
    refuse_double_equals(&tokens)?;
    // The default nesting limit (50) is below what generated SQL reaches; the parser's own recursion
    // is stack-protected, and the lowering walks an `AND`/`OR` chain iteratively.
    // Read to the end: the parser's own loop stops at an unquoted `END` and says nothing ([`parse`]).
    let mut parser =
        Parser::new(&DIALECT).with_recursion_limit(depth::MAX_DEPTH).with_tokens_with_locations(tokens.clone());
    let mut statements = parse::to_the_end(&mut parser).map_err(|e| FrontendError::Parse(e.to_string()))?;
    // Before any pass that recurses on the tree: a loop in the parser can build one deeper than its
    // recursion limit.
    depth::check(&mut statements)?;
    refuse_only_as_a_table_name(&statements)?;
    refuse_unread_labels(&statements, &tokens)?;
    refuse_reserved_names(&statements)?;
    Ok((fns, statements))
}

/// Refuse the operator `==` (#325).
///
/// PostgreSQL has no `==` of its own. The text names an operator a schema may define, with whatever
/// meaning it gives it, and is an error where none does. sqlparser reads it as `=`, so `a == b`
/// was one plan with `a = b`.
fn refuse_double_equals(tokens: &[sqlparser::tokenizer::TokenWithSpan]) -> Result<()> {
    if tokens.iter().any(|t| t.token == sqlparser::tokenizer::Token::DoubleEq) {
        return Err(error::unsupported(
            "the operator `==`: Postgres has none of its own and reads one the schema defines, where the \
             frontend's parser reads `=`",
        ));
    }
    Ok(())
}

/// The words PostgreSQL does not read as a column label unless `AS` stands before them: the
/// keywords its list marks `AS_LABEL` (`src/include/parser/kwlist.h`, PostgreSQL 17), lower case.
/// After a select item each of them begins or continues something else there: a clause (`FROM`,
/// `WHERE`, `UNION`), a test (`ISNULL`, `NOTNULL`), an operator (`OVERLAPS`), a call's tail
/// (`FILTER`, `OVER`, `WITHIN`), or the rest of a type's name (`VARYING`, `PRECISION`, `YEAR`).
const NOT_BARE_LABELS: [&str; 39] = [
    "array", "as", "char", "character", "create", "day", "except", "fetch", "filter", "for", "from", "grant", "group",
    "having", "hour", "intersect", "into", "isnull", "limit", "minute", "month", "notnull", "offset", "on", "order",
    "over", "overlaps", "precision", "returning", "second", "to", "union", "varying", "where", "window", "with",
    "within", "without", "year",
];

/// Hand the parser PostgreSQL's postfix `ISNULL` as the `IS NULL` it is (#324).
///
/// `x ISNULL` is `x IS NULL` to PostgreSQL, and `ISNULL`, `NOTNULL` and `IS` share one
/// non-associative level of its grammar, so the two spellings group alike wherever they stand:
/// `p AND q ISNULL` is `p AND (q IS NULL)`, written either way. sqlparser knows `NOTNULL` and not
/// `ISNULL`, which it takes for a name, and after a select item for an alias: `SELECT q ISNULL` was
/// `SELECT q AS isnull`, one plan with `SELECT q`. So the unquoted word becomes the two keywords,
/// in the token stream, where no offset moves.
///
/// Left as the name it is where PostgreSQL reads one: after `AS` (a label, or a cast's target), after
/// `.` (a column of that name) or `::` (a type), and before `(` (a function, which a keyword of its
/// kind may name). Anywhere else PostgreSQL reads the test or rejects the text, and the parser then
/// reads the test or fails, which the lowering refuses as syntax it does not read.
fn read_isnull(tokens: Vec<sqlparser::tokenizer::TokenWithSpan>) -> Vec<sqlparser::tokenizer::TokenWithSpan> {
    use sqlparser::keywords::Keyword;
    use sqlparser::tokenizer::{Token, TokenWithSpan};
    let blank = |t: &TokenWithSpan| matches!(t.token, Token::Whitespace(_));
    let mut out = Vec::with_capacity(tokens.len() + 1);
    for (i, t) in tokens.iter().enumerate() {
        let isnull = matches!(&t.token, Token::Word(w) if w.quote_style.is_none() && w.value.eq_ignore_ascii_case("isnull"));
        let a_name = isnull
            && (tokens[..i].iter().rev().find(|p| !blank(p)).is_some_and(|p| match &p.token {
                Token::Word(w) => w.keyword == Keyword::AS,
                other => matches!(other, Token::Period | Token::DoubleColon),
            }) || tokens[i + 1..].iter().find(|n| !blank(n)).is_some_and(|n| n.token == Token::LParen));
        if isnull && !a_name {
            out.push(TokenWithSpan { token: Token::make_keyword("IS"), span: t.span });
            out.push(TokenWithSpan { token: Token::make_keyword("NULL"), span: t.span });
        } else {
            out.push(t.clone());
        }
    }
    out
}

/// SOUNDNESS GUARD (#324): refuse an alias that PostgreSQL cannot have read as one.
///
/// sqlparser takes a word after a select item for its alias unless it knows the word for something
/// else. PostgreSQL takes it for one only if the word may be a bare label, which its
/// [`NOT_BARE_LABELS`] may not: there the word is the start of something the parser did not read,
/// and the item is another expression, or the same one at another type. `a::nchar varying` is a
/// cast to `varchar`, which keeps the string; read as `a::nchar AS varying` it keeps one character.
/// Written after `AS`, any word is a label to both, so what decides is the token before the alias,
/// in the stream the parser was given. A `RETURNING` list is read by the same rule.
fn refuse_unread_labels(
    statements: &[sqlparser::ast::Statement],
    tokens: &[sqlparser::tokenizer::TokenWithSpan],
) -> Result<()> {
    use sqlparser::ast::{Ident, Select, SelectItem, Statement, Visit, Visitor};
    use sqlparser::keywords::Keyword;
    use sqlparser::tokenizer::Token;
    use std::ops::ControlFlow;
    struct Labels<'a>(&'a [sqlparser::tokenizer::TokenWithSpan]);
    impl Labels<'_> {
        /// Whether `alias` is one of the words, with no `AS` before it. An alias the token stream
        /// does not hold is not one the text spells, and is refused with the rest.
        fn unread(&self, alias: &Ident) -> bool {
            if alias.quote_style.is_some() || !NOT_BARE_LABELS.iter().any(|w| alias.value.eq_ignore_ascii_case(w)) {
                return false;
            }
            let Some(at) = self.0.iter().position(|t| t.span.start == alias.span.start) else {
                return true;
            };
            !self.0[..at]
                .iter()
                .rev()
                .find(|t| !matches!(t.token, Token::Whitespace(_)))
                .is_some_and(|t| matches!(&t.token, Token::Word(w) if w.keyword == Keyword::AS))
        }
        fn check(&self, items: &[SelectItem]) -> ControlFlow<String> {
            for item in items {
                if let SelectItem::ExprWithAlias { alias, .. } = item {
                    if self.unread(alias) {
                        return ControlFlow::Break(alias.value.clone());
                    }
                }
            }
            ControlFlow::Continue(())
        }
    }
    impl Visitor for Labels<'_> {
        type Break = String;
        fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<String> {
            self.check(&select.projection)
        }
        fn pre_visit_statement(&mut self, st: &Statement) -> ControlFlow<String> {
            let returning = match st {
                Statement::Insert(i) => i.returning.as_deref(),
                Statement::Update(u) => u.returning.as_deref(),
                Statement::Delete(d) => d.returning.as_deref(),
                _ => None,
            };
            self.check(returning.unwrap_or_default())
        }
    }
    for st in statements {
        if let ControlFlow::Break(word) = st.visit(&mut Labels(tokens)) {
            return Err(error::unsupported(format!(
                "`{word}` after a select item with no AS before it: the frontend's parser reads an alias there, and \
                 Postgres never does, since the word is a keyword that cannot be a bare column label"
            )));
        }
    }
    Ok(())
}

/// SOUNDNESS GUARD (#420): refuse an unquoted reserved word that the parser read as a name.
///
/// PostgreSQL never reads one of its reserved words ([`keywords::reserved`]) as a column: the text
/// it accepted, which is every text that gets here, has the word as something else. sqlparser takes
/// most of them for a name where it expects an operand, and that is how it reads past a label.
/// `and`, `or`, `like` and `ilike` may be bare column labels, so `SELECT true and FROM t` is
/// `SELECT true AS "and" FROM t` to PostgreSQL; the parser reads `and` as the operator and `FROM`
/// as its right operand, a column, with `t` for the item's alias and no `FROM` clause at all. Where
/// an enclosing query has a column of that name the subquery lowered, over no table, and
/// `EXISTS (SELECT true and FROM t)` was true on an empty `t`.
///
/// After a bare label PostgreSQL's grammar goes on with punctuation or a reserved word, and only
/// the word can be read as an operand, so the guard covers the misreading for whatever the parser
/// takes the label for, not for those four words alone. The words that are a value by themselves
/// ([`keywords::a_value`]) are not names the parser made up, and have their own rules where they
/// need one ([`lower::refuse_session_value_keywords`], `DEFAULT` in [`dml`]). After a `.` any word
/// is a column to PostgreSQL, so only a reference's first part is looked at.
///
/// Queries and data-changing statements only, which is where a select list is read: a setting's
/// value (`SET … = on`) is a word and no expression, and the catalog reads no view body.
fn refuse_reserved_names(statements: &[sqlparser::ast::Statement]) -> Result<()> {
    use sqlparser::ast::{visit_expressions, Expr, Statement};
    use std::ops::ControlFlow;
    for st in statements {
        if !matches!(
            st,
            Statement::Query(_)
                | Statement::Insert(_)
                | Statement::Update(_)
                | Statement::Delete(_)
                | Statement::Merge(_)
        ) {
            continue;
        }
        let misread = visit_expressions(st, |e| {
            let first = match e {
                Expr::Identifier(id) => Some(id),
                Expr::CompoundIdentifier(parts) => parts.first(),
                _ => None,
            };
            match first.filter(|id| id.quote_style.is_none()).map(|id| id.value.to_ascii_lowercase()) {
                Some(word) if keywords::reserved(&word) && !keywords::a_value(&word) => ControlFlow::Break(word),
                _ => ControlFlow::Continue(()),
            }
        });
        if let ControlFlow::Break(word) = misread {
            return Err(error::unsupported(format!(
                "an unquoted `{word}` where the frontend's parser reads a name: Postgres reserves the word and \
                 never reads a name there, so it read the text another way"
            )));
        }
    }
    Ok(())
}

/// SOUNDNESS GUARD (#190): refuse a relation named by the unquoted word `ONLY`.
///
/// sqlparser from 0.64 on reads `ONLY t` and `t *` as markers on the table reference
/// (`TableFactor::Table::inheritance`), which [`read_inheritance_markers`] decides once the catalog
/// is built. Before, it took `FROM ONLY t` as a table named `ONLY` with the alias `t`, which
/// resolved to a table or CTE named `only`. Postgres reserves `ONLY`, so an unquoted `ONLY` as a
/// relation name is that marker misread, wherever the parser may still read it so, and is refused.
/// Statements the frontend reads as DDL are skipped: a view body is not lowered, and the catalog
/// does not resolve its relations.
fn refuse_only_as_a_table_name(statements: &[sqlparser::ast::Statement]) -> Result<()> {
    use sqlparser::ast::{visit_relations, ObjectNamePart};
    use std::ops::ControlFlow;
    for st in statements.iter().filter(|st| names_tables(st)) {
        let misread = visit_relations(st, |name| match name.0.first() {
            Some(ObjectNamePart::Identifier(id)) if id.quote_style.is_none() && id.value.eq_ignore_ascii_case("only") => {
                ControlFlow::Break(())
            }
            _ => ControlFlow::Continue(()),
        });
        if misread.is_break() {
            return Err(error::unsupported(
                "ONLY in a table reference, where the frontend's parser reads a table named `ONLY`: Postgres \
                 reserves the word, and reads the marker that leaves a table's inheritance children out",
            ));
        }
    }
    Ok(())
}

/// Whether `st` is a statement of the pair's, whose table references are read: a query or a
/// data-changing statement, and not the DDL.
fn names_tables(st: &sqlparser::ast::Statement) -> bool {
    use sqlparser::ast::Statement;
    matches!(st, Statement::Query(_) | Statement::Insert(_) | Statement::Update(_) | Statement::Delete(_))
}

/// Whether a table reference of the pair's statements is written `ONLY t` or `t *`.
fn has_inheritance_marker(statements: &[sqlparser::ast::Statement]) -> bool {
    use sqlparser::ast::{TableFactor, Visit, Visitor};
    use std::ops::ControlFlow;
    struct Marked;
    impl Visitor for Marked {
        type Break = ();
        fn pre_visit_table_factor(&mut self, tf: &TableFactor) -> ControlFlow<()> {
            match tf {
                TableFactor::Table { inheritance: Some(_), .. } => ControlFlow::Break(()),
                _ => ControlFlow::Continue(()),
            }
        }
    }
    statements.iter().filter(|st| names_tables(st)).any(|st| st.visit(&mut Marked).is_break())
}

/// Read `t *` as `t`, and `ONLY t` as `t` where every reference to the table in the pair says
/// `ONLY`; refuse any other `ONLY`.
///
/// **`t *`** names `t` with the tables that inherit from it, which is what the bare `t` names. The
/// marker is dropped.
///
/// **`ONLY t`** reads the rows of `t` itself and none of a table that inherits from it, and an
/// `UPDATE` or a `DELETE` of `ONLY t` writes those rows alone. The frontend has one relation for a
/// table, so it cannot say how `ONLY t` and `t` differ; but a pair that names the table by `ONLY t`
/// alone, in both statements, is a pair over one relation, the rows of `t` itself, and is lowered
/// as if the marker were not there. What the catalog says of `t` holds of that relation: a table's
/// own rows meet its keys, its `NOT NULL`s and its `CHECK`s, and a reference to `t` is to one of
/// them. (For a table another inherits from the catalog keeps none of these, which loses proofs
/// and nothing else.)
///
/// Refused:
/// * `ONLY t` beside a reference to `t` without it, anywhere in the pair. The target of an `INSERT`
///   is such a reference: it cannot be written with `ONLY`. So is a `TABLE t`. Which references are
///   to one table is decided later than this, with the pair's qualifiers
///   ([`normalize::resolve_tables`]), so here two references are taken for one table wherever their
///   names end alike, as Postgres folds them: `ONLY t` beside `public.t`, beside `s.t`, and beside
///   a CTE named `t`. No resolution changes the last part of a name, so two references to one
///   table are never told apart.
/// * `ONLY` of a partitioned table, which holds no row of its own: the statement reads nothing and
///   writes nothing, and the frontend does not model that.
/// * `ONLY` of a name the DDL declares no table by (a CTE's, a view's, a table whose columns the
///   reader lost).
///
/// After this no reference carries a marker, so the passes below, which read a reference by its
/// name, need not know of one. Before the DML reduction for that reason.
fn read_inheritance_markers(catalog: &catalog::Catalog, statements: &mut [sqlparser::ast::Statement]) -> Result<()> {
    use sqlparser::ast::{
        ObjectName, Query, SetExpr, TableFactor, TableInheritance, Visit, VisitMut, Visitor, VisitorMut,
    };
    use std::collections::BTreeMap;
    use std::ops::ControlFlow;
    // The last part of a name, folded as Postgres folds it.
    let last = |name: &ObjectName| name.0.last().and_then(|p| p.as_ident()).map(dml::fold_ident);
    /// Per last name, how often the pair names a relation by it, and how often with `ONLY`.
    struct Count<F> {
        last: F,
        named: BTreeMap<String, usize>,
        only: BTreeMap<String, Vec<ObjectName>>,
    }
    impl<F: Fn(&ObjectName) -> Option<String>> Visitor for Count<F> {
        type Break = FrontendError;
        fn pre_visit_relation(&mut self, name: &ObjectName) -> ControlFlow<FrontendError> {
            if let Some(bare) = (self.last)(name) {
                *self.named.entry(bare).or_default() += 1;
            }
            ControlFlow::Continue(())
        }
        /// `TABLE t` is `SELECT * FROM t` with no table reference: a reference to `t` without
        /// `ONLY` all the same. (No lowering reads the form today.)
        fn pre_visit_query(&mut self, q: &Query) -> ControlFlow<FrontendError> {
            let mut bodies = vec![&*q.body];
            while let Some(body) = bodies.pop() {
                match body {
                    SetExpr::Table(t) => {
                        if let Some(name) = &t.table_name {
                            *self.named.entry(dml::fold_ident(name)).or_default() += 1;
                        }
                    }
                    SetExpr::SetOperation { left, right, .. } => bodies.extend([&**left, &**right]),
                    _ => {}
                }
            }
            ControlFlow::Continue(())
        }
        fn pre_visit_table_factor(&mut self, tf: &TableFactor) -> ControlFlow<FrontendError> {
            let TableFactor::Table { name, inheritance: Some(TableInheritance::Only { .. }), .. } = tf else {
                return ControlFlow::Continue(());
            };
            match (self.last)(name) {
                Some(bare) => {
                    self.only.entry(bare).or_default().push(name.clone());
                    ControlFlow::Continue(())
                }
                None => {
                    ControlFlow::Break(error::unsupported("ONLY in a table reference to a name that is no identifier"))
                }
            }
        }
    }
    let mut count = Count { last, named: BTreeMap::new(), only: BTreeMap::new() };
    for st in statements.iter().filter(|st| names_tables(st)) {
        if let ControlFlow::Break(e) = st.visit(&mut count) {
            return Err(e);
        }
    }
    for (bare, marked) in &count.only {
        if count.named.get(bare) != Some(&marked.len()) {
            return Err(error::unsupported(format!(
                "ONLY in a table reference to {bare} beside a reference to {bare} without it: `ONLY` leaves out \
                 the rows of the tables that inherit from {bare}, and the frontend has one relation for a table"
            )));
        }
        for name in marked {
            let Some(t) = catalog.resolve(name) else {
                return Err(error::unsupported(format!(
                    "ONLY in a table reference to {}, which the DDL declares no table by",
                    catalog::display_name(name)
                )));
            };
            if catalog.tables[t].stated.partitioned {
                return Err(error::unsupported(format!(
                    "ONLY in a table reference to {}, which is partitioned: its rows are its partitions', and \
                     `ONLY` reads none of them",
                    catalog.tables[t].name
                )));
            }
        }
    }
    struct Plain;
    impl VisitorMut for Plain {
        type Break = ();
        fn pre_visit_table_factor(&mut self, tf: &mut TableFactor) -> ControlFlow<()> {
            if let TableFactor::Table { inheritance, .. } = tf {
                *inheritance = None;
            }
            ControlFlow::Continue(())
        }
    }
    for st in statements.iter_mut().filter(|st| names_tables(st)) {
        let _ = st.visit(&mut Plain);
    }
    Ok(())
}

/// The input with its `declare ... function` DSL lines split off: the functions they declare, and the
/// SQL that is left.
fn split_declares(src: &str) -> (HashMap<String, FnDecl>, String) {
    let mut fns: HashMap<String, FnDecl> = HashMap::new();
    let mut sql_lines: Vec<&str> = Vec::new();
    for line in src.lines() {
        let t = line.trim_start().to_lowercase();
        if t.starts_with("declare ") && t.contains("function") {
            if let Some((name, ret)) = parse_declare(line) {
                fns.insert(name, ret);
            }
        } else {
            sql_lines.push(line);
        }
    }
    (fns, sql_lines.join("\n"))
}

/// Refuse, as [`FrontendError::Parse`], text that Postgres's own grammar does not accept.
///
/// sqlparser reads more than Postgres does (`TOP`, `TRY_CAST`, `QUALIFY`, a number run into a name)
/// and less (`SELECT;`, `TABLE t`), so whether it parses cannot say whether the text is Postgres.
/// libpg_query can: it is Postgres's parser, built from the Postgres source it vendors. Only the
/// grammar runs; nothing is resolved or typed. The lowering path asks this before sqlparser, so a
/// sqlparser failure after it is Postgres syntax this frontend does not read. [`reflexive`] does not
/// ask: it compares what sqlparser reads, as before.
fn postgres_parses(src: &str) -> Result<()> {
    let (_, sql) = split_declares(src);
    match pg_query::split_with_parser(&sql) {
        Ok(_) => Ok(()),
        Err(pg_query::Error::Split(m)) => Err(FrontendError::Parse(m)),
        Err(e) => Err(FrontendError::Parse(e.to_string())),
    }
}

/// Refuse a number run into the name after it, with nothing in between: `0b101`, `0o17`, `0X1F`,
/// `1x`, `5L`.
///
/// Postgres reads such a spelling as one token. Since Postgres 16 that token is an integer in base
/// 2, 8 or 16 (`0b101` is 5, `0o17` is 15, `0x1F` is 31), and any other one is a syntax error
/// ("trailing junk after numeric literal"). sqlparser splits it instead, into the number `0` and a
/// name, which in a select list is an alias: `SELECT 0b101` read as `SELECT 0 AS b101`, one query
/// with `SELECT 0`. Elsewhere the split usually fails to parse, and this refuses it there too, before
/// the parser runs. A name in quotes, or one after whitespace or a comment, is a separate token in
/// Postgres as well, and is left alone; `0x1F` itself sqlparser reads as a hex string, which
/// lowering refuses as a literal it does not model. A tokenizer error is left for the parser to
/// report.
fn check_number_spellings(sql: &str) -> Result<()> {
    use sqlparser::tokenizer::{Token, Tokenizer};
    let Ok(tokens) = Tokenizer::new(&DIALECT, sql).tokenize() else {
        return Ok(());
    };
    for (i, t) in tokens.iter().enumerate() {
        let Token::Number(n, long) = t else { continue };
        let name = match tokens.get(i + 1) {
            // sqlparser folds a trailing `L` into the number (a MySQL long), Postgres does not.
            _ if *long => "L",
            Some(Token::Word(w)) if w.quote_style.is_none() => w.value.as_str(),
            _ => continue,
        };
        return Err(error::unsupported(format!(
            "numeric literal {n}{name}: a number run into a name is one token in Postgres, a prefixed \
             integer such as 0b101 or a syntax error"
        )));
    }
    Ok(())
}

/// Which of [`reflexive_with`]'s normalizations are switched on.
///
/// Exists for one reason: attribution. A reflexive verdict is only as strong as the rewrites it
/// rests on, and "which rewrite closed this pair" is not answerable from the outside — so a caller
/// re-runs the check with one bit cleared at a time and reads off the difference.
/// [`Rewrites::ALL`] is what [`reflexive`] uses and the only combination that ships.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rewrites(u16);

impl Rewrites {
    pub const FIX_PRECEDENCE: Rewrites = Rewrites(1 << 0);
    pub const DEMOTE_OPERATORS: Rewrites = Rewrites(1 << 1);
    pub const STRIP_IN_EXISTS_DISTINCT: Rewrites = Rewrites(1 << 2);
    pub const UNNEST_IN_TO_ANY: Rewrites = Rewrites(1 << 3);
    pub const INLINE_CTES: Rewrites = Rewrites(1 << 4);
    pub const STRIP_IDENTICAL_PAGINATION: Rewrites = Rewrites(1 << 5);
    pub const STRIP_DEAD_ORDER_BY: Rewrites = Rewrites(1 << 6);
    pub const STRIP_SCHEMA: Rewrites = Rewrites(1 << 7);
    pub const DISTRIBUTE_ARRAY_CAST: Rewrites = Rewrites(1 << 8);
    pub const STRIP_IDENTICAL_LOCKS: Rewrites = Rewrites(1 << 9);
    pub const DESUGAR_SPECIAL_FORMS: Rewrites = Rewrites(1 << 10);
    pub const COLLAPSE_REPEATED_CASTS: Rewrites = Rewrites(1 << 11);
    pub const CANONICAL_ALIASES: Rewrites = Rewrites(1 << 12);
    /// The thirteen bits above and exactly those. Not `u16::MAX`: a bit [`Rewrites::EACH`] does not name
    /// is a rewrite an attribution pass reports as "no rewrite was necessary" for every row it
    /// closes, so the two are pinned equal by a test and this mask is what makes that pin possible.
    pub const ALL: Rewrites = Rewrites((1 << 13) - 1);
    /// Every rewrite except one — the single-subtraction counterfactual.
    pub const NONE: Rewrites = Rewrites(0);

    pub fn without(self, other: Rewrites) -> Rewrites {
        Rewrites(self.0 & !other.0)
    }

    pub fn with(self, other: Rewrites) -> Rewrites {
        Rewrites(self.0 | other.0)
    }

    fn has(self, other: Rewrites) -> bool {
        self.0 & other.0 != 0
    }

    /// The individual rewrites, in the order [`reflexive_with`] runs them, each with the stable name
    /// an attribution pass reports it under.
    pub const EACH: [(&'static str, Rewrites); 13] = [
        ("fix_precedence", Rewrites::FIX_PRECEDENCE),
        ("desugar_special_forms", Rewrites::DESUGAR_SPECIAL_FORMS),
        ("demote_operators", Rewrites::DEMOTE_OPERATORS),
        ("strip_in_exists_distinct", Rewrites::STRIP_IN_EXISTS_DISTINCT),
        ("unnest_in_to_any", Rewrites::UNNEST_IN_TO_ANY),
        ("distribute_array_casts", Rewrites::DISTRIBUTE_ARRAY_CAST),
        ("collapse_repeated_casts", Rewrites::COLLAPSE_REPEATED_CASTS),
        ("inline_ctes", Rewrites::INLINE_CTES),
        ("strip_identical_locks", Rewrites::STRIP_IDENTICAL_LOCKS),
        ("strip_identical_pagination", Rewrites::STRIP_IDENTICAL_PAGINATION),
        ("strip_dead_order_by", Rewrites::STRIP_DEAD_ORDER_BY),
        ("strip_schema", Rewrites::STRIP_SCHEMA),
        ("canonical_aliases", Rewrites::CANONICAL_ALIASES),
    ];
}

/// Whether the pair's two sides become the **same tree** under this crate's normalizations — so the
/// row is settled by inspection, with no schema, no types and no prover.
///
/// ## Why this exists
///
/// The frontend refuses on the *first* construct it cannot lower, and that refusal happens before
/// anything notices the two sides had already collapsed into one. A pair whose only difference is an
/// inserted `DISTINCT` — a difference [`normalize::strip_in_exists_distinct`] erases — is therefore
/// reported as unhandled because of some unrelated construct further down the query. The row is
/// answered; the answer is just not reached.
///
/// This is not a second lowering path and it cannot become one: it returns a `bool`, it emits no IR,
/// and every way it can fail returns `false`. It can only turn a refusal into "the two sides are the
/// same query", never into a proof about two different ones.
///
/// ## Why it is sound without a catalog
///
/// Every normalization it runs is purely syntactic — none of them takes a [`catalog::Catalog`]. So
/// each one's existing equivalence argument, and each one's guards, carry over unchanged to pairs
/// this crate cannot type-check: `q ≡ q` needs no schema. Two consequences worth stating rather than
/// leaving implicit:
///
/// * A verdict here is exactly as strong as the weakest normalization it rests on. Two are worth
///   naming: [`normalize::unnest_in_to_any`], whose claim is NULL-vs-FALSE in filter position rather
///   than exact equality, and [`normalize::strip_dead_order_by`], which asserts an ordering is
///   unobservable. Both already ship on the lowering path, but there a refusal further down can hide
///   a rewrite that claims too much, and here nothing is lowered. The lowering refuses `string_agg`
///   whatever order its rows arrive in; here the strip itself has to keep the `ORDER BY` of a
///   subquery that feeds one, and it does, for every construct that can see that order. So this
///   widens their reach without adding a new kind of risk.
/// * Nondeterminism is a hazard only for a rewrite that changes how many times a call is evaluated.
///   If both sides normalize to one tree they are one query, and a query is equivalent to itself
///   however many `now()`s or `random()`s it contains — but only if each normalization kept the
///   number of evaluations. Every one does except [`normalize::inline_ctes`], which evaluates a
///   binding's body once per use where Postgres evaluates it once: `WITH c AS (SELECT random() AS r)
///   SELECT x.r = y.r FROM c AS x, c AS y` is always true, and its inlined form almost never is.
///   On the lowering path that is safe because lowering refuses every volatile call; here nothing is
///   lowered, so a pair in which inlining would duplicate a call to one of [`VOLATILE_FUNCTIONS`] is
///   declined instead (see [`inlining_duplicates_volatile_call`]).
///
/// Structural equality is the right comparison because sqlparser's `PartialEq` is span-insensitive:
/// `Ident` destructures with `span: _`, `ValueWithSpan` compares only `.value`, and `AttachedToken`
/// compares equal unconditionally.
///
/// ## What it deliberately skips
///
/// [`dml::reduce`], which is the only stage here that would need the catalog — and the stage that
/// raises on `UPDATE ... RETURNING`, so skipping it is what makes a DML pair reachable at all. For
/// those the comparison is on the unreduced statements, which is the simpler claim anyway: two
/// identical `UPDATE`s are the same statement, no reduction required.
// The prose above cites the normalizations it depends on by name; those live in private
// modules, so the links only resolve under `--document-private-items`.
#[allow(rustdoc::private_intra_doc_links)]
pub fn reflexive(src: &str) -> bool {
    reflexive_with(src, Rewrites::ALL)
}

/// Until the value returned is dropped, a pair this thread reads is read beside the functions the
/// raw DDL `ddl` creates (`catalog::UnreadFunction`): a call of one it creates volatile is a
/// volatile call. For [`reflexive`] and its kin, which take the pair and no DDL, where the DDL
/// is a text of its own (`--ddl`, a corpus row): a pair that reads a `WITH` binding twice and the
/// pair with the binding written out twice are one tree to them unless the binding calls a
/// volatile function, and only the DDL says that a function it creates is one. A pair file's own
/// DDL needs no such scope: a pair file with a `CREATE FUNCTION` is not compared at all.
#[must_use = "the functions the DDL creates are names like any other again when this is dropped"]
pub fn beside_ddl(ddl: &str) -> FunctionScope {
    let scope = lower::function_scope();
    lower::declare_unread(&pgddl::unread_functions(ddl));
    scope
}

/// What `sqleq-frontend <input.sql>` writes to stderr when it refuses a pair that [`reflexive`]
/// nonetheless settles: the single-file counterpart of the corpus report's `reflexive` status. It is
/// a line of its own, written *before* the refusal, so the refusal stays the last line -- the one a
/// caller classifying the refusal reads -- and the exit code still says no plan was written.
pub const REFLEXIVE_NOTE: &str = "reflexive: refused, but both sides normalize to one query";

/// [`reflexive`] with an explicit set of normalizations; see [`Rewrites`].
pub fn reflexive_with(src: &str, rewrites: Rewrites) -> bool {
    match normalized_pair(src, rewrites) {
        Some((a, b)) => a == b,
        None => false,
    }
}

/// What a pair [`reflexive`] settles says of the order of its rows: `None` where neither query
/// ends in an `ORDER BY`, and of a pair [`reflexive`] does not settle. See [`Order`].
///
/// [`reflexive`] compares the two queries without the `ORDER BY` each ends in, where nothing reads
/// it (`normalize::strip_dead_order_by`): `SELECT … ORDER BY a` and `SELECT … ORDER BY a DESC` are
/// one tree to it, and return two lists. This reads the two clauses it set aside, on the trees
/// the same normalizations leave with them in place: one query is ordered as itself, and two
/// that differ only in how they spell one ordering are told by the select-list position of each
/// key (`order::of_trees`).
pub fn reflexive_order(src: &str) -> Option<Order> {
    let (a, b, kept) = normalized(src, Rewrites::ALL)?;
    if a != b {
        return None;
    }
    let [x, y] = kept?;
    order::of_trees(&x, &y)
}

/// What the frontend finds about the order of a pair's rows ([`Order`]), for a tool that reads the
/// pair itself and has no plan of it: `sqleq-fuzz`, which says `NO-COUNTEREXAMPLE-UNORDERED` of a
/// pair whose two lists it compared as bags and the frontend does not show ordered alike.
///
/// It is the finding of the plan the pair lowers to, under the first catalog it lowers against:
/// the declared one, then the two inferred ones ([`CatalogSource`]), which a pair with a `$N`
/// needs. `sqleq-frontend` is given one catalog, so a pair that lowers under two could in
/// principle be found two ways; the finding reads the keys' positions, directions and column
/// types, and the declared columns are the same under all three.
///
/// A pair that lowers under none has no plan, and the finding is read off the text
/// (`text_order`), or, where the frontend's parser does not read the text either, off its tokens
/// (`order::of_source`): the tool runs the pair whatever the frontend makes of it, so a pair the
/// frontend cannot read is still told what was not compared. `None` where neither query ends in
/// an `ORDER BY`.
pub fn pair_order(src: &str, dialect: Dialect) -> Option<Order> {
    pair_orderings(src, dialect).map(|found| found.order)
}

/// [`pair_order`], and with it the returned columns each query sorts by ([`Orderings`]), for a
/// tool that compares the two lists it gets from running the pair.
///
/// The columns are the plan's, and only of a plan lowered against the tables as they are declared:
/// a catalog inferred from the pair's own text gives a table the columns the pair names and no
/// others, so a `SELECT *` there is not the one the database returns, and its positions are not
/// handed on. A pair that lowers under no catalog has none either: its finding
/// is read off the text, where a key's place among the columns the database returns is not
/// settled (a `SELECT *` has as many as the table). A tool told none compares the rows alone.
pub fn pair_orderings(src: &str, dialect: Dialect) -> Option<Orderings> {
    // Only PostgreSQL's reading has a type inference: the others read the tables the pair states.
    let sources: &[CatalogSource] =
        dialect.pick(ByDialect { postgres: &CATALOG_SOURCES[..], mysql: &CATALOG_SOURCES[..1], sqlite: &CATALOG_SOURCES[..1] });
    for source in sources {
        if let Ok(plan) = lower_with_dialect(src, *source, dialect) {
            return Orderings::of_lowered(&plan, *source);
        }
    }
    let _entered = dialect::enter(dialect);
    text_order(src).unwrap_or_else(|| order::of_source(src, dialect)).map(Orderings::unread)
}

/// The catalogs [`pair_order`] tries, in order.
const CATALOG_SOURCES: [CatalogSource; 3] =
    [CatalogSource::Declared, CatalogSource::InferredSeeded, CatalogSource::Inferred];

/// The finding for a pair that does not lower, read off its two queries as they are written, in
/// the dialect entered.
///
/// In PostgreSQL, off the trees [`reflexive`] compares, with the `ORDER BY` each ends in left in
/// place (`order::of_trees`): a key is placed by the text alone, so only what the text settles is
/// the same order. In MySQL and in SQLite, and of a pair those normalizations decline, nothing
/// here reads a key: one query is ordered as itself, and any other final ordering was not compared
/// (`order::of_unread`).
///
/// The outer `None` is of text the dialect's reader does not take: there is no tree to read then,
/// and the caller reads the tokens.
fn text_order(src: &str) -> Option<Option<Order>> {
    use sqlparser::ast::Statement;
    let statements = match dialect::current() {
        Dialect::Postgres => {
            if let Some((_, _, kept)) = normalized(src, Rewrites::ALL) {
                return Some(kept.and_then(|[x, y]| order::of_trees(&x, &y)));
            }
            parse_statements(src).ok()?.1
        }
        Dialect::MySql => mysql::read(src).ok()?,
        Dialect::Sqlite => sqlite::read(src).ok()?,
    };
    // The queries among the statements: a pair of two, or no pair to find an order of.
    let queries: Vec<sqlparser::ast::Query> = statements
        .into_iter()
        .filter_map(|st| match st {
            Statement::Query(q) => Some(*q),
            _ => None,
        })
        .collect();
    Some(order::of_unread(&queries))
}

/// The two sides as [`reflexive_with`] compares them, rendered back to SQL. For reading hits by
/// hand: a `bool` says a pair collapsed but not to what, and an attribution that surprises you is
/// only answerable by looking at the tree. `None` whenever [`reflexive_with`] would not compare them.
pub fn reflexive_forms(src: &str, rewrites: Rewrites) -> Option<(String, String)> {
    normalized_pair(src, rewrites).map(|(a, b)| (a.to_string(), b.to_string()))
}

/// The pair under `rewrites`, or `None` when the input is not a pair at all, or when inlining its
/// `WITH` bindings would duplicate a volatile call ([`inlining_duplicates_volatile_call`]). Splitting
/// this out of [`reflexive_with`] keeps the comparison and the rendering reading the very same tree.
fn normalized_pair(
    src: &str,
    rewrites: Rewrites,
) -> Option<(sqlparser::ast::Statement, sqlparser::ast::Statement)> {
    normalized(src, rewrites).map(|(a, b, _)| (a, b))
}

/// [`normalized_pair`], and beside it the two queries under the same rewrites with the `ORDER BY`
/// each ends in left in place, for [`reflexive_order`]: `None` of a pair of statements that are
/// not queries, and of one neither side of which ends in an `ORDER BY`.
#[allow(clippy::type_complexity)]
fn normalized(
    src: &str,
    rewrites: Rewrites,
) -> Option<(sqlparser::ast::Statement, sqlparser::ast::Statement, Option<[sqlparser::ast::Query; 2]>)> {
    let Ok((fns, mut statements)) = parse_statements(src) else {
        return None;
    };
    // `ONLY t` and `t` are two relations, which only the lowering path tells apart, with the
    // catalog ([`read_inheritance_markers`]). A rewrite below that rebuilds a table reference
    // need not keep the marker, so a pair that holds one is not compared here.
    if has_inheritance_marker(&statements) {
        return None;
    }
    // As in `parse_input`: an identifier spelled like one of the rewrites' own could be read as it,
    // so such a pair is not compared.
    if statements.iter().any(|st| !matches!(lower::reserved_identifier(&st.to_string()), Ok(None))) {
        return None;
    }
    // A repair of a parser bug rather than a rewrite, so it runs here for the same reason it runs
    // first in `parse_input`: everything below reads the tree it produces.
    if rewrites.has(Rewrites::FIX_PRECEDENCE)
        && normalize::fix_precedence(&mut statements).is_err()
    {
        return None;
    }
    if rewrites.has(Rewrites::DESUGAR_SPECIAL_FORMS) {
        normalize::desugar_special_forms(&mut statements);
    }
    if rewrites.has(Rewrites::DEMOTE_OPERATORS) {
        normalize::demote_operators(&mut statements);
    }
    if rewrites.has(Rewrites::STRIP_IN_EXISTS_DISTINCT) {
        normalize::strip_in_exists_distinct(&mut statements);
    }
    if rewrites.has(Rewrites::UNNEST_IN_TO_ANY) {
        normalize::unnest_in_to_any(&mut statements, &fns);
    }
    if rewrites.has(Rewrites::DISTRIBUTE_ARRAY_CAST) {
        normalize::distribute_array_casts(&mut statements);
    }
    if rewrites.has(Rewrites::COLLAPSE_REPEATED_CASTS) {
        normalize::collapse_repeated_casts(&mut statements);
    }

    // The pair, without the `CREATE TABLE`s `catalog::scan_ddl` reads. Anything but exactly two is
    // not a pair, whatever else it is.
    let rest: Vec<sqlparser::ast::Statement> = statements
        .into_iter()
        .filter(|st| !matches!(st, sqlparser::ast::Statement::CreateTable(_)))
        .collect();
    if rest.len() != 2 {
        return None;
    }
    if !rest.iter().all(|st| matches!(st, sqlparser::ast::Statement::Query(_))) {
        let mut it = rest.into_iter();
        return Some((it.next()?, it.next()?, None));
    }
    // Both sides are queries, so the query-level normalizations apply too — in `parse_input`'s order,
    // which two of them depend on (see the comments there).
    let mut queries: Vec<sqlparser::ast::Query> = rest
        .into_iter()
        .filter_map(|st| match st {
            sqlparser::ast::Statement::Query(q) => Some(*q),
            _ => None,
        })
        .collect();
    // As in `parse_input`: where each query writes its parameters, before a rewrite below can drop
    // a use of one. Two queries that are one tree already are one statement, whatever is dropped.
    let written: Vec<params::Uses> = queries.iter().map(params::Uses::of).collect();
    let one_statement = queries[0] == queries[1];
    if rewrites.has(Rewrites::INLINE_CTES) {
        // Declined rather than compared without the inlining: a `WITH` left in place would meet
        // `strip_schema` below, which can turn a qualified table into a reference to the binding.
        if queries.iter().any(inlining_duplicates_volatile_call) {
            return None;
        }
        normalize::inline_ctes(&mut queries);
    }
    if rewrites.has(Rewrites::STRIP_IDENTICAL_LOCKS) {
        normalize::strip_identical_locks(&mut queries);
    }
    // As in `parse_input`: the `ORDER BY` each query ends in, before the two strips can drop it.
    let order = order::aside(&queries);
    if rewrites.has(Rewrites::STRIP_IDENTICAL_PAGINATION) {
        normalize::strip_identical_pagination(&mut queries);
    }
    // Not where an `ORDER BY` has a key that changes its query's rows, a set-returning call or a
    // lone aggregate: such an `ORDER BY` is not dead, and stays, so two sides that differ in it are
    // two queries (`lower::order_by_changes_rows`).
    if rewrites.has(Rewrites::STRIP_DEAD_ORDER_BY)
        && !queries.iter().any(|q| lower::order_by_changes_rows(&fns, q).is_some())
    {
        normalize::strip_dead_order_by(&mut queries);
    }
    // The same queries with those clauses put back, under the rewrites the compared ones still
    // get: a second pair, so that the compared one is what it was before anything read the order.
    let mut kept = (!order.is_empty()).then(|| {
        let mut kept = queries.clone();
        for (q, taken) in kept.iter_mut().zip(&order.sides) {
            if let Some(taken) = taken {
                order::restore(q, taken);
            }
        }
        kept
    });
    for queries in [Some(&mut queries), kept.as_mut()].into_iter().flatten() {
        if rewrites.has(Rewrites::STRIP_SCHEMA) {
            normalize::strip_schema(queries);
        }
        if rewrites.has(Rewrites::CANONICAL_ALIASES) {
            normalize::canonical_aliases(queries);
        }
    }
    // SOUNDNESS GUARD (#582), as in `parse_input`: a parameter one of the two names in a part
    // dropped above and in a part that is compared may have another type in it than in the other.
    if !one_statement && params::check_dropped(&written, &queries).is_err() {
        return None;
    }
    let kept = kept.and_then(|kept| <[sqlparser::ast::Query; 2]>::try_from(kept).ok());
    let mut it = queries.into_iter().map(|q| sqlparser::ast::Statement::Query(Box::new(q)));
    Some((it.next()?, it.next()?, kept))
}

/// Whether [`normalize::inline_ctes`] would evaluate a volatile call in `q` more times than Postgres
/// does: whether a `WITH` binding read more than once has a body that calls one of
/// [`VOLATILE_FUNCTIONS`], itself or through another binding it reads.
///
/// SOUNDNESS GUARD for [`reflexive_with`]. Postgres evaluates a binding read more than once a single
/// time per statement, and one that calls a volatile function always a single time; inlining
/// evaluates the body once per read. `inline_ctes` argues that the difference is unobservable
/// because lowering refuses every volatile call, and this check is where that refusal is applied to
/// the trees `reflexive_with` compares without lowering them.
///
/// Over-approximated, in the direction that declines more: names are compared without case and
/// without scope, so a binding counts as read wherever any table of its name is, and every binding of
/// a name is taken to call a volatile function if one of them does. A call counts by its unqualified
/// name, in an expression or as a table function.
fn inlining_duplicates_volatile_call(q: &sqlparser::ast::Query) -> bool {
    use sqlparser::ast::Visit;
    let mut bindings = BindingReads::default();
    let _ = q.visit(&mut bindings);
    let mut volatile: BTreeSet<String> =
        bindings.bodies.iter().filter(|b| b.volatile).map(|b| b.name.clone()).collect();
    // Through other bindings: one that reads a volatile binding duplicates its call when inlined.
    loop {
        let more: Vec<String> = bindings
            .bodies
            .iter()
            .filter(|b| !volatile.contains(&b.name) && b.reads.iter().any(|r| volatile.contains(r)))
            .map(|b| b.name.clone())
            .collect();
        if more.is_empty() {
            break;
        }
        volatile.extend(more);
    }
    let reads = table_reads(q);
    volatile.iter().any(|v| reads.iter().filter(|r| *r == v).count() > 1)
}

/// One `WITH` binding, as [`inlining_duplicates_volatile_call`] sees it.
struct BindingBody {
    /// The binding's name, lowercased.
    name: String,
    /// Whether its body calls a volatile function.
    volatile: bool,
    /// The single-part table names its body reads, lowercased.
    reads: Vec<String>,
}

/// Every `WITH` binding in a query, at any depth.
#[derive(Default)]
struct BindingReads {
    bodies: Vec<BindingBody>,
}

impl sqlparser::ast::Visitor for BindingReads {
    type Break = ();

    fn pre_visit_query(&mut self, q: &sqlparser::ast::Query) -> std::ops::ControlFlow<()> {
        for cte in q.with.iter().flat_map(|w| &w.cte_tables) {
            self.bodies.push(BindingBody {
                name: cte.alias.name.value.to_lowercase(),
                volatile: calls_volatile(&cte.query),
                reads: table_reads(&cte.query),
            });
        }
        std::ops::ControlFlow::Continue(())
    }
}

/// Every table name of one part that `q` reads, lowercased, once per read.
fn table_reads(q: &sqlparser::ast::Query) -> Vec<String> {
    use sqlparser::ast::{TableFactor, Visit, Visitor};
    struct Reads(Vec<String>);
    impl Visitor for Reads {
        type Break = ();
        fn pre_visit_table_factor(&mut self, tf: &TableFactor) -> std::ops::ControlFlow<()> {
            if let TableFactor::Table { name, .. } = tf {
                if let [part] = &name.0[..] {
                    if let Some(id) = part.as_ident() {
                        self.0.push(id.value.to_lowercase());
                    }
                }
            }
            std::ops::ControlFlow::Continue(())
        }
    }
    let mut reads = Reads(Vec::new());
    let _ = q.visit(&mut reads);
    reads.0
}

/// Whether `q` calls a function on [`VOLATILE_FUNCTIONS`] anywhere, in an expression or as a table
/// function, matched on the unqualified name.
fn calls_volatile(q: &sqlparser::ast::Query) -> bool {
    calls(q, &is_volatile)
}

/// Whether `node`, a query or an expression, calls a function `named` takes by its unqualified
/// name, anywhere in it, in an expression or as a table function.
pub(crate) fn calls<T: sqlparser::ast::Visit>(node: &T, named: &dyn Fn(&str) -> bool) -> bool {
    use sqlparser::ast::{Expr, ObjectName, TableFactor, Visitor};
    struct Calls<'a>(&'a dyn Fn(&str) -> bool);
    impl Calls<'_> {
        fn takes(&self, name: &ObjectName) -> bool {
            name.0.last().and_then(|p| p.as_ident()).is_some_and(|id| (self.0)(&id.value))
        }
    }
    impl Visitor for Calls<'_> {
        type Break = ();
        fn pre_visit_expr(&mut self, e: &Expr) -> std::ops::ControlFlow<()> {
            match e {
                Expr::Function(f) if self.takes(&f.name) => std::ops::ControlFlow::Break(()),
                _ => std::ops::ControlFlow::Continue(()),
            }
        }
        fn pre_visit_table_factor(&mut self, tf: &TableFactor) -> std::ops::ControlFlow<()> {
            match tf {
                TableFactor::Table { name, args: Some(_), .. } | TableFactor::Function { name, .. }
                    if self.takes(name) =>
                {
                    std::ops::ControlFlow::Break(())
                }
                _ => std::ops::ControlFlow::Continue(()),
            }
        }
    }
    node.visit(&mut Calls(named)).is_break()
}

/// Split the preprocessor `.sql` format into its function declarations, its declared catalog and its
/// two queries. The `declare ... function` lines are a custom DSL, not SQL, so they come out first.
///
/// `ddl_catalog` is the caller's own schema, from [`lower_with_ddl`]; when it is given, the input's own
/// `CREATE TABLE`s are ignored. It is resolved *here* rather than by the caller because the DML
/// reduction needs the catalog the pair will actually be lowered against, and it runs inside this
/// function.
///
/// `which` is the query each statement of a pair of `UPDATE`s, `DELETE`s or `INSERT`s is reduced
/// to: the one that states the whole pair, or one goal of it ([`dml::Select`]).
fn parse_input(
    src: &str,
    ddl_catalog: Option<catalog::Catalog>,
    resolve: bool,
    which: dml::Select,
    gathered: bool,
) -> Result<ParsedInput> {
    // A pair in MySQL or in SQLite is read by its dialect's own reader, which admits and rewrites it
    // ([`mysql::read`], [`sqlite::read`]); the passes below then see a tree Postgres reads the same
    // way. It has no `declare` lines. A text the MySQL reader wrote, a `CHECK`'s violation, is
    // parsed as it is spelled ([`mysql::own_text`]).
    let (mut fns, mut statements) = match dialect::current() {
        Dialect::MySql if !mysql::is_own_text() => (HashMap::new(), mysql::read(src)?),
        Dialect::Sqlite => (HashMap::new(), sqlite::read(src)?),
        Dialect::Postgres | Dialect::MySql => {
            postgres_parses(src)?;
            // Postgres parses the text, so if sqlparser does not, that is a gap in this frontend's parser.
            parse_statements(src).map_err(|e| match e {
                FrontendError::Parse(m) => {
                    error::unsupported(format!("Postgres syntax the frontend's parser does not read: {m}"))
                }
                e => e,
            })?
        }
    };
    // Before anything reads the tree: sqlparser mis-parses `IS [NOT] DISTINCT FROM`, and lowering
    // the mis-parse is a false-proof channel. See `normalize`.
    normalize::fix_precedence(&mut statements)?;
    // Also before anything reads the tree: sqlparser gives `TRY_CAST`/`SAFE_CAST` a `CAST`'s node,
    // and every rewrite and lowering below would treat it as one.
    casts::refuse_foreign_kinds(&statements)?;
    // Also before any rewrite, which writes calls of its own under names this refuses.
    lower::refuse_reserved_call_names(&statements)?;
    // Also before any rewrite: the aliases the rewrites write begin with `__sqleq_`, and an
    // identifier of the input spelled so would be read as one of them.
    lower::refuse_reserved_identifiers(&statements)?;
    // Before name resolution can take a session keyword the parser reads as a name for a column.
    lower::refuse_session_value_keywords(&statements)?;
    // Before the shape check and the placeholder passes, which see a `$N` only in an expression
    // position, and a typed literal's `DATE $1` is not one.
    normalize::desugar_special_forms(&mut statements);
    // Before the DML reduction, and so before every refusal in it: a pair whose two halves want a row
    // value and an array at the same `$N` is not a question the reduction's capability has anything to
    // say about. The other two alignment sub-reasons are raised *last* instead;
    // `params::check_shape` argues the difference. Under the gather rule the pair is first made
    // the one the rule binds it to, below, where the catalog is.
    if !gathered {
        params::check_shape(&statements)?;
    }
    // The catalog next, because the DML reduction needs the target table's columns; and the reduction
    // before every rewrite below it, so that nothing downstream of here has to know DML exists.
    // Beside `--ddl` the pair file holds the pair, and a statement before its two is refused
    // rather than dropped (#373).
    if let Some(schema) = &ddl_catalog {
        catalog::check_pair_file_beside_ddl(&statements, schema)?;
    }
    let mut catalog = ddl_catalog.unwrap_or_else(|| catalog::scan_ddl(&statements));
    // From here on a call of a function the DDL creates volatile, returning a set or as an
    // aggregate is a call of one, to every pass that asks ([`lower::is_volatile`]) and to the
    // lowering, which refuses it (#591). Until the pair is read ([`lower::function_scope`]).
    lower::declare_unread(&catalog.unread_functions);
    // And of the pair's own statements it is asked here, of every part of them: a part the two
    // share by its text, a `RETURNING` list or an `ON CONFLICT` clause, is never lowered.
    lower::refuse_unread_calls(&statements)?;
    // First of the catalog's own refusals: a DDL that drops, renames or moves what it declared is
    // not read, so nothing else the catalog says of it is asked.
    catalog.check_supported()?;
    catalog.check_case_collisions()?;
    // Before anything reads a table reference by its name alone, the DML reduction first.
    read_inheritance_markers(&catalog, &mut statements)?;
    // The pair the gather rule binds this one to, in place of it ([`gather::bind`]): its `unnest`
    // side reads the other side's `VALUES` rows. `$N` then means one thing in both, which the
    // check the rule stood in for still asks of what the rule left.
    if gathered {
        gather::bind(&catalog, &mut statements).map_err(error::unsupported)?;
        params::check_shape(&statements)?;
    }
    // A function declared to return a row type of the DDL's returns a row, which is refused where a
    // plan carries one (`types::RECORD`). Its declaration names the type, and only the catalog says
    // the name is a row type.
    for decl in fns.values_mut() {
        if catalog.row_types.names_spelled(&decl.ret) {
            decl.ret = types::RECORD.to_string();
        }
    }
    // A `DELETE`, an `UPDATE` or an `INSERT` returns no list: the query it is reduced to has no
    // final ordering, whatever `ORDER BY` its source ends in ([`order`]).
    let returns_rows = !statements.iter().any(dml::is_dml);
    // A set-returning call in a list of a statement that is no query's (`RETURNING`, `SET`), which
    // Postgres does not accept. Asked here because the reduction writes those lists as a
    // `SELECT`'s, where such a call is one `unnest::lift` reads; raised with the rest of `unread`
    // below, as it was when the call was found there.
    let listed_call = statements.iter().flat_map(dml::listed).find_map(lower::set_returning_call_of);
    let dml::Reduced { stores, goals } = dml::reduce(&catalog, &mut statements, which)?;
    // A statement that writes and returns rows, beside a query one of whose bindings writes, is
    // the query its `RETURNING` is (`dml`, "Several statements that write"): the pair returns
    // rows, in the order of its two queries, and a statement's own rows come in none.
    let returns_rows = returns_rows || goals.iter().any(|name| name == dml::GOAL_RESULT);
    // Then the normalizations, which are rewrites of a correct tree rather than repairs of a
    // wrong one — so each carries its equivalence argument and that argument's guards.
    //
    // Demotion first: it turns operators into `q_*` calls, which is the form inference and the
    // declaration synthesis downstream both expect to see.
    normalize::demote_operators(&mut statements);
    normalize::strip_in_exists_distinct(&mut statements);
    // After the `DISTINCT` strip above, so the subquery it matches has already been simplified, and
    // on statements rather than queries so it reaches a reduced `DELETE`'s `WHERE` (which `dml`
    // turns into a plain `SELECT ... WHERE`).
    normalize::unnest_in_to_any(&mut statements, &fns);
    // After `unnest_in_to_any`, which is what produces the `= ANY(ARRAY[..]::t[])` several of
    // the rows this reaches are written as `IN (SELECT unnest(..))`. Before `infer`, so the
    // element cast it leaves behind types the placeholder under it.
    normalize::distribute_array_casts(&mut statements);
    // Before `params::mentioned`, `infer` and the cast rules, which would each read the outer of
    // `$1::uuid::uuid` differently from the inner.
    normalize::collapse_repeated_casts(&mut statements);
    let mut queries = catalog::collect_queries(statements)?;
    // Where a call of `unnest` over closed arrays is read as the relation its rows are
    // ([`unnest::rows`], below): where the lowering reads the declared catalog, which is where the
    // table of an array is declared; and Postgres's `unnest`, no other dialect's.
    let arrays = resolve && dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false });
    // Before the check below, which refuses a set-returning call left in an expression: such a
    // call that is an item of a select list is the same call in the `FROM` ([`unnest::lift`]).
    if arrays {
        unnest::lift(&fns, &mut queries);
    }
    // What changes a query's rows from a place the lowering does not read, asked of the trees before
    // the strips below erase it: a set-returning call left in an expression (an `ORDER BY` key
    // nothing takes a slice of is dropped unread), and an `ORDER BY` key that holds the query's only
    // aggregate. Not raised here: `lower_inner` raises it once the pair has otherwise lowered, so a
    // pair refused for another reason keeps that reason.
    let unread = listed_call
        .or_else(|| queries.iter().find_map(lower::set_returning_call))
        .map(|name| format!("set-returning function {name} in scalar position"))
        .or_else(|| queries.iter().find_map(|q| lower::order_by_changes_rows(&fns, q)))
        .or_else(|| {
            // A cast to a row type the DDL declares, which the lowering would read as a cast to a
            // type it does not know, a scalar's.
            queries.iter().find_map(|q| lower::row_typed_cast(&catalog, q)).map(|target| {
                format!(
                    "a cast to {target}, a row type: a row is NULL where every field is and NOT NULL \
                     where none is, which no prover's null test does"
                )
            })
        })
        .map(error::unsupported);
    // The `$N` each query mentions, read here and not later: the pair is decided (the DML is reduced,
    // the two queries separated) and no rewrite below has yet been able to delete a placeholder. Every
    // strip after this point can, and `params::mentioned` documents what that cost when the check read
    // the trees instead.
    let seen = params::mentioned(&queries);
    // After `params::mentioned`, which is to read the `$N` of an array this writes into a table's
    // name, and before every pass that reads a `FROM`: a call of `unnest` over closed arrays is
    // the relation its rows are ([`unnest::rows`]).
    if arrays {
        unnest::rows(&mut catalog, &mut queries)?;
    }
    // Where each query writes its parameters, read before the rewrites below can drop a use of
    // one: an untyped parameter has the type its first use gives it, read or not
    // (`params::check_dropped`).
    let written: Vec<params::Uses> = queries.iter().map(params::Uses::of).collect();
    // Before `strip_schema`, which would otherwise turn `part_16.c` into something a CTE named `c`
    // captures.
    normalize::inline_ctes(&mut queries);
    // After `inline_ctes`, so a `LATERAL` item in a binding is read where it now sits, and before
    // everything that reads a join: a `LATERAL` subquery that only filters one table becomes the
    // join on its filter (#316). Postgres's reading of it; MySQL's `LATERAL` is left refused, and
    // SQLite has none.
    if dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false }) {
        normalize::lateral_filters_to_joins(&mut queries, &catalog);
    }
    // After `inline_ctes`, so a `RANK()` in a binding is rewritten where it now sits, over the
    // table the binding read. Before `strip_schema`: the rewrite writes the table's own name, which
    // `strip_schema` then treats like any other.
    normalize::lower_rank_windows(&mut queries);
    // After `inline_ctes`, so a lock clause inside a `WITH` binding sits on the derived table that
    // replaced it and is compared in the position lowering will see it.
    normalize::strip_identical_locks(&mut queries);
    // The `ORDER BY` each query ends in, read here and not later: the two strips below drop it,
    // from both sides alike, whether or not the two order their rows alike. The trees they leave
    // are lowered as they always were, and the lowering says of the clauses set aside here whether
    // the two results come in one order ([`order`]).
    let order = if returns_rows { order::aside(&queries) } else { order::Aside::default() };
    // Pair-level, so it needs both queries and runs after they are separated out. Before the
    // `ORDER BY` strip, which it can unblock: removing the pair's only `LIMIT` leaves an ordering
    // with nothing downstream to consume it. Not where a column declares a collation: one ordering
    // spelling can then sort the two sides' equal outputs under two collations, which pick two
    // different pages (see `collation`).
    // Nor where the pair is lowered for the audit of its slices, each where it is written
    // ([`sqlite::keeping_slices`]).
    if !collation::varies(&catalog) && !sqlite::slices_kept() {
        normalize::strip_identical_pagination(&mut queries);
    }
    // Not in MySQL, which rejects a query over an `ORDER BY` key it does not take whether or not
    // anything takes a slice of the rows (ERROR 1055, 3065): there the lowering reads every key
    // before it drops an `ORDER BY` that orders nothing (`lower::apply_pagination`).
    if dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: true }) {
        normalize::strip_dead_order_by(&mut queries);
    }
    // Against the declared catalog, where lowering reads one; the inferring catalog is built from the
    // queries' names, so there the qualifiers are only stripped.
    if resolve {
        normalize::resolve_tables(&mut queries, &catalog);
    } else {
        normalize::strip_schema(&mut queries);
    }
    // Last, so it reads the trees lowering will actually see. After the DML reduction on purpose: an
    // `UPDATE`'s projection is the declared table shape, not the widened one. They are Postgres's:
    // to MySQL and to SQLite `ctid` is a column the table does not have.
    if dialect::current().pick(ByDialect { postgres: true, mysql: false, sqlite: false }) {
        catalog::add_system_columns(&mut catalog, &queries);
    }
    // A parameter named in a part the rewrites above dropped, or the lowering will, and in a part
    // that is read. Raised with `unread`, after it: once the pair has otherwise lowered.
    let unread = unread.or_else(|| params::check_dropped(&written, &queries).err());
    Ok((fns, catalog, queries, seen, stores, unread, order, goals))
}
