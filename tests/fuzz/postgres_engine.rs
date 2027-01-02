// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The Postgres engine (`--engine postgres`) answers as Postgres does.
//!
//! Each pair here is one the DuckDB engine refutes although Postgres says otherwise, cannot evaluate
//! at all, or needed a rewrite to evaluate; or one that pins a rule of the Postgres engine's own (how
//! a placeholder gets its type, how captured DDL is made to run). The non-equivalent pairs check that
//! the engine still refutes what it should.
//!
//! Each test starts a private cluster. Without a PostgreSQL 17 (`$SQLEQ_PG_BIN`, or `postgres` on
//! `PATH`) the tests are skipped, unless `$SQLEQ_PG_REQUIRED` is set, as CI sets it.

use sqleq::fuzz::pg::{test_pair_pg, test_pair_pg_sorted, Outcome, Server};
use sqleq::fuzz::{Config, Verdict};

/// The budget `sqleq-check` passes.
const CFG: Config = Config {
    trials: 120,
    nrows: 5,
    seed: 0,
    further: None,
};

/// A private cluster, or `None` when no Postgres is there to start and none is required.
fn server() -> Option<Server> {
    match Server::start(1) {
        Ok(s) => Some(s),
        Err(e) if std::env::var_os("SQLEQ_PG_REQUIRED").is_none() => {
            eprintln!("skipped, no PostgreSQL {}: {e}", sqleq::fuzz::pg::MAJOR);
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn outcome(a: &str, b: &str, ddl: &str) -> Option<Outcome> {
    let server = server()?;
    let mut client = server.worker(0).expect("connect");
    Some(test_pair_pg(&mut client, a, b, ddl, CFG))
}

/// The part of the pair's label before its `:`, or `None` when no Postgres is there to ask.
fn kind(a: &str, b: &str, ddl: &str) -> Option<String> {
    let o = outcome(a, b, ddl)?;
    Some(
        o.verdict
            .label()
            .split(':')
            .next()
            .unwrap_or_default()
            .to_string(),
    )
}

macro_rules! assert_kind {
    ($a:expr, $b:expr, $ddl:expr, $want:expr) => {
        if let Some(got) = kind($a, $b, $ddl) {
            assert_eq!(got, $want, "\n  A: {}\n  B: {}", $a, $b);
        }
    };
}

const T: &str = r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER, "j" JSONB)"#;

// -- The frontend's list of set-returning functions, against the catalog ------------------------

/// Issue #322. The frontend refuses a set-returning function in an expression by its name, from a
/// list (`sqleq::SET_RETURNING_FUNCTIONS`). The list was fourteen names where this catalog marks
/// eighty-three, so it is checked against the catalog a pair runs on: a function a later
/// PostgreSQL adds fails here, rather than lowering as a scalar.
#[test]
fn every_set_returning_function_of_the_catalog_is_on_the_frontends_list() {
    let Some(server) = server() else { return };
    let mut client = server.worker(0).expect("connect");
    let rows = client
        .query(
            "SELECT DISTINCT p.proname::text FROM pg_proc p \
             JOIN pg_namespace n ON n.oid = p.pronamespace \
             WHERE n.nspname = 'pg_catalog' AND p.proretset ORDER BY 1",
            &[],
        )
        .expect("pg_proc");
    let names: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
    assert!(names.len() >= 83, "{} set-returning names in pg_catalog", names.len());
    let missing: Vec<&String> = names.iter().filter(|f| !sqleq::is_set_returning(f)).collect();
    assert!(missing.is_empty(), "set-returning in pg_catalog, and not on SET_RETURNING_FUNCTIONS: {missing:?}");
    // A name is set-returning in every overload or in none, which is what lets the name decide.
    let mixed = client
        .query(
            "SELECT p.proname::text FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
             WHERE n.nspname = 'pg_catalog' GROUP BY p.proname \
             HAVING bool_and(p.proretset) <> bool_or(p.proretset)",
            &[],
        )
        .expect("pg_proc");
    assert!(mixed.is_empty(), "{:?}", mixed.iter().map(|r| r.get::<_, String>(0)).collect::<Vec<_>>());
}

// -- Constraints the DuckDB engine does not enforce --------------------------------------------

#[test]
fn a_check_constraint_holds_on_every_instance() {
    let ddl = r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER NOT NULL CHECK ("a" >= 1))"#;
    assert_kind!(
        r#"SELECT "id" FROM "t" WHERE "a" >= 1"#,
        r#"SELECT "id" FROM "t""#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn a_foreign_key_holds_on_every_instance() {
    let ddl = r#"create table "p" ("id" INTEGER PRIMARY KEY);
create table "c" ("id" INTEGER PRIMARY KEY, "pid" INTEGER NOT NULL REFERENCES "p" ("id"))"#;
    // The join can only drop a child whose parent is missing, and the key forbids one.
    assert_kind!(
        r#"SELECT "c"."id" FROM "c" JOIN "p" ON "c"."pid" = "p"."id""#,
        r#"SELECT "id" FROM "c""#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
    // Without the key the same rewrite is refuted, by a child with no parent.
    let loose = r#"create table "p" ("id" INTEGER PRIMARY KEY);
create table "c" ("id" INTEGER PRIMARY KEY, "pid" INTEGER NOT NULL)"#;
    assert_kind!(
        r#"SELECT "c"."id" FROM "c" JOIN "p" ON "c"."pid" = "p"."id""#,
        r#"SELECT "id" FROM "c""#,
        loose,
        "NOT-EQUIVALENT"
    );
}

// -- Comparison under Postgres `=` --------------------------------------------------------------

#[test]
fn values_equal_under_equality_are_the_same_rows() {
    // 1.00 and 1.0 print differently and are one value.
    assert_kind!(
        r#"SELECT CAST("a" AS NUMERIC(10,2)) FROM "t""#,
        r#"SELECT CAST("a" AS NUMERIC(10,1)) FROM "t""#,
        T,
        "NO-COUNTEREXAMPLE"
    );
    // A numeric division keeps its scale: 1 / 2.0 is 0.50000000000000000000, and equal to 0.5.
    assert_kind!(
        r#"SELECT "a" / 2.0 FROM "t""#,
        r#"SELECT "a" * 0.5 FROM "t""#,
        T,
        "NO-COUNTEREXAMPLE"
    );
    // Their text is not one value.
    assert_kind!(
        r#"SELECT CAST(CAST("a" AS NUMERIC(10,2)) AS TEXT) FROM "t""#,
        r#"SELECT CAST(CAST("a" AS NUMERIC(10,1)) AS TEXT) FROM "t""#,
        T,
        "NOT-EQUIVALENT"
    );
}

#[test]
fn a_char_or_bit_value_is_compared_whole() {
    // A result column's type comes with no length, and `character` and `bit` so named are
    // `character(1)` and `bit(1)` as the target of a cast. Each value was read back by its first
    // character, or its first bit, so two columns that agree on that much were the same rows.
    assert_kind!(
        r#"SELECT ("a"::text || 'x')::bpchar FROM "t""#,
        r#"SELECT "a"::text::bpchar FROM "t""#,
        r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER NOT NULL)"#,
        "NOT-EQUIVALENT"
    );
    // Over a `char(5)` column. The empty string is left out: there the two differ in their first
    // character, which the comparison did read.
    let ddl = r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER NOT NULL, "c" CHAR(5) NOT NULL)"#;
    assert_kind!(
        r#"SELECT "c" FROM "t" WHERE "c" <> ''"#,
        r#"SELECT ("c" || 'x')::char(5) FROM "t" WHERE "c" <> ''"#,
        ddl,
        "NOT-EQUIVALENT"
    );
    // `~b # B'1000'` keeps the first bit of `b` and flips the other three.
    assert_kind!(
        r#"SELECT "a"::bit(4) FROM "t""#,
        r#"SELECT ~("a"::bit(4)) # B'1000' FROM "t""#,
        ddl,
        "NOT-EQUIVALENT"
    );
    // An array of either is read back the same way.
    assert_kind!(
        r#"SELECT ARRAY["c"] FROM "t" WHERE "c" <> ''"#,
        r#"SELECT ARRAY[("c" || 'x')::char(5)] FROM "t" WHERE "c" <> ''"#,
        ddl,
        "NOT-EQUIVALENT"
    );
    // The comparison is still `char(n)`'s own, which ignores trailing spaces.
    assert_kind!(
        r#"SELECT "c" FROM "t""#,
        r#"SELECT ("c" || '  ')::bpchar FROM "t""#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn a_value_with_no_equality_is_compared_by_its_text() {
    // `json` has no `=`, and `true` and `1` are two texts.
    assert_kind!(
        r#"SELECT "id", to_json(TRUE) AS "j" FROM "t""#,
        r#"SELECT "id", to_json(1) AS "j" FROM "t""#,
        T,
        "NOT-EQUIVALENT"
    );
    // Two spellings of one document are one `jsonb` and two `json` texts.
    assert_kind!(
        r#"SELECT "id", '{"a":1}'::json AS "j" FROM "t""#,
        r#"SELECT "id", '{"a": 1}'::json AS "j" FROM "t""#,
        T,
        "NOT-EQUIVALENT"
    );
    // Every other column is still compared under `=`: 1.00 and 1.0 are one value beside equal texts.
    assert_kind!(
        r#"SELECT CAST("a" AS NUMERIC(10,2)), '{"a":1}'::json FROM "t""#,
        r#"SELECT CAST("a" AS NUMERIC(10,1)), '{"a":1}'::json FROM "t""#,
        T,
        "NO-COUNTEREXAMPLE"
    );
    // Not `json` alone: any type with no `=`, here a `point`.
    assert_kind!(
        r#"SELECT CAST("a" AS NUMERIC(10,2)), point("a", 0) FROM "t""#,
        r#"SELECT CAST("a" AS NUMERIC(10,1)), point("a", 0) FROM "t""#,
        T,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn an_aggregate_over_integers_is_numeric() {
    // avg of an integer is numeric, so a cast to numeric is the identity.
    assert_kind!(
        r#"SELECT avg("a") AS "m" FROM "t""#,
        r#"SELECT CAST(avg("a") AS NUMERIC) AS "m" FROM "t""#,
        T,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn results_of_different_shapes_differ() {
    // `*` names the columns in table order; the other side names them in another.
    let ddl = r#"create table "t" ("id" INTEGER PRIMARY KEY, "u" UUID, "j" JSONB)"#;
    assert_kind!(
        r#"SELECT * FROM "t""#,
        r#"SELECT "id", "j", "u" FROM "t""#,
        ddl,
        "NOT-EQUIVALENT"
    );
}

// -- What the DuckDB engine cannot evaluate, or evaluates only after a rewrite -------------------

#[test]
fn a_json_accessor_binds_tighter_than_and() {
    assert_kind!(
        r#"SELECT "id" FROM "t" WHERE "a" = 1 AND "j" ->> 'a' IS NULL"#,
        r#"SELECT "id" FROM "t" WHERE "j" ->> 'a' IS NULL AND "a" = 1"#,
        T,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn grouping_by_a_key_determines_the_other_columns() {
    assert_kind!(
        r#"SELECT "id", "a" FROM "t" GROUP BY "id""#,
        r#"SELECT "id", "a" FROM "t""#,
        T,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn a_semi_join_is_a_semi_join_however_it_is_spelled() {
    let ddl = r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER);
create table "u" ("id" INTEGER PRIMARY KEY, "b" INTEGER)"#;
    assert_kind!(
        r#"SELECT "id" FROM "t" WHERE "a" IN (SELECT "b" FROM "u")"#,
        r#"SELECT "id" FROM "t" WHERE EXISTS (SELECT 1 FROM "u" WHERE "u"."b" = "t"."a")"#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
}

// -- How a placeholder gets its type ------------------------------------------------------------

#[test]
fn a_placeholder_one_side_leaves_untyped_takes_the_other_sides_type() {
    // Postgres reads `SELECT $1 AS x` as text; the application bound one timestamptz to both.
    assert_kind!(
        r#"SELECT "id", $1::timestamptz AS "x" FROM "t" WHERE "id" = $2"#,
        r#"SELECT "id", $1 AS "x" FROM "t" WHERE "id" = $2"#,
        T,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn a_cast_to_text_is_the_sides_own_choice() {
    // '02' is 2 as an integer and not as text.
    assert_kind!(
        r#"SELECT "id" FROM "t" WHERE "id"::text = $1::text"#,
        r#"SELECT "id" FROM "t" WHERE "id" = $1"#,
        T,
        "NOT-EQUIVALENT"
    );
}

#[test]
fn a_placeholder_takes_the_type_postgres_gives_it_over_a_same_named_column() {
    // `id` is a bigint in `attachments` and a uuid in `docs`: `$1` is compared with the uuid.
    let ddl = r#"create table "attachments" ("id" BIGINT PRIMARY KEY, "doc_id" UUID NOT NULL);
create table "docs" ("id" UUID PRIMARY KEY)"#;
    assert_kind!(
        r#"SELECT a."id" FROM "attachments" a WHERE a."doc_id" IN (SELECT d."id" FROM "docs" d WHERE d."id" IN ($1))"#,
        r#"SELECT a."id" FROM "attachments" a WHERE a."doc_id" IN (SELECT DISTINCT d."id" FROM "docs" d WHERE d."id" IN ($1))"#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn an_array_on_one_side_and_a_scalar_on_the_other_is_not_compared() {
    assert_kind!(
        r#"SELECT "id" FROM "t" WHERE "a" = $1"#,
        r#"SELECT "id" FROM "t" WHERE "a" = ANY($1::int[])"#,
        T,
        "NOT-COMPARABLE"
    );
}

#[test]
fn an_array_on_a_side_postgres_cannot_prepare_is_still_not_compared_with_a_scalar() {
    // The `unnest` side assigns text to a uuid column, so Postgres types none of its placeholders;
    // its own casts still say they are arrays. Its `WHERE` makes it no pair of the gather rule's
    // shape, which would be run under that rule instead (below).
    let ddl = r#"create table "s" ("id" UUID PRIMARY KEY, "name" TEXT)"#;
    assert_kind!(
        r#"INSERT INTO "s" ("id", "name") VALUES (CAST($1 AS UUID), $2)"#,
        r#"INSERT INTO "s" ("id", "name") SELECT * FROM unnest($1::text[], $2::pg_catalog.text[]) WHERE true"#,
        ddl,
        "NOT-COMPARABLE"
    );
}

#[test]
fn a_placeholder_where_no_parameter_may_stand_is_a_literal() {
    // `interval $1` is a syntax error with a parameter; captured SQL writes a literal's place so.
    let ddl = r#"create table "t" ("id" INTEGER PRIMARY KEY, "ts" TIMESTAMP)"#;
    assert_kind!(
        r#"SELECT "id" FROM "t" WHERE "ts" <= now() - interval $1"#,
        r#"SELECT "id" FROM "t" WHERE "ts" <= now() - interval $1 AND "id" IS NOT NULL"#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
}

// -- Captured DDL made to run -------------------------------------------------------------------

#[test]
fn a_table_is_found_under_the_schema_the_queries_name() {
    // The DDL comes from one schema and the queries from another of the same layout.
    let ddl = r#"CREATE TABLE t (id integer PRIMARY KEY, a integer);
CREATE INDEX t_a ON east.t USING btree (a);"#;
    assert_kind!(
        "SELECT a FROM west.t WHERE id = 1",
        "SELECT a FROM west.t WHERE id = 1 AND a IS NOT NULL",
        ddl,
        "NOT-EQUIVALENT"
    );
}

#[test]
fn an_undeclared_type_is_read_as_text_and_said_so() {
    let ddl = r#"CREATE TABLE t (id integer PRIMARY KEY, st status_kind NOT NULL)"#;
    let Some(o) = outcome(
        "SELECT id FROM t WHERE st = 'a'",
        "SELECT id FROM t WHERE st IN ('a')",
        ddl,
    ) else {
        return;
    };
    assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE");
    assert_eq!(o.timing.stand_ins, 1);
    assert!(o.timing.caveat().unwrap().contains("read as text"));
}

/// A default calling `uuid-ossp`'s time-based generator is kept, whether or not the build's own
/// extension loads: an INSERT that omits the column stores a fresh uuid, as it does on Postgres.
#[test]
fn a_uuid_generate_v1mc_default_is_kept() {
    let ddl = "CREATE TABLE events (id uuid PRIMARY KEY DEFAULT uuid_generate_v1mc(), kind text NOT NULL)";
    let Some(o) = outcome(
        "INSERT INTO events (kind) VALUES ($1)",
        "INSERT INTO events (kind) SELECT $1",
        ddl,
    ) else {
        return;
    };
    assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE");
    assert_eq!(o.timing.dropped_defaults, 0);
    assert_kind!(
        "INSERT INTO events (kind) VALUES ($1), ($2)",
        "INSERT INTO events (kind) SELECT * FROM unnest($1::text[])",
        ddl,
        "NO-COUNTEREXAMPLE-GATHER"
    );
}

#[test]
fn an_escape_string_in_the_ddl_is_read_as_postgres_reads_it() {
    // `\'` is part of the string: unescaped first, the string ended early and no table was read.
    let ddl = r#"CREATE TABLE t (id integer PRIMARY KEY, p text DEFAULT E'x\';y', a integer)"#;
    let Some(k) = kind("SELECT id FROM t WHERE a > 0", "SELECT id FROM t WHERE 0 < a", ddl) else {
        return;
    };
    assert_eq!(k, "NO-COUNTEREXAMPLE");
}

#[test]
fn a_default_calling_an_undeclared_function_is_dropped_and_said_so() {
    let ddl = r#"CREATE TABLE t (id uuid PRIMARY KEY DEFAULT gen_id(), a integer)"#;
    let Some(o) = outcome(
        "SELECT a FROM t WHERE a > 0",
        "SELECT a FROM t WHERE a >= 1",
        ddl,
    ) else {
        return;
    };
    assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE");
    assert_eq!(o.timing.dropped_defaults, 1);
}

/// #591: a function the DDL creates over `random()` makes its pair untestable, as `random()`
/// does; a volatile one that only reads tables returns the same rows on every run, and a pair
/// it tells apart is refuted.
#[test]
fn a_function_of_the_ddl_is_skipped_only_where_it_draws_a_random_value() {
    let t = "CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);";
    let r = "CREATE FUNCTION r() RETURNS double precision LANGUAGE sql AS 'SELECT random()';";
    assert_kind!(
        "SELECT r() FROM t",
        "SELECT r() FROM t WHERE true",
        &format!("{t}\n{r}"),
        "NONDET-SKIP"
    );
    let f = "CREATE FUNCTION f() RETURNS bigint LANGUAGE sql AS 'SELECT sum(a) FROM t';";
    assert_kind!(
        "UPDATE t SET a = (SELECT f())",
        "UPDATE t SET a = f()",
        &format!("{t}\n{f}"),
        "NOT-EQUIVALENT"
    );
    assert_kind!(
        "SELECT f() FROM t",
        "SELECT f() FROM t WHERE true",
        &format!("{t}\n{f}"),
        "NO-COUNTEREXAMPLE"
    );
}

// -- Mutations ----------------------------------------------------------------------------------

#[test]
fn each_side_draws_the_same_sequence_values() {
    // Without a reset before each side, the second insert would take the next id.
    let ddl = r#"create table "t" ("id" SERIAL PRIMARY KEY, "a" INTEGER)"#;
    assert_kind!(
        r#"INSERT INTO "t" ("a") VALUES (7)"#,
        r#"INSERT INTO "t" ("a") SELECT 7"#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn a_volatile_default_draws_a_value_of_its_own_on_each_side() {
    // Each side's insert draws its own uuid for `id`, so the two tables differ in it whatever the
    // statements are; only the number of rows is a fact about them.
    let ddl = r#"create table "t" ("id" UUID PRIMARY KEY DEFAULT gen_random_uuid(), "a" INTEGER)"#;
    assert_kind!(
        r#"INSERT INTO "t" ("a") VALUES (7)"#,
        r#"INSERT INTO "t" ("a") SELECT 7"#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
    assert_kind!(
        r#"INSERT INTO "t" ("a") VALUES (7)"#,
        r#"INSERT INTO "t" ("a") VALUES (7), (8)"#,
        ddl,
        "NOT-EQUIVALENT"
    );
}

#[test]
fn a_mutation_that_touches_other_rows_is_refuted() {
    assert_kind!(
        r#"UPDATE "t" SET "a" = "a" + 1 WHERE "id" = $1"#,
        r#"UPDATE "t" SET "a" = "a" + 1"#,
        T,
        "NOT-EQUIVALENT"
    );
}

/// A query one of whose `WITH` bindings writes is observed by its rows and by the tables it leaves:
/// two such statements whose queries show the same rows and whose bindings store two values are
/// told apart, and so is one whose binding writes from one that reads.
#[test]
fn a_binding_that_writes_is_observed_by_the_table_it_leaves() {
    // The same rows returned; `a` is left as 1 or as 2.
    assert_kind!(
        r#"WITH w AS (UPDATE "t" SET "a" = 1 WHERE "id" = $1 RETURNING "id") SELECT "id" FROM w"#,
        r#"WITH w AS (UPDATE "t" SET "a" = 2 WHERE "id" = $1 RETURNING "id") SELECT "id" FROM w"#,
        T,
        "NOT-EQUIVALENT"
    );
    // A binding the query never reads still runs.
    assert_kind!(
        r#"WITH w AS (DELETE FROM "t" WHERE "a" = 1) SELECT count(*) FROM "t""#,
        r#"WITH w AS (DELETE FROM "t" WHERE "a" = 2) SELECT count(*) FROM "t""#,
        T,
        "NOT-EQUIVALENT"
    );
    // Against a query that writes nothing: the same rows, and another table.
    assert_kind!(
        r#"WITH w AS (DELETE FROM "t" RETURNING "id") SELECT "id" FROM w"#,
        r#"SELECT "id" FROM "t""#,
        T,
        "NOT-EQUIVALENT"
    );
    // The same statement written two ways.
    assert_kind!(
        r#"WITH w AS (UPDATE "t" SET "a" = 1 WHERE "id" = $1 RETURNING "id", "a") SELECT "id", "a" FROM w"#,
        r#"WITH w AS (UPDATE "t" SET "a" = 1 WHERE $1 = "id" RETURNING "id") SELECT "id", 1 FROM w"#,
        T,
        "NO-COUNTEREXAMPLE"
    );
}

/// A query one of whose bindings writes is compared with a statement that writes and returns
/// rows: each is its rows and the tables it leaves. Against one that returns none there is
/// nothing to compare its rows with.
#[test]
fn a_query_that_writes_is_compared_with_a_statement_that_returns_rows() {
    // The statement is the query over a binding that is that statement.
    assert_kind!(
        r#"WITH w AS (UPDATE "t" SET "a" = "a" + 1 WHERE "id" = $1 RETURNING "id", "a") SELECT "id", "a" FROM w"#,
        r#"UPDATE "t" SET "a" = "a" + 1 WHERE "id" = $1 RETURNING "id", "a""#,
        T,
        "NO-COUNTEREXAMPLE"
    );
    // The rows as they were are not the rows it returns.
    assert_kind!(
        r#"WITH w AS (UPDATE "t" SET "a" = "a" + 1 RETURNING "id") SELECT "t"."id", "t"."a" FROM "t", w WHERE w."id" = "t"."id""#,
        r#"UPDATE "t" SET "a" = "a" + 1 RETURNING "id", "a""#,
        T,
        "NOT-EQUIVALENT"
    );
    // The same rows returned, and another table left.
    assert_kind!(
        r#"UPDATE "t" SET "a" = 1 RETURNING "id""#,
        r#"WITH w AS (UPDATE "t" SET "a" = 2 RETURNING "id") SELECT "id" FROM w"#,
        T,
        "NOT-EQUIVALENT"
    );
    let Some(o) = outcome(
        r#"WITH w AS (UPDATE "t" SET "a" = 1 RETURNING "id") SELECT "id" FROM w"#,
        r#"UPDATE "t" SET "a" = 1"#,
        T,
    ) else {
        return;
    };
    match o.verdict {
        Verdict::NotComparable(why) => assert_eq!(why, "one-sided RETURNING: returning vs none"),
        v => panic!("{}", v.label()),
    }
    // A query that writes nothing and a statement that writes are still two kinds.
    let Some(o) = outcome(r#"SELECT "id" FROM "t""#, r#"DELETE FROM "t" RETURNING "id""#, T) else {
        return;
    };
    match o.verdict {
        Verdict::NotComparable(why) => assert_eq!(why, "mixed-kind: query vs mutation"),
        v => panic!("{}", v.label()),
    }
}

/// A statement that writes under a binding that writes is observed by every table the pair
/// names: two that agree on one table are told apart by the other.
#[test]
fn a_statement_that_writes_two_tables_is_observed_by_both() {
    let two = r#"create table "t" ("id" INTEGER PRIMARY KEY, "a" INTEGER);
create table "u" ("k" INTEGER PRIMARY KEY, "x" INTEGER)"#;
    assert_kind!(
        r#"WITH w AS (DELETE FROM "t" WHERE "a" = 1 RETURNING "id") DELETE FROM "u" WHERE "k" IN (SELECT "id" FROM w)"#,
        r#"WITH w AS (DELETE FROM "t" WHERE "a" = 1 RETURNING "id") DELETE FROM "u" WHERE "k" IN (SELECT "id" FROM "t")"#,
        two,
        "NOT-EQUIVALENT"
    );
    assert_kind!(
        r#"WITH w AS (DELETE FROM "t" WHERE "a" = 1) DELETE FROM "u" WHERE "x" = 1"#,
        r#"WITH w AS (DELETE FROM "u" WHERE "x" = 1) DELETE FROM "t" WHERE "a" = 1"#,
        two,
        "NO-COUNTEREXAMPLE"
    );
}

// -- The clock ----------------------------------------------------------------------------------

const EVENTS: &str = r#"create table "e" ("id" INTEGER PRIMARY KEY, "at" TIMESTAMPTZ NOT NULL)"#;

#[test]
fn a_boundary_at_the_clock_is_refuted() {
    // The middle clock is a generated instant, so a row stamped with it tells `<` from `<=`.
    assert_kind!(
        r#"SELECT "id" FROM "e" WHERE "at" < now()"#,
        r#"SELECT "id" FROM "e" WHERE "at" <= now()"#,
        EVENTS,
        "NOT-EQUIVALENT"
    );
}

#[test]
fn a_comparison_with_the_clock_that_one_side_drops_is_refuted() {
    // Against a clock after every generated row the comparison holds for all of them; against one
    // before them, for none. The counterexample names the clock it was found under.
    if let Some(o) = outcome(
        r#"SELECT "id" FROM "e" WHERE "at" < current_timestamp - interval '1 day'"#,
        r#"SELECT "id" FROM "e""#,
        EVENTS,
    ) {
        match o.verdict {
            Verdict::NotEquivalent(witness) => assert!(witness.contains("clock: "), "{witness}"),
            v => panic!("{}", v.label()),
        }
    }
}

#[test]
fn every_read_of_the_clock_in_a_trial_reads_one_instant() {
    // A default and a statement's own read; `now()`, `current_timestamp` and an old dump's
    // `('now'::text)::date` against `current_date`.
    let ddl = r#"create table "e" ("id" INTEGER PRIMARY KEY, "at" TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
  "day" DATE DEFAULT ('now'::text)::date)"#;
    assert_kind!(
        r#"INSERT INTO "e" ("id", "at", "day") VALUES ($1, now(), current_date)"#,
        r#"INSERT INTO "e" ("id") VALUES ($1)"#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
    assert_kind!(
        r#"SELECT "id", now()::time AS "x", now()::date AS "d" FROM "e""#,
        r#"SELECT "id", localtime AS "x", pg_catalog.now()::date AS "d" FROM "e""#,
        EVENTS,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn a_function_body_that_reads_the_clock_is_not_compared() {
    // The trigger would stamp the row with the real clock, which no statement's own read sees.
    let ddl = r#"create table "e" ("id" INTEGER PRIMARY KEY, "at" TIMESTAMPTZ);
create function "stamp"() returns trigger language plpgsql as $$ begin new."at" := now(); return new; end $$;
create trigger "e_stamp" before update on "e" for each row execute function "stamp"()"#;
    assert_kind!(
        r#"UPDATE "e" SET "at" = now() WHERE "id" = $1"#,
        r#"UPDATE "e" SET "id" = "id" WHERE "id" = $1"#,
        ddl,
        "NOT-COMPARABLE"
    );
}

// -- The gather rule: `INSERT … VALUES` against `INSERT … SELECT * FROM unnest(…)` ----------------
//
// Each class of mismatch is refuted, beside a control the same but for the mismatch.

const VALUES2: &str = r#"INSERT INTO "s" ("id", "name") VALUES ($1, $2), ($3, $4)"#;

/// `VALUES2` against `unnest` of these two arrays.
fn unnest2(id: &str, name: &str) -> String {
    format!(r#"INSERT INTO "s" ("id", "name") SELECT * FROM unnest($1::{id}[], $2::{name}[])"#)
}

/// The counterexample, or `None` when no Postgres is there to ask.
fn witness(a: &str, b: &str, ddl: &str) -> Option<String> {
    match outcome(a, b, ddl)?.verdict {
        Verdict::NotEquivalentGather(w) => Some(w),
        v => panic!("not a gather counterexample: {}\n  A: {a}\n  B: {b}", v.label()),
    }
}

#[test]
fn text_elements_into_a_uuid_column_are_refuted() {
    let ddl = r#"create table "s" ("id" UUID PRIMARY KEY, "name" TEXT)"#;
    assert_kind!(VALUES2, &unnest2("text", "text"), ddl, "NOT-EQUIVALENT-GATHER");
    assert_kind!(VALUES2, &unnest2("uuid", "text"), ddl, "NO-COUNTEREXAMPLE-GATHER");
    // Which side comes first does not matter.
    assert_kind!(&unnest2("text", "text"), VALUES2, ddl, "NOT-EQUIVALENT-GATHER");
    if let Some(w) = witness(VALUES2, &unnest2("text", "text"), ddl) {
        assert!(w.contains("unnest side: $1='{"), "{w}");
        assert!(w.contains("B raises 42804"), "{w}");
    }
}

#[test]
fn elements_narrower_than_the_column_are_refuted_past_their_range() {
    let ddl = r#"create table "s" ("id" BIGINT, "name" TEXT)"#;
    assert_kind!(VALUES2, &unnest2("int", "text"), ddl, "NOT-EQUIVALENT-GATHER");
    assert_kind!(VALUES2, &unnest2("bigint", "text"), ddl, "NO-COUNTEREXAMPLE-GATHER");
}

#[test]
fn an_element_cast_that_truncates_is_refuted() {
    // A bare `char` is `char(1)`: the explicit cast keeps one character, the column all of them.
    let ddl = r#"create table "s" ("id" INTEGER, "name" TEXT)"#;
    assert_kind!(VALUES2, &unnest2("int", "char"), ddl, "NOT-EQUIVALENT-GATHER");
    assert_kind!(VALUES2, &unnest2("int", "text"), ddl, "NO-COUNTEREXAMPLE-GATHER");
    // Into a `varchar(8)` column the `VALUES` side raises on a long value, where the cast to
    // `varchar(8)` truncates it; with `text` elements both sides raise.
    let ddl = r#"create table "s" ("id" INTEGER, "name" VARCHAR(8))"#;
    assert_kind!(VALUES2, &unnest2("int", "varchar(8)"), ddl, "NOT-EQUIVALENT-GATHER");
    assert_kind!(VALUES2, &unnest2("int", "text"), ddl, "NO-COUNTEREXAMPLE-GATHER");
}

#[test]
fn an_element_cast_that_rounds_is_refuted() {
    let ddl = r#"create table "s" ("id" NUMERIC(10, 2), "name" TEXT)"#;
    assert_kind!(VALUES2, &unnest2("numeric(10, 1)", "text"), ddl, "NOT-EQUIVALENT-GATHER");
    // The same modifier rounds as the assignment does, and none leaves it to the assignment.
    assert_kind!(VALUES2, &unnest2("numeric(10, 2)", "text"), ddl, "NO-COUNTEREXAMPLE-GATHER");
    assert_kind!(VALUES2, &unnest2("numeric", "text"), ddl, "NO-COUNTEREXAMPLE-GATHER");
}

#[test]
fn timestamptz_elements_into_a_timestamp_column_are_refuted_where_the_clocks_change() {
    // A local time that does not exist in New York comes back an hour later from `timestamptz`.
    let ddl = r#"create table "s" ("id" TIMESTAMP, "name" TEXT)"#;
    assert_kind!(VALUES2, &unnest2("timestamp", "text"), ddl, "NO-COUNTEREXAMPLE-GATHER");
    if let Some(w) = witness(VALUES2, &unnest2("timestamptz", "text"), ddl) {
        assert!(w.contains("TimeZone: America/New_York"), "{w}");
    }
}

#[test]
fn an_array_column_is_refuted() {
    // `unnest` flattens, so a `text[]` element is a `text`, and the column wants a `text[]`.
    let ddl = r#"create table "s" ("id" INTEGER, "name" TEXT[])"#;
    assert_kind!(VALUES2, &unnest2("int", "text"), ddl, "NOT-EQUIVALENT-GATHER");
}

#[test]
fn the_arrays_follow_the_values_sides_columns() {
    let ddl = r#"create table "s" ("id" INTEGER PRIMARY KEY, "name" TEXT)"#;
    // Listed the other way round on both sides, the same pair.
    let tail = r#"ON CONFLICT ("id") DO NOTHING RETURNING "id""#;
    assert_kind!(
        &format!(r#"INSERT INTO "s" ("name", "id") VALUES ($1, $2), ($3, $4) {tail}"#),
        &format!(r#"INSERT INTO "s" ("name", "id") SELECT * FROM unnest($1::text[], $2::int[]) {tail}"#),
        ddl,
        "NO-COUNTEREXAMPLE-GATHER"
    );
    // The arrays the other way round: `$1` is the `id` column, whatever argument it is.
    let ddl = r#"create table "s" ("id" TEXT, "name" TEXT)"#;
    let swapped = r#"INSERT INTO "s" ("id", "name") SELECT * FROM unnest($2::text[], $1::text[])"#;
    assert_kind!(VALUES2, swapped, ddl, "NOT-EQUIVALENT-GATHER");
}

#[test]
fn a_one_sided_error_counts_only_when_the_statements_alone_explain_it() {
    // The same text-into-uuid pair, but a trigger could raise on either side's rows, and an
    // undeclared type is a text domain here: no trial is a counterexample.
    let trigger = r#"create table "s" ("id" UUID PRIMARY KEY, "name" TEXT);
create function "f"() returns trigger language plpgsql as $$ begin return new; end $$;
create trigger "s_f" before insert on "s" for each row execute function "f"()"#;
    assert_kind!(VALUES2, &unnest2("text", "text"), trigger, "ERROR");
    let repaired = r#"create table "s" ("id" UUID PRIMARY KEY, "name" "status")"#;
    assert_kind!(VALUES2, &unnest2("text", "status"), repaired, "ERROR");
    // A `VALUES` side Postgres cannot prepare as written: how a client typed its parameters could
    // change whether it runs, so its raising is not counted either, though here it always would.
    let ddl = r#"create table "s" ("id" INTEGER, "name" TEXT)"#;
    assert_kind!(
        r#"INSERT INTO "s" ("id", "name") VALUES ($1::text, $2), ($3::text, $4)"#,
        &unnest2("int", "text"),
        ddl,
        "ERROR"
    );
}

#[test]
fn a_gather_pair_the_rule_cannot_bind_is_not_compared() {
    let ddl = r#"create table "s" ("id" SERIAL PRIMARY KEY, "name" TEXT)"#;
    assert_kind!(
        r#"INSERT INTO "s" ("id", "name") VALUES (DEFAULT, $1), (DEFAULT, $2)"#,
        &unnest2("int", "text"),
        ddl,
        "NOT-COMPARABLE"
    );
}

/// The rejection probe: a gather pair the rule cannot bind, because a `VALUES` cell has no
/// parameter, is refuted when Postgres will not prepare its `unnest` side as written and its `VALUES`
/// side runs. No array makes the `unnest` side run, so no binding makes the two agree.
#[test]
fn a_gather_pair_whose_unnest_side_cannot_prepare_is_refuted() {
    // An array column fed the scalars `unnest` yields: the unnest side is `text` into `text[]`.
    assert_kind!(
        r#"INSERT INTO "s" ("id", "tags") VALUES (DEFAULT, $1), (DEFAULT, $2)"#,
        r#"INSERT INTO "s" ("id", "tags") SELECT * FROM unnest($1::int[], $2::text[])"#,
        r#"create table "s" ("id" SERIAL PRIMARY KEY, "tags" TEXT[])"#,
        "NOT-EQUIVALENT-GATHER"
    );
    // A cast Postgres makes only when asked: `text` into `numeric` on the unnest side.
    assert_kind!(
        r#"INSERT INTO "s" ("id", "amount") VALUES (DEFAULT, $1), (DEFAULT, $2)"#,
        r#"INSERT INTO "s" ("id", "amount") SELECT * FROM unnest($1::int[], $2::text[])"#,
        r#"create table "s" ("id" SERIAL PRIMARY KEY, "amount" NUMERIC)"#,
        "NOT-EQUIVALENT-GATHER"
    );
}

/// What the probe does not count: an unnest side that prepares (both sides then fail alike, here on
/// the NOT NULL key neither supplies), one that fails for want of something the DDL may just not
/// declare, and a pair the probe never gets to ask about, because Postgres will not apply its DDL.
#[test]
fn the_rejection_probe_counts_only_an_unnest_side_that_cannot_prepare() {
    assert_kind!(
        r#"INSERT INTO "s" ("name") VALUES (lower($1)), (lower($2))"#,
        r#"INSERT INTO "s" ("name") SELECT * FROM unnest($1::text[])"#,
        r#"create table "s" ("id" INTEGER NOT NULL, "name" TEXT)"#,
        "NOT-COMPARABLE"
    );
    assert_kind!(
        r#"INSERT INTO "s" ("id", "name") VALUES (DEFAULT, $1), (DEFAULT, $2)"#,
        r#"INSERT INTO "s" ("id", "name") SELECT * FROM unnest($1::int[], $2::no_such_type[])"#,
        r#"create table "s" ("id" SERIAL PRIMARY KEY, "name" TEXT)"#,
        "NOT-COMPARABLE"
    );
    // A default naming another column, which Postgres rejects: the pair stays as not comparable as
    // it was before the probe, rather than becoming an error.
    assert_kind!(
        r#"INSERT INTO "s" ("id", "tags") VALUES (DEFAULT, $1), (DEFAULT, $2)"#,
        r#"INSERT INTO "s" ("id", "tags") SELECT * FROM unnest($1::int[], $2::text[])"#,
        r#"create table "s" ("id" SERIAL PRIMARY KEY, "tags" TEXT[], "n" INTEGER DEFAULT "id")"#,
        "NOT-COMPARABLE"
    );
}

// -- Rows for the tables the DDL leaves (issue #143) ---------------------------------------------
//
// The rows are generated for each table as Postgres's catalog holds it once the DDL has run: its
// own columns, each NOT NULL exactly where Postgres says, and every table inheriting from one the
// queries read.

#[test]
fn a_dropped_not_null_admits_a_null() {
    let a = r#"SELECT "a" FROM "t" WHERE "id" IS NOT NULL"#;
    let b = r#"SELECT "a" FROM "t""#;
    let ddl = r#"create table "t" ("id" INTEGER NOT NULL, "a" INTEGER);
                 alter table "t" alter column "id" drop not null"#;
    assert_kind!(a, b, ddl, "NOT-EQUIVALENT");
    // Wherever the DDL drops it: the catalog is read, not the DDL's text.
    let ddl = r#"create table "t" ("id" INTEGER NOT NULL, "a" INTEGER);
                 do $$ begin alter table "t" alter column "id" drop not null; end $$"#;
    assert_kind!(a, b, ddl, "NOT-EQUIVALENT");
    // A column still NOT NULL gets no NULL.
    let ddl = r#"create table "t" ("id" INTEGER NOT NULL, "a" INTEGER NOT NULL);
                 alter table "t" alter column "a" drop not null"#;
    assert_kind!(a, b, ddl, "NO-COUNTEREXAMPLE");
}

#[test]
fn a_renamed_column_is_filled_under_its_new_name() {
    // Two renames move the NOT NULL from the name `a` to the name `c`.
    let ddl = r#"create table "t" ("a" INTEGER NOT NULL, "b" INTEGER);
                 alter table "t" rename column "a" to "c";
                 alter table "t" rename column "b" to "a""#;
    assert_kind!(
        r#"SELECT "a" FROM "t" WHERE "a" IS NOT NULL"#,
        r#"SELECT "a" FROM "t""#,
        ddl,
        "NOT-EQUIVALENT"
    );
    // Three swap the two, and `b` is the NOT NULL one.
    let ddl = r#"create table "t" ("a" INTEGER NOT NULL, "b" INTEGER);
                 alter table "t" rename column "a" to "c";
                 alter table "t" rename column "b" to "a";
                 alter table "t" rename column "c" to "b""#;
    assert_kind!(
        r#"SELECT "b" FROM "t" WHERE "b" IS NOT NULL"#,
        r#"SELECT "b" FROM "t""#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn a_table_inheriting_from_one_the_queries_read_has_rows() {
    let ddl = r#"create table "p" ("id" INTEGER PRIMARY KEY);
                 create table "c" ("x" INTEGER) inherits ("p")"#;
    assert_kind!(
        r#"SELECT DISTINCT "id" FROM "p""#,
        r#"SELECT "id" FROM "p""#,
        ddl,
        "NOT-EQUIVALENT"
    );
    // `ONLY` reads the parent alone, which its key binds.
    assert_kind!(
        r#"SELECT DISTINCT "id" FROM ONLY "p""#,
        r#"SELECT "id" FROM ONLY "p""#,
        ddl,
        "NO-COUNTEREXAMPLE"
    );
    // The rows reach every generation, and the counterexample shows them.
    let ddl = r#"create table "p" ("id" INTEGER PRIMARY KEY);
                 create table "c" () inherits ("p");
                 create table "g" ("y" INTEGER) inherits ("c")"#;
    if let Some(o) = outcome(r#"SELECT DISTINCT "id" FROM "p""#, r#"SELECT "id" FROM "p""#, ddl) {
        match o.verdict {
            Verdict::NotEquivalent(w) => assert!(w.contains("g=["), "{w}"),
            v => panic!("{}", v.label()),
        }
    }
}

#[test]
fn a_table_created_like_another_has_its_columns() {
    let a = r#"SELECT DISTINCT "id" FROM "t""#;
    let b = r#"SELECT "id" FROM "t""#;
    let ddl = r#"create table "o" ("id" INTEGER PRIMARY KEY);
                 create table "t" (like "o")"#;
    assert_kind!(a, b, ddl, "NOT-EQUIVALENT");
    // With its indexes, it has the key too.
    let ddl = r#"create table "o" ("id" INTEGER PRIMARY KEY);
                 create table "t" (like "o" including indexes)"#;
    assert_kind!(a, b, ddl, "NO-COUNTEREXAMPLE");
}

#[test]
fn the_gather_rule_loads_rows_into_a_renamed_column() {
    // Only a row already in the table, with the `id` the `VALUES` row brings, tells `DO UPDATE`
    // from
    // `DO NOTHING`; under its old name `id` was left out of the rows loaded, and every one of them
    // was refused.
    let ddl = r#"create table "s" ("k" INTEGER PRIMARY KEY, "name" TEXT);
                 alter table "s" rename column "k" to "id""#;
    assert_kind!(
        r#"INSERT INTO "s" ("id", "name") VALUES ($1, $2) ON CONFLICT ("id") DO UPDATE SET "name" = excluded."name""#,
        r#"INSERT INTO "s" ("id", "name") SELECT * FROM unnest($1::int[], $2::text[]) ON CONFLICT ("id") DO NOTHING"#,
        ddl,
        "NOT-EQUIVALENT-GATHER"
    );
}

// -- Plain refutations still found --------------------------------------------------------------

#[test]
fn a_changed_predicate_is_refuted() {
    assert_kind!(
        r#"SELECT "id" FROM "t" WHERE "a" > 0"#,
        r#"SELECT "id" FROM "t" WHERE "a" >= 0"#,
        T,
        "NOT-EQUIVALENT"
    );
}

// -- Types the generator draws Postgres's own values for -----------------------------------------

/// The pair's verdict and partial-trial note, or `None` when no Postgres is there to ask.
fn full(a: &str, b: &str, ddl: &str) -> Option<(String, Option<String>, Option<String>)> {
    let o = outcome(a, b, ddl)?;
    let partial = o.verdict.partial().map(|(ok, e)| format!("{ok}: {e}"));
    Some((o.verdict.label(), partial, o.timing.caveat()))
}

#[test]
fn a_column_of_a_type_with_a_domain_of_its_own_is_gathered() {
    // No key, so no trial is lost to two rows meeting on one.
    for ty in ["time", "timetz", "inet", "cidr", "macaddr", "macaddr8", "hstore", "money", "xid8"] {
        let ddl = format!(r#"create table "s" ("id" INTEGER, "v" {ty} NOT NULL)"#);
        let a = r#"INSERT INTO "s" ("id", "v") VALUES ($1, $2), ($3, $4)"#;
        let b = format!(r#"INSERT INTO "s" ("id", "v") SELECT * FROM unnest($1::int4[], $2::{ty}[])"#);
        if let Some((label, partial, _)) = full(a, &b, &ddl) {
            assert_eq!(label, "NO-COUNTEREXAMPLE-GATHER", "{ty}");
            assert_eq!(partial, None, "{ty}");
        }
    }
}

#[test]
fn a_moved_value_stays_within_its_columns_typmod() {
    // A moved value past the column's typmod failed every other trial on both sides. Only the
    // boundary trials, which try a value one past a length on purpose, may still fail now.
    for ty in ["numeric(3,1)", "char(1)", "varchar(2)"] {
        let ddl = format!(r#"create table "s" ("id" INTEGER, "v" {ty} NOT NULL)"#);
        let a = r#"INSERT INTO "s" ("id", "v") VALUES ($1, $2), ($3, $4)"#;
        let elem = ty.split('(').next().unwrap().replace("char", "bpchar").replace("varbpchar", "varchar");
        let b = format!(r#"INSERT INTO "s" ("id", "v") SELECT * FROM unnest($1::int4[], $2::{elem}[])"#);
        let Some(o) = outcome(a, &b, &ddl) else { return };
        assert_eq!(o.verdict.label(), "NO-COUNTEREXAMPLE-GATHER", "{ty}");
        let ran = o.verdict.partial().map_or(CFG.total_trials(), |(ok, _)| ok);
        assert!(ran * 5 >= CFG.total_trials() * 4, "{ty}: {:?}", o.verdict.partial());
    }
}

#[test]
fn a_time_parameter_is_bound_a_time() {
    let ddl = r#"create table "s" ("id" INTEGER, "v" TIME NOT NULL)"#;
    if let Some((label, partial, _)) = full(
        r#"INSERT INTO "s" ("id", "v") VALUES ($1, $2)"#,
        r#"INSERT INTO "s" ("id", "v") SELECT $1, $2"#,
        ddl,
    ) {
        assert_eq!(label, "NO-COUNTEREXAMPLE");
        assert_eq!(partial, None);
    }
}

#[test]
fn a_table_with_a_time_column_holds_rows() {
    // Drawn as `'a'`, every row was rejected, and the pair was compared over an empty table.
    let ddl = r#"create table "s" ("id" INTEGER PRIMARY KEY, "v" TIME NOT NULL)"#;
    assert_kind!(
        r#"SELECT "id" FROM "s" WHERE "v" < '12:00:00'"#,
        r#"SELECT "id" FROM "s" WHERE "v" <= '12:00:00'"#,
        ddl,
        "NOT-EQUIVALENT"
    );
}

#[test]
fn a_table_no_drawn_row_of_was_accepted_is_said_so() {
    // A `CHECK` no value passes, so not one the constraint trials find a row for either.
    let ddl = r#"create table "e" ("id" INTEGER PRIMARY KEY, "v" INTEGER NOT NULL CHECK ("v" > 100 AND "v" < 50))"#;
    if let Some((label, _, caveat)) = full(
        r#"SELECT "id" FROM "e" WHERE "v" < 5"#,
        r#"SELECT "id" FROM "e" WHERE "v" <= 5"#,
        ddl,
    ) {
        assert_eq!(label, "NO-COUNTEREXAMPLE");
        assert_eq!(caveat.as_deref(), Some("no generated row of e was accepted"));
    }
    // Nor for a `CHECK` that names no constant to draw by.
    let ddl = r#"create table "e" ("id" INTEGER PRIMARY KEY, "v" INTEGER NOT NULL, "w" INTEGER NOT NULL, CHECK ("v" > "w" AND "w" > "v"))"#;
    if let Some((label, _, caveat)) = full(r#"SELECT "id" FROM "e""#, r#"SELECT "id" FROM "e" WHERE "v" > 0"#, ddl) {
        assert_eq!(label, "NO-COUNTEREXAMPLE");
        assert_eq!(caveat.as_deref(), Some("no generated row of e was accepted"));
    }
    // A table that holds rows says nothing, though Postgres rejects the rows that repeat a key.
    if let Some((_, _, caveat)) = full(r#"SELECT "id" FROM "t""#, r#"SELECT "id" FROM "t" WHERE true"#, T) {
        assert_eq!(caveat, None);
    }
}

/// Issue #380. A table that the queries' tables reference, and that neither query names, was
/// created and left empty, so Postgres refused every drawn row that held a reference: all of them
/// where the reference is NOT NULL, which left the pair compared over an empty table, and all but
/// the rows with a NULL there otherwise, with nothing said.
#[test]
fn a_table_reached_only_through_a_foreign_key_has_rows() {
    let not_null = "CREATE TABLE parent (id INTEGER PRIMARY KEY, name TEXT);
                    CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL REFERENCES parent(id), v INTEGER)";
    if let Some(o) = outcome("SELECT v FROM child", "SELECT DISTINCT v FROM child", not_null) {
        assert_eq!(o.timing.caveat(), None);
        match o.verdict {
            // The instance shows the referenced rows too: it does not load without them.
            Verdict::NotEquivalent(w) => assert!(w.contains("child=[") && w.contains("parent=["), "{w}"),
            v => panic!("{}", v.label()),
        }
    }
    // The key of `child` still binds it.
    assert_kind!("SELECT id FROM child", "SELECT DISTINCT id FROM child", not_null, "NO-COUNTEREXAMPLE");
    // A nullable reference: the rows that hold one are in the instance, not only the ones with NULL.
    let nullable = not_null.replace("NOT NULL REFERENCES", "REFERENCES");
    assert_kind!(
        "SELECT v FROM child WHERE parent_id IS NOT NULL",
        "SELECT DISTINCT v FROM child WHERE parent_id IS NOT NULL",
        &nullable,
        "NOT-EQUIVALENT"
    );
    // One level further: `parent` is named and references a table that is not. `child` is drawn
    // first, by its name, and is inserted last.
    let chain = "CREATE TABLE grandparent (id INTEGER PRIMARY KEY);
                 CREATE TABLE parent (id INTEGER PRIMARY KEY, g INTEGER NOT NULL REFERENCES grandparent(id));
                 CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER NOT NULL REFERENCES parent(id), v INTEGER)";
    let (a, b) = (
        "SELECT c.v FROM child c JOIN parent p ON p.id = c.parent_id",
        "SELECT DISTINCT c.v FROM child c JOIN parent p ON p.id = c.parent_id",
    );
    assert_kind!(a, b, chain, "NOT-EQUIVALENT");
    // Two levels of tables neither query names.
    assert_kind!("SELECT v FROM child", "SELECT DISTINCT v FROM child", chain, "NOT-EQUIVALENT");
    // References that come back to where they started end, and a table that references itself is
    // no parent to wait for.
    let cycle = "CREATE TABLE a (id INTEGER PRIMARY KEY, b_id INTEGER, self INTEGER REFERENCES a(id));
                 CREATE TABLE b (id INTEGER PRIMARY KEY, a_id INTEGER REFERENCES a(id));
                 ALTER TABLE a ADD FOREIGN KEY (b_id) REFERENCES b(id);
                 CREATE TABLE child (id INTEGER PRIMARY KEY, a_id INTEGER NOT NULL REFERENCES a(id), v INTEGER)";
    assert_kind!("SELECT v FROM child", "SELECT DISTINCT v FROM child", cycle, "NOT-EQUIVALENT");
    // A constraint the DDL dropped on the way is not followed: `parent` stays out of the instance.
    let dropped = format!("{not_null}; ALTER TABLE child DROP CONSTRAINT child_parent_id_fkey");
    if let Some(o) = outcome("SELECT v FROM child", "SELECT DISTINCT v FROM child", &dropped) {
        match o.verdict {
            Verdict::NotEquivalent(w) => assert!(!w.contains("parent=["), "{w}"),
            v => panic!("{}", v.label()),
        }
    }
}

/// No statement names a table reached only through a foreign key, so what is asked of the tables
/// the statements write is not asked of it: its volatile default weakens no comparison.
#[test]
fn a_referenced_table_is_not_one_the_statements_write() {
    let ddl = "CREATE TABLE parent (id INTEGER PRIMARY KEY, token UUID DEFAULT gen_random_uuid());
               CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent(id), v INTEGER)";
    assert_kind!(
        "INSERT INTO child (id, v) VALUES ($1, 1)",
        "INSERT INTO child (id, v) VALUES ($1, 2)",
        ddl,
        "NOT-EQUIVALENT"
    );
    // With the default on the table written, only the number of rows is compared.
    let own = "CREATE TABLE parent (id INTEGER PRIMARY KEY);
               CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent(id), v INTEGER,
                                   token UUID DEFAULT gen_random_uuid())";
    assert_kind!(
        "INSERT INTO child (id, v) VALUES ($1, 1)",
        "INSERT INTO child (id, v) VALUES ($1, 2)",
        own,
        "NO-COUNTEREXAMPLE"
    );
}

#[test]
fn a_gather_parameter_of_a_type_with_no_domain_is_not_compared() {
    let ddl = r#"create table "s" ("id" INTEGER, "v" POINT NOT NULL)"#;
    if let Some((label, _, _)) = full(
        r#"INSERT INTO "s" ("id", "v") VALUES ($1, $2), ($3, $4)"#,
        r#"INSERT INTO "s" ("id", "v") SELECT * FROM unnest($1::int4[], $2::point[])"#,
        ddl,
    ) {
        assert!(label.starts_with("NOT-COMPARABLE:gather: no value drawn is of type point ($"), "{label}");
    }
}

// -- Literals the queries compare their columns with ---------------------------------------------

#[test]
fn a_boundary_at_a_literal_outside_the_domain_is_refuted() {
    for (ddl, a, b) in [
        ("CREATE TABLE t (c int8 NOT NULL)", "SELECT * FROM t WHERE 334 <= c", "SELECT * FROM t WHERE 334 < c"),
        ("CREATE TABLE t (c1 date)", "SELECT * FROM t WHERE c1 > '2000-01-01'::date", "SELECT * FROM t WHERE c1 >= '2000-01-01'::date"),
        ("CREATE TABLE t (c0 numeric)", "SELECT * FROM t WHERE c0 >= '-820'::numeric", "SELECT * FROM t WHERE c0 > '-820'::numeric"),
        ("CREATE TABLE t (c1 int8)", "SELECT * FROM t WHERE 334 <= c1", "SELECT * FROM t WHERE 335 <= c1"),
        ("CREATE TABLE t (c int8 NOT NULL)", "SELECT * FROM t WHERE c BETWEEN 10 AND 20", "SELECT * FROM t WHERE c > 10 AND c < 20"),
    ] {
        assert_kind!(a, b, ddl, "NOT-EQUIVALENT");
    }
}

#[test]
fn a_special_value_tells_apart_what_no_ordinary_value_does() {
    // Each pair agrees on every value of the small domains and differs at one the special trials
    // draw: an infinite date or timestamp, NaN or an infinity of a numeric or a float, the empty
    // string (#210, #234, #207).
    for (ddl, a, b) in [
        // 'infinity' + 1 is 'infinity'.
        ("CREATE TABLE t (id int PRIMARY KEY, d date)", "SELECT id FROM t WHERE d + 1 > d", "SELECT id FROM t WHERE d IS NOT NULL"),
        // A parameter takes one too: for an infinite $1 the one-day range is empty.
        (
            "CREATE TABLE t (id int PRIMARY KEY, ts timestamp)",
            "SELECT id FROM t WHERE ts::date = $1",
            "SELECT id FROM t WHERE ts >= $1::date AND ts < ($1::date + 1)",
        ),
        ("CREATE TABLE t (id int PRIMARY KEY, d date)", "SELECT id FROM t WHERE d = $1", "SELECT id FROM t WHERE d >= $1 AND d < $1 + 1"),
        // NaN * 0 is NaN, and Infinity + 1 is not above Infinity.
        ("CREATE TABLE t (id int PRIMARY KEY, amt numeric)", "SELECT id FROM t WHERE amt * 0 = 0", "SELECT id FROM t WHERE amt IS NOT NULL"),
        ("CREATE TABLE t (id int PRIMARY KEY, amt numeric)", "SELECT id FROM t WHERE amt + 1 > amt", "SELECT id FROM t WHERE amt IS NOT NULL"),
        // A numeric(p, s) holds NaN, and no infinity.
        ("CREATE TABLE t (id int PRIMARY KEY, amt numeric(10,2))", "SELECT id FROM t WHERE amt * 0 = 0", "SELECT id FROM t WHERE amt IS NOT NULL"),
        ("CREATE TABLE t (id int PRIMARY KEY, f float8)", "SELECT id FROM t WHERE f - f = 0", "SELECT id FROM t WHERE f IS NOT NULL"),
        ("CREATE TABLE t (id int PRIMARY KEY, c text)", "SELECT id FROM t WHERE length(c) = 0", "SELECT id FROM t WHERE false"),
    ] {
        assert_kind!(a, b, ddl, "NOT-EQUIVALENT");
    }
}

#[test]
fn a_special_value_refutes_nothing_equivalent() {
    for (ddl, a, b) in [
        // The infinities are ordered like any other value, and NaN is above every one and equal to itself.
        ("CREATE TABLE t (id int PRIMARY KEY, d date)", "SELECT id FROM t WHERE NOT (d < $1)", "SELECT id FROM t WHERE d >= $1"),
        ("CREATE TABLE t (id int PRIMARY KEY, amt numeric)", "SELECT id FROM t WHERE NOT (amt < 1)", "SELECT id FROM t WHERE amt >= 1"),
        ("CREATE TABLE t (id int PRIMARY KEY, amt numeric)", "SELECT id FROM t WHERE amt = amt", "SELECT id FROM t WHERE amt IS NOT NULL"),
        // A numeric(p, s) column holds no infinity: Postgres refuses the row, and the generator
        // draws none.
        ("CREATE TABLE t (id int PRIMARY KEY, amt numeric(10,2))", "SELECT id FROM t WHERE amt + 1 > amt OR amt = 'NaN'", "SELECT id FROM t WHERE amt IS NOT NULL"),
        // A row a CHECK refuses is in no instance: NaN is above 100, and -Infinity below 0.
        (
            "CREATE TABLE t (id int PRIMARY KEY, amt numeric CHECK (amt >= 0 AND amt < 100))",
            "SELECT id FROM t WHERE amt * 0 = 0",
            "SELECT id FROM t WHERE amt IS NOT NULL",
        ),
        // A parameter of a type the generator only stands in for takes none: `money` is drawn as
        // a number and holds no NaN.
        ("CREATE TABLE t (id int PRIMARY KEY, m money)", "SELECT id FROM t WHERE m = $1", "SELECT id FROM t WHERE $1 = m"),
        ("CREATE TABLE t (id int PRIMARY KEY, c text)", "SELECT id FROM t WHERE c = ''", "SELECT id FROM t WHERE length(c) = 0"),
    ] {
        assert_kind!(a, b, ddl, "NO-COUNTEREXAMPLE");
    }
}

#[test]
fn a_special_trial_that_raises_is_not_reported() {
    // `'infinity'::date - 'infinity'::date` raises. The two agree wherever the first runs, and the
    // run says so, with no partial verdict for the trials that raised.
    let (ddl, a, b) = ("CREATE TABLE t (id int PRIMARY KEY, d date)", "SELECT id FROM t WHERE d - d = 0", "SELECT id FROM t WHERE d IS NOT NULL");
    if let Some(o) = outcome(a, b, ddl) {
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert!(o.verdict.partial().is_none(), "{:?}", o.verdict.partial());
    }
}

/// Four filters on one table, three of them equalities with a parameter.
const FILTERED: &str = "CREATE TABLE t (id int PRIMARY KEY, tenant text, status text, kind text, created_at timestamp)";

#[test]
fn parameters_bound_to_one_row_reach_a_row_several_filters_must_select() {
    // #296. The two differ only at an infinite `$4` and a row that holds `infinity` and is also the
    // row `$1`, `$2` and `$3` select. Drawn one by one the four seldom agree on a row: at the default
    // seed and trials no trial found it. Bound to one row's values they do.
    assert_kind!(
        "SELECT id FROM t WHERE tenant = $1 AND status = $2 AND kind = $3 AND created_at::date = $4",
        "SELECT id FROM t WHERE tenant = $1 AND status = $2 AND kind = $3 \
         AND (created_at >= $4::date AND created_at < ($4::date + 1))",
        FILTERED,
        "NOT-EQUIVALENT"
    );
}

#[test]
fn parameters_are_bound_whatever_the_spelling_of_the_columns() {
    // #301's review. The same pair with every name quoted, as an ORM or pg_dump writes it, and
    // with every column qualified by a quoted alias. The parameters are linked to their columns
    // off the parsed statements, where a pattern over the text read neither.
    for (a, b) in [
        (
            r#"SELECT "id" FROM "t" WHERE "tenant" = $1 AND "status" = $2 AND "kind" = $3 AND "created_at"::date = $4"#,
            r#"SELECT "id" FROM "t" WHERE "tenant" = $1 AND "status" = $2 AND "kind" = $3
               AND ("created_at" >= $4::date AND "created_at" < ($4::date + 1))"#,
        ),
        (
            r#"SELECT "x"."id" FROM "t" AS "x" WHERE "x"."tenant" = $1 AND "x"."status" = $2 AND "x"."kind" = $3
               AND "x"."created_at"::date = $4"#,
            r#"SELECT "x"."id" FROM "t" AS "x" WHERE "x"."tenant" = $1 AND "x"."status" = $2 AND "x"."kind" = $3
               AND ("x"."created_at" >= $4::date AND "x"."created_at" < ($4::date + 1))"#,
        ),
    ] {
        assert_kind!(a, b, FILTERED, "NOT-EQUIVALENT");
    }
}

#[test]
fn a_parameter_is_bound_through_a_cast_of_its_column() {
    // `$4` meets `created_at` only under a cast, on both sides. Postgres makes it a `date`, which
    // reads the timestamp the row holds, so it is bound from the row with the other three, and the
    // column takes its special values in the row trials. The two differ at an infinite date:
    // `infinity + 1` is `infinity`, which nothing is below.
    assert_kind!(
        "SELECT id FROM t WHERE tenant = $1 AND status = $2 AND kind = $3 AND created_at::date = $4",
        "SELECT id FROM t WHERE tenant = $1 AND status = $2 AND kind = $3 \
         AND created_at::date >= $4 AND created_at::date < $4 + 1",
        FILTERED,
        "NOT-EQUIVALENT"
    );
}


#[test]
fn parameters_bound_to_one_row_refute_nothing_equivalent() {
    for (ddl, a, b) in [
        (
            FILTERED,
            "SELECT id FROM t WHERE tenant = $1 AND status = $2 AND kind = $3 AND created_at >= $4",
            "SELECT id FROM t WHERE kind = $3 AND NOT (created_at < $4) AND status = $2 AND tenant = $1",
        ),
        // A date parameter takes the row's timestamp, which it reads as that timestamp's date:
        // through a cast of the column, and compared with the column itself.
        (
            FILTERED,
            "SELECT id FROM t WHERE tenant = $1 AND status = $2 AND created_at::date = $3",
            "SELECT id FROM t WHERE tenant = $1 AND status = $2 AND created_at::date >= $3 AND created_at::date <= $3",
        ),
        (
            FILTERED,
            "SELECT id FROM t WHERE tenant = $1 AND status = $2 AND created_at >= $3::date",
            "SELECT id FROM t WHERE status = $2 AND tenant = $1 AND NOT (created_at < $3::date)",
        ),
        // A range over one column: the bound that holds of the row's own value is bound from it.
        (
            FILTERED,
            "SELECT id FROM t WHERE tenant = $1 AND created_at >= $2 AND created_at < $3",
            "SELECT id FROM t WHERE tenant = $1 AND NOT (created_at < $2) AND $3 > created_at",
        ),
        // Quoted and qualified names.
        (
            FILTERED,
            r#"SELECT "x"."id" FROM "t" "x" WHERE "x"."tenant" = $1 AND "x"."status" = $2 AND "x"."kind" = $3"#,
            r#"SELECT "id" FROM "t" WHERE "kind" = $3 AND "status" = $2 AND "tenant" = $1"#,
        ),
        // One column alone, which no row trial is run for.
        (
            FILTERED,
            "SELECT id FROM t WHERE created_at >= $1 AND created_at < $2",
            "SELECT id FROM t WHERE NOT (created_at < $1) AND created_at < $2",
        ),
        // An array parameter takes the row's value as an element.
        (
            FILTERED,
            "SELECT id FROM t WHERE tenant = $1 AND status = ANY($2) AND kind = $3",
            "SELECT id FROM t WHERE kind = $3 AND tenant = $1 AND status = ANY($2)",
        ),
        // Two tables, each with parameters of its own: each takes a row of its own table.
        (
            "CREATE TABLE o (id int PRIMARY KEY, tenant text, status text); \
             CREATE TABLE l (lid int PRIMARY KEY, o_id int, kind text, qty int)",
            "SELECT l.lid FROM o JOIN l ON l.o_id = o.id WHERE o.tenant = $1 AND o.status = $2 AND l.kind = $3 AND l.qty = $4",
            "SELECT l.lid FROM l JOIN o ON o.id = l.o_id WHERE l.qty = $4 AND l.kind = $3 AND o.status = $2 AND o.tenant = $1",
        ),
    ] {
        assert_kind!(a, b, ddl, "NO-COUNTEREXAMPLE");
    }
}

#[test]
fn a_row_trial_that_raises_is_not_reported() {
    // A row trial gives `d` an infinite value and binds `$2` to it, and `d - d` then raises. The two
    // agree wherever the first runs, and the run says so, with no partial verdict.
    let ddl = "CREATE TABLE t (id int PRIMARY KEY, tenant text, d date)";
    let a = "SELECT id FROM t WHERE tenant = $1 AND d = $2 AND d - d = 0";
    let b = "SELECT id FROM t WHERE tenant = $1 AND d = $2 AND d IS NOT NULL";
    if let Some(o) = outcome(a, b, ddl) {
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert!(o.verdict.partial().is_none(), "{:?}", o.verdict.partial());
    }
}

#[test]
fn a_special_trial_that_does_not_end_is_not_an_error() {
    // The recursion stops at the largest date, and never once that date is infinity, where
    // `d + 1` is `d`. The statement is cancelled at its time limit, which ends the special trials
    // and is no verdict on the pair: the ordinary trials ran.
    let ddl = "CREATE TABLE t (id int PRIMARY KEY, d date NOT NULL)";
    let q = |step: &str| {
        format!(
            "WITH RECURSIVE s(d) AS (SELECT min(d) FROM t UNION ALL SELECT {step} FROM s WHERE d < (SELECT max(d) FROM t)) \
             SELECT count(*) FROM s"
        )
    };
    assert_kind!(&q("d + 1"), &q("1 + d"), ddl, "NO-COUNTEREXAMPLE");
}

// -- Values the small domains leave out, and types they have none for (issue #329) ---------------
//
// Each non-equivalent pair here agrees on every trial but the extended ones: on every value of the
// small domains, or over a table Postgres accepted no drawn row of. Its counterexample shows the
// value that tells the two apart.

/// The pair's counterexample, or `None` when no Postgres is there to ask.
fn refuted(a: &str, b: &str, ddl: &str) -> Option<String> {
    match outcome(a, b, ddl)?.verdict {
        Verdict::NotEquivalent(w) => Some(w),
        v => panic!("no counterexample: {}\n  A: {a}\n  B: {b}", v.label()),
    }
}

const MOOD: &str = "CREATE TYPE mood AS ENUM ('sad', 'ok')";

#[test]
fn a_negative_or_a_two_digit_integer_tells_apart_what_no_ordinary_value_does() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)";
    // `abs(a)` is `a` on 0, 1 and 2.
    if let Some(w) = refuted("SELECT id, a FROM t", "SELECT id, abs(a) FROM t", ddl) {
        assert!(w.contains("'-1'") || w.contains("'-2'") || w.contains("'-10'"), "{w}");
    }
    // As text, 10 is below 2, and no integer of one digit is ordered otherwise than as a number.
    if let Some(w) = refuted("SELECT id FROM t WHERE a::text < '2'", "SELECT id FROM t WHERE a < 2", ddl) {
        assert!(w.contains(",'10')"), "{w}");
    }
    // A parameter takes one too: `abs($1)` is `$1` on 0, 1 and 2.
    if let Some(w) = refuted("SELECT id FROM t WHERE a >= $1", "SELECT id FROM t WHERE a >= abs($1)", ddl) {
        assert!(w.contains("$1='-"), "{w}");
    }
}

#[test]
fn a_fraction_tells_apart_what_no_ordinary_value_does() {
    // `round(x)` is `x` on 0, 1 and 2, and on -1.
    for ty in ["NUMERIC", "NUMERIC(10,2)", "DOUBLE PRECISION", "REAL"] {
        let ddl = format!("CREATE TABLE t (id INTEGER PRIMARY KEY, x {ty})");
        if let Some(w) = refuted("SELECT id, x FROM t", "SELECT id, round(x) FROM t", &ddl) {
            assert!(w.contains("0.5'") || w.contains("'1.5'"), "{ty}: {w}");
        }
    }
}

#[test]
fn a_longer_or_an_upper_case_string_tells_apart_what_no_ordinary_value_does() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT)";
    if let Some(w) = refuted("SELECT id, a FROM t", "SELECT id, left(a, 1) FROM t", ddl) {
        assert!(w.contains("'ab'") || w.contains("'ba'") || w.contains("'abc'"), "{w}");
    }
    if let Some(w) = refuted("SELECT id, a FROM t", "SELECT id, lower(a) FROM t", ddl) {
        assert!(w.contains("'A'"), "{w}");
    }
    // A `varchar(1)` holds none of the longer ones, and still the upper-case one.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a VARCHAR(1))";
    if let Some(w) = refuted("SELECT id, a FROM t", "SELECT id, lower(a) FROM t", ddl) {
        assert!(w.contains("'A'"), "{w}");
    }
}

#[test]
fn a_range_column_holds_ranges() {
    // Drawn as an integer, every range was rejected, and the column held NULL alone. `upper(r)` is
    // NULL for a range with no upper bound and for the empty one.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, r INT4RANGE)";
    let (a, b) = ("SELECT id FROM t WHERE upper(r) IS NULL", "SELECT id FROM t WHERE r IS NULL");
    if let Some(w) = refuted(a, b, ddl) {
        assert!(w.contains("'[0,)'") || w.contains("'empty'") || w.contains("'(,)'"), "{w}");
    }
    // Over a date and a timestamp as well, and a multirange.
    for ty in ["DATERANGE", "TSRANGE", "TSTZRANGE", "NUMRANGE", "INT8RANGE"] {
        let ddl = format!("CREATE TABLE t (id INTEGER PRIMARY KEY, r {ty})");
        assert_kind!(a, b, &ddl, "NOT-EQUIVALENT");
    }
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, r INT4MULTIRANGE)";
    if let Some(w) = refuted("SELECT id FROM t WHERE isempty(r)", "SELECT id FROM t WHERE false", ddl) {
        assert!(w.contains("'{}'"), "{w}");
    }
}

#[test]
fn a_bit_string_column_holds_bit_strings() {
    // Drawn as a string, every row was rejected, and the table was empty on every trial.
    // `~b # B'1000'` keeps the first bit of `b` and flips the other three.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, b BIT(4) NOT NULL)";
    if let Some(w) = refuted("SELECT b FROM t", "SELECT ~b # B'1000' FROM t", ddl) {
        assert!(w.contains("'0000'") || w.contains("'1111'") || w.contains("'1010'"), "{w}");
    }
    // A `bit varying` reads the `b` drawn for it as the empty bit string, and held that alone.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, b BIT VARYING(8) NOT NULL)";
    if let Some(w) = refuted("SELECT id FROM t", "SELECT id FROM t WHERE length(b) = 0", ddl) {
        assert!(w.contains(",'1')") || w.contains(",'10')"), "{w}");
    }
}

#[test]
fn an_enum_column_holds_its_labels() {
    let ddl = format!("{MOOD}; CREATE TABLE t (id INTEGER PRIMARY KEY, m mood NOT NULL)");
    if let Some(w) = refuted("SELECT id FROM t", "SELECT id FROM t WHERE m = 'sad'", &ddl) {
        assert!(w.contains("'ok'"), "{w}");
    }
}

#[test]
fn a_composite_column_holds_rows() {
    // A row with one field NULL is neither NULL nor NOT NULL.
    let ddl = "CREATE TYPE pt AS (x INTEGER, y INTEGER); CREATE TABLE t (id INTEGER PRIMARY KEY, c pt)";
    if let Some(w) = refuted("SELECT id FROM t WHERE c IS NOT NULL", "SELECT id FROM t WHERE NOT (c IS NULL)", ddl) {
        assert!(w.contains("'(,0)'"), "{w}");
    }
}

#[test]
fn a_domain_or_an_array_takes_what_its_type_is_made_of_takes() {
    // A domain over an enum, which has no `=` of its own, and an array of an enum, which was drawn
    // as `{"a"}`.
    let ddl = format!("{MOOD}; CREATE DOMAIN feeling AS mood; CREATE TABLE t (id INTEGER PRIMARY KEY, m feeling NOT NULL)");
    assert_kind!("SELECT id FROM t", "SELECT id FROM t WHERE m::mood = 'sad'", &ddl, "NOT-EQUIVALENT");
    let ddl = format!("{MOOD}; CREATE TABLE t (id INTEGER PRIMARY KEY, ms mood[] NOT NULL)");
    if let Some(w) = refuted("SELECT id FROM t", "SELECT id FROM t WHERE 'sad' = ANY(ms)", &ddl) {
        assert!(w.contains(r#"'{"ok"}'"#) || w.contains(r#"'{"ok","ok"}'"#) || w.contains(r#"'{"ok","ok","ok"}'"#), "{w}");
    }
    // An integer array takes negative elements, and a domain over an integer what its check admits.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, xs INTEGER[] NOT NULL)";
    assert_kind!("SELECT id FROM t", "SELECT id FROM t WHERE xs[1] >= 0", ddl, "NOT-EQUIVALENT");
    let ddl = "CREATE DOMAIN amount AS integer CHECK (VALUE <> -1); CREATE TABLE t (id INTEGER PRIMARY KEY, a amount)";
    if let Some(w) = refuted("SELECT id, a FROM t", "SELECT id, abs(a) FROM t", ddl) {
        assert!((w.contains(",'-2')") || w.contains(",'-10')")) && !w.contains(",'-1')"), "{w}");
    }
}

#[test]
fn an_extended_value_refutes_nothing_equivalent() {
    let int = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)";
    let pt = "CREATE TYPE pt AS (x INTEGER, y INTEGER); CREATE TABLE t (id INTEGER PRIMARY KEY, c pt)";
    let mood = format!("{MOOD}; CREATE TABLE t (id INTEGER PRIMARY KEY, m mood NOT NULL)");
    for (ddl, a, b) in [
        (int, "SELECT id, a FROM t", "SELECT id, a + 0 FROM t"),
        (int, "SELECT id FROM t WHERE NOT (a < $1)", "SELECT id FROM t WHERE a >= $1"),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, x NUMERIC)", "SELECT id, x FROM t", "SELECT id, x + 0 FROM t"),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, x REAL)", "SELECT sum(x) FROM t", "SELECT sum(x + 0) FROM t"),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT)", "SELECT id, a FROM t", "SELECT id, a || '' FROM t"),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT)", "SELECT id FROM t WHERE a = $1", "SELECT id FROM t WHERE $1 = a"),
        (
            "CREATE TABLE t (id INTEGER PRIMARY KEY, r INT4RANGE)",
            "SELECT id FROM t WHERE r IS NOT NULL",
            "SELECT id FROM t WHERE NOT (r IS NULL)",
        ),
        // `upper(r)` is NULL for no range, for one with no upper bound and for the empty one.
        (
            "CREATE TABLE t (id INTEGER PRIMARY KEY, r INT4RANGE)",
            "SELECT id FROM t WHERE upper(r) IS NULL",
            "SELECT id FROM t WHERE r IS NULL OR upper_inf(r) OR isempty(r)",
        ),
        ("CREATE TABLE t (id INTEGER PRIMARY KEY, b BIT(4) NOT NULL)", "SELECT b FROM t", "SELECT ~(~b) FROM t"),
        // An enum's labels are ordered as they were declared.
        (mood.as_str(), "SELECT id FROM t WHERE m = 'sad'", "SELECT id FROM t WHERE m < 'ok'"),
        // A field is a scalar, of which `IS NULL` and `IS NOT NULL` are each other's negation.
        (pt, "SELECT id FROM t WHERE (c).x IS NULL", "SELECT id FROM t WHERE NOT ((c).x IS NOT NULL)"),
    ] {
        let Some(o) = outcome(a, b, ddl) else { return };
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}\n  A: {a}\n  B: {b}", o.verdict);
        assert!(o.verdict.partial().is_none(), "{:?}", o.verdict.partial());
        // The pair was given extended trials, and every trial it was given ran.
        assert_eq!(o.timing.extended_trials, CFG.trials / 4, "\n  A: {a}\n  B: {b}");
        let given = o.timing.trials + o.timing.row_trials + o.timing.extended_trials + o.timing.null_trials;
        assert_eq!(o.timing.trial_ms.len(), given, "\n  A: {a}\n  B: {b}");
    }
}

#[test]
fn an_extended_trial_that_raises_is_not_reported() {
    // `1 / (a + 1)` divides by zero at -1. The two agree wherever the first runs, and the run says
    // so, with no partial verdict for the trials that raised.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)";
    if let Some(o) = outcome("SELECT id, 1 / (a + 1) FROM t", "SELECT id, 1 / (1 + a) FROM t", ddl) {
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert!(o.verdict.partial().is_none(), "{:?}", o.verdict.partial());
    }
    // Where every trial before them raised, the extended trials are not run, and the pair's
    // verdict is that error, as it was. No ordinary value is below zero, so each of those trials
    // divides by a count of zero; a negative one is, and the two sides differ where they run.
    assert_kind!(
        "SELECT 1 / count(*) FROM t WHERE abs(a) > a",
        "SELECT 2 / count(*) FROM t WHERE abs(a) > a",
        ddl,
        "ERROR"
    );
}

#[test]
fn an_extended_trial_that_does_not_end_is_not_an_error() {
    // Each row counts a thousand million times what it holds above 2: nothing for an ordinary
    // value, and eight thousand million rows for 10, which do not finish in time. The statement
    // is cancelled at its time limit, which ends the extended trials and is no verdict on the pair.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)";
    if let Some(o) = outcome(
        "SELECT count(*) FROM (SELECT generate_series(1, (a - 2) * 1000000000::bigint) FROM t) AS s",
        "SELECT coalesce(sum(greatest(a - 2, 0)) * 1000000000, 0) FROM t",
        ddl,
    ) {
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert!(o.verdict.partial().is_none(), "{:?}", o.verdict.partial());
    }
}

#[test]
fn a_pair_with_no_extended_value_runs_the_trials_it_ran_without() {
    // A boolean and a uuid have none: every trial is one the pair ran before there were any.
    let ddl = "CREATE TABLE t (id UUID PRIMARY KEY, b BOOLEAN)";
    if let Some(o) = outcome("SELECT id FROM t WHERE b", "SELECT id FROM t WHERE b IS TRUE", ddl) {
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert_eq!(o.timing.extended_trials, 0);
        assert_eq!(o.timing.trial_ms.len(), CFG.total_trials());
    }
    // An integer column has some, and its pair runs them after the trials it ran before, which
    // are counted as they were.
    let ddl = "CREATE TABLE t (id UUID PRIMARY KEY, a INTEGER)";
    if let Some(o) = outcome("SELECT id FROM t WHERE a > 0", "SELECT id FROM t WHERE a >= 1", ddl) {
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert_eq!(o.timing.extended_trials, CFG.trials / 4);
        assert_eq!(o.timing.trials, CFG.total_trials() + CFG.trials / 4);
        assert_eq!(o.timing.trial_ms.len(), o.timing.trials + o.timing.extended_trials);
    }
}

// -- A parameter bound to NULL ------------------------------------------------------------------

/// Issue #382. Each pair differs when `$1` is NULL and under no other binding, and no trial bound
/// a parameter to NULL: every draw for one was of a value. A last block of trials now binds one
/// parameter to NULL, the parameters in turn.
#[test]
fn a_pair_that_differs_only_under_a_null_parameter_is_refuted() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)";
    for (a, b) in [
        // The optional filter.
        ("SELECT id FROM t WHERE a = $1", "SELECT id FROM t WHERE ($1::int IS NULL OR a = $1)"),
        // A comparison that reads NULL as a value.
        ("SELECT id FROM t WHERE a = $1", "SELECT id FROM t WHERE a IS NOT DISTINCT FROM $1"),
        // A count of the parameter.
        ("SELECT COUNT($1::int) FROM t", "SELECT COUNT(*) FROM t"),
        // An array parameter is NULL as a whole: `= ANY` of it is NULL, and its `unnest` no row.
        (
            "SELECT id FROM t WHERE NOT (a = ANY($1::int[]))",
            "SELECT id FROM t WHERE a NOT IN (SELECT unnest($1::int[]))",
        ),
    ] {
        let Some(o) = outcome(a, b, ddl) else { return };
        assert_eq!(o.timing.null_trials, CFG.trials / 4, "\n  A: {a}\n  B: {b}");
        match o.verdict {
            Verdict::NotEquivalent(w) => assert!(w.contains("$1=NULL"), "{w}\n  A: {a}\n  B: {b}"),
            v => panic!("{}\n  A: {a}\n  B: {b}", v.label()),
        }
    }
    // A guard on the parameter, in a statement that writes. One parameter is NULL at a time: the
    // row is found by a `$2` that holds a value.
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER NOT NULL DEFAULT 0, note TEXT)";
    let (a, b) = ("UPDATE t SET note = $1 WHERE id = $2", "UPDATE t SET note = $1 WHERE id = $2 AND $1 IS NOT NULL");
    if let Some(o) = outcome(a, b, ddl) {
        match o.verdict {
            Verdict::NotEquivalent(w) => assert!(w.contains("$1=NULL") && !w.contains("$2=NULL"), "{w}"),
            v => panic!("{}", v.label()),
        }
    }
}

#[test]
fn a_pair_that_agrees_under_a_null_parameter_is_given_the_trials_and_not_refuted() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)";
    for (a, b) in [
        ("SELECT id FROM t WHERE a = $1", "SELECT id FROM t WHERE $1 = a"),
        ("SELECT id FROM t WHERE a = $1 OR a = $2", "SELECT id FROM t WHERE a IN ($1, $2)"),
        // The optional filter, written two ways.
        (
            "SELECT id FROM t WHERE ($1::int IS NULL OR a = $1)",
            "SELECT id FROM t WHERE CASE WHEN $1::int IS NULL THEN true ELSE a = $1 END",
        ),
        // In a filter, NULL and FALSE select alike: `= ANY` of a NULL array, and `IN` of no row.
        ("SELECT id FROM t WHERE a = ANY($1::int[])", "SELECT id FROM t WHERE a IN (SELECT unnest($1::int[]))"),
    ] {
        let Some(o) = outcome(a, b, ddl) else { return };
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}\n  A: {a}\n  B: {b}", o.verdict);
        assert!(o.verdict.partial().is_none(), "{:?}", o.verdict.partial());
        assert_eq!(o.timing.null_trials, CFG.trials / 4, "\n  A: {a}\n  B: {b}");
        // Every trial the pair was given ran or was skipped with its time taken, and the NULL
        // trials are none of the ones it is said to agree on.
        let given = o.timing.trials + o.timing.row_trials + o.timing.extended_trials + o.timing.null_trials;
        assert_eq!(o.timing.trial_ms.len(), given, "\n  A: {a}\n  B: {b}");
    }
    // A key bound to NULL is refused by both statements. A NULL trial that raises says nothing of
    // the pair, and what it raises is not the error the run reports: that is still the one an
    // ordinary trial raised, over as many trials as ran before.
    let (a, b) = ("INSERT INTO t (id, a) VALUES ($1, 1)", "INSERT INTO t (id, a) VALUES ($1, 2 - 1)");
    if let Some(o) = outcome(a, b, ddl) {
        assert_eq!(o.timing.null_trials, CFG.trials / 4);
        match o.verdict.partial() {
            Some((ok, err)) => {
                assert!(err.contains("duplicate key") && !err.contains("null value"), "{err}");
                assert!(ok <= o.timing.trials, "{ok}");
            }
            None => panic!("{:?}", o.verdict),
        }
    }
}

#[test]
fn a_parameter_is_bound_to_null_only_where_the_null_can_be_typed_and_is_no_count() {
    let ddl = "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER)";
    // No parameter: the trials the pair ran before there were any of these.
    if let Some(o) = outcome("SELECT id FROM t WHERE a > 0", "SELECT id FROM t WHERE a >= 1", ddl) {
        assert_eq!(o.timing.null_trials, 0);
    }
    // A parameter that counts rows keeps its count.
    if let Some(o) = outcome("SELECT id FROM t ORDER BY id LIMIT $1", "SELECT id FROM t ORDER BY id LIMIT $1 OFFSET 0", ddl)
    {
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert_eq!(o.timing.null_trials, 0);
    }
    // The gather rule reads a NULL cell itself.
    let s = r#"CREATE TABLE "s" ("id" INTEGER PRIMARY KEY, "name" TEXT)"#;
    if let Some(o) = outcome(
        r#"INSERT INTO "s" ("id", "name") VALUES ($1, $2), ($3, $4)"#,
        r#"INSERT INTO "s" ("id", "name") SELECT * FROM unnest($1::int[], $2::text[])"#,
        s,
    ) {
        assert_eq!(o.timing.null_trials, 0, "{:?}", o.verdict);
    }
}

#[test]
fn a_literal_held_against_an_expression_of_a_column_is_drawn_into_it() {
    // Each pair differs only at a row that holds a literal the pair never compares the bare column
    // with: it is compared with an expression of the column, a `CASE` holds its operand against
    // it, or it is behind a cast or arithmetic that makes another value of it (#207).
    for (ddl, a, b) in [
        ("CREATE TABLE t (c int4)", "SELECT * FROM t WHERE coalesce(c, 0) <= -2", "SELECT * FROM t WHERE coalesce(c, 0) < -2"),
        ("CREATE TABLE t (c date)", "SELECT * FROM t WHERE (CASE c WHEN '2001-01-13'::date THEN 1 END) = 1", "SELECT * FROM t WHERE false"),
        ("CREATE TABLE t (c int4)", "SELECT * FROM t WHERE NOT ((CASE WHEN false THEN 0 ELSE c END) > -2)", "SELECT * FROM t WHERE false"),
        ("CREATE TABLE t (c int4)", "SELECT * FROM t WHERE c + 0 <= -2", "SELECT * FROM t WHERE false"),
        // The cast is 0, which the text inside it is not; the row c = -1 is below it.
        ("CREATE TABLE t (c int8)", "SELECT * FROM t WHERE c < CAST('-1.7305e-12'::float8 AS int8)", "SELECT * FROM t WHERE false"),
        // The cast is '1.7976931348623157e+308', and the text inside it sorts above that. The
        // check keeps the empty string out, which would tell the two apart by itself.
        (
            "CREATE TABLE t (c text NOT NULL CHECK (c <> ''))",
            "SELECT * FROM t WHERE CAST('1.7976931348623157e308'::float8 AS text) >= c",
            "SELECT * FROM t WHERE false",
        ),
        // Arithmetic over literals has no literal to read at all.
        ("CREATE TABLE t (c int4)", "SELECT * FROM t WHERE c <= 300 + 34", "SELECT * FROM t WHERE c < 300 + 34"),
    ] {
        assert_kind!(a, b, ddl, "NOT-EQUIVALENT");
    }
}

#[test]
fn a_literal_held_against_an_expression_refutes_nothing_equivalent() {
    for (ddl, a, b) in [
        // No value of c puts abs(c) at -2.
        ("CREATE TABLE t (c int4)", "SELECT * FROM t WHERE abs(c) <= -2", "SELECT * FROM t WHERE abs(c) < -2"),
        ("CREATE TABLE t (c int4)", "SELECT * FROM t WHERE coalesce(c, 0) <= -2", "SELECT * FROM t WHERE coalesce(c, 0) < -1"),
        ("CREATE TABLE t (c int8)", "SELECT * FROM t WHERE c < CAST('-1.7305e-12'::float8 AS int8)", "SELECT * FROM t WHERE c < 0"),
        // 2020 is no timestamp, and is not drawn into the column under EXTRACT.
        (
            "CREATE TABLE t (id int PRIMARY KEY, ts timestamp NOT NULL)",
            "SELECT id FROM t WHERE EXTRACT(year FROM ts) = 2020",
            "SELECT id FROM t WHERE 2020 = EXTRACT(year FROM ts)",
        ),
    ] {
        assert_kind!(a, b, ddl, "NO-COUNTEREXAMPLE");
    }
    // A constant that raises is no value to draw, and the two sides raise alike.
    let (a, b) = ("SELECT * FROM t WHERE c = CAST('x' AS int4)", "SELECT * FROM t WHERE CAST('x' AS int4) = c");
    if let Some(got) = kind(a, b, "CREATE TABLE t (c int4)") {
        assert_ne!(got, "NOT-EQUIVALENT");
    }
}

#[test]
fn a_literal_drawn_into_a_column_refutes_nothing_equivalent() {
    for (ddl, a, b) in [
        ("CREATE TABLE t (c int4 NOT NULL)", "SELECT * FROM t WHERE c < 334", "SELECT * FROM t WHERE c <= 333"),
        ("CREATE TABLE t (c int4 NOT NULL)", "SELECT * FROM t WHERE c > 2.5", "SELECT * FROM t WHERE c >= 3"),
        // The neighbour past the check is a row Postgres rejects.
        ("CREATE TABLE t (c int4 NOT NULL CHECK (c < 100))", "SELECT * FROM t WHERE c >= 100", "SELECT * FROM t WHERE false"),
        ("CREATE TABLE t (c smallint NOT NULL)", "SELECT * FROM t WHERE c <= 32767", "SELECT * FROM t"),
    ] {
        assert_kind!(a, b, ddl, "NO-COUNTEREXAMPLE");
    }
}

/// Issue #433. PostgreSQL 16 and 17 take a grouping column that the `WHERE` holds to one value for
/// that value in the rows a grouping set leaves it out of, where it is NULL: `DISTINCT` drops
/// the NULL row, and an `ORDER BY` under a `LIMIT` sorts without the column. Their rows refuted
/// the first two pairs, which are equivalent, and which 18 agrees on. Such a level gets no verdict;
/// the same queries with nothing to pin the column, or with nothing that reads the grouped rows
/// by value at their level, are compared as before.
#[test]
fn a_grouping_column_postgres_17_misreads_is_not_compared() {
    let ddl = r#"create table "t" ("a" INTEGER NOT NULL, "b" INTEGER)"#;
    for (a, b) in [
        (
            r#"SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a")"#,
            r#"SELECT DISTINCT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a")"#,
        ),
        (
            r#"SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY ROLLUP ("a") ORDER BY "a" NULLS FIRST LIMIT 1"#,
            r#"SELECT "a" FROM (SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY ROLLUP ("a")) AS "s" ORDER BY "a" NULLS FIRST LIMIT 1"#,
        ),
    ] {
        assert_kind!(a, b, ddl, "NOT-COMPARABLE");
        assert_kind!(b, a, ddl, "NOT-COMPARABLE");
    }
    for (a, b) in [
        // No `WHERE`: over a column that is never NULL the total's row is the only NULL one.
        (r#"SELECT "a" FROM "t" GROUP BY CUBE ("a")"#, r#"SELECT DISTINCT "a" FROM "t" GROUP BY CUBE ("a")"#),
        // No reader at the level of the grouping sets: the rows are 17's and 18's alike.
        (
            r#"SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a")"#,
            r#"SELECT "a" FROM "t" WHERE 7 = "a" GROUP BY CUBE ("a")"#,
        ),
        (
            r#"SELECT DISTINCT "a" FROM (SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a")) AS "s""#,
            r#"SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a")"#,
        ),
    ] {
        assert_kind!(a, b, ddl, "NO-COUNTEREXAMPLE");
    }
    // And a difference there is still found.
    assert_kind!(
        r#"SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY CUBE ("a")"#,
        r#"SELECT "a" FROM "t" WHERE "a" = 7 GROUP BY "a""#,
        ddl,
        "NOT-EQUIVALENT"
    );
}

// -- The order of the rows (#474) ---------------------------------------------------------------

/// The pair as `sqleq-fuzz` runs it: the two lists read by the columns the frontend finds each
/// query to sort by. With the finding, and `None` when no Postgres is there to ask.
fn sorted_as_found(a: &str, b: &str, ddl: &str) -> Option<(Verdict, Option<sqleq::Orderings>)> {
    let found = sqleq::pair_orderings(&format!("{ddl};\n{a};\n{b};"), sqleq::Dialect::Postgres);
    let unsorted = [None, None];
    let sort = found.as_ref().map_or(&unsorted, |found| &found.sorted);
    let server = server()?;
    let mut client = server.worker(0).expect("connect");
    Some((test_pair_pg_sorted(&mut client, a, b, ddl, CFG, sort).verdict, found))
}

/// The pair's label with the two lists read by the columns given, `a`'s then `b`'s, from 0.
fn sorted_by(a: &str, b: &str, ddl: &str, columns: [Option<&[usize]>; 2], width: usize) -> Option<String> {
    let keys = |c: Option<&[usize]>| c.map(|c| sqleq::SortKeys { columns: c.to_vec(), width });
    let server = server()?;
    let mut client = server.worker(0).expect("connect");
    let o = test_pair_pg_sorted(&mut client, a, b, ddl, CFG, &[keys(columns[0]), keys(columns[1])]);
    Some(o.verdict.label().split(':').next().unwrap_or_default().to_string())
}

/// Two queries that return the same rows as two lists are told apart, with the instance: two
/// orderings, and an ordering on one side only. Without the columns the engine compares the rows
/// alone, as before.
#[test]
fn the_same_rows_in_another_order_are_a_counterexample_of_their_own() {
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL, b INT)";
    for (a, b, order) in [
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a DESC", sqleq::Unordered::Differs),
        ("SELECT a, b FROM t ORDER BY a, b", "SELECT a, b FROM t ORDER BY b, a", sqleq::Unordered::Differs),
        ("SELECT a, b FROM t ORDER BY b NULLS FIRST", "SELECT a, b FROM t ORDER BY b", sqleq::Unordered::Differs),
        ("SELECT id, a FROM t ORDER BY a", "SELECT id, a FROM t", sqleq::Unordered::OneSide),
        ("SELECT id, a FROM t", "SELECT id, a FROM t ORDER BY 2 DESC", sqleq::Unordered::OneSide),
        // A longer ordering is another: the rows that tie on `a` come in the order of `id` in
        // one list alone.
        ("SELECT id, a FROM t ORDER BY a", "SELECT id, a FROM t ORDER BY a, id DESC", sqleq::Unordered::Differs),
    ] {
        let Some((v, found)) = sorted_as_found(a, b, ddl) else { return };
        assert_eq!(found.as_ref().map(|f| f.order), Some(sqleq::Order::Unordered(order)), "\n  A: {a}\n  B: {b}");
        let Verdict::NotEquivalentOrder(witness) = &v else { panic!("{}\n  A: {a}\n  B: {b}", v.label()) };
        assert!(witness.starts_with("order: the same rows, and ") && witness.contains("  |  t=["), "{witness}");
        assert_eq!(v.label(), "NOT-EQUIVALENT-ORDER");
        // The label is the same whatever the frontend found: it is a difference the engine saw.
        assert_eq!(v.label_ordered(found.map(|f| f.order)), "NOT-EQUIVALENT-ORDER");
        assert_kind!(a, b, ddl, "NO-COUNTEREXAMPLE");
    }
    // Which list breaks which ordering is said, and by which columns.
    let (a, b) = ("SELECT id, a FROM t", "SELECT id, a FROM t ORDER BY 2 DESC");
    if let Some((Verdict::NotEquivalentOrder(witness), _)) = sorted_as_found(a, b, ddl) {
        assert!(witness.contains("A's are not in the order of B's ORDER BY (column 2 of the result)"), "{witness}");
    }
}

/// Rows that tie on every key may come in either order, and are no difference: only the keys
/// are read. Nor is a key spelled another way, nor one that orders nothing.
#[test]
fn rows_that_tie_and_orderings_that_are_one_are_no_difference_in_order() {
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL, b INT)";
    for (a, b) in [
        // The second reads its rows in another order before it sorts them, so the ties differ.
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM (SELECT a, b FROM t ORDER BY b DESC, id DESC) s ORDER BY a"),
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY 1 ASC NULLS LAST"),
        ("SELECT id, a FROM t ORDER BY id", "SELECT id, a FROM t ORDER BY id, a DESC"),
        ("SELECT id, a FROM t WHERE a = 3 ORDER BY a, id", "SELECT id, a FROM t WHERE a = 3 ORDER BY id"),
    ] {
        let Some((v, found)) = sorted_as_found(a, b, ddl) else { return };
        assert_eq!(found.as_ref().map(|f| f.order), Some(sqleq::Order::Same), "\n  A: {a}\n  B: {b}");
        assert!(found.is_some_and(|f| f.sorted.iter().all(Option::is_some)), "the two lists are read\n  A: {a}\n  B: {b}");
        assert_eq!(v.label(), "NO-COUNTEREXAMPLE", "\n  A: {a}\n  B: {b}");
    }
    // The ties do differ on some instance: read by a column that is no key, the two lists are two.
    let (a, b) = ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM (SELECT a, b FROM t ORDER BY b DESC, id DESC) s ORDER BY a");
    if let Some(got) = sorted_by(a, b, ddl, [Some(&[0, 1]), None], 2) {
        assert_eq!(got, "NOT-EQUIVALENT-ORDER");
    }
}

/// The keys are compared under Postgres's `=`, as the sort compares them: `2.0` where the other
/// list has `2.00` is the same value at that place.
#[test]
fn a_key_spelled_two_ways_is_one_value_to_the_order() {
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY)";
    let side = |first: &str, second: &str| {
        format!("SELECT x.n FROM (VALUES ({first}), ({second})) AS x(n), (SELECT count(*) FROM t) AS c ORDER BY 1")
    };
    let (a, b) = (side("2.0", "2.00"), side("2.00", "2.0"));
    if let Some(got) = sorted_by(&a, &b, ddl, [Some(&[0]), Some(&[0])], 1) {
        assert_eq!(got, "NO-COUNTEREXAMPLE");
    }
    // Two values are two.
    let (a, b) = (side("2.0", "3.0"), side("3.0", "2.0").replace("ORDER BY 1", "ORDER BY 1 DESC"));
    if let Some(got) = sorted_by(&a, &b, ddl, [Some(&[0]), Some(&[0])], 1) {
        assert_eq!(got, "NOT-EQUIVALENT-ORDER");
    }
}

/// Where nothing is said of the order: a difference in the rows, which is the stronger finding;
/// a trial that compares the number of rows alone; two key columns of two types; a result of
/// another width than the columns were read against; a pair of mutations.
#[test]
fn the_order_is_read_only_of_the_same_rows_as_two_lists_of_one_type() {
    let ddl = "CREATE TABLE t (id INT PRIMARY KEY, a INT NOT NULL, b INT)";
    let one = Some(&[0usize][..]);
    for (a, b, columns, width, want) in [
        // The rows differ on some instance, whatever the order of the ones that agree.
        ("SELECT a FROM t ORDER BY a", "SELECT a FROM t WHERE a > 0 ORDER BY a DESC", [one, one], 1, "NOT-EQUIVALENT"),
        // A cut among tied rows: only the number of rows is compared, and no order.
        ("SELECT id FROM t ORDER BY a LIMIT 2", "SELECT id FROM t ORDER BY a DESC LIMIT 2", [one, one], 1, "NO-COUNTEREXAMPLE"),
        // The same text in two types: an integer does not sort as its text does.
        ("SELECT a FROM t ORDER BY a", "SELECT a::text FROM t ORDER BY 1 DESC", [one, one], 1, "NO-COUNTEREXAMPLE"),
        // Columns read against a result of three columns say nothing of one of two.
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a DESC", [one, one], 3, "NO-COUNTEREXAMPLE"),
        // No columns, no reading.
        ("SELECT a, b FROM t ORDER BY a", "SELECT a, b FROM t ORDER BY a DESC", [None, None], 2, "NO-COUNTEREXAMPLE"),
        // Two statements return no list.
        ("DELETE FROM t WHERE a = 1 RETURNING id", "DELETE FROM t WHERE 1 = a RETURNING id", [one, one], 1, "NO-COUNTEREXAMPLE"),
    ] {
        if let Some(got) = sorted_by(a, b, ddl, columns, width) {
            assert_eq!(got, want, "\n  A: {a}\n  B: {b}");
        }
    }
}

/// PostgreSQL 17 drops a grouping column its `WHERE` holds to one value from the sort of a level
/// with grouping sets (#433), so the list it returns there is not the statement's, and is not
/// read: beside the same rows sorted a level up, which 17 sorts right, it is no counterexample.
/// The rows are still compared.
#[test]
fn a_level_postgres_17_sorts_wrongly_is_not_read_for_its_order() {
    let ddl = "CREATE TABLE t (a INT, b INT)";
    let grouped = "SELECT a, b, count(*) FROM t WHERE a = 7 GROUP BY CUBE (a, b)";
    let a = format!("{grouped} ORDER BY a NULLS FIRST, b NULLS FIRST");
    let b = format!("SELECT * FROM ({grouped}) AS s ORDER BY a NULLS FIRST, b NULLS FIRST");
    let both = Some(&[0usize, 1][..]);
    if let Some(got) = sorted_by(&a, &b, ddl, [both, both], 3) {
        assert_eq!(got, "NO-COUNTEREXAMPLE");
    }
    // Without the pin 17 sorts the level as written, and it is read.
    let grouped = "SELECT a, b, count(*) FROM t GROUP BY CUBE (a, b)";
    let a = format!("{grouped} ORDER BY a NULLS FIRST, b NULLS FIRST");
    let b = format!("SELECT * FROM ({grouped}) AS s ORDER BY a NULLS FIRST, b NULLS FIRST");
    if let Some(got) = sorted_by(&a, &b, ddl, [both, both], 3) {
        assert_eq!(got, "NO-COUNTEREXAMPLE");
    }
    let b = format!("SELECT * FROM ({grouped}) AS s ORDER BY a NULLS LAST, b NULLS FIRST");
    if let Some(got) = sorted_by(&a, &b, ddl, [both, both], 3) {
        assert_eq!(got, "NOT-EQUIVALENT-ORDER");
    }
}

// -- An error that is Postgres's refusal of a statement (issue #472) -----------------------------

/// The tables of the pairs below. `ts` has a time zone, for the overloads of `date_trunc`.
/// `explains` raises what `EXPLAIN` says of a `TRUNCATE`.
const REFUSALS: &str = "CREATE TABLE t (id INT PRIMARY KEY, a INT, b TEXT, d DATE, ts TIMESTAMPTZ);
CREATE FUNCTION explains() RETURNS INT LANGUAGE plpgsql AS $$ BEGIN EXECUTE 'EXPLAIN TRUNCATE t'; RETURN 1; END $$";

/// A default that calls a function nothing declares, which the fuzzer drops.
const DROPPED_DEFAULT: &str = "CREATE TABLE t (id TEXT DEFAULT gen_id(), a INT)";

/// Each pair's error, and whether the engine is said to refuse one of its statements.
#[track_caller]
fn assert_errors(ddl: &str, refused: bool, pairs: &[(&str, &str, &str)]) {
    let Some(server) = server() else { return };
    let mut client = server.worker(0).expect("connect");
    for (a, b, error) in pairs {
        let got = test_pair_pg(&mut client, a, b, ddl, CFG);
        let label = got.verdict.label();
        assert!(label.starts_with("ERROR:") && label.contains(error), "{label}\n  A: {a}\n  B: {b}");
        assert_eq!(got.timing.engine_refused, refused, "{label}\n  A: {a}\n  B: {b}");
    }
}

#[test]
fn a_statement_postgres_will_not_plan_is_refused() {
    let good = "SELECT a FROM t";
    assert_errors(REFUSALS, true, &[
        // A name that is not there: in the second query, the first, both, and in a mutation.
        (good, "SELECT nope FROM t", "column \"nope\" does not exist"),
        ("SELECT nope FROM t", good, "column \"nope\" does not exist"),
        ("SELECT nope FROM t", "SELECT nope + 0 FROM t", "column \"nope\" does not exist"),
        // A column whose name has the words of a timeout: it is still a column that is not there.
        (good, "SELECT \"statement timeout\" FROM t", "column \"statement timeout\" does not exist"),
        (good, "SELECT a FROM zz", "relation \"zz\" does not exist"),
        (good, "SELECT s.f(a) FROM t", "schema \"s\" does not exist"),
        (good, "SELECT f(a) FROM t", "function f(integer) does not exist"),
        ("UPDATE t SET a = 1", "UPDATE t SET nope = 1", "column \"nope\" of relation \"t\" does not exist"),
        ("DELETE FROM t", "DELETE FROM t WHERE nope = 1", "column \"nope\" does not exist"),
        ("INSERT INTO t (id) VALUES (1)", "INSERT INTO t (nope) VALUES (1)", "column \"nope\" of relation \"t\" does not exist"),
        // A statement it has a rule against, or no reading of.
        (good, "SELECT a, b FROM t GROUP BY a", "must appear in the GROUP BY clause"),
        (good, "SELECT a::uuid FROM t", "cannot cast type integer to uuid"),
        (good, "SELECT CAST(ts AS DATETIME) FROM t", "type \"datetime\" does not exist"),
        (good, "SELECT a FROM t WHERE", "syntax error at or near \";\""),
        (good, "SELECT a FROM t WHERE d = 'notadate'", "invalid input syntax for type date"),
        // Only when it plans: a join it has no method for, a constant it computes.
        ("SELECT 1 FROM t", "SELECT 1 FROM t x FULL JOIN t y ON x.a < y.a", "FULL JOIN is only supported"),
        ("SELECT 1 / 0 FROM t", "SELECT 1 / 0 FROM t", "division by zero"),
        // Beside a parameter, what the parameter's type has no part in.
        ("SELECT a FROM t WHERE a = $1", "SELECT nope FROM t WHERE a = $1", "column \"nope\" does not exist"),
        ("SELECT a FROM t WHERE a = $1", "SELECT a FROM t WHERE a = = $1", "syntax error at or near \"=\""),
        // The first runs in the trials, and has no plan without a type for `$1`: the second is still asked.
        ("SELECT a FROM t WHERE $1 IS NULL OR a = $1", "SELECT nope FROM t", "column \"nope\" does not exist"),
        // The first raises on some rows, in the last trial too: the second is refused on any rows.
        ("SELECT id, 100 / a FROM t", "SELECT id, a FROM t HAVING a > 1", "must appear in the GROUP BY clause"),
        ("SELECT id FROM t WHERE b::date > '2020-01-01'", "SELECT id FROM t WHERE nope(b) > '2020-01-01'", "function nope(text) does not exist"),
        // Two ways to insert a list: each side is run, whether the other raises or not.
        ("INSERT INTO t (id) VALUES ($1) RETURNING a", "INSERT INTO t (id) SELECT * FROM unnest($1::int[]) RETURNING nope", "column \"nope\" does not exist"),
        ("INSERT INTO t (id) VALUES ($1) RETURNING nope", "INSERT INTO t (id) SELECT * FROM unnest($1::int[]) RETURNING a", "column \"nope\" does not exist"),
        // `(ANALYZE)` stays a part of the statement: read as an option of `EXPLAIN`, it would run it.
        (good, "(ANALYZE) SELECT pg_sleep(60)", "syntax error at or near \"ANALYZE\""),
    ]);
    // No row goes in: both sides raise in every trial, and the refusal is the second's.
    assert_errors("CREATE TABLE t (id INT CHECK (false), a INT)", true, &[
        ("INSERT INTO t (id) VALUES ($1) RETURNING a", "INSERT INTO t (id) SELECT * FROM unnest($1::int[]) RETURNING nope", "column \"nope\" does not exist"),
    ]);
    assert_errors(DROPPED_DEFAULT, true, &[(good, "SELECT nope FROM t", "column \"nope\" does not exist")]);
}

#[test]
fn any_other_error_is_no_refusal() {
    let raises = "SELECT 1 / count(*) FROM t WHERE false";
    assert_errors(REFUSALS, false, &[
        // Both statements plan, and raise on the rows.
        (raises, raises, "division by zero"),
        // The second is refused, and no trial got to it: the error is the first's.
        (raises, "SELECT nope FROM t", "division by zero"),
        // The error is of the clock's rewriting: `current_date` names the column as written.
        ("SELECT s.id FROM (SELECT id, current_date FROM t) s WHERE s.current_date > '2000-01-01'", "SELECT id FROM t", "column s.current_date does not exist"),
        // The type an application declares for `$1` settles which `date_trunc` it is.
        ("SELECT id FROM t WHERE ts > date_trunc('day', $1) - interval '7 days'", "SELECT id FROM t", "is not unique"),
        // Nor is a missing function a refusal beside a `$1`, whose type may settle which function it is.
        ("SELECT f(a) FROM t WHERE a = $1", "SELECT id FROM t WHERE a = $1", "function f(integer) does not exist"),
        // The application may make the setting or the role, or read the day of a date first.
        ("SELECT id FROM t WHERE b = current_setting('app.tenant')", "SELECT id FROM t", "unrecognized configuration parameter"),
        ("SELECT id FROM t WHERE 'app_admin'::regrole IS NOT NULL", "SELECT id FROM t", "role \"app_admin\" does not exist"),
        ("SELECT id FROM t WHERE d >= '25/12/2023'", "SELECT id FROM t", "date/time field value out of range"),
        // The application's database may be named `appdb`.
        ("SELECT id FROM appdb.public.t", "SELECT id FROM t", "cross-database references are not implemented"),
        // `EXPLAIN` takes no `TRUNCATE`, and calls it a syntax error; Postgres runs it.
        ("TRUNCATE t", "INSERT INTO t (id) SELECT 1 / count(*) FROM t WHERE false", "division by zero"),
        // Nor is it one where the other statement raises those very words.
        ("TRUNCATE t", "INSERT INTO t (id) VALUES (explains())", "syntax error at or near \"TRUNCATE\""),
        // Only the trials of special values get to the second, and their errors are not reported.
        ("SELECT 1 / count(*) FROM t WHERE NOT isfinite(d)", "SELECT nope FROM t", "division by zero"),
        // Two statements in a side are not asked about: planning the first would run the second.
        ("DELETE FROM t; DELETE FROM t WHERE nope = 1", "DELETE FROM t", "column \"nope\" does not exist"),
        // The fuzzer's own word, not the engine's.
        ("SELECT a FROM t WHERE a = $0", "SELECT a FROM t", "there is no parameter $0"),
    ]);
    // A type nothing declares is read as `text`, which may be all that is wrong with the statement.
    let undeclared = "CREATE TABLE t (id INT, n uint4)";
    assert_errors(undeclared, false, &[("SELECT n + 1 FROM t", "SELECT n + 1 FROM t", "operator does not exist")]);
    // The table's default says the application has the function, which the fuzzer has not.
    assert_errors(DROPPED_DEFAULT, false, &[
        ("SELECT gen_id() FROM t", "SELECT a FROM t", "function gen_id() does not exist"),
        ("SELECT gen_id(a) FROM t", "SELECT a FROM t", "function gen_id(integer) does not exist"),
    ]);
    // Postgres refuses the DDL, for the table the queries miss too.
    let broken = "CREATE TABLE t (id INT); CREATE INDEX i ON zz (id)";
    assert_errors(broken, false, &[("SELECT t.id FROM zz, t", "SELECT t.id FROM zz, t", "ddl: relation \"zz\" does not exist")]);
}

/// Postgres runs an `IMMUTABLE` function of constants while it plans, and can reach the statement
/// timeout there, with the message a trial has. Asked about a refusal it is given a second, so that
/// a slow function in one query does not hold up the error of the other.
#[test]
fn a_statement_that_runs_out_of_time_is_not_refused() {
    let ddl = "CREATE TABLE t (id INT);
CREATE FUNCTION slow(INT) RETURNS INT LANGUAGE plpgsql IMMUTABLE AS $$ BEGIN PERFORM pg_sleep(60); RETURN 1; END $$";
    assert_errors(ddl, false, &[("SELECT slow(1) FROM t", "SELECT slow(1) FROM t", "statement timeout")]);
    let started = std::time::Instant::now();
    assert_errors(ddl, false, &[("SELECT 1 / count(*) FROM t WHERE false", "SELECT slow(1) FROM t", "division by zero")]);
    assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

// -- A pattern matched against a column (issue #520) ---------------------------------------------

/// The pair's verdict at each of four seeds, on one cluster; nothing when no Postgres is there.
fn verdicts_at_four_seeds(a: &str, b: &str, ddl: &str) -> Vec<Verdict> {
    let Some(server) = server() else { return Vec::new() };
    let mut client = server.worker(0).expect("connect");
    (0..4).map(|seed| test_pair_pg(&mut client, a, b, ddl, Config { seed, ..CFG }).verdict).collect()
}

const IDX: &str = "CREATE TABLE idx (id text PRIMARY KEY, body text)";

/// `c LIKE $1` links `$1` to `c` as `c = $1` does, so the parameter was a value of the column on
/// every trial, and a value has no wildcard in it: `LIKE` was `=` at every seed and however many
/// the trials. A last block of trials now gives such a parameter a pattern with one.
#[test]
fn a_pattern_matched_against_a_column_takes_a_wildcard() {
    let items = "CREATE TABLE items (id int PRIMARY KEY, sku text NOT NULL, qty int NOT NULL)";
    for (a, b, ddl) in [
        ("SELECT id, body FROM idx WHERE id LIKE $1", "SELECT id, body FROM idx WHERE id = $1", IDX),
        // In the other order, and on a column that is no key.
        ("SELECT id, body FROM idx WHERE id = $1", "SELECT id, body FROM idx WHERE id LIKE $1", IDX),
        ("SELECT id, body FROM idx WHERE body LIKE $1", "SELECT id, body FROM idx WHERE body = $1", IDX),
        // Without regard to case on both sides, so that only a wildcard tells the two apart.
        ("SELECT id FROM idx WHERE body ILIKE $1", "SELECT id FROM idx WHERE lower(body) = lower($1)", IDX),
        // A cast to text is no cast of the pattern.
        ("SELECT id FROM idx WHERE body LIKE $1::text", "SELECT id FROM idx WHERE body = $1", IDX),
        // Each element of an array of patterns is drawn as one.
        ("SELECT id FROM idx WHERE body LIKE ANY ($1)", "SELECT id FROM idx WHERE body = ANY ($1)", IDX),
        // In a statement that writes.
        ("DELETE FROM items WHERE sku LIKE $1", "DELETE FROM items WHERE sku = $1", items),
        // Matched against an expression, where the parameter has always been a pattern.
        ("SELECT id FROM idx WHERE lower(id) LIKE $1", "SELECT id FROM idx WHERE lower(id) = $1", IDX),
    ] {
        for (seed, v) in verdicts_at_four_seeds(a, b, ddl).into_iter().enumerate() {
            let Verdict::NotEquivalent(w) = v else {
                panic!("seed {seed}: {}\n  A: {a}\n  B: {b}", v.label());
            };
            let bound = w.split("$1=").nth(1).unwrap_or_default();
            assert!(bound.contains('%') || bound.contains('_'), "seed {seed}: {w}\n  A: {a}\n  B: {b}");
        }
    }
}

/// The patterns are values for a parameter and nothing else: two sides that read the pattern alike
/// agree under each of them, and a parameter that is no pattern takes none and is given no trial.
#[test]
fn a_pattern_is_drawn_for_a_pattern_only_and_refutes_no_pair_that_reads_it_alike() {
    for (a, b, trials) in [
        ("SELECT id FROM idx WHERE body LIKE $1", "SELECT id FROM idx WHERE body LIKE $1 AND true", CFG.trials / 4),
        ("SELECT id FROM idx WHERE body LIKE $1", "SELECT id FROM idx WHERE body ~~ $1", CFG.trials / 4),
        (
            "SELECT id FROM idx WHERE body ILIKE $1",
            "SELECT id FROM idx WHERE lower(body) LIKE lower($1)",
            CFG.trials / 4,
        ),
        (
            "SELECT id FROM idx WHERE body LIKE ANY ($1)",
            "SELECT id FROM idx WHERE body LIKE ANY ($1::text[])",
            CFG.trials / 4,
        ),
        // `$1` is compared with the column and matched against nothing: a wildcard in it would
        // select every row on the second side.
        (
            "SELECT id FROM idx WHERE body = $1",
            "SELECT id FROM idx WHERE body = $1 OR strpos($1, '%') > 0 OR strpos($1, '_') > 0",
            0,
        ),
        // Matched against an expression, the parameter is linked to no column and has been a
        // pattern on every trial.
        ("SELECT id FROM idx WHERE lower(body) LIKE $1", "SELECT id FROM idx WHERE lower(body) LIKE $1 AND true", 0),
        // A pattern that is something other than text before it is one is left alone.
        (
            "SELECT id FROM idx WHERE body LIKE $1::int::text",
            "SELECT id FROM idx WHERE body LIKE $1::int::text AND true",
            0,
        ),
    ] {
        let Some(server) = server() else { return };
        let mut client = server.worker(0).expect("connect");
        for seed in 0..4 {
            let o = test_pair_pg(&mut client, a, b, IDX, Config { seed, ..CFG });
            assert_eq!(o.timing.pattern_trials, trials, "seed {seed}\n  A: {a}\n  B: {b}");
            assert!(
                matches!(o.verdict, Verdict::NoCounterexample),
                "seed {seed}: {}\n  A: {a}\n  B: {b}",
                o.verdict.label()
            );
        }
    }
}

/// A pattern trial is one more trial after every other, from a stream of its own: the trials
/// before it are what they were, so the pair's other counterexamples are the ones it had, and a
/// trial that agrees is not one the pair is said to agree on.
#[test]
fn the_pattern_trials_come_after_every_other_and_count_toward_nothing() {
    let Some(server) = server() else { return };
    let mut client = server.worker(0).expect("connect");
    // Refuted before any pattern trial, by the instance that refutes it without the `LIKE`.
    let with = test_pair_pg(
        &mut client,
        "SELECT id FROM idx WHERE body LIKE $1",
        "SELECT id FROM idx WHERE body LIKE $1 AND id <> 'a'",
        IDX,
        CFG,
    );
    let without = test_pair_pg(
        &mut client,
        "SELECT id FROM idx WHERE body = $1",
        "SELECT id FROM idx WHERE body = $1 AND id <> 'a'",
        IDX,
        CFG,
    );
    assert_eq!(with.timing.pattern_trials, CFG.trials / 4);
    assert_eq!(without.timing.pattern_trials, 0);
    match (with.verdict, without.verdict) {
        (Verdict::NotEquivalent(w), Verdict::NotEquivalent(v)) => assert_eq!(w, v),
        (w, v) => panic!("{} / {}", w.label(), v.label()),
    }
    // Every pattern trial runs, after the trials the pair was given before there were any.
    let o = test_pair_pg(
        &mut client,
        "SELECT id FROM idx WHERE body LIKE $1",
        "SELECT id FROM idx WHERE body LIKE $1 AND true",
        IDX,
        CFG,
    );
    let given = o.timing.trials + o.timing.row_trials + o.timing.extended_trials + o.timing.null_trials;
    assert_eq!(o.timing.trial_ms.len(), given + o.timing.pattern_trials);
}

// -- Rows the schema's own constraints let in (issue #603) ---------------------------------------

/// Sittings of a course, each in a venue, and who is enrolled in one: a `CHECK` list and a `CHECK`
/// range on columns of a key, and two foreign keys of several columns. No row drawn column by
/// column from the small domains is one `sitting` takes, and so none is one `enrol` takes.
const TERMS: &str = "\
CREATE TABLE venue (hall varchar(12), room varchar(6), seats numeric(4,0), PRIMARY KEY (hall, room));
CREATE TABLE sitting (
  course varchar(8), part varchar(8),
  term varchar(6) CHECK (term IN ('Fall', 'Winter', 'Spring', 'Summer')),
  yr numeric(4,0) CHECK (yr > 1701 AND yr < 2100),
  hall varchar(12), room varchar(6),
  PRIMARY KEY (course, part, term, yr),
  FOREIGN KEY (hall, room) REFERENCES venue (hall, room)
);
CREATE TABLE enrol (
  who varchar(5), course varchar(8), part varchar(8), term varchar(6), yr numeric(4,0), mark varchar(2),
  PRIMARY KEY (who, course, part, term, yr),
  FOREIGN KEY (course, part, term, yr) REFERENCES sitting (course, part, term, yr)
)";

/// A table whose every row a `CHECK` holds to values outside the small domains.
const GADGET: &str = "CREATE TABLE gadget (id int PRIMARY KEY, \
    state varchar(8) NOT NULL CHECK (state IN ('on', 'off')), level int NOT NULL CHECK (level >= 10))";

/// Such a table was empty on every trial, and the pair was compared over no rows of it. The
/// constraint trials draw a column by what its `CHECK` accepts and fill a foreign key from a row
/// of the table it references, so the table holds rows and a pair that differs on them is refuted.
#[test]
fn a_table_its_constraints_kept_empty_holds_rows() {
    let Some(o) = outcome("SELECT who FROM enrol", "SELECT who FROM enrol WHERE mark IS NOT NULL", TERMS) else {
        return;
    };
    assert_eq!(o.timing.constraint_trials, CFG.trials / 4);
    assert_eq!(o.timing.caveat(), None);
    match o.verdict {
        // The instance holds the rows each row names, down to the venue.
        Verdict::NotEquivalent(w) => {
            assert!(w.contains("enrol=[(") && w.contains("sitting=[(") && w.contains("venue=[("), "{w}")
        }
        v => panic!("{}", v.label()),
    }
    for (a, b, ddl, holds) in [
        // The column's values are the ones its `CHECK` accepts, at the bound and past it.
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE level > 10", GADGET, "'10'"),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE level < 10", GADGET, "gadget=[("),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE state = 'on'", GADGET, "'off'"),
        // Both ends of a range, and a value the pair itself names inside it.
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE yr > 1702", TERMS, "'1702"),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE yr < 2099", TERMS, "'2099"),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE yr <> 2009", TERMS, "'2009"),
        // A key that may be NULL is NULL in some rows and names a row in others.
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE hall IS NULL", TERMS, "sitting=[("),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE hall IS NOT NULL", TERMS, "NULL"),
    ] {
        match outcome(a, b, ddl).map(|o| o.verdict) {
            Some(Verdict::NotEquivalent(w)) => assert!(w.contains(holds), "{w}\n  A: {a}\n  B: {b}"),
            Some(v) => panic!("{}\n  A: {a}\n  B: {b}", v.label()),
            None => return,
        }
    }
}

/// Postgres still decides which rows are valid: what the constraints make equivalent is not
/// refuted, and now on tables that hold rows, so nothing is said of an empty one.
#[test]
fn the_constraint_trials_refute_nothing_the_constraints_make_equivalent() {
    for (a, b, ddl) in [
        // The foreign keys: every row names a row that is there, by all the key's columns.
        (
            "SELECT who FROM enrol",
            "SELECT e.who FROM enrol e JOIN sitting s \
             ON e.course = s.course AND e.part = s.part AND e.term = s.term AND e.yr = s.yr",
            TERMS,
        ),
        (
            "SELECT s.course FROM sitting s JOIN venue v ON s.hall = v.hall AND s.room = v.room",
            "SELECT course FROM sitting WHERE hall IS NOT NULL AND room IS NOT NULL",
            TERMS,
        ),
        // The `CHECK`s: the list, and the range as a `numeric(4,0)` holds it.
        (
            "SELECT course FROM sitting",
            "SELECT course FROM sitting WHERE term IN ('Fall', 'Winter', 'Spring', 'Summer')",
            TERMS,
        ),
        ("SELECT course FROM sitting", "SELECT course FROM sitting WHERE yr >= 1702 AND yr <= 2099", TERMS),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE state = 'on' OR state = 'off'", GADGET),
        ("SELECT id FROM gadget", "SELECT id FROM gadget WHERE level > 9", GADGET),
        // The key of each table still binds it.
        ("SELECT id FROM gadget", "SELECT DISTINCT id FROM gadget", GADGET),
        ("SELECT course, part, term, yr FROM sitting", "SELECT DISTINCT course, part, term, yr FROM sitting", TERMS),
    ] {
        let Some(o) = outcome(a, b, ddl) else { return };
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}\n  A: {a}\n  B: {b}", o.verdict);
        assert!(o.verdict.partial().is_none(), "{:?}", o.verdict.partial());
        assert_eq!(o.timing.caveat(), None, "\n  A: {a}\n  B: {b}");
        // Every constraint trial ran, after the trials the pair was given before there were any.
        assert_eq!(o.timing.constraint_trials, CFG.trials / 4, "\n  A: {a}\n  B: {b}");
        let given = o.timing.trials + o.timing.row_trials + o.timing.extended_trials + o.timing.null_trials;
        let given = given + o.timing.pattern_trials + o.timing.constraint_trials;
        assert_eq!(o.timing.trial_ms.len(), given, "\n  A: {a}\n  B: {b}");
    }
}

/// A constraint trial is one more trial after every other, from a stream of its own, and counts
/// toward nothing: what one raises is not reported, and a schema with no `CHECK` to draw by and
/// no foreign key is given none, so its pair runs the trials it ran.
#[test]
fn the_constraint_trials_come_after_every_other_and_count_toward_nothing() {
    // Both sides divide by zero on a row at the bound, which only a constraint trial holds.
    if let Some(o) = outcome(
        "SELECT 100 / (level - 10) FROM gadget",
        "SELECT 100 / (level - 10) FROM gadget WHERE state <> 'x'",
        GADGET,
    ) {
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert!(o.verdict.partial().is_none(), "{:?}", o.verdict.partial());
        assert_eq!(o.timing.constraint_trials, CFG.trials / 4);
        assert_eq!(o.timing.caveat(), None);
    }
    for ddl in [
        T,
        // A `CHECK` that compares two columns names no constant.
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER, b INTEGER, CHECK (a <= b))",
        // A `CHECK` on a boolean has no value to draw beside the two it has.
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a BOOLEAN CHECK (a = true))",
        // A table another references is loaded for the pair that reads the other, and not the
        // other for the pair that reads this one: its rows are held to nothing.
        "CREATE TABLE t (id INTEGER PRIMARY KEY); CREATE TABLE c (id INTEGER PRIMARY KEY, t INTEGER REFERENCES t (id))",
    ] {
        let Some(o) = outcome("SELECT id FROM t", "SELECT id FROM t WHERE true", ddl) else { return };
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert_eq!(o.timing.constraint_trials, 0, "{ddl}");
    }
    // A foreign key alone is reason for them, and a `CHECK` that holds a column alone.
    for ddl in [
        "CREATE TABLE p (id INTEGER PRIMARY KEY); CREATE TABLE t (id INTEGER PRIMARY KEY, p INTEGER REFERENCES p (id))",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER CHECK (a < 0))",
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a INTEGER); ALTER TABLE t ADD CONSTRAINT low CHECK (a < 0)",
    ] {
        let Some(o) = outcome("SELECT id FROM t", "SELECT id FROM t WHERE true", ddl) else { return };
        assert!(matches!(o.verdict, Verdict::NoCounterexample), "{:?}", o.verdict);
        assert_eq!(o.timing.constraint_trials, CFG.trials / 4, "{ddl}");
    }
    // Not under the gather rule, whose trials are its own.
    let ddl = "CREATE TABLE t (id INTEGER, a INTEGER NOT NULL CHECK (a >= 10))";
    if let Some(o) = outcome(
        "INSERT INTO t (id, a) VALUES ($1, $2), ($3, $4)",
        "INSERT INTO t (id, a) SELECT * FROM unnest($1::int4[], $2::int4[])",
        ddl,
    ) {
        assert_eq!(o.timing.constraint_trials, 0, "{:?}", o.verdict);
    }
}

// ---- Further rounds, past the fixed schedule (issue #604)

/// A table with a one-column key, which its small domain holds to three rows.
const STAFF: &str = "CREATE TABLE staff (id int PRIMARY KEY, boss int, pay int NOT NULL)";
const AT_LEAST_4: &str = "SELECT boss FROM staff GROUP BY boss HAVING count(*) >= 4";
const AT_LEAST_5: &str = "SELECT boss FROM staff GROUP BY boss HAVING count(*) >= 5";

/// The fixed schedule's ordinary trials draw a key from three values, so `staff` holds at most
/// three rows there, and the few more its literal trials give it make no group of exactly four:
/// the pair has no counterexample there. A further round gives a repeated key a value of its
/// own, so the table holds the rows it draws, and a group of exactly four tells the two apart.
#[test]
fn a_further_round_fills_a_table_its_key_held_to_three_rows() {
    let Some(server) = server() else { return };
    let mut client = server.worker(0).expect("connect");
    let fixed = test_pair_pg(&mut client, AT_LEAST_4, AT_LEAST_5, STAFF, CFG);
    assert!(matches!(fixed.verdict, Verdict::NoCounterexample), "{}", fixed.verdict.label());
    let round = test_pair_pg(&mut client, AT_LEAST_4, AT_LEAST_5, STAFF, CFG.round(1, None));
    match &round.verdict {
        // A group of four rows, in a table of more keys than the domain has values.
        Verdict::NotEquivalent(w) => assert!(w.matches("('").count() >= 4 && w.contains("('3',"), "{w}"),
        v => panic!("{}", v.label()),
    }
    // The round is fixed by its number: the same again.
    let again = test_pair_pg(&mut client, AT_LEAST_4, AT_LEAST_5, STAFF, CFG.round(1, None));
    assert_eq!(again.verdict.label(), round.verdict.label());
    match (&again.verdict, &round.verdict) {
        (Verdict::NotEquivalent(x), Verdict::NotEquivalent(y)) => assert_eq!(x, y),
        _ => unreachable!(),
    }
    // And the fixed schedule after it is what it was: nothing of the round stays in the session.
    let after = test_pair_pg(&mut client, AT_LEAST_4, AT_LEAST_5, STAFF, CFG);
    assert!(matches!(after.verdict, Verdict::NoCounterexample), "{}", after.verdict.label());
    assert_eq!(after.timing.trials, fixed.timing.trials);
}

/// A round past its time begins no trial, and one with a key over two columns fills its table
/// as one with a key over one does.
#[test]
fn a_round_past_its_time_runs_no_trial() {
    let Some(server) = server() else { return };
    let mut client = server.worker(0).expect("connect");
    let over = CFG.round(1, Some(std::time::Instant::now()));
    let o = test_pair_pg(&mut client, AT_LEAST_4, AT_LEAST_5, STAFF, over);
    assert!(o.timing.trial_ms.is_empty(), "{} trials ran", o.timing.trial_ms.len());
    assert!(!matches!(o.verdict, Verdict::NotEquivalent(_)), "{}", o.verdict.label());
    // More than the nine rows two small domains give a key over two columns.
    let visits = "CREATE TABLE visits (guest int NOT NULL, day date NOT NULL, spent int, PRIMARY KEY (guest, day))";
    let (a, b) = (
        "SELECT guest FROM visits GROUP BY guest HAVING count(*) > 9",
        "SELECT guest FROM visits GROUP BY guest HAVING count(*) > 10",
    );
    assert!(matches!(test_pair_pg(&mut client, a, b, visits, CFG).verdict, Verdict::NoCounterexample));
    let found = test_pair_pg(&mut client, a, b, visits, CFG.round(2, None)).verdict;
    assert!(matches!(found, Verdict::NotEquivalent(_)), "{}", found.label());
}

/// A statement of a round is given a second, where the session gives it ten: a join of six
/// tables of forty rows is not waited for, and ends the round with no verdict on the pair.
#[test]
fn a_rounds_statement_is_given_a_second() {
    let Some(server) = server() else { return };
    let mut client = server.worker(0).expect("connect");
    let (a, b) = (
        "SELECT count(*) FROM staff a, staff b, staff c, staff d, staff e, staff f",
        "SELECT count(f.id) FROM staff a, staff b, staff c, staff d, staff e, staff f",
    );
    let began = std::time::Instant::now();
    let o = test_pair_pg(&mut client, a, b, STAFF, CFG.round(2, None));
    let took = began.elapsed();
    match &o.verdict {
        Verdict::Error(e) => assert!(e.contains("statement timeout"), "{e}"),
        v => panic!("{}", v.label()),
    }
    assert!(took < std::time::Duration::from_secs(8), "{took:?}");
    // The session's own limit is back: the same pair on the fixed schedule, whose tables the
    // key holds to three rows, runs through.
    let fixed = test_pair_pg(&mut client, a, b, STAFF, CFG);
    assert!(matches!(fixed.verdict, Verdict::NoCounterexample), "{}", fixed.verdict.label());
    let limit: String = client.query_one("SHOW statement_timeout", &[]).expect("a setting").get(0);
    assert_eq!(limit, "10s");
}
