// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Function and aggregate calls: what lowering may read of a call, which calls are aggregates, and
//! which are volatile. Each refusal here is a call that used to lower to the same term as a
//! different call, or to a per-row scalar where Postgres returns one row.

use sqleq::{lower_sql, reflexive, reflexive_forms, FrontendError, Rewrites};

const T: &str = r#"create table "t" ("a" INTEGER, "b" VARCHAR, "c" DOUBLE PRECISION, unique ("a"));
create table "u" ("k" INTEGER, unique ("k"));"#;

/// A pair whose two sides are both `q`, over [`T`].
fn same(q: &str) -> String {
    format!("{T}\n{q};\n{q};")
}

fn ok(sql: &str) -> serde_json::Value {
    lower_sql(sql).unwrap_or_else(|e| panic!("expected Ok, got {e}"))
}

/// Assert `sql` is refused as text Postgres's own grammar rejects.
fn not_postgres(sql: &str) {
    match lower_sql(sql) {
        Err(FrontendError::Parse(_)) => {}
        other => panic!("expected a parse refusal, got {other:?}: {sql}"),
    }
}

/// Assert `sql` is refused as unsupported, with `needle` in the reason.
fn refused(sql: &str, needle: &str) {
    match lower_sql(sql) {
        Err(FrontendError::Unsupported(m)) => {
            assert!(m.contains(needle), "refused, but for {m:?} rather than {needle:?}")
        }
        Err(e) => panic!("expected an Unsupported refusal mentioning {needle:?}, got {e}"),
        Ok(_) => panic!("expected an Unsupported refusal mentioning {needle:?}, but it lowered: {sql}"),
    }
}

/// The aggregate calls of every `group` node in `v`.
fn group_calls(v: &serde_json::Value) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let mut stack = vec![v];
    while let Some(x) = stack.pop() {
        match x {
            serde_json::Value::Object(m) => {
                if let Some(fs) = m.get("group").and_then(|g| g.get("function")).and_then(|f| f.as_array()) {
                    out.extend(fs.iter().cloned());
                }
                stack.extend(m.values());
            }
            serde_json::Value::Array(a) => stack.extend(a.iter()),
            _ => {}
        }
    }
    out
}

/// The aggregate call named `op` in `v`, if a `group` node folds it.
fn group_call(v: &serde_json::Value, op: &str) -> Option<serde_json::Value> {
    group_calls(v).into_iter().find(|c| c["operator"] == op)
}

/// Whether `op` appears anywhere in `v` as an operator.
fn has_op(v: &serde_json::Value, op: &str) -> bool {
    match v {
        serde_json::Value::Object(m) => {
            m.get("operator").and_then(|o| o.as_str()) == Some(op) || m.values().any(|x| has_op(x, op))
        }
        serde_json::Value::Array(a) => a.iter().any(|x| has_op(x, op)),
        _ => false,
    }
}

mod volatile {
    use super::*;

    #[test]
    fn volatile_functions_the_old_list_missed_are_refused() {
        // Each is `VOLATILE` in Postgres (`uuidv4`/`uuidv7` from 18, `uuid_generate_v7` from the
        // pg_uuidv7 extension), and each was an uninterpreted function: two calls one value.
        for f in [
            "random_normal()",
            "timeofday()",
            "gen_random_bytes(16)",
            "gen_salt('bf')",
            "uuid_generate_v1mc()",
            "uuidv4()",
            "uuidv7()",
            "uuid_generate_v7()",
            "lastval()",
            "setseed(0.5)",
            "array_shuffle(ARRAY[1, 2])",
            "pgp_sym_encrypt('x', 'k')",
        ] {
            refused(&same(&format!(r#"SELECT {f} FROM "t""#)), "non-deterministic function");
        }
    }

    #[test]
    fn a_name_that_is_no_postgres_function_is_an_uninterpreted_function() {
        // `uuid()` and `random_uuid()` were on the old list, but Postgres has neither; the list is
        // Postgres's volatile functions and nothing else.
        for f in ["uuid", "random_uuid"] {
            let v = ok(&same(&format!(r#"SELECT {f}() FROM "t""#)));
            assert!(has_op(&v, &f.to_uppercase()), "{f}() is lowered as a call");
        }
    }

    /// The reflexive check compares trees without lowering, so it never met lowering's refusal.
    /// Postgres evaluates a `WITH` binding read twice once; its inlined form calls `random()` twice.
    #[test]
    fn a_cte_read_twice_that_calls_random_is_not_its_inlined_form() {
        let p = format!(
            "{T}\n\
             WITH \"c\" AS (SELECT random() AS \"r\") SELECT \"x\".\"r\" = \"y\".\"r\" FROM \"c\" AS \"x\", \"c\" AS \"y\";\n\
             SELECT \"x\".\"r\" = \"y\".\"r\" FROM (SELECT random() AS \"r\") AS \"x\", (SELECT random() AS \"r\") AS \"y\";"
        );
        assert!(!reflexive(&p));
        assert_eq!(reflexive_forms(&p, Rewrites::ALL), None, "the forms are not offered either");
    }

    #[test]
    fn a_uuid_cte_read_twice_is_not_its_inlined_form() {
        let p = format!(
            "{T}\n\
             WITH \"k\" AS (SELECT gen_random_uuid() AS \"id\") SELECT \"id\" FROM \"k\" UNION ALL SELECT \"id\" FROM \"k\";\n\
             SELECT \"id\" FROM (SELECT gen_random_uuid() AS \"id\") AS \"k\" \
             UNION ALL SELECT \"id\" FROM (SELECT gen_random_uuid() AS \"id\") AS \"k\";"
        );
        assert!(!reflexive(&p));
    }

    #[test]
    fn a_volatile_call_reached_through_another_binding_counts() {
        // `a` is read once, by `b`; `b` is read twice, and inlining it copies `a`'s call into both.
        let p = format!(
            "{T}\n\
             WITH \"a\" AS (SELECT random() AS \"r\"), \"b\" AS (SELECT \"r\" FROM \"a\") \
             SELECT \"x\".\"r\" = \"y\".\"r\" FROM \"b\" AS \"x\", \"b\" AS \"y\";\n\
             SELECT \"x\".\"r\" = \"y\".\"r\" FROM (SELECT \"r\" FROM (SELECT random() AS \"r\") AS \"a\") AS \"x\", \
             (SELECT \"r\" FROM (SELECT random() AS \"r\") AS \"a\") AS \"y\";"
        );
        assert!(!reflexive(&p));
    }

    #[test]
    fn a_volatile_table_function_counts() {
        let p = format!(
            "{T}\n\
             WITH \"c\" AS (SELECT \"r\" FROM random() AS \"r\") SELECT \"x\".\"r\" = \"y\".\"r\" FROM \"c\" AS \"x\", \"c\" AS \"y\";\n\
             SELECT \"x\".\"r\" = \"y\".\"r\" FROM (SELECT \"r\" FROM random() AS \"r\") AS \"x\", \
             (SELECT \"r\" FROM random() AS \"r\") AS \"y\";"
        );
        assert!(!reflexive(&p));
    }

    #[test]
    fn a_cte_read_once_still_inlines_with_a_volatile_call() {
        // One read is one evaluation either way, so nothing is duplicated.
        let p = format!(
            "{T}\n\
             WITH \"c\" AS (SELECT random() AS \"r\") SELECT \"r\" FROM \"c\";\n\
             SELECT \"r\" FROM (SELECT random() AS \"r\") AS \"c\";"
        );
        assert!(reflexive(&p));
    }

    #[test]
    fn a_cte_read_twice_still_inlines_without_a_volatile_call() {
        // `now()` is stable: one value for the whole statement, however many times it is evaluated.
        let p = format!(
            "{T}\n\
             WITH \"c\" AS (SELECT now() AS \"r\", \"a\" FROM \"t\") SELECT \"x\".\"r\" FROM \"c\" AS \"x\", \"c\" AS \"y\";\n\
             SELECT \"x\".\"r\" FROM (SELECT now() AS \"r\", \"a\" FROM \"t\") AS \"x\", (SELECT now() AS \"r\", \"a\" FROM \"t\") AS \"y\";"
        );
        assert!(reflexive(&p));
    }
}

mod aggregates {
    use super::*;

    /// Every aggregate in Postgres 17's `pg_aggregate`, by name.
    const POSTGRES_AGGREGATES: &[&str] = &[
        "any_value", "array_agg", "avg", "bit_and", "bit_or", "bit_xor", "bool_and", "bool_or",
        "corr", "count", "covar_pop", "covar_samp", "cume_dist", "dense_rank", "every", "json_agg",
        "json_agg_strict", "json_object_agg", "json_object_agg_strict", "json_object_agg_unique",
        "json_object_agg_unique_strict", "jsonb_agg", "jsonb_agg_strict", "jsonb_object_agg",
        "jsonb_object_agg_strict", "jsonb_object_agg_unique", "jsonb_object_agg_unique_strict", "max",
        "min", "mode", "percent_rank", "percentile_cont", "percentile_disc", "range_agg",
        "range_intersect_agg", "rank", "regr_avgx", "regr_avgy", "regr_count", "regr_intercept",
        "regr_r2", "regr_slope", "regr_sxx", "regr_sxy", "regr_syy", "stddev", "stddev_pop",
        "stddev_samp", "string_agg", "sum", "var_pop", "var_samp", "variance", "xmlagg",
        // Not in `pg_aggregate`, but aggregates all the same: the SQL/JSON spellings, and two
        // other dialects' names for `string_agg`.
        "json_arrayagg", "json_objectagg", "group_concat", "listagg",
    ];

    /// The guarantee the lists exist for: no built-in aggregate is lowered as a per-row scalar.
    /// Each call either folds in a `group` node or is refused.
    #[test]
    fn every_postgres_aggregate_is_an_aggregate_or_refused() {
        for f in POSTGRES_AGGREGATES {
            let sql = same(&format!(r#"SELECT {f}("a") FROM "t""#));
            match lower_sql(&sql) {
                Ok(v) => assert!(
                    group_call(&v, &f.to_uppercase()).is_some(),
                    "{f} lowered, but not as an aggregate: {v}"
                ),
                // A parse refusal is a refusal too: Postgres spells the SQL/JSON aggregates with a
                // grammar of their own, which this plain call does not match.
                Err(FrontendError::Unsupported(_) | FrontendError::Parse(_)) => {}
                Err(e) => panic!("{f}: {e}"),
            }
        }
    }

    #[test]
    fn an_unlisted_aggregate_returns_one_row_under_count() {
        // The issue's pair: on an empty `t` the left side counts one row, the right side none. As a
        // per-row scalar, `var_pop` made the two sides one query.
        let v = ok(&format!(
            "{T}\nSELECT count(*) FROM (SELECT var_pop(\"a\") AS \"v\" FROM \"t\") AS \"q\";\nSELECT count(*) FROM \"t\";"
        ));
        assert!(group_call(&v, "VAR_POP").is_some(), "var_pop folds in a group: {v}");
    }

    #[test]
    fn an_unlisted_aggregate_under_in_is_an_aggregate() {
        let v = ok(&same(r#"SELECT "k" FROM "u" WHERE "k" IN (SELECT CAST(bit_or("a") AS INTEGER) FROM "t")"#));
        assert!(group_call(&v, "BIT_OR").is_some(), "bit_or folds in a group: {v}");
    }

    #[test]
    fn opaque_aggregates_carry_postgres_return_types() {
        // Postgres's own type where it has exactly one; opaque where it follows the argument.
        // (`corr` and the other aggregates that add in floating point are refused, and so is
        // `stddev` over the float `c`: see `tests/float_aggregates.rs`. Over `c` they would be refused
        // anyway, as reads of a float not known to give equal results on `-0` and `0`: see
        // `tests/coarse_equality.rs`.)
        for (f, ty) in [
            (r#"bool_or("a" > 1)"#, "BOOLEAN"),
            (r#"regr_count("c", "c")"#, "INTEGER"),
            (r#"var_pop("a")"#, "VARBINARY"),
            (r#"stddev("a")"#, "VARBINARY"),
            (r#"bit_xor("a")"#, "VARBINARY"),
        ] {
            let v = ok(&same(&format!(r#"SELECT {f} FROM "t""#)));
            let op = f.split('(').next().unwrap().to_uppercase();
            let call = group_call(&v, &op).unwrap_or_else(|| panic!("{f} is not a group call: {v}"));
            assert_eq!(call["type"], ty, "{f}");
            assert_eq!(call["ignoreNulls"], false, "{f}: null handling is not asserted");
        }
    }

    #[test]
    fn an_aggregate_the_bag_does_not_determine_is_refused() {
        for f in [
            r#"any_value("a")"#,
            r#"mode() WITHIN GROUP (ORDER BY "a")"#,
            r#"percentile_cont(0.5) WITHIN GROUP (ORDER BY "a")"#,
            r#"percentile_disc(0.5) WITHIN GROUP (ORDER BY "a")"#,
            r#"rank(1) WITHIN GROUP (ORDER BY "a")"#,
            r#"cume_dist(1) WITHIN GROUP (ORDER BY "a")"#,
        ] {
            refused(&same(&format!(r#"SELECT {f} FROM "t""#)), "unmodelled aggregate");
        }
    }

    #[test]
    fn the_newer_order_sensitive_aggregates_are_refused() {
        for f in [
            r#"json_agg_strict("a")"#,
            r#"jsonb_object_agg_unique("b", "a")"#,
            r#"json_arrayagg("a")"#,
        ] {
            refused(&same(&format!(r#"SELECT {f} FROM "t""#)), "order-sensitive aggregate");
        }
    }

    #[test]
    fn a_qualified_newly_listed_aggregate_is_refused() {
        refused(&same(r#"SELECT "s".var_pop("a") FROM "t""#), "qualified builtin aggregate");
    }

    /// An aggregate whose arguments read only an enclosing query's columns is that query's
    /// (Postgres manual 4.2.7): here it folds over `t`, making the outer query return one row.
    #[test]
    fn an_aggregate_over_outer_columns_only_is_refused() {
        refused(
            &same(r#"SELECT (SELECT count("t"."a") FROM "u" WHERE "u"."k" = 1) AS "c" FROM "t""#),
            "enclosing query",
        );
        // The `FILTER` counts as part of the arguments.
        refused(
            &same(r#"SELECT (SELECT count(*) FILTER (WHERE "t"."a" > 0) FROM "u") AS "c" FROM "t""#),
            "enclosing query",
        );
        // So does a column read through a subquery inside the argument.
        refused(
            &same(r#"SELECT (SELECT max((SELECT "t"."a")) FROM "u") AS "c" FROM "t""#),
            "enclosing query",
        );
    }

    #[test]
    fn an_aggregate_reading_its_own_query_stays_its_own() {
        for q in [
            // No column at all: the subquery's.
            r#"SELECT (SELECT count(*) FROM "u" WHERE "u"."k" = "t"."a") AS "c" FROM "t""#,
            // One column of its own is enough, in the argument or in the FILTER.
            r#"SELECT (SELECT count("u"."k" + "t"."a") FROM "u") AS "c" FROM "t""#,
            r#"SELECT (SELECT count("t"."a") FILTER (WHERE "u"."k" > 0) FROM "u") AS "c" FROM "t""#,
        ] {
            ok(&same(q));
        }
    }
}

mod call_parts {
    use super::*;

    #[test]
    fn a_named_argument_is_refused() {
        // Both used to lower to the nullary `MAKE_INTERVAL()` / `JSON_OBJECT()`.
        refused(&same(r#"SELECT make_interval(days => "a") FROM "t""#), "days");
        refused(&same(r#"SELECT json_object('k' VALUE "a") FROM "t""#), "VALUE");
    }

    #[test]
    fn a_star_argument_is_refused_off_count() {
        refused(&same(r#"SELECT row_to_json("t".*) FROM "t""#), "argument");
        // `COALESCE` has a grammar of its own, which takes no `*`.
        not_postgres(&same(r#"SELECT coalesce(*) FROM "t""#));
    }

    #[test]
    fn within_group_is_refused_even_on_a_declared_aggregate() {
        let sql = format!(
            "{T}\ndeclare aggregate function my_pct(REAL) returns REAL;\n\
             SELECT my_pct(0.5) WITHIN GROUP (ORDER BY \"a\") FROM \"t\";\n\
             SELECT my_pct(0.5) WITHIN GROUP (ORDER BY \"a\") FROM \"t\";"
        );
        refused(&sql, "WITHIN GROUP");
    }

    #[test]
    fn sql_json_clauses_are_refused() {
        refused(&same(r#"SELECT json_array("a" ABSENT ON NULL) FROM "t""#), "ABSENT ON NULL");
        refused(&same(r#"SELECT json_array("a" RETURNING jsonb) FROM "t""#), "RETURNING");
    }

    #[test]
    fn a_where_inside_an_aggregate_call_is_refused() {
        // sqlparser reads `count(a WHERE p)` in every dialect, and it used to lower as `count(a)`.
        // Postgres's grammar has no such clause.
        not_postgres(&same(r#"SELECT count("a" WHERE "a" > 1) FROM "t""#));
    }

    #[test]
    fn distinct_or_filter_on_a_scalar_call_is_refused() {
        // Postgres accepts either only on an aggregate. `DISTINCT` was dropped on the scalar path,
        // and `FILTER` on a call over an aggregate result.
        refused(&same(r#"SELECT upper(DISTINCT "b") FROM "t""#), "DISTINCT or FILTER");
        // `COALESCE`'s own grammar takes no `FILTER`.
        not_postgres(&same(r#"SELECT coalesce(sum("a"), 0) FILTER (WHERE "a" > 1) FROM "t""#));
        refused(&same(r#"SELECT upper(DISTINCT max("b")) FROM "t""#), "DISTINCT or FILTER");
    }

    #[test]
    fn an_ordinary_call_still_lowers() {
        let v = ok(&same(r#"SELECT upper("b"), count(*), sum(DISTINCT "a") FROM "t" GROUP BY "b""#));
        assert!(has_op(&v, "UPPER"));
        assert_eq!(group_call(&v, "SUM").expect("sum folds")["distinct"], true);
    }
}

/// Issue #320. An `integer` and a `bigint` are one type to the IR, and a cast between them is the
/// identity. Postgres keeps the width, and a few functions read it: `to_hex(-1)` is `ffffffff` for
/// one and `ffffffffffffffff` for the other. Lowered as uninterpreted functions they were one
/// function of the value, so `to_hex(a)` and `to_hex(b)` were proved equal under `a = b`.
mod type_readers {
    use super::*;

    const WHY: &str = "reads the type of its argument";

    const CALLS: [&str; 11] = [
        r#"to_hex("a")"#,
        r#"to_bin("a")"#,
        r#"to_oct("a")"#,
        r#"pg_typeof("a")"#,
        r#"pg_typeof("a" + 0)"#,
        r#"pg_column_size("a")"#,
        r#"pg_collation_for("b")"#,
        r#"pg_column_compression("b")"#,
        r#"pg_column_toast_chunk_id("b")"#,
        r#"pg_catalog.to_hex("a")"#,
        r#"TO_HEX("a"::bigint)"#,
    ];

    #[test]
    fn a_function_that_reads_its_arguments_type_is_refused() {
        for call in CALLS {
            // In the select list, in a filter, and as the argument of another call.
            refused(&same(&format!(r#"SELECT {call} FROM "t""#)), WHY);
            refused(&same(&format!(r#"SELECT "a" FROM "t" WHERE {call}::text = 'x'"#)), WHY);
            refused(&same(&format!(r#"SELECT upper({call}::text) FROM "t""#)), WHY);
        }
    }

    #[test]
    fn and_over_a_group_as_over_a_row() {
        for call in CALLS {
            // Over a group's key, which is lowered where a group's outputs are.
            refused(&same(&format!(r#"SELECT {call}, count(*) FROM "t" GROUP BY "a", "b""#)), WHY);
        }
        // Over an aggregate.
        refused(&same(r#"SELECT to_hex(max("a")) FROM "t""#), WHY);
        refused(&same(r#"SELECT pg_typeof(sum("a")) FROM "t" GROUP BY "b""#), WHY);
        refused(&same(r#"SELECT "b" FROM "t" GROUP BY "b" HAVING to_hex(max("a")) = 'ff'"#), WHY);
    }

    #[test]
    fn one_plan_is_refused_too() {
        // The merged column of `USING ("a")` over an `integer` and a `bigint` is a `bigint`, and
        // `"t"."a"` the `integer`: one column to the IR, so the pair was one plan.
        let ddl = r#"create table "t" ("a" INTEGER); create table "w" ("a" BIGINT);"#;
        refused(
            &format!(
                r#"{ddl}
SELECT to_hex("a") FROM "t" JOIN "w" USING ("a");
SELECT to_hex("t"."a") FROM "t" JOIN "w" USING ("a");"#
            ),
            WHY,
        );
    }

    #[test]
    fn a_function_of_the_value_alone_still_lowers() {
        for call in [r#"abs("a")"#, r#"to_char("a", '999')"#, r#"md5("b")"#, r#"hex("a")"#, r#"typeof("a")"#] {
            ok(&same(&format!(r#"SELECT {call} FROM "t""#)));
        }
    }
}

mod select_into {
    use super::*;

    #[test]
    fn select_into_is_refused() {
        // `SELECT ... INTO x` creates `x` and returns no rows; it was lowered as the plain `SELECT`.
        refused(&same(r#"SELECT "a" INTO "x" FROM "t""#), "INTO");
        refused(&same(r#"SELECT 1 INTO "x""#), "INTO");
    }
}

/// A function the pair's own DDL creates is read by its declaration (#591): a call of one that is
/// volatile, returns a set or is an aggregate was read as a function of its arguments, as a call
/// of any function nothing knows is, and both provers proved pairs PostgreSQL tells apart.
mod declared_in_the_ddl {
    use super::*;
    use sqleq::{beside_ddl, lower_with_ddl, CatalogSource};

    const TABLE: &str = "CREATE TABLE t (id bigint PRIMARY KEY, a integer, b integer);";
    /// How every such refusal ends.
    const RULE: &str = "only where it is created IMMUTABLE or STABLE and returns one value";

    /// A pair file: [`TABLE`], `ddl` and the two statements.
    fn pair(ddl: &str, a: &str, b: &str) -> String {
        format!("{TABLE}\n{ddl}\n{a};\n{b};")
    }

    /// Assert the pair `a`, `b` beside `ddl` is refused for what the DDL makes of a function.
    fn refused_as(ddl: &str, a: &str, b: &str, why: &str) {
        let sql = pair(ddl, a, b);
        refused(&sql, why);
        refused(&sql, RULE);
    }

    const R: &str = "CREATE FUNCTION r() RETURNS double precision LANGUAGE sql AS 'SELECT random()';";
    const VOLATILE: &str = "which the DDL creates as a volatile function";

    #[test]
    fn a_call_of_a_function_created_volatile_is_refused() {
        // 0.7 = 0.2 is false of almost every row.
        refused_as(R, "SELECT r() = r() FROM t", "SELECT true FROM t", VOLATILE);
        // The word says what leaving it out says.
        let said = R.replace("LANGUAGE sql", "LANGUAGE sql VOLATILE");
        refused_as(&said, "SELECT r() = r() FROM t", "SELECT true FROM t", VOLATILE);
        // One call is enough in a statement that writes: a volatile function sees the rows the
        // statement has written so far, and the subquery is run once, before any is.
        let sum = "CREATE FUNCTION f() RETURNS bigint LANGUAGE sql AS 'SELECT sum(a) FROM t';";
        refused_as(sum, "UPDATE t SET a = (SELECT f())", "UPDATE t SET a = f()", VOLATILE);
    }

    #[test]
    fn wherever_the_call_stands() {
        for q in [
            "SELECT a FROM t WHERE a < r()",
            "SELECT a FROM t AS x JOIN t AS y ON x.a < r()",
            "SELECT count(*) FROM t GROUP BY r()",
            "SELECT a FROM t GROUP BY a HAVING a < r()",
            "SELECT (SELECT r()) FROM t",
            "SELECT a FROM t WHERE EXISTS (SELECT 1 FROM t AS u WHERE u.a < r())",
            "WITH c AS (SELECT r() AS x) SELECT x FROM c",
            "SELECT CASE WHEN a > 0 THEN r() END FROM t",
            "SELECT coalesce(r(), 0) FROM t",
            "SELECT sum(r()) FROM t",
            "INSERT INTO t (id, a) VALUES (1, r()::integer)",
            "INSERT INTO t (id, a) SELECT id + 100, r()::integer FROM t",
            "UPDATE t SET a = r()::integer",
            "UPDATE t SET a = 1 WHERE b < r()",
            "UPDATE t SET a = 1 RETURNING r()",
            "DELETE FROM t WHERE a < r()",
            "DELETE FROM t RETURNING r()",
        ] {
            refused_as(R, q, q, VOLATILE);
        }
        // Where a call is not read at all the pair is refused for that, and refused all the same.
        for q in ["SELECT x FROM r() AS x", "SELECT a FROM t ORDER BY r()", "SELECT a FROM t LIMIT r()::integer"] {
            assert!(lower_sql(&pair(R, q, q)).is_err(), "{q}");
        }
    }

    #[test]
    fn by_any_spelling_of_the_name() {
        // The name is compared without its case, its quotes and its schema: more is refused than
        // PostgreSQL would call one function, and nothing less.
        for call in ["R()", "public.r()", "\"r\"()", "PUBLIC.\"r\"()"] {
            let q = format!("SELECT {call} FROM t");
            refused_as(R, &q, &q, VOLATILE);
        }
        for create in ["CREATE OR REPLACE FUNCTION r()", "CREATE FUNCTION public.r()", "CREATE FUNCTION \"R\"()"] {
            let ddl = R.replace("CREATE FUNCTION r()", create);
            refused_as(&ddl, "SELECT r() FROM t", "SELECT r() FROM t", VOLATILE);
        }
    }

    #[test]
    fn a_function_that_returns_a_set_is_refused() {
        // Two rows for each row of `t`, and one in the plan that read it as a value.
        for returns in ["SETOF integer", "TABLE (x integer)"] {
            let ddl = format!(
                "CREATE FUNCTION g() RETURNS {returns} LANGUAGE sql IMMUTABLE AS 'SELECT 1 UNION ALL SELECT 2';"
            );
            let (a, b) = ("SELECT count(*) FROM (SELECT g() FROM t) AS s", "SELECT count(*) FROM t");
            refused_as(&ddl, a, b, "which the DDL creates as a function that returns a set of rows");
        }
    }

    #[test]
    fn an_aggregate_the_ddl_creates_is_refused() {
        // One row, and a row for each row of `t` in the plan that read it as a value.
        let ddl = "CREATE AGGREGATE total (integer) (SFUNC = int4pl, STYPE = integer, INITCOND = '0');";
        let (a, b) = ("SELECT count(*) FROM (SELECT total(a) FROM t) AS s", "SELECT count(*) FROM t");
        refused_as(ddl, a, b, "which the DDL creates as an aggregate");
    }

    const INC: &str = "CREATE FUNCTION inc(integer) RETURNS integer LANGUAGE sql IMMUTABLE AS 'SELECT $1 + 1';";

    #[test]
    fn a_function_created_immutable_or_stable_is_a_function_of_its_arguments() {
        let q = "SELECT inc(a) FROM t";
        ok(&pair(INC, q, q));
        ok(&pair(&INC.replace("IMMUTABLE", "STABLE"), q, q));
        // And so is a function no statement of the DDL creates, as it always was.
        ok(&pair("", q, q));
        // One the DDL creates beside a volatile one is still read, where the pair calls it alone.
        ok(&pair(&format!("{INC}\n{R}"), q, q));
        refused_as(&format!("{INC}\n{R}"), "SELECT inc(a), r() FROM t", "SELECT inc(a), r() FROM t", VOLATILE);
    }

    #[test]
    fn one_volatile_function_of_a_name_makes_every_function_of_the_name_one() {
        // Which `inc` a call is depends on its arguments' types, which are not followed here.
        let other = "CREATE FUNCTION inc(text) RETURNS text LANGUAGE sql AS 'SELECT $1';";
        refused_as(&format!("{INC}\n{other}"), "SELECT inc(a) FROM t", "SELECT inc(a) FROM t", VOLATILE);
    }

    #[test]
    fn an_altered_function_is_refused_unless_only_its_owner_changed() {
        let q = "SELECT inc(a) FROM t";
        refused_as(&format!("{INC}\nALTER FUNCTION inc(integer) VOLATILE;"), q, q, "which the DDL alters");
        refused_as(&format!("{INC}\nALTER FUNCTION inc(integer) STRICT;"), q, q, "which the DDL alters");
        // What a dump writes after every function it creates.
        ok(&pair(&format!("{INC}\nALTER FUNCTION inc(integer) OWNER TO postgres;"), q, q));
        ok(&pair(&format!("{INC}\nALTER FUNCTION public.inc(integer) OWNER TO postgres;"), q, q));
    }

    /// A pair without DDL of its own, lowered against raw DDL.
    fn beside(ddl: &str, q: &str) -> Result<serde_json::Value, FrontendError> {
        lower_with_ddl(&format!("{q};\n{q};"), &format!("{TABLE}\n{ddl}"), CatalogSource::Declared)
    }

    #[test]
    fn raw_ddl_is_read_the_same_way() {
        let q = "SELECT inc(a) FROM t";
        beside(INC, q).expect("an immutable function is read");
        let refusal = |ddl: &str| match beside(ddl, q) {
            Err(FrontendError::Unsupported(m)) => m,
            other => panic!("expected an Unsupported refusal, got {other:?}: {ddl}"),
        };
        assert!(refusal(&INC.replace("IMMUTABLE", "")).contains(VOLATILE));
        // A statement the frontend's parser rejects says nothing it reads, so the function it
        // creates is not read either, whatever the statement says.
        let rejected = INC.replace("IMMUTABLE", "IMMUTABLE COST 5");
        assert!(refusal(&rejected).contains("which the DDL creates in a statement the frontend's parser does not read"));
        // A dump's owner line changes nothing, and a `ROLLBACK` takes nothing back from the list.
        beside(&format!("{INC}\nALTER FUNCTION public.inc(integer) OWNER TO postgres;"), q).expect("only the owner");
        let undone = "BEGIN;\nCREATE FUNCTION inc(integer) RETURNS integer LANGUAGE sql AS 'SELECT 1';\nROLLBACK;";
        assert!(beside(undone, q).is_err());
    }

    #[test]
    fn a_function_whose_name_is_not_readable_leaves_no_ddl_to_read() {
        let e = beside("CREATE FUNCTION (integer) RETURNS integer LANGUAGE sql AS 'SELECT 1';", "SELECT a FROM t")
            .expect_err("any call may be a call of it");
        assert!(e.to_string().contains("a function whose name is not readable"), "{e}");
    }

    #[test]
    fn the_functions_of_one_pair_are_not_the_next_pair_s() {
        let q = "SELECT r() FROM t";
        refused_as(R, q, q, VOLATILE);
        // The same call beside a DDL that creates no `r`: a name like any other again.
        ok(&pair("", q, q));
        assert!(!sqleq::is_volatile("r"));
    }

    #[test]
    fn a_binding_read_twice_is_not_its_inlined_form_beside_the_ddl_of_a_volatile_function() {
        // The check that compares two trees takes no DDL, and only the DDL says `r` is volatile.
        let p = "WITH c AS (SELECT r() AS x) SELECT p.x = q.x FROM c AS p, c AS q;\n\
                 SELECT p.x = q.x FROM (SELECT r() AS x) AS p, (SELECT r() AS x) AS q;";
        assert!(reflexive(p), "a function nothing declares is a name like any other");
        {
            let _functions = beside_ddl(&format!("{TABLE}\n{R}"));
            assert!(!reflexive(p));
            assert_eq!(reflexive_forms(p, Rewrites::ALL), None);
        }
        assert!(reflexive(p), "and is one again where the DDL is left");
        // A pair file that holds the declaration is not compared at all, whatever it declares.
        assert!(!reflexive(&format!("{TABLE}\n{R}\n{p}")));
        assert!(!reflexive(&format!("{TABLE}\n{INC}\n{p}")));
        // An immutable one is evaluated twice to one value.
        let p = p.replace("r()", "inc(1)");
        let _functions = beside_ddl(&format!("{TABLE}\n{INC}"));
        assert!(reflexive(&p));
    }
}
