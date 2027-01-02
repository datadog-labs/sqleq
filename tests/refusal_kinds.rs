// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! A refusal's kind says what Postgres makes of the input (see `FrontendError`): `parse` when its
//! grammar rejects the text, `schema` when Postgres parses it and rejects it, `unsupported` when
//! Postgres accepts it and the frontend declines, its own parser included. Each pair
//! below was run through Postgres 17, and what it said about side A is written beside the pair: its
//! error, or that it prepares. A tie-break refusal is `unsupported` although the input shown fails in
//! Postgres, because the same refusal also meets input Postgres accepts and the syntax in front of
//! the frontend cannot tell the two apart. The controls are the valid neighbours, which still lower.

use sqleq::{lower_with, CatalogSource, FrontendError};

const T: &str = r#"create table "t" ("a" INTEGER, "b" INTEGER, unique ("a"));
create table "u" ("a" INTEGER, "c" INTEGER);"#;

const BOTH: [CatalogSource; 2] = [CatalogSource::Declared, CatalogSource::InferredSeeded];

#[derive(Clone, Copy, Debug)]
enum Kind {
    Parse,
    Schema,
    Unsupported,
}

/// A refused pair: its two sides, the kind and a fragment of the reason, and Postgres's verdict on
/// side A.
struct Row {
    kind: Kind,
    a: &'static str,
    b: &'static str,
    reason: &'static str,
    postgres: &'static str,
}

const fn row(kind: Kind, a: &'static str, b: &'static str, reason: &'static str, postgres: &'static str) -> Row {
    Row { kind, a, b, reason, postgres }
}

use Kind::{Parse, Schema, Unsupported};

/// Text Postgres's grammar rejects, whatever sqlparser made of it.
const NOT_POSTGRES: &[Row] = &[
    row(Parse, r#"SELECT TOP 1 "a" FROM "t""#, r#"SELECT "a" FROM "t" LIMIT 1"#, "syntax error",
        r#"42601 syntax error at or near "1""#),
    row(Parse, r#"SELECT TRY_CAST("b" AS TEXT) FROM "t""#, r#"SELECT CAST("b" AS TEXT) FROM "t""#, "syntax error",
        r#"42601 syntax error at or near "AS""#),
    row(Parse, r#"SELECT "a" FROM "t" QUALIFY "a" > 1"#, r#"SELECT "a" FROM "t""#, "syntax error",
        r#"42601 syntax error at or near "a", with QUALIFY read as the table's alias"#),
    row(Parse, r#"SELECT 1x FROM "t""#, r#"SELECT 1 FROM "t""#, "trailing junk",
        r#"42601 trailing junk after numeric literal at or near "1x""#),
    // Two clauses sqlparser accepts and the lowering used to drop, so that each side lowered like the
    // other: Postgres's grammar has neither.
    row(Parse, r#"SELECT CAST("a" AS TEXT FORMAT 'YYYY') FROM "t""#, r#"SELECT CAST("a" AS TEXT) FROM "t""#,
        "syntax error", r#"42601 syntax error at or near "FORMAT""#),
    row(Parse, r#"SELECT "a", count(*) FROM "t" GROUP BY "a" GROUPING SETS (("a"), ())"#,
        r#"SELECT "a", count(*) FROM "t" GROUP BY "a""#, "syntax error",
        r#"42601 syntax error at or near "GROUPING""#),
];

/// Input Postgres rejects.
const REJECTED: &[Row] = &[
    row(Schema, r#"UPDATE "t" SET "b" = 1, "b" = 2"#, r#"UPDATE "t" SET "b" = 2"#, "SET assigns b twice",
        "42601 multiple assignments to same column"),
    row(Schema, r#"INSERT INTO "t" ("a", "a") VALUES (1, 2)"#, r#"INSERT INTO "t" ("a") VALUES (2)"#,
        "INSERT lists a twice", "42701 column specified more than once"),
    row(Schema, r#"DELETE FROM "t"; DELETE FROM "t" WHERE "a" = 1"#, r#"DELETE FROM "t" WHERE "a" = 2"#,
        "expected 2 queries, got 3", "not a pair"),
    row(Schema, r#"INSERT INTO "t" ("a") VALUES (1) ON CONFLICT DO UPDATE SET "b" = 1"#,
        r#"INSERT INTO "t" ("a") VALUES (1)"#, "without a conflict target",
        "42601 ON CONFLICT DO UPDATE requires inference specification or constraint name"),
    row(Schema, r#"SELECT "a" FROM "t" ORDER BY 1.5 LIMIT 1"#, r#"SELECT "a" FROM "t""#, "ORDER BY position 1.5",
        "42601 non-integer constant in ORDER BY"),
    row(Schema, r#"SELECT "a" FROM "t" ORDER BY 2 LIMIT 1"#, r#"SELECT "a" FROM "t""#,
        "ORDER BY position 2 out of range", "42P10 ORDER BY position 2 is not in select list"),
    row(Schema, r#"SELECT DISTINCT "a" FROM "t" ORDER BY "b" LIMIT 5"#, r#"SELECT "a" FROM "t""#,
        "of a SELECT DISTINCT", "42P10 for SELECT DISTINCT, ORDER BY expressions must appear in select list"),
    row(Schema, r#"SELECT "a" FROM "t" UNION SELECT "a" FROM "t" ORDER BY "b" LIMIT 5"#, r#"SELECT "a" FROM "t""#,
        "of a set operation", r#"42703 column "b" does not exist"#),
    row(Schema, r#"SELECT "a" FROM "t" WHERE ("a", "b") IN ((1, 2, 3))"#, r#"SELECT "a" FROM "t""#,
        "row IN arity mismatch", "42601 unequal number of entries in row expressions"),
    row(Schema, r#"SELECT "x" FROM (SELECT "a" FROM "t") AS "s"("x", "y")"#, r#"SELECT "a" FROM "t""#,
        "fewer columns than its alias names", "42P10 table has 1 columns available but 2 columns specified"),
    row(Schema, r#"SELECT sum() FILTER (WHERE "a" > 0) FROM "t""#, r#"SELECT count(*) FROM "t""#,
        "FILTER on argument-less SUM", "42883 function sum() does not exist"),
    row(Schema, r#"SELECT "a" FROM "t" GROUP BY 0"#, r#"SELECT "a" FROM "t""#, "GROUP BY position 0",
        "42P10 GROUP BY position 0 is not in select list"),
    row(Schema, r#"SELECT "a" FROM "t" GROUP BY 1.5"#, r#"SELECT "a" FROM "t""#, "GROUP BY position 1.5",
        "42601 non-integer constant in GROUP BY"),
    row(Schema, r#"SELECT "a" FROM "t" GROUP BY 2147483648"#, r#"SELECT "a" FROM "t""#,
        "GROUP BY position 2147483648", "42601 non-integer constant in GROUP BY"),
    row(Schema, r#"SELECT "a" FROM "t" GROUP BY -1"#, r#"SELECT "a" FROM "t""#, "GROUP BY position -1",
        "42P10 GROUP BY position -1 is not in select list"),
    row(Schema, r#"SELECT "a" FROM "t" GROUP BY -(-2)"#, r#"SELECT "a" FROM "t""#, "GROUP BY position 2",
        "42P10 GROUP BY position 2 is not in select list"),
    row(Schema, r#"SELECT count(*) FROM "t" GROUP BY 'a'"#, r#"SELECT count(*) FROM "t""#,
        "non-integer constant 'a' in GROUP BY", "42601 non-integer constant in GROUP BY"),
    row(Schema, r#"SELECT "a" FROM "t" ORDER BY TRUE LIMIT 1"#, r#"SELECT "a" FROM "t""#,
        "non-integer constant true in ORDER BY", "42601 non-integer constant in ORDER BY"),
    row(Schema, r#"SELECT "a" FROM "t" GROUP BY 2"#, r#"SELECT "a" FROM "t""#, "GROUP BY position 2",
        "42P10 GROUP BY position 2 is not in select list"),
    row(Schema, r#"SELECT count(*) FROM "t" GROUP BY 1"#, r#"SELECT count(*) FROM "t""#,
        "of an item with an aggregate in it", "42803 aggregate functions are not allowed in GROUP BY"),
    row(Schema, "SELECT *", "SELECT 1", "FROM-less SELECT *", "42601 SELECT * with no tables specified is not valid"),
    row(Schema, r#"SELECT "z".* FROM "t""#, r#"SELECT "a" FROM "t""#, "unknown qualifier z.*",
        r#"42P01 missing FROM-clause entry for table "z""#),
    row(Schema, r#"SELECT "a" AS "x", "b" AS "x" FROM "t" GROUP BY "x""#, r#"SELECT "a" FROM "t""#,
        "ambiguous GROUP BY key x", r#"42702 GROUP BY "x" is ambiguous"#),
    // A `RETURNING` item is a name the statement can see, as a select-list item is.
    row(Schema, r#"UPDATE "t" SET "a" = 1 RETURNING "zz""#, r#"UPDATE "t" SET "a" = 2 - 1 RETURNING "zz""#,
        "column zz does not exist", r#"42703 column "zz" does not exist"#),
    row(Schema, r#"DELETE FROM "t" RETURNING "zz""#, r#"DELETE FROM "t" WHERE true RETURNING "zz""#,
        "column zz does not exist", r#"42703 column "zz" does not exist"#),
    row(Schema, r#"INSERT INTO "t" ("a") VALUES (1) RETURNING "zz""#, r#"INSERT INTO "t" ("a") VALUES (2 - 1) RETURNING "zz""#,
        "column zz does not exist", r#"42703 column "zz" does not exist"#),
    row(Schema, r#"DELETE FROM "t" RETURNING "t"."zz""#, r#"DELETE FROM "t" WHERE true RETURNING "t"."zz""#,
        "column t.zz does not exist", r#"42703 column t.zz does not exist"#),
    row(Schema, r#"DELETE FROM "t" RETURNING "q".*"#, r#"DELETE FROM "t" WHERE true RETURNING "q".*"#,
        "missing FROM-clause entry for table q", r#"42P01 missing FROM-clause entry for table "q""#),
    row(Schema, r#"UPDATE "t" SET "a" = 1 RETURNING "old"."a""#, r#"UPDATE "t" SET "a" = 2 - 1 RETURNING "old"."a""#,
        "missing FROM-clause entry for table old", r#"42P01 missing FROM-clause entry for table "old" (Postgres 18 adds old and new)"#),
    // `GROUPING` over what is not a grouping expression, over too many, and inside an aggregate.
    row(Schema, r#"SELECT GROUPING("b") FROM "t" GROUP BY ROLLUP("a")"#, r#"SELECT "a" FROM "t""#,
        "arguments to GROUPING must be grouping expressions",
        "42803 arguments to GROUPING must be grouping expressions of the associated query level"),
    row(Schema, r#"SELECT GROUPING("a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a", "a") FROM "t" GROUP BY ROLLUP("a")"#,
        r#"SELECT "a" FROM "t""#, "GROUPING must have between one and 31 arguments",
        "54023 GROUPING must have fewer than 32 arguments"),
    row(Schema, r#"SELECT count(GROUPING("a")) FROM "t" GROUP BY ROLLUP("a")"#, r#"SELECT "a" FROM "t""#,
        "aggregate function calls cannot be nested", "42803 aggregate function calls cannot be nested"),
];

/// Input Postgres accepts.
const ACCEPTED: &[Row] = &[
    // An empty select list: the parser reads it (from sqlparser 0.64 on), and the frontend refuses it.
    row(Unsupported, "SELECT", "SELECT 1", "FROM-less SELECT with no projection", "prepares: a select list may be empty"),
    row(Unsupported, r#"SELECT "a" FROM ONLY "t""#, r#"SELECT "a" FROM "t""#, "ONLY in a table reference", "prepares"),
    // A catalog relation Postgres reads and the frontend does not model, not an unknown table (#202).
    row(Unsupported, r#"SELECT "relname" FROM "pg_class""#, r#"SELECT "relname" FROM "pg_class" WHERE true"#,
        "system relation", "prepares: reads pg_catalog.pg_class"),
    // Grouping sets the expansion declines (src/lower.rs, `expand_grouping_sets`): Postgres accepts each.
    row(Unsupported, r#"SELECT "a", count(*) FROM "t" GROUP BY GROUPING SETS (ROLLUP("a"), ("b"))"#,
        r#"SELECT "a" FROM "t""#, "nested in GROUPING SETS", "prepares"),
    row(Unsupported, r#"SELECT DISTINCT ON ("a") "a", count(*) FROM "t" GROUP BY ROLLUP("a")"#,
        r#"SELECT "a" FROM "t""#, "DISTINCT ON beside grouping sets", "prepares"),
    row(Unsupported, r#"SELECT * FROM "t" GROUP BY ROLLUP("a", "b")"#, r#"SELECT "a" FROM "t""#,
        "a wildcard beside grouping sets", "prepares: every column is grouped"),
    row(Unsupported, r#"SELECT (SELECT 1), count(*) FROM "t" GROUP BY ROLLUP("a")"#, r#"SELECT "a" FROM "t""#,
        "a subquery in the select list or HAVING", "prepares"),
    row(Unsupported, r#"SELECT 5 AS "x", count(*) FROM "t" GROUP BY ROLLUP("x")"#, r#"SELECT "a" FROM "t""#,
        "reads no column of the query's own tables", "prepares: x is the constant, NULL in the total row"),
    row(Unsupported, r#"SELECT count(*) FROM "t" GROUP BY GROUPING SETS ((NOT "a" = 1), ("a" <> 1))"#,
        r#"SELECT "a" FROM "t""#, "spelled differently, that lower alike", "prepares"),
    // An identifier spelled like one the frontend's own rewrites write.
    row(Unsupported, r#"SELECT 1 AS "__sqleq_x" FROM "t""#, r#"SELECT 1 AS "x" FROM "t""#,
        "reserves for its own rewrites", "prepares"),
    row(Unsupported, r#"TABLE "t""#, r#"SELECT * FROM "t""#, "parser does not read", "prepares"),
    row(Unsupported, r#"DELETE FROM "t""#, r#"SELECT "a" FROM "t""#, "DELETE paired with non-DELETE", "prepares"),
    row(Unsupported, r#"MERGE INTO "t" USING "u" ON "t"."a" = "u"."a" WHEN MATCHED THEN DELETE"#,
        r#"MERGE INTO "t" USING "u" ON "t"."a" = "u"."a" WHEN MATCHED THEN UPDATE SET "b" = 1"#, "MERGE", "prepares"),
    row(Unsupported, r#"SELECT 1 FROM "t" AS "x"("b")"#, r#"SELECT 1 FROM "t""#, "two columns", "prepares"),
    row(Unsupported, r#"SELECT "a" FROM "t" WHERE EXISTS (SELECT "t".* FROM "u")"#, r#"SELECT "a" FROM "t""#,
        "over an enclosing query's binding", "prepares"),
    row(Unsupported, r#"SELECT "t" FROM "t""#, r#"SELECT "a" FROM "t""#, "whole-row reference t", "prepares"),
    row(Unsupported, r#"SELECT "a" AS "x", "a" AS "x" FROM "t" ORDER BY "x" LIMIT 5"#, r#"SELECT "a" FROM "t""#,
        "ambiguous ORDER BY key x", "prepares"),
    row(Unsupported, r#"SELECT "a" AS "x", "a" AS "x" FROM "t" GROUP BY "x""#, r#"SELECT "a" FROM "t""#,
        "names one expression twice", "prepares"),
    // A position counts the columns `*` expands to, which are not counted here.
    row(Unsupported, r#"SELECT "t".*, count(*) FROM "t" GROUP BY 1, 2"#,
        r#"SELECT "a", "b", count(*) FROM "t" GROUP BY "a", "b""#, "at or after a * of the select list", "prepares"),
    row(Unsupported, r#"SELECT DISTINCT ON ("a") "a" FROM "t" ORDER BY "a", "b" LIMIT 1"#, r#"SELECT "a" FROM "t""#,
        "ORDER BY key is not an output column", "prepares"),
    // Postgres compares the two at their common type, numeric, and returns a numeric; cast to the
    // first argument's type, `1.5` would be the integer `2`.
    row(Unsupported, r#"SELECT NULLIF("a", 1.5) FROM "t""#, r#"SELECT NULLIF("a", 2) FROM "t""#,
        "NULLIF of a value of type INTEGER against one of type REAL", "prepares: nullif(integer, numeric) is a numeric"),
    // An argument of unknown type selects Postgres's regular-expression form, `substring(text, text)`.
    row(Unsupported, r#"SELECT SUBSTRING(CAST("a" AS TEXT) FROM '1') FROM "t""#,
        r#"SELECT SUBSTRING(CAST("a" AS TEXT) FROM 1) FROM "t""#, "SUBSTRING with a position or length of type VARCHAR",
        "prepares: the match of the pattern '1'"),
    // A system column the statement itself sets on the row `RETURNING` reads (#576): where the row
    // version landed and what wrote it, which no row that is compared holds.
    row(Unsupported, r#"UPDATE "t" SET "a" = 1 RETURNING "ctid", "t".*"#,
        r#"UPDATE "t" SET "a" = 2 - 1 RETURNING "ctid", "t".*"#, "UPDATE ... RETURNING that reads ctid", "prepares"),
    row(Unsupported, r#"INSERT INTO "t" ("a") VALUES (1) RETURNING "a", "xmin""#,
        r#"INSERT INTO "t" ("a") VALUES (2 - 1) RETURNING "a", "xmin""#, "INSERT ... RETURNING that reads xmin",
        "prepares"),
    row(Unsupported, r#"DELETE FROM "t" RETURNING "a", "xmax""#, r#"DELETE FROM "t" WHERE true RETURNING "a", "xmax""#,
        "DELETE ... RETURNING that reads xmax", "prepares"),
];

/// Tie-breaks: the input shown fails in Postgres, but the same refusal meets valid input too.
const TIE_BREAKS: &[Row] = &[
    // `SET c.x` assigns field `x` of a composite column `c`, which only the catalog can tell from
    // this table-qualified name.
    row(Unsupported, r#"UPDATE "t" SET "t"."b" = 1"#, r#"UPDATE "t" SET "b" = 1"#, "qualified SET target",
        r#"42703 column "t" of relation "t" does not exist"#),
    // A composite column is a row, so whether the right side is one is a question for the catalog.
    row(Unsupported, r#"SELECT "a" FROM "t" WHERE ("a", "b") = "a""#, r#"SELECT "a" FROM "t""#,
        "row comparison against a non-row operand", "42883 operator does not exist: record = integer"),
];

fn assert_refused(ddl: &str, r: &Row, sources: &[CatalogSource]) {
    let src = format!("{ddl}\n{};\n{};", r.a, r.b);
    for &source in sources {
        match (r.kind, lower_with(&src, source)) {
            (Parse, Err(FrontendError::Parse(m)))
            | (Schema, Err(FrontendError::Schema(m)))
            | (Unsupported, Err(FrontendError::Unsupported(m))) => {
                assert!(m.contains(r.reason), "{source:?}: refused for {m:?}, not {:?}\n{src}", r.reason)
            }
            (kind, other) => panic!(
                "{source:?}: expected a {kind:?} refusal mentioning {:?} (Postgres: {}), got {other:?}\n{src}",
                r.reason, r.postgres
            ),
        }
    }
}

#[test]
fn a_refusal_of_text_postgres_cannot_parse_is_parse() {
    for r in NOT_POSTGRES {
        assert_refused(T, r, &BOTH);
    }
}

#[test]
fn a_refusal_of_input_postgres_rejects_is_schema() {
    for r in REJECTED {
        assert_refused(T, r, &BOTH);
    }
}

#[test]
fn a_refusal_of_input_postgres_accepts_is_unsupported() {
    for r in ACCEPTED.iter().chain(TIE_BREAKS) {
        assert_refused(T, r, &BOTH);
    }
    // Only the inferring modes type `$N` and attribute a bare column. Each query types on its own in
    // Postgres; under one `$1` they would need two types.
    let typed = r#"create table "t" ("a" INTEGER, "b" VARCHAR, unique ("a"));"#;
    let conflict = row(Unsupported, r#"SELECT "a" FROM "t" WHERE "a" = $1 AND "b" = $2"#,
        r#"SELECT "a" FROM "t" WHERE "a" = $2 AND "b" = $1"#, "type conflict", "both sides prepare");
    assert_refused(typed, &conflict, &[CatalogSource::InferredSeeded]);
    // Postgres types `$1` at its first use: a text on the left, the regular-expression form of
    // `substring`, and an integer on the right. Inference gives it one type, the integer. The bare
    // use is an argument of a function, which states no type, so the cast is refused before the
    // check of `substring`'s own arguments is reached.
    let position = row(Unsupported, r#"SELECT SUBSTRING("b" FROM $1) FROM "t""#,
        r#"SELECT SUBSTRING("b" FROM $1::integer) FROM "t""#, "not every use of $1 states that type",
        "both sides prepare");
    assert_refused(typed, &position, &[CatalogSource::InferredSeeded]);
    // Postgres types `$1` a `real` on the left and a `double precision` on the right, and both
    // prepare. The frontend has no class for either, and refuses a cast that not every use of the
    // parameter states.
    let floats = r#"create table "t" ("a" INTEGER, "f" DOUBLE PRECISION, unique ("a"));"#;
    let cast = row(Unsupported, r#"SELECT "a" FROM "t" WHERE "f" = $1::float4"#,
        r#"SELECT "a" FROM "t" WHERE "f" = $1"#, "not every use of $1 states that type", "both sides prepare");
    assert_refused(floats, &cast, &[CatalogSource::InferredSeeded]);
    // A name `JOIN ... USING` merged is one column to Postgres.
    let two = r#"create table "t" ("id" INTEGER, "x" INTEGER, unique ("id"));
create table "u" ("id" INTEGER, "x" INTEGER, unique ("id"));"#;
    let merged = row(Unsupported, r#"SELECT "x" FROM "t" JOIN "u" USING ("x")"#,
        r#"SELECT "t"."x" FROM "t" JOIN "u" USING ("x")"#, "ambiguous unqualified column x", "prepares");
    assert_refused(two, &merged, &[CatalogSource::InferredSeeded]);
}

#[test]
fn the_valid_neighbours_still_lower() {
    for (a, b) in [
        (r#"UPDATE "t" SET "a" = 1, "b" = 2"#, r#"UPDATE "t" SET "b" = 2, "a" = 1"#),
        (r#"SELECT "a" FROM "t" WHERE ("a", "b") IN ((1, 2))"#, r#"SELECT "a" FROM "t" WHERE "a" = 1 AND "b" = 2"#),
        (r#"SELECT "a" FROM "t" ORDER BY 1 LIMIT 1"#, r#"SELECT "a" FROM "t" ORDER BY "a" LIMIT 1"#),
        (r#"SELECT "x" FROM (SELECT "a" FROM "t") AS "s"("x")"#, r#"SELECT "a" FROM "t""#),
        // Postgres 16 and later accept a derived table with no alias.
        (r#"SELECT "a" FROM (SELECT "a" FROM "t")"#, r#"SELECT "a" FROM "t""#),
        // A shorter list renames the first columns and keeps the rest.
        (r#"SELECT "x", "b" FROM (SELECT "a", "b" FROM "t") AS "s"("x")"#, r#"SELECT "a", "b" FROM "t""#),
        (
            r#"SELECT "a" FROM "t" UNION SELECT "a" FROM "t" ORDER BY "a" LIMIT 5"#,
            r#"SELECT "a" FROM "t" UNION SELECT "a" FROM "t" ORDER BY 1 LIMIT 5"#,
        ),
        (r#"SELECT DISTINCT "a" FROM "t" ORDER BY "a" LIMIT 5"#, r#"SELECT DISTINCT "a" FROM "t" ORDER BY 1 LIMIT 5"#),
        // `RETURNING` names that do resolve: a system column the statement does not set, a wildcard, an
        // alias, an expression, and a subquery's own scope.
        (
            r#"UPDATE "t" SET "a" = 1 RETURNING "tableoid", "t".*"#,
            r#"UPDATE "t" SET "a" = 2 - 1 RETURNING "tableoid", "t".*"#,
        ),
        (r#"DELETE FROM "t" AS "x" RETURNING "x"."a" + 1 AS "n", *"#, r#"DELETE FROM "t" AS "x" WHERE true RETURNING "x"."a" + 1 AS "n", *"#),
        (r#"DELETE FROM "t" RETURNING (SELECT max("c") FROM "u")"#, r#"DELETE FROM "t" WHERE true RETURNING (SELECT max("c") FROM "u")"#),
        (
            r#"INSERT INTO "t" ("a") VALUES (1) RETURNING "a", "tableoid""#,
            r#"INSERT INTO "t" ("a") VALUES (2 - 1) RETURNING "a", "tableoid""#,
        ),
        // The two system columns a `DELETE` leaves as the table held them.
        (
            r#"DELETE FROM "t" RETURNING "a", "ctid", "xmin""#,
            r#"DELETE FROM "t" WHERE true RETURNING "a", "ctid", "xmin""#,
        ),
        (r#"UPDATE "t" SET "a" = 1 RETURNING make_interval(secs => "b")"#,
            r#"UPDATE "t" SET "a" = 2 - 1 RETURNING make_interval(secs => "b")"#),
    ] {
        let src = format!("{T}\n{a};\n{b};");
        for source in BOTH {
            lower_with(&src, source).unwrap_or_else(|e| panic!("{source:?}: {e}\n{src}"));
        }
    }
}
