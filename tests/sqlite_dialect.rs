// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! The SQLite dialect (`sqleq::Dialect::Sqlite`, `sqleq-frontend --dialect sqlite`): what it lowers,
//! how the plan differs from the one PostgreSQL's reading of the same text makes, and what it
//! refuses by name.
//!
//! The dialect is sound by refusal (`src/sqlite.rs`): a pair goes through PostgreSQL's lowering only
//! where SQLite 3.55 gives the text the same meaning over typed rows, the databases whose values
//! are of the kind their column declares. So the tests come in three kinds. A pair of the shared
//! subset lowers, and to the plan PostgreSQL makes of the same pair spelled its way, over the
//! tables as SQLite holds their rows. A pair SQLite reads otherwise than PostgreSQL in a way the
//! plan can state (the place of NULLs in an order, a name in any case and any quotes, a primary key
//! that holds NULL, a float written out) lowers to the plan of that other reading. And everything
//! else is refused, each refusal naming what was not read.
//!
//! What SQLite makes of each pair is not checked here: that is the fuzz axis, on the SQLite
//! compiled into `sqleq-fuzz`, over the pinned pairs in `tests/pairs-sqlite`.

use serde_json::{json, Value};
use sqleq::{lower_with, lower_with_dialect, pair_orderings, CatalogSource, Dialect, FrontendError, Order, Unordered};

/// Three tables as SQLite declares them: names in three kinds of quotes and in mixed case, the
/// types of the four kinds, a row id, a key of two columns, a `UNIQUE`, a `FOREIGN KEY` written on
/// a column, and the clauses that say nothing of what a row holds.
const LITE_DDL: &str = "
CREATE TABLE IF NOT EXISTS \"Team\" (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  `Title` TEXT NOT NULL,
  [budget] REAL DEFAULT 0,
  founded DATE,
  city VARCHAR(40)
);
CREATE TABLE staff (
  id INTEGER PRIMARY KEY,
  name TEXT,
  team INTEGER REFERENCES Team(id) ON DELETE CASCADE,
  pay INT,
  rate FLOAT,
  joined DATETIME,
  code CHAR(3) UNIQUE
);
CREATE TABLE tag (staff BIGINT, label TEXT, PRIMARY KEY (staff, label));
";

/// The same three tables as PostgreSQL declares them, as the SQLite reading hands them on: every
/// name in lower case, an integer of 64 bits, a string of no length, a date as the string a typed
/// row holds there, and `NOT NULL` on a key only where SQLite enforces it.
const PG_DDL: &str = r#"
CREATE TABLE "team" (
  "id" bigint NOT NULL,
  "title" text NOT NULL,
  "budget" double precision,
  "founded" text,
  "city" text,
  PRIMARY KEY ("id")
);
CREATE TABLE "staff" (
  "id" bigint NOT NULL,
  "name" text,
  "team" bigint,
  "pay" bigint,
  "rate" double precision,
  "joined" text,
  "code" text,
  PRIMARY KEY ("id"),
  UNIQUE ("code"),
  FOREIGN KEY ("team") REFERENCES "team" ("id")
);
CREATE TABLE "tag" ("staff" bigint, "label" text, UNIQUE ("staff", "label"));
"#;

fn sqlite_over(ddl: &str, a: &str, b: &str) -> Result<Value, FrontendError> {
    lower_with_dialect(&format!("{ddl}\n{a};\n{b};\n"), CatalogSource::Declared, Dialect::Sqlite)
}

fn sqlite(a: &str, b: &str) -> Result<Value, FrontendError> {
    sqlite_over(LITE_DDL, a, b)
}

fn postgres(a: &str, b: &str) -> Result<Value, FrontendError> {
    lower_with(&format!("{PG_DDL}\n{a};\n{b};\n"), CatalogSource::Declared)
}

/// The plan's two queries: what a prover reads of the pair.
fn queries(plan: &Value) -> &Value {
    &plan["queries"]
}

/// The refusal of what was lowered, which must be one: its kind and its text.
#[track_caller]
fn refusal_of(got: Result<Value, FrontendError>, what: &str) -> (&'static str, String) {
    match got {
        Ok(_) => panic!("lowered, and should have been refused: {what}"),
        Err(FrontendError::Parse(m)) => ("parse", m),
        Err(FrontendError::Unsupported(m)) => ("unsupported", m),
        Err(FrontendError::Schema(m)) => ("schema", m),
        Err(FrontendError::ParameterMisaligned(m)) => ("parameter-misaligned", m),
    }
}

/// The query, as both sides of a pair, is refused as `unsupported`, for a reason that says
/// `fragment`.
#[track_caller]
fn refused(q: &str, fragment: &str) {
    let (kind, why) = refusal_of(sqlite(q, q), q);
    assert_eq!(kind, "unsupported", "{q}: {why}");
    assert!(why.contains(fragment), "{q}\n  refused for: {why}\n  expected to say: {fragment}");
}

fn table_refused(ddl: &str, fragment: &str) {
    let (kind, why) = refusal_of(sqlite_over(ddl, "SELECT 1", "SELECT 1"), ddl);
    assert_eq!(kind, "unsupported", "{ddl}: {why}");
    assert!(why.contains(fragment), "{ddl}\n  refused for: {why}\n  expected to say: {fragment}");
}

/// The query, as both sides of a pair, lowers.
#[track_caller]
fn read(q: &str) -> Value {
    sqlite(q, q).unwrap_or_else(|e| panic!("{q}\n  refused: {e}"))
}

/// Pairs of the shared subset, as (SQLite's spelling, PostgreSQL's spelling) of each side. SQLite's
/// spelling uses what only it has where that changes nothing: backticks and brackets, any case for
/// a name, a `JOIN` with no `ON`, a number with a point.
const SHARED: &[[(&str, &str); 2]] = &[
    [
        ("SELECT ID FROM Staff WHERE TEAM = 1", r#"SELECT "id" FROM "staff" WHERE "team" = 1"#),
        ("SELECT `id` FROM [staff] WHERE 1 = \"Team\"", r#"SELECT "id" FROM "staff" WHERE 1 = "team""#),
    ],
    [
        (
            "SELECT s.name FROM staff s JOIN team t ON s.team = t.id",
            r#"SELECT "s"."name" FROM "staff" "s" JOIN "team" "t" ON "s"."team" = "t"."id""#,
        ),
        (
            "SELECT s.name FROM Team AS T INNER JOIN staff AS S ON t.id = s.team",
            r#"SELECT "s"."name" FROM "team" AS "t" INNER JOIN "staff" AS "s" ON "t"."id" = "s"."team""#,
        ),
    ],
    [
        ("SELECT name FROM staff WHERE name = 'it''s'", r#"SELECT "name" FROM "staff" WHERE "name" = 'it''s'"#),
        ("SELECT name FROM staff WHERE 'bob' <> name", r#"SELECT "name" FROM "staff" WHERE 'bob' <> "name""#),
    ],
    [
        (
            "SELECT team, COUNT(*) AS n FROM staff GROUP BY team HAVING COUNT(*) > 1",
            r#"SELECT "team", COUNT(*) AS "n" FROM "staff" GROUP BY "team" HAVING COUNT(*) > 1"#,
        ),
        (
            "SELECT team, COUNT(id) AS n FROM staff GROUP BY 1 HAVING COUNT(id) > 1",
            r#"SELECT "team", COUNT("id") AS "n" FROM "staff" GROUP BY 1 HAVING COUNT("id") > 1"#,
        ),
    ],
    [
        ("SELECT id FROM team WHERE budget > 1.50", r#"SELECT "id" FROM "team" WHERE "budget" > float8 '1.5'"#),
        ("SELECT id FROM team WHERE NOT budget <= -0.25", r#"SELECT "id" FROM "team" WHERE NOT "budget" <= float8 '-0.25'"#),
    ],
    [
        (
            "SELECT id FROM staff WHERE team IN (SELECT id FROM team)",
            r#"SELECT "id" FROM "staff" WHERE "team" IN (SELECT "id" FROM "team")"#,
        ),
        (
            "SELECT s.id FROM staff s WHERE EXISTS (SELECT 1 FROM team t WHERE t.id = s.team)",
            r#"SELECT "s"."id" FROM "staff" "s" WHERE EXISTS (SELECT 1 FROM "team" "t" WHERE "t"."id" = "s"."team")"#,
        ),
    ],
    [
        (
            "SELECT CASE WHEN pay > 10 THEN 'hi' ELSE 'lo' END AS band FROM staff",
            r#"SELECT CASE WHEN "pay" > 10 THEN 'hi' ELSE 'lo' END AS "band" FROM "staff""#,
        ),
        (
            "SELECT COALESCE(name, code, 'none') AS band FROM staff WHERE pay BETWEEN 1 AND 9 OR name IS NULL",
            r#"SELECT COALESCE("name", "code", 'none') AS "band" FROM "staff" WHERE "pay" BETWEEN 1 AND 9 OR "name" IS NULL"#,
        ),
    ],
    [
        (
            "SELECT name FROM staff UNION SELECT label FROM tag EXCEPT SELECT city FROM team",
            r#"(SELECT "name" FROM "staff" UNION SELECT "label" FROM "tag") EXCEPT SELECT "city" FROM "team""#,
        ),
        (
            "SELECT id FROM team UNION ALL SELECT pay FROM staff",
            r#"SELECT "id" FROM "team" UNION ALL SELECT "pay" FROM "staff""#,
        ),
    ],
    [
        (
            "WITH c AS (SELECT id, team FROM staff WHERE pay IN (1, 2, 3)) SELECT x.id FROM c x",
            r#"WITH "c" AS (SELECT "id", "team" FROM "staff" WHERE "pay" IN (1, 2, 3)) SELECT "x"."id" FROM "c" "x""#,
        ),
        (
            "SELECT x.id FROM (SELECT id, team FROM staff) x WHERE x.team >= 1 AND x.team <= 3",
            r#"SELECT "x"."id" FROM (SELECT "id", "team" FROM "staff") "x" WHERE "x"."team" >= 1 AND "x"."team" <= 3"#,
        ),
    ],
    [
        (
            "SELECT s.* FROM staff s LEFT JOIN team t ON s.team = t.id WHERE t.id IS NULL",
            r#"SELECT "s".* FROM "staff" "s" LEFT JOIN "team" "t" ON "s"."team" = "t"."id" WHERE "t"."id" IS NULL"#,
        ),
        (
            "SELECT * FROM staff s WHERE NOT EXISTS (SELECT 1 FROM team t WHERE s.team = t.id)",
            r#"SELECT * FROM "staff" "s" WHERE NOT EXISTS (SELECT 1 FROM "team" "t" WHERE "s"."team" = "t"."id")"#,
        ),
    ],
    [
        (
            "SELECT COUNT(DISTINCT team) AS n, SUM(pay) AS s, MIN(joined) AS j, MAX(rate) AS r FROM staff",
            r#"SELECT COUNT(DISTINCT "team") AS "n", SUM("pay") AS "s", MIN("joined") AS "j", MAX("rate") AS "r" FROM "staff""#,
        ),
        (
            "SELECT s.id, t.id FROM staff s JOIN team t",
            r#"SELECT "s"."id", "t"."id" FROM "staff" "s" CROSS JOIN "team" "t""#,
        ),
    ],
    [
        (
            "SELECT id FROM staff WHERE pay = (SELECT MAX(pay) FROM staff) AND joined < (SELECT MIN(founded) FROM team)",
            r#"SELECT "id" FROM "staff" WHERE "pay" = (SELECT MAX("pay") FROM "staff") AND "joined" < (SELECT MIN("founded") FROM "team")"#,
        ),
        (
            "SELECT id FROM team WHERE budget > 3 AND budget <> - 1",
            r#"SELECT "id" FROM "team" WHERE "budget" > float8 '3.0' AND "budget" <> float8 '-1.0'"#,
        ),
    ],
];

#[test]
fn a_pair_of_the_shared_subset_lowers_to_the_plan_postgres_makes_of_it() {
    for [(lite_a, pg_a), (lite_b, pg_b)] in SHARED {
        let lite = sqlite(lite_a, lite_b).unwrap_or_else(|e| panic!("{lite_a}\n{lite_b}\n  refused: {e}"));
        let pg = postgres(pg_a, pg_b).unwrap_or_else(|e| panic!("{pg_a}\n{pg_b}\n  refused: {e}"));
        assert_eq!(queries(&lite), queries(&pg), "{lite_a}\n{lite_b}");
        assert_eq!(lite["schemas"], pg["schemas"], "{lite_a}");
    }
}

#[test]
fn the_plan_names_its_dialect_and_postgres_plans_do_not() {
    let [(lite_a, pg_a), (lite_b, pg_b)] = SHARED[0];
    assert_eq!(sqlite(lite_a, lite_b).unwrap()["dialect"], "sqlite");
    assert!(postgres(pg_a, pg_b).unwrap().get("dialect").is_none(), "a PostgreSQL plan is the plan it always was");
}

/// The dialect is entered for one lowering and left after it, refused or not: a PostgreSQL pair
/// lowered next on the same thread is read as PostgreSQL.
#[test]
fn the_dialect_does_not_outlive_its_lowering() {
    let [(_, pg_a), (_, pg_b)] = SHARED[2];
    let before = postgres(pg_a, pg_b).unwrap();
    read("SELECT id FROM staff");
    assert_eq!(postgres(pg_a, pg_b).unwrap(), before);
    refused("SELECT HEX(name) AS h FROM staff", "the function HEX");
    assert_eq!(postgres(pg_a, pg_b).unwrap(), before);
    // To PostgreSQL the untyped literal '1' takes the type of what it meets; had the SQLite reading
    // stayed entered, this would be a conversion, and refused.
    postgres(r#"SELECT "id" FROM "staff" WHERE "id" = '1'"#, r#"SELECT "id" FROM "staff" WHERE "id" = 1"#).unwrap();
}

/// The frontend's finding about the order of the two queries' rows, as the plan states it.
fn order(a: &str, b: &str) -> Value {
    sqlite(a, b).unwrap_or_else(|e| panic!("{a}\n{b}\n  refused: {e}"))["order"]["finding"].clone()
}

/// SQLite sorts a NULL below every value: first in an ascending order, last in a descending one.
/// PostgreSQL's default is the other way round, so a key that does not say is read as SQLite's.
#[test]
fn an_order_puts_nulls_where_sqlite_does() {
    let q = |order: &str| format!("SELECT id, pay FROM staff ORDER BY {order}");
    assert_eq!(order(&q("pay"), &q("pay NULLS FIRST")), "same");
    assert_eq!(order(&q("pay ASC"), &q("pay NULLS FIRST")), "same");
    assert_eq!(order(&q("pay DESC"), &q("pay DESC NULLS LAST")), "same");
    assert_eq!(order(&q("pay DESC, name"), &q("pay DESC NULLS LAST, name ASC NULLS FIRST")), "same");
    // And not PostgreSQL's own default, under which each of these pairs is one order.
    assert_eq!(order(&q("pay"), &q("pay NULLS LAST")), "unordered");
    assert_eq!(order(&q("pay DESC"), &q("pay DESC NULLS FIRST")), "unordered");
    let pg = |order: &str| format!(r#"SELECT "id", "pay" FROM "staff" ORDER BY {order}"#);
    assert_eq!(postgres(&pg(r#""pay""#), &pg(r#""pay" NULLS LAST"#)).unwrap()["order"]["finding"], "same");

    // What a tool that runs the pair is told: the columns each query sorts by, and the finding.
    let pair = format!("{LITE_DDL}\n{};\n{};\n", q("pay DESC, 1"), q("2 DESC NULLS LAST, id"));
    let found = pair_orderings(&pair, Dialect::Sqlite).expect("both queries end in an ORDER BY");
    assert_eq!(found.order, Order::Same);
    let columns = |side: usize| found.sorted[side].as_ref().map(|keys| keys.columns.clone());
    assert_eq!((columns(0), columns(1)), (Some(vec![1, 0]), Some(vec![1, 0])));
    // A pair the dialect does not read is still told what its text says.
    let unread = format!("{LITE_DDL}\nSELECT pay & 1 FROM staff ORDER BY 1;\nSELECT pay & 1 FROM staff;\n");
    assert_eq!(pair_orderings(&unread, Dialect::Sqlite).map(|f| f.order), Some(Order::Unordered(Unordered::OneSide)));
    let unread = format!("{LITE_DDL}\nSELECT pay & 1 FROM staff ORDER BY 1;\nSELECT 1 & pay FROM staff ORDER BY 1 DESC;\n");
    assert_eq!(pair_orderings(&unread, Dialect::Sqlite).map(|f| f.order), Some(Order::Unordered(Unordered::NotCompared)));
}

/// An `ORDER BY` name that is no alias of the select list is one SQLite looks up among the tables,
/// where PostgreSQL reads the column of that name the select returns. With two tables that have
/// it SQLite rejects the query, and under a set operation goes on to the next query's columns.
#[test]
fn an_order_by_name_is_read_where_sqlite_finds_what_the_plan_reads() {
    let joined = "FROM staff s JOIN team t ON s.team = t.id";
    refused(&format!("SELECT s.id {joined} ORDER BY id"), "the ORDER BY key id: no alias of the select list");
    read(&format!("SELECT s.id AS id {joined} ORDER BY id"));
    read(&format!("SELECT s.id {joined} ORDER BY s.id"));
    read(&format!("SELECT s.id {joined} ORDER BY 1"));
    // One table has the name: it is that table's column to both.
    read(&format!("SELECT s.name {joined} ORDER BY name"));
    // A derived table, or a WITH query, may have a column of any name.
    refused("SELECT s.id FROM staff s JOIN (SELECT team FROM staff) d ON d.team = s.team ORDER BY id", "the ORDER BY key id");
    refused("WITH tag AS (SELECT id FROM team) SELECT s.id FROM staff s JOIN tag g ON g.id = s.team ORDER BY id", "the ORDER BY key id");
    read("WITH c AS (SELECT id FROM team) SELECT s.id FROM staff s JOIN tag g ON g.staff = s.id ORDER BY id");
    // Under a set operation SQLite finds `id` in the second query, as its second column.
    refused(
        &format!("SELECT s.id, s.pay {joined} UNION SELECT pay, id FROM staff ORDER BY id"),
        "reads off another query of the set operation",
    );
    read("SELECT id, pay FROM staff UNION SELECT pay, id FROM staff ORDER BY id");
    refused("SELECT id, pay FROM staff UNION SELECT pay, id FROM staff ORDER BY staff.id", "reads a position or a column's name");
    // An alias is read first by both, as the whole of a key, and inside one by SQLite alone.
    assert_eq!(order("SELECT pay AS name FROM staff ORDER BY name", "SELECT pay AS name FROM staff ORDER BY 1"), "same");
    refused("SELECT pay AS wage FROM staff ORDER BY CASE WHEN wage > 1 THEN 1 ELSE 2 END", "the select alias wage named in an ORDER BY key");
}

/// A name is matched whatever the case of its ASCII letters, a table's too, and is read in double
/// quotes, in backticks and in brackets. One in single quotes is a string.
#[test]
fn a_name_is_matched_in_any_case_and_read_in_any_quotes() {
    let plain = read("SELECT name, pay FROM staff WHERE team = 1");
    for q in [
        "SELECT NAME, Pay FROM STAFF WHERE TeAm = 1",
        "SELECT \"Name\", `PAY` FROM [Staff] WHERE [team] = 1",
        "SELECT S.name, s.PAY FROM staff AS s WHERE S.team = 1",
    ] {
        assert_eq!(queries(&read(q)), queries(&plain), "{q}");
    }
    // A name with a blank or a sign, in quotes.
    let ddl = "CREATE TABLE \"Order Line\" (`Unit Price (USD)` REAL, [% off] INTEGER, \"a-b/c\" TEXT);";
    let q = "SELECT `unit price (usd)`, \"% OFF\", [A-B/C] FROM [order line]";
    sqlite_over(ddl, q, q).unwrap_or_else(|e| panic!("{q}\n  refused: {e}"));
    refused("SELECT id AS 'n' FROM staff", "a string after AS: SQLite reads a name there, an alias");
    refused("SELECT id 'n' FROM staff", "SQLite reads a name there, an alias");
    refused("SELECT \"na\"\"me\" FROM staff", "the name \"na\"\"me\"");
    refused("SELECT nämé FROM staff", "the name nämé");
    refused("SELECT id AS $x FROM staff", "a parameter is not read in the SQLite dialect");
    // A word SQLite gives a meaning of its own is a name only in quotes.
    refused("SELECT id AS key FROM staff", "key as a name: it is a keyword of SQLite");
    refused("SELECT id AS replace FROM staff", "replace as a name");
    read("SELECT id AS \"key\", pay AS [Replace] FROM staff");
    // The row id by its three names, and the columns PostgreSQL gives every table.
    for hidden in ["rowid", "_ROWID_", "oid", "ctid", "xmin", "tableoid"] {
        refused(&format!("SELECT {hidden} FROM staff"), "it is a table's row id to SQLite");
        refused(&format!("SELECT \"{hidden}\" FROM staff"), "it is a table's row id to SQLite");
    }
    refused("SELECT main.staff.id FROM staff", "a column named with its database");
    refused("SELECT id FROM main.staff", "a table named with its database");
}

/// The tables reach the catalog as SQLite holds their rows: see `LITE_DDL` and `PG_DDL`.
#[test]
fn a_table_is_what_sqlite_holds_its_rows_to() {
    let plan = read("SELECT s.id, s.team, s.pay, s.code, g.staff, t.city FROM staff s JOIN tag g ON g.staff = s.id JOIN team t ON t.id = s.team");
    let schema = |name: &str| {
        plan["schemas"].as_array().unwrap().iter().find(|s| s["name"] == name).unwrap_or_else(|| panic!("no table {name}")).clone()
    };
    let (team, staff, tag) = (schema("team"), schema("staff"), schema("tag"));
    assert_eq!(team["types"], json!(["INTEGER", "VARCHAR", "VARBINARY", "VARCHAR", "VARCHAR"]));
    assert_eq!(staff["types"], json!(["INTEGER", "VARCHAR", "INTEGER", "INTEGER", "VARBINARY", "VARCHAR", "VARCHAR"]));
    // The row id is never NULL, and is the key. `NOT NULL` is said where the column says it.
    assert_eq!(team["key"], json!([[0]]));
    assert_eq!(team["nullable"], json!([false, false, true, true, true]));
    assert_eq!(staff["nullable"], json!([false, true, true, true, true, true, true]));
    assert_eq!(staff["unique"], json!([[6]]));
    assert_eq!(staff["references"], json!([{"columns": [2], "table": 0, "to": [0]}]));
    // A primary key that is not the row id holds NULL: a key of the rows without one, no more.
    assert_eq!(tag["key"], json!([]));
    assert_eq!(tag["unique"], json!([[0, 1]]));
    assert_eq!(tag["nullable"], json!([true, true]));
    // Every integer type is of 64 bits, and a `VARCHAR(40)` or a `CHAR(3)` of no length.
    let limits = |s: &Value| s["limits"].as_array().cloned().unwrap_or_default();
    assert!(limits(&staff).contains(&json!({"bits": 64, "column": 3})), "{staff}");
    assert!(limits(&tag).contains(&json!({"bits": 64, "column": 0})), "{tag}");
    for s in [&team, &staff, &tag] {
        assert!(limits(s).iter().all(|l| l.get("bits") == Some(&json!(64))), "{s}");
    }

    // What SQLite enforces and the plan does not carry is said of the table: a CHECK, and a
    // FOREIGN KEY between columns of two kinds, to a table created later, or to no key.
    let lacks = |ddl: &str| -> Vec<String> {
        let plan = sqlite_over(ddl, "SELECT 1 FROM c", "SELECT 1 FROM c").unwrap_or_else(|e| panic!("{ddl}\n  refused: {e}"));
        let c = plan["schemas"].as_array().unwrap().iter().find(|s| s["name"] == "c").expect("table c").clone();
        assert!(c.get("references").is_none(), "{c}");
        c["left_out"].as_array().cloned().unwrap_or_default().iter().map(|l| l["what"].as_str().unwrap_or("").to_string()).collect()
    };
    let p = "CREATE TABLE p (id INTEGER PRIMARY KEY, word TEXT, n INTEGER);";
    assert_eq!(lacks("CREATE TABLE c (n INTEGER CHECK (n > 0), m INTEGER, CHECK (m <> n));"), ["2 CHECK constraint(s), which the SQLite dialect does not read"]);
    let said = lacks(&format!("{p} CREATE TABLE c (pid TEXT REFERENCES p (id));"));
    assert!(said.len() == 1 && said[0].contains("between pid and id of p, columns of two kinds"), "{said:?}");
    let said = lacks(&format!("CREATE TABLE c (pid INTEGER REFERENCES p (id)); {p}"));
    assert!(said.len() == 1 && said[0].contains("to p, a table not created before it"), "{said:?}");
    let said = lacks(&format!("{p} CREATE TABLE c (pid INTEGER, FOREIGN KEY (pid) REFERENCES p (n));"));
    assert!(said.len() == 1 && said[0].contains("to columns of p that are not a key of it"), "{said:?}");
    // With no columns named, the parent's primary key; and a table may refer to itself.
    let carried = sqlite_over(
        &format!("{p} CREATE TABLE c (id INTEGER PRIMARY KEY, pid INTEGER REFERENCES p, boss INTEGER REFERENCES c (id));"),
        "SELECT 1 FROM c",
        "SELECT 1 FROM c",
    )
    .unwrap();
    let c = carried["schemas"].as_array().unwrap().iter().find(|s| s["name"] == "c").unwrap().clone();
    assert_eq!(c["references"].as_array().map(Vec::len), Some(2), "{c}");
    assert!(c.get("left_out").is_none(), "{c}");
    // A default says nothing of the rows a table holds, and a TEXT with a length is a string
    // column of no length, as a VARCHAR is.
    let q = "SELECT word FROM c WHERE word = 'none'";
    let plan = sqlite_over("CREATE TABLE c (word TEXT(20) DEFAULT 'none', n INTEGER DEFAULT 0);", q, q)
        .unwrap_or_else(|e| panic!("refused: {e}"));
    assert_eq!(plan["schemas"][0]["types"], json!(["VARCHAR", "INTEGER"]));
}

/// A table SQLite holds to other rules than the ones read, or whose rows are of no one kind, is
/// refused, and the pair with it.
#[test]
fn a_table_the_dialect_does_not_read_is_refused() {
    for ty in ["NUMERIC", "DECIMAL(10,2)", "BOOLEAN", "BLOB", "FLOAT(10)", "DATETIME(6)", "JSON", "TIME"] {
        table_refused(&format!("CREATE TABLE t (c {ty});"), "a column of type");
    }
    table_refused("CREATE TABLE t (id INTEGER PRIMARY KEY, n INTEGER) WITHOUT ROWID;", "this states something more");
    table_refused("CREATE TABLE t (n INTEGER) STRICT;", "this states something more");
    table_refused("CREATE TEMP TABLE t (n INTEGER);", "this states something more");
    table_refused("CREATE TABLE t (n INTEGER); CREATE TABLE u AS SELECT n FROM t;", "this states something more");
    table_refused("CREATE TABLE t (n INTEGER); CREATE TABLE T (m INTEGER);", "the table is created twice");
    table_refused("CREATE TABLE t (n INTEGER, N TEXT);", "two columns named n");
    table_refused("CREATE TABLE t (a INTEGER PRIMARY KEY, b INTEGER, PRIMARY KEY (b));", "two primary keys");
    table_refused("CREATE TABLE t (a TEXT PRIMARY KEY AUTOINCREMENT);", "AUTOINCREMENT on a");
    table_refused("CREATE TABLE t (a INT PRIMARY KEY AUTOINCREMENT);", "AUTOINCREMENT on a");
    table_refused("CREATE TABLE t (a INTEGER, b TEXT, UNIQUE (a, a));", "a key over the column a twice");
    table_refused("CREATE TABLE t (a INTEGER, UNIQUE (z));", "a key over z, which is not a column of the table");
    table_refused("CREATE TABLE t (a INTEGER, b TEXT, PRIMARY KEY (a DESC));", "which is not a column by its name");
    table_refused("CREATE TABLE t (a TEXT COLLATE NOCASE);", "the column option COLLATE");
    table_refused("CREATE TABLE t (a INTEGER GENERATED ALWAYS AS (1));", "the column option");
    table_refused("CREATE TABLE t (rowid INTEGER);", "the name rowid");
    table_refused("CREATE TABLE t (key INTEGER);", "key as a name");
    table_refused("CREATE TABLE main.t (a INTEGER);", "a table named with its database");
    table_refused("CREATE TABLE t (a INTEGER, FOREIGN KEY (z) REFERENCES t (a));", "a FOREIGN KEY over z, a column the table does not have");
    table_refused("CREATE TABLE sqlite_t (a INTEGER);", "a name that begins with sqlite_");
    table_refused("CREATE TABLE \"SQLite_t\" (a INTEGER);", "a name that begins with sqlite_");
    table_refused("CREATE VIRTUAL TABLE t USING fts5 (a);", "the SQLite dialect reads CREATE TABLE");
    table_refused("CREATE TABLE t (a INTEGER); CREATE VIEW v AS SELECT a FROM t;", "the SQLite dialect reads CREATE TABLE");
    table_refused("CREATE TABLE t (a INTEGER); INSERT INTO t VALUES (1);", "the SQLite dialect reads CREATE TABLE");
    // `INTEGER PRIMARY KEY DESC` is no row id, and holds NULL: the parser does not read it.
    let got = sqlite_over("CREATE TABLE t (a INTEGER PRIMARY KEY DESC);", "SELECT 1", "SELECT 1");
    let (kind, why) = refusal_of(got, "INTEGER PRIMARY KEY DESC");
    assert!(matches!(kind, "parse" | "unsupported"), "{kind}: {why}");
}

/// A number with a point is a float, the one it spells, where PostgreSQL has a `numeric`. An
/// integer written out beside a float is that float, which it is to SQLite as long as a float
/// holds it exactly.
#[test]
fn a_number_with_a_point_is_the_float_it_spells() {
    let q = |n: &str| format!("SELECT id FROM team WHERE budget > {n}");
    let plan = read(&q("1.5"));
    for same in ["1.50", "01.5", "1.500000"] {
        assert_eq!(queries(&read(&q(same))), queries(&plan), "{same}");
    }
    assert_ne!(queries(&read(&q("1.25"))), queries(&plan));
    assert_ne!(queries(&read(&q("-1.5"))), queries(&plan));
    read(&q("9007199254740992"));
    refused(&q("9007199254740993"), "an integer held against a float");
    refused(&q("1e3"), "the number 1e3");
    refused(&q("1."), "the number 1.");
    refused(&q(".5"), "the number .5");
    refused(&q("0x10"), "not a token the SQLite dialect reads");
    refused(&q("1234567890123456.5"), "a number with a point of at most 15");
    refused("SELECT id FROM staff WHERE pay = 1234567890123456789", "a whole number of at most 18 digits");
    read("SELECT id FROM staff WHERE pay = -123456789012345678");
    // An integer column beside a float one: SQLite compares the two numbers as they are, and the
    // plan would make the integer a float. A float written out is read, as the whole number the
    // integer is held against (`a_comparison_converts_by_the_affinity_of_a_column`).
    refused("SELECT id FROM staff WHERE pay < rate", "an integer held against a float");
    refused("SELECT id FROM staff WHERE pay = (SELECT MAX(budget) FROM team)", "SQLite compares the two numbers as they are");
    // A sum of floats is the order SQLite read the rows in.
    refused("SELECT SUM(rate) FROM staff", "SUM adds in floating point");
}

/// The condition of `SELECT id FROM staff WHERE {condition}`, as the plan writes it. The columns of
/// `staff` are `id`, `name`, `team`, `pay`, `rate`, `joined` and `code`, from `c0` on.
#[track_caller]
fn condition(condition: &str) -> String {
    let q = format!("SELECT id FROM staff WHERE {condition}");
    let plan = read(&q);
    let filter = &queries(&plan)[0]["project"]["source"]["filter"]["condition"];
    assert!(!filter.is_null(), "{q}: no condition in {plan}");
    written(filter)
}

/// The two conditions, each over `staff`, lower to one plan.
#[track_caller]
fn one_condition(a: &str, b: &str) {
    one_plan(&format!("SELECT id FROM staff WHERE {a}"), &format!("SELECT id FROM staff WHERE {b}"));
}

/// SQLite converts one side of a comparison of two kinds before it compares, by the affinity of
/// the other: a number written out and held against a column of strings is its text, and a string
/// held against a column of numbers is the number it spells. Each lowers to the plan of the
/// comparison of one kind that says the same.
#[test]
fn a_comparison_converts_by_the_affinity_of_a_column() {
    // A column of strings and a number written out: the text SQLite writes the number as.
    one_condition("name = 1", "name = '1'");
    one_condition("name <> 007", "name <> '7'");
    one_condition("name < -1", "name < '-1'");
    one_condition("1 = name", "'1' = name");
    one_condition("code >= 7", "code >= '7'");
    one_condition("name = 1.5", "name = '1.5'");
    one_condition("name >= 2.50", "name >= '2.5'");
    one_condition("name = 100.0", "name = '100.0'");
    // A column of numbers and a string written out: the number the string spells, between blanks
    // and under a sign.
    one_condition("pay = '1'", "pay = 1");
    one_condition("pay = ' 7 '", "pay = 7");
    one_condition("pay = '+7'", "pay = 7");
    one_condition("pay = '-7'", "pay = -7");
    one_condition("pay = '2.0'", "pay = 2");
    one_condition("rate = '1.5'", "rate = 1.5");
    one_condition("rate < '1'", "rate < 1.0");
    one_condition("rate >= ' 10.50'", "rate >= 10.5");
    // An integer and a number with a fraction, written out as a string or as it is: SQLite
    // compares the two numbers, so the integer is held against the whole number next to it.
    one_condition("pay > '2.5'", "pay > 2");
    one_condition("pay >= '2.5'", "pay > 2");
    one_condition("pay < '2.5'", "pay < 3");
    one_condition("pay <= '-2.5'", "pay < -2");
    one_condition("'2.5' < pay", "pay > 2");
    one_condition("pay > 2.5", "pay > 2");
    one_condition("pay = 2.0", "pay = 2");
    // No integer equals one: `x <> x` holds in no row, and is NULL where `x` is.
    one_condition("pay = '1.5'", "pay <> pay");
    one_condition("pay <> '1.5'", "pay = pay");
    one_condition("pay = 2.5", "pay <> pay");
    // `IN` over a list, `BETWEEN` and the `CASE` of a value compare as `=` and `<=` do.
    one_condition("pay IN (1, '2')", "pay IN (1, 2)");
    one_condition("name IN (1, 'b')", "name IN ('1', 'b')");
    one_condition("pay BETWEEN '1' AND 2", "pay BETWEEN 1 AND 2");
    one_condition("CASE name WHEN 1 THEN pay ELSE 0 END = 1", "CASE name WHEN '1' THEN pay ELSE 0 END = 1");
    one_condition("CASE pay WHEN '1' THEN name END = 'a'", "CASE pay WHEN 1 THEN name END = 'a'");
    // The comparison is a value like any other, and a condition wherever one stands.
    one_plan("SELECT pay = '1', COUNT(CASE WHEN name = 1 THEN 1 END) FROM staff GROUP BY pay HAVING pay > '5'",
             "SELECT pay = 1, COUNT(CASE WHEN name = '1' THEN 1 END) FROM staff GROUP BY pay HAVING pay > 5");
    one_plan("SELECT s.id FROM staff s JOIN team t ON s.team = t.id AND t.budget > '0.5'",
             "SELECT s.id FROM staff s JOIN team t ON s.team = t.id AND t.budget > 0.5");
}

/// A number is below every string to SQLite. Where neither side is converted, or the string
/// spells no number, the comparison is of a number and a string in every row: it holds wherever
/// neither side is NULL, or nowhere, which the plan says as `x = x` or as `x <> x`.
#[test]
fn a_number_is_below_every_string() {
    // A string that spells no number stays one beside a column of numbers.
    one_condition("pay = 'abc'", "pay <> pay");
    one_condition("pay <> 'abc'", "pay = pay");
    one_condition("pay < 'abc'", "pay = pay");
    one_condition("pay > ''", "pay <> pay");
    one_condition("pay = '0x10'", "pay <> pay");
    one_condition("rate >= '1,5'", "rate <> rate");
    // A value that is computed has no affinity to convert the other side by.
    one_condition("SUBSTR(name, 1, 4) = 2014", "SUBSTR(name, 1, 4) <> SUBSTR(name, 1, 4)");
    one_condition("STRFTIME('%Y', joined) > 2010", "STRFTIME('%Y', joined) = STRFTIME('%Y', joined)");
    one_condition("pay + 0 = '1'", "pay + 0 <> pay + 0");
    one_condition("LENGTH(name) = code || ''", "LENGTH(name) <> LENGTH(name) OR code || '' <> code || ''");
    one_condition("LENGTH(name) < code || ''", "LENGTH(name) = LENGTH(name) AND code || '' = code || ''");
    // A column declared a date holds a string that spells no number: it is above every number,
    // and a string that spells a number is one beside it.
    one_condition("joined = 2020", "joined <> joined");
    one_condition("joined > 2020", "joined = joined");
    one_condition("joined > pay", "pay = pay AND joined = joined");
    one_condition("joined >= '2020'", "joined = joined");
    one_condition("joined < '2020'", "joined <> joined");
    one_condition("joined > '1e3'", "joined = joined");
    one_condition("joined BETWEEN '2020' AND '2021'", "joined = joined AND joined <> joined");
}

/// A string of a date column spells no number, so `=` of it and a string is of the two strings
/// whatever SQLite converts. An order is of the two strings where the date is computed, or the
/// string is written out and spells no number either.
#[test]
fn a_date_and_a_string_are_two_strings() {
    assert_eq!(condition("joined = '2020-01-01'"), "=(c5, 2020-01-01)");
    assert_eq!(condition("joined = '2020'"), "=(c5, 2020)");
    assert_eq!(condition("joined < '2020-01-01'"), "q_str_lt(c5, 2020-01-01)");
    assert_eq!(condition("joined >= '2019-06-01 00:00:00'"), "q_str_le(2019-06-01 00:00:00, c5)");
    assert_eq!(
        condition("joined BETWEEN '2020-01-01' AND '2020-12-31'"),
        "AND(q_str_le(2020-01-01, c5), q_str_le(c5, 2020-12-31))"
    );
    assert_eq!(condition("joined = name OR joined <> code"), "OR(=(c5, c1), <>(c5, c6))");
    assert_eq!(condition("joined = STRFTIME('%Y', joined)"), "=(c5, q_lite_strftime(%Y, c5))");
    assert_eq!(condition("COALESCE(joined, joined) < name"), "q_str_lt(COALESCE(c5, c5), c1)");
    read("SELECT s.id FROM staff s JOIN team t ON s.joined = t.city WHERE s.joined < t.founded OR s.joined = t.founded");
    read("SELECT COALESCE(joined, joined) FROM staff WHERE joined IN (SELECT founded FROM team)");
    // An order of a date column and a string that is read or computed: where the string spells a
    // number SQLite sorts it below every date, and the rows say where that is.
    for q in ["joined < name", "joined < SUBSTR(name, 1, 4)", "joined >= STRFTIME('%Y', joined)"] {
        refused(&format!("SELECT id FROM staff WHERE {q}"), "an order of a string of a column declared a date and a string");
    }
}

/// What the rows decide is refused, and so is what the plan does not tell: a string that is a
/// number in one row and none in the next, a number whose text the plan cannot write, and a value
/// whose affinity the plan has lost.
#[test]
fn a_comparison_of_two_kinds_the_rows_decide_is_refused() {
    let refused = |condition: &str, fragment: &str| refused(&format!("SELECT id FROM staff WHERE {condition}"), fragment);
    refused("'1' = 1", "both written out");
    // A column of numbers and a string that is not written out.
    for q in ["name > pay", "pay = code", "pay = name || ''", "rate = SUBSTR(name, 1, 2)", "name = rate"] {
        refused(q, "a column of numbers and a string that is not written out");
    }
    // A column of strings and a number that is computed, or one SQLite writes in other digits.
    for q in ["name = pay + 1", "name = LENGTH(code)", "pay + 0 < name", "name = 0.000986", "name = 0.1234567890123"] {
        refused(q, "SQLite compares the text it writes the number as");
    }
    // A string that spells a number the dialect does not read.
    for q in ["pay = '1e3'", "pay = '1234567890123456789'", "rate = '0.1234567890123456'", "pay = '9007199254740993.5'"] {
        refused(q, "spells a number with an exponent or in more digits");
    }
    // A `CAST` has the affinity of its type, a column of a set operation that of either side, and
    // `MIN` or `MAX` may stand for the first row of a sorted column.
    for q in [
        "CAST(name AS INTEGER) = '1'",
        "CAST(pay AS REAL) = '1'",
        "pay = (SELECT MAX(name) FROM staff)",
        "(SELECT MAX(founded) FROM team) < '2020'",
        "id IN (SELECT u.id FROM (SELECT pay AS id FROM staff UNION SELECT team FROM staff) AS u WHERE u.id = '1')",
    ] {
        refused(q, "SQLite converts by the affinity of each side");
    }
    self::refused("SELECT MAX(pay) FROM staff GROUP BY team HAVING MAX(pay) > '5'", "SQLite converts by the affinity of each side");
    // Where the reader drops what tells a column from a value, no comparison of two kinds in the
    // pair is read.
    refused("pay = '1' AND name IN (code, 'x')", "in a pair with an IN list of values that are not written out");
    refused("rate * 1.0 = '5'", "in a pair with a CAST of a number written out or of a float, or a float times 1.0");
    refused("name = CAST(5 AS INTEGER)", "in a pair with a CAST of a number written out or of a float, or a float times 1.0");
    // A cast of a float to REAL is the float in the plan, and a column of a derived table that
    // computes its value has no affinity where the cast has one.
    for q in [
        "SELECT s.id FROM (SELECT id, rate + rate AS twice FROM staff) AS s WHERE CAST(s.twice AS REAL) = '2.5'",
        "SELECT s.id FROM (SELECT id, 2.5 AS part FROM staff) AS s WHERE CAST(s.part AS REAL) = '2.5'",
        "SELECT id FROM staff WHERE CAST(rate AS REAL) = '2.5'",
        "SELECT id FROM staff WHERE CAST(rate AS REAL) > 1.5 AND name = 5",
    ] {
        self::refused(q, "in a pair with a CAST of a number written out or of a float, or a float times 1.0");
    }
    read("SELECT s.id FROM (SELECT id, rate + rate AS twice FROM staff) AS s WHERE CAST(s.twice AS REAL) = 2.5");
    refused("name = 1 AND pay", "in a pair with a value read as a condition");
    read("SELECT id FROM staff WHERE name IN (code, 'x') AND rate * 1.0 > 5 AND pay");
    // Two numbers that are not one kind: SQLite compares them as they are, an integer past 2^53
    // too, where the plan would make the integer a float.
    refused("pay < rate", "an integer held against a float");
    refused("pay = (SELECT MAX(budget) FROM team)", "SQLite compares the two numbers as they are");
    refused("pay > (SELECT AVG(pay) FROM staff)", "SQLite compares the two numbers as they are");
}

/// Outside a comparison two kinds do not meet: a `CASE`, a `COALESCE`, a `NULLIF`, an `IN` over a
/// subquery and a set operation hold values of one kind, or are refused.
#[test]
fn two_kinds_do_not_meet_outside_a_comparison() {
    for q in [
        "SELECT id FROM staff WHERE COALESCE(pay, '0') = 0",
        "SELECT CASE WHEN pay > 1 THEN pay ELSE 'none' END FROM staff",
        "SELECT COALESCE(name, 1) FROM staff",
        "SELECT id FROM staff WHERE pay IN (SELECT name FROM staff)",
    ] {
        refused(q, "a conversion of an integer to VARCHAR");
    }
    refused("SELECT id FROM staff WHERE NULLIF(pay, '1') = 1", "NULLIF of a value of type INTEGER against one of type VARCHAR");
    refused("SELECT pay FROM staff UNION SELECT name FROM staff", "set operation over columns of type INTEGER and VARCHAR");
    refused("SELECT pay FROM staff UNION SELECT '1' FROM staff", "set operation over columns of type INTEGER and VARCHAR");
    for q in [
        "SELECT COALESCE(joined, 'never') FROM staff",
        "SELECT joined FROM staff UNION SELECT name FROM staff",
        "SELECT id FROM staff WHERE name IN (SELECT founded FROM team)",
    ] {
        refused(q, "a string of a column declared a date");
    }
    // NULL written out is of every kind.
    read("SELECT COALESCE(pay, NULL), CASE WHEN pay > 1 THEN name END FROM staff WHERE joined = NULL OR pay IN (1, NULL)");
    read("SELECT NULL, name FROM staff UNION SELECT name, NULL FROM staff");
}

/// The two sides of the pair lower to one plan: the first is in a spelling of SQLite's own, and
/// the second says the same in the spelling the plan is made from.
#[track_caller]
fn one_plan_over(ddl: &str, a: &str, b: &str) {
    let plan = sqlite_over(ddl, a, b).unwrap_or_else(|e| panic!("{a}\n{b}\n  refused: {e}"));
    assert_eq!(queries(&plan)[0], queries(&plan)[1], "{a}\n  is not\n{b}");
}

#[track_caller]
fn one_plan(a: &str, b: &str) {
    one_plan_over(LITE_DDL, a, b);
}

/// SQLite's own spellings of what the plan states already: `==`, `IIF`, `IFNULL`, and a comma
/// between tables. Each lowers to the plan of the spelling the dialects share.
#[test]
fn a_spelling_of_sqlites_own_is_read_as_what_it_says() {
    // `==` is `=`, before a string as before a number.
    one_plan("SELECT id FROM staff WHERE pay == 1 AND name == 'ann'", "SELECT id FROM staff WHERE pay = 1 AND name = 'ann'");
    // `IIF` is a `CASE`: of one condition or of several, with a value left over for `ELSE` or not.
    one_plan("SELECT IIF(pay > 1, 'a', 'b') FROM staff", "SELECT CASE WHEN pay > 1 THEN 'a' ELSE 'b' END FROM staff");
    one_plan("SELECT iif(pay > 1, name) FROM staff", "SELECT CASE WHEN pay > 1 THEN name END FROM staff");
    one_plan(
        "SELECT IIF(pay > 3, 'a', pay > 1, 'b', 'c') FROM staff",
        "SELECT CASE WHEN pay > 3 THEN 'a' WHEN pay > 1 THEN 'b' ELSE 'c' END FROM staff",
    );
    one_plan(
        "SELECT IIF(pay > 3, 'a', pay > 1, 'b') FROM staff",
        "SELECT CASE WHEN pay > 3 THEN 'a' WHEN pay > 1 THEN 'b' END FROM staff",
    );
    one_plan(
        "SELECT team, SUM(IIF(pay > 1, pay, id)) FROM staff WHERE IIF(team = 1, pay, id) > 2 GROUP BY team HAVING MAX(IIF(pay > 1, 1, 0)) = 1",
        "SELECT team, SUM(CASE WHEN pay > 1 THEN pay ELSE id END) FROM staff WHERE CASE WHEN team = 1 THEN pay ELSE id END > 2 GROUP BY team HAVING MAX(CASE WHEN pay > 1 THEN 1 ELSE 0 END) = 1",
    );
    // `IFNULL` is `COALESCE` of two.
    one_plan("SELECT IFNULL(name, 'x'), ifnull(pay, team) FROM staff", "SELECT COALESCE(name, 'x'), COALESCE(pay, team) FROM staff");
    for (q, said) in [
        ("SELECT IIF(pay > 1) FROM staff", "IIF over 1 argument(s)"),
        ("SELECT IIF() FROM staff", "IIF over 0 argument(s)"),
        ("SELECT IIF(DISTINCT pay > 1, 1, 2) FROM staff", "IIF over 3 argument(s) with DISTINCT or ALL"),
        ("SELECT IIF(*) FROM staff", "IIF with `*`"),
        ("SELECT IIF(pay > 1, 1, 2) OVER () FROM staff", "the window function IIF"),
        ("SELECT \"iif\"(pay > 1, 1, 2) FROM staff", "the function \"iif\""),
        // What a `CASE` is refused for.
        ("SELECT IIF(name, 1, 2) FROM staff", "a value read as a condition"),
        ("SELECT IIF(pay > 1, 1, 'b') FROM staff", "a conversion of an integer to VARCHAR"),
        ("SELECT IFNULL(pay) FROM staff", "IFNULL over 1 argument(s)"),
        ("SELECT IFNULL(pay, 1, 2) FROM staff", "IFNULL over 3 argument(s)"),
        ("SELECT IFNULL(DISTINCT pay, 1) FROM staff", "IFNULL over 2 argument(s) with DISTINCT or ALL"),
        ("SELECT IFNULL(pay, 'x') FROM staff", "a conversion of an integer to VARCHAR"),
    ] {
        refused(q, said);
    }
    // A comma between tables is a join with no ON.
    one_plan("SELECT s.id FROM staff s, team t WHERE s.team = t.id", "SELECT s.id FROM staff s CROSS JOIN team t WHERE s.team = t.id");
    one_plan(
        "SELECT s.id FROM staff s, (SELECT id FROM team) d WHERE d.id = s.team",
        "SELECT s.id FROM staff s CROSS JOIN (SELECT id FROM team) d WHERE d.id = s.team",
    );
    // SQLite groups it with the joins beside it, from the left: the ON of a join after it reads
    // the table before it, which to PostgreSQL is out of reach there.
    one_plan(
        "SELECT s.id FROM staff s, tag g JOIN team t ON s.team = t.id",
        "SELECT s.id FROM staff s CROSS JOIN tag g JOIN team t ON s.team = t.id",
    );
    one_plan(
        "SELECT s.id FROM staff s, tag g LEFT JOIN team t ON s.team = t.id, staff u",
        "SELECT s.id FROM staff s CROSS JOIN tag g LEFT JOIN team t ON s.team = t.id CROSS JOIN staff u",
    );
    refused("SELECT staff.id FROM staff, staff", "two tables named staff in one FROM");
    refused("SELECT s.id FROM staff s, team t NATURAL JOIN tag", "NATURAL, USING, RIGHT and FULL are not read");
    refused("SELECT id FROM staff, team", "the column id without its table");
}

/// A name in double quotes that names nothing is a string to SQLite. It is read as one where
/// its text is written nowhere else in the pair, so that no table, column, alias or select item
/// can be called by it.
#[test]
fn a_name_in_double_quotes_that_names_nothing_is_a_string() {
    let lone = "SELECT id FROM staff WHERE name = 'ann'";
    one_plan("SELECT id FROM staff WHERE name = \"ann\"", lone);
    // With the letters as written, and with what no name the dialect reads may hold.
    one_plan(
        "SELECT id FROM staff WHERE name = \"O'Brien\" OR name IN (\"St. Louis, MO\", \"a/b\", \"Ann\")",
        "SELECT id FROM staff WHERE name = 'O''Brien' OR name IN ('St. Louis, MO', 'a/b', 'Ann')",
    );
    one_plan("SELECT \"zz top\", id FROM staff", "SELECT 'zz top', id FROM staff");
    // The text may stand in a string, in a comment, in another such name, and inside a word.
    one_plan("SELECT id FROM staff WHERE name = \"ann\" /* ann */ OR code = \"ANN\" -- ann\n", "SELECT id FROM staff WHERE name = 'ann' OR code = 'ANN'");
    one_plan("SELECT id FROM staff WHERE name = \"am\"", "SELECT id FROM staff WHERE name = 'am'");
    one_plan("SELECT id FROM staff t1 WHERE name = \"T\"", "SELECT id FROM staff t1 WHERE name = 'T'");

    // What the text names, it is: a column, in any case.
    one_plan("SELECT id FROM staff WHERE name = \"CODE\"", "SELECT id FROM staff WHERE name = code");
    // Written elsewhere in the pair, it may be a name there, and is left one: an alias of the
    // other query, a table's alias, a number, the text of a select item.
    for other in [
        "SELECT id AS zz FROM staff",
        "SELECT id FROM staff zz",
        "SELECT id FROM staff WHERE name = [zz]",
        "SELECT id FROM staff WHERE pay = zz",
    ] {
        let (kind, why) = refusal_of(sqlite("SELECT id FROM staff WHERE name = \"zz\"", other), other);
        assert!(kind == "schema" && why.contains("zz"), "{other}: {kind}: {why}");
    }
    let (kind, why) = refusal_of(sqlite("SELECT id FROM staff WHERE name = \"2014\"", "SELECT id FROM staff WHERE pay = 2014"), "a number");
    assert_eq!(kind, "schema", "{why}");
    let (kind, why) = refusal_of(sqlite("SELECT \"max(pay)\" FROM (SELECT MAX(pay) FROM staff) d", "SELECT MAX(pay) FROM staff"), "a text name");
    assert!(kind == "unsupported" && why.contains("after its text, which this name may be"), "{kind}: {why}");
    refused("SELECT pay AS zz FROM staff WHERE name = \"zz\"", "the select alias zz named in WHERE or ON");
    // A name SQLite makes up for a column of a derived table, and a row id's.
    refused("SELECT d.id FROM (SELECT id, id FROM staff) d WHERE \"id:1\" = 1", "the name \"id:1\"");
    refused("SELECT id FROM staff WHERE name = \"rowid\"", "it is a table's row id to SQLite");
    let (kind, why) = refusal_of(sqlite(lone, "SELECT id FROM staff WHERE name = \"column1\""), "column1");
    assert_eq!(kind, "schema", "{why}");
    // A text with a sign another quoting writes twice or PostgreSQL reads as an escape.
    refused("SELECT id FROM staff WHERE name = \"a\\b\"", "the name \"a\\b\"");
    refused("SELECT id FROM staff WHERE name = \"a`b\"", "the name \"a`b\"");
    refused("SELECT id FROM staff WHERE name = \"a\"\"b\"", "the name \"a\"\"b\"");
    refused("SELECT id FROM staff WHERE name = \"two\nlines\"", "the name \"two\nlines\"");
    // A select item that is such a name and no more is the string, and SQLite calls its column
    // by the text: where the text stands again in the statement, that may be the column.
    refused(
        "SELECT s.id FROM staff s LEFT JOIN (SELECT \"zz\", id FROM team) d ON d.id = s.team WHERE \"zz\" IS NULL",
        "\"zz\" as a select item and once more in its statement",
    );
    refused("SELECT (\"zz\") FROM staff WHERE name = \"ZZ\"", "as a select item and once more in its statement");
    one_plan(
        "SELECT s.id FROM staff s LEFT JOIN (SELECT \"zz\", id FROM team) d ON d.id = s.team WHERE s.name = \"zy\"",
        "SELECT s.id FROM staff s LEFT JOIN (SELECT 'zz', id FROM team) d ON d.id = s.team WHERE s.name = 'zy'",
    );
    // Where SQLite reads a name and no value, it is a name: an alias here, which the string of
    // the other side does not make a column.
    one_plan("SELECT id \"zz y\" FROM staff \"z z\" WHERE name = 'zz y'", "SELECT id FROM staff WHERE name = 'zz y'");
    refused("SELECT id AS \"St. Louis\" FROM staff", "the name \"St. Louis\"");
    table_refused("CREATE TABLE t (\"a.b\" INTEGER);", "the name \"a.b\"");
    // As a key it is a constant, which is refused like any other.
    refused("SELECT id FROM staff ORDER BY \"zz\"", "the ORDER BY key 'zz': a constant");
    refused("SELECT team FROM staff GROUP BY \"zz\"", "the GROUP BY key 'zz': a constant");
    refused("SELECT id FROM staff WHERE pay IN \"zz\"", "not a form the SQLite dialect reads");
}

/// `VIRTUAL` and `MATCH` are keywords SQLite's grammar has a place for only after `CREATE` and
/// after a value: anywhere else SQLite takes the word for a name, and so does the dialect.
#[test]
fn a_keyword_sqlite_takes_for_a_name_is_one() {
    let ddl = "
        CREATE TABLE schools (id INTEGER PRIMARY KEY, Virtual TEXT, name TEXT, UNIQUE (Virtual, name));
        CREATE TABLE IF NOT EXISTS Match (
          id INTEGER PRIMARY KEY, Match INTEGER, home INTEGER REFERENCES schools (id),
          FOREIGN KEY (Match) REFERENCES Match (id)
        );";
    let same = |a: &str, b: &str| one_plan_over(ddl, a, b);
    same(
        "SELECT Virtual, s.VIRTUAL FROM schools s WHERE virtual = 'F' AND NOT Virtual = name GROUP BY Virtual ORDER BY Virtual",
        "SELECT \"virtual\", s.\"virtual\" FROM schools s WHERE \"virtual\" = 'F' AND NOT \"virtual\" = name GROUP BY \"virtual\" ORDER BY \"virtual\"",
    );
    // `MATCH` after each word and sign SQLite reads a name after.
    same(
        "SELECT Match, Match.id, COUNT(Match), COUNT(DISTINCT Match) FROM Match WHERE Match = 3 AND Match > 1 OR id < Match GROUP BY Match, Match.id HAVING Match >= 2 ORDER BY Match",
        "SELECT \"match\", \"match\".id, COUNT(\"match\"), COUNT(DISTINCT \"match\") FROM \"match\" WHERE \"match\" = 3 AND \"match\" > 1 OR id < \"match\" GROUP BY \"match\", \"match\".id HAVING \"match\" >= 2 ORDER BY \"match\"",
    );
    same(
        "SELECT ALL CASE Match WHEN Match THEN Match ELSE Match END FROM schools s JOIN Match ON Match.home = s.id AND Match BETWEEN Match AND Match.id",
        "SELECT ALL CASE \"match\" WHEN \"match\" THEN \"match\" ELSE \"match\" END FROM schools s JOIN \"match\" ON \"match\".home = s.id AND \"match\" BETWEEN \"match\" AND \"match\".id",
    );
    same("SELECT DISTINCT Match AS Match, id AS virtual FROM Match", "SELECT DISTINCT \"match\" AS \"match\", id AS \"virtual\" FROM \"match\"");
    same(
        "SELECT id FROM schools s WHERE EXISTS (SELECT Match FROM Match WHERE Match == s.id AND id IN (Match, 2))",
        "SELECT id FROM schools s WHERE EXISTS (SELECT \"match\" FROM \"match\" WHERE \"match\" = s.id AND id IN (\"match\", 2))",
    );
    // After a value, and after NOT and IN, where it may be the operator, the word stays the keyword.
    let over = |q: &str, said: &str| {
        let (kind, why) = refusal_of(sqlite_over(ddl, q, q), q);
        assert!(kind == "unsupported" && why.contains(said), "{q}: {kind}: {why}");
    };
    over("SELECT id FROM Match WHERE NOT Match = 3", "Match as a name: it is a keyword of SQLite");
    over("SELECT id Match FROM Match", "the operator MATCH");
    over("SELECT id FROM schools WHERE name MATCH 'x'", "a string after MATCH");
    let q = "SELECT id FROM schools WHERE name NOT MATCH name";
    let (kind, why) = refusal_of(sqlite_over(ddl, q, q), q);
    assert_eq!(kind, "parse", "{why}");
    over("SELECT id FROM Match WHERE id IN Match", "not a form the SQLite dialect reads");
    // Every other keyword is a name only in quotes.
    over("SELECT id AS key FROM schools", "key as a name: it is a keyword of SQLite");
    // In a REFERENCES, after the table referred to, it is the clause, which SQLite takes no
    // notice of.
    let q = "SELECT a FROM t";
    let ddl = "CREATE TABLE t (a INTEGER PRIMARY KEY, b INTEGER REFERENCES t (a) MATCH FULL, c INTEGER REFERENCES t MATCH SIMPLE);";
    let plan = sqlite_over(ddl, q, q).unwrap_or_else(|e| panic!("{ddl}\n  refused: {e}"));
    assert_eq!(plan["schemas"][0]["references"].as_array().map(Vec::len), Some(2), "{}", plan["schemas"][0]);
}

/// An index over columns of a table is read, and a `UNIQUE` one is a key of the table: to the
/// plan, and to a `FOREIGN KEY` of a table created after it.
#[test]
fn an_index_is_read_and_a_unique_one_is_a_key() {
    let model = "CREATE TABLE model (id INTEGER PRIMARY KEY, maker INTEGER, name TEXT);";
    let q = "SELECT m.id FROM model m JOIN car c ON c.model = m.name";
    let ddl = format!(
        "{model}
         CREATE UNIQUE INDEX IF NOT EXISTS \"Model Name\" ON Model (Name DESC);
         CREATE INDEX model_maker ON model (maker ASC, name);
         CREATE TABLE car (id INTEGER PRIMARY KEY, model TEXT REFERENCES model (name));"
    );
    let plan = sqlite_over(&ddl, q, q).unwrap_or_else(|e| panic!("refused: {e}"));
    assert_eq!(plan["schemas"][0]["unique"], json!([[2]]), "{}", plan["schemas"][0]);
    assert_eq!(plan["schemas"][1]["references"], json!([{"columns": [1], "table": 0, "to": [2]}]));
    assert!(plan["schemas"][1].get("left_out").is_none(), "{}", plan["schemas"][1]);
    // An index that is not UNIQUE is no key.
    let plan = sqlite_over(&format!("{model} CREATE INDEX i ON model (name);"), "SELECT id FROM model", "SELECT id FROM model").unwrap();
    assert!(plan["schemas"][0].get("unique").is_none(), "{}", plan["schemas"][0]);
    for (index, said) in [
        ("CREATE UNIQUE INDEX i ON model (name) WHERE maker > 1", "this states something more"),
        ("CREATE UNIQUE INDEX i ON model (name COLLATE NOCASE)", "which is not a column by its name"),
        ("CREATE UNIQUE INDEX i ON model (lower(name))", "which is not a column by its name"),
        ("CREATE UNIQUE INDEX i ON model ('name')", "which is not a column by its name"),
        // In double quotes, what is no column is a string to SQLite, and the index one over it.
        ("CREATE UNIQUE INDEX i ON model (\"nome\")", "an index over nome, which is no column of model"),
        ("CREATE UNIQUE INDEX i ON model (name, Name)", "an index over the column name twice"),
        ("CREATE UNIQUE INDEX i ON maker (name)", "maker is no table created before it"),
        ("CREATE UNIQUE INDEX Model ON model (name)", "a table or an index of that name is there already"),
        ("CREATE INDEX i ON model (name); CREATE INDEX I ON model (maker)", "a table or an index of that name is there already"),
        ("CREATE INDEX i ON model (name); CREATE TABLE I (a INTEGER)", "an index of that name is there already"),
        ("CREATE UNIQUE INDEX main.i ON model (name)", "named with its database"),
        ("CREATE UNIQUE INDEX sqlite_i ON model (name)", "a name that begins with sqlite_"),
        ("CREATE UNIQUE INDEX key ON model (name)", "key as a name"),
        // The FOREIGN KEY was read as one to no key, which the index would make one.
        (
            "CREATE TABLE car (model TEXT REFERENCES model (name)); CREATE UNIQUE INDEX i ON model (name)",
            "a UNIQUE index on model after a FOREIGN KEY to columns of it that were no key",
        ),
    ] {
        table_refused(&format!("{model} {index};"), said);
    }
}

/// A column outside the `GROUP BY` is read where the keys make it one value in each group: SQLite
/// returns it from some row of the group, and every row of the group has that value. The keys
/// determine a column equal to one of them in every row the query groups, a column `WHERE` holds
/// to a value written out, and every column of a table whose key they determine. The plan groups
/// by such a column too, which makes no more groups, so it is the plan of the query that says so.
#[test]
fn a_column_outside_the_group_by_is_read_where_the_keys_determine_it() {
    #[track_caller]
    fn also_grouped_by(q: &str, more: &str) {
        let (keys, having) = q.split_once(" HAVING ").map_or((q, String::new()), |(q, h)| (q, format!(" HAVING {h}")));
        one_plan(q, &format!("{keys}, {more}{having}"));
    }
    // The row id of the column's own table, as PostgreSQL reads it.
    also_grouped_by("SELECT id, name FROM staff GROUP BY id", "name");
    // A column equal to a key in every row: by the ON of an inner join, and by WHERE.
    also_grouped_by("SELECT t.title, COUNT(*) FROM staff s JOIN team t ON s.team = t.id GROUP BY s.team", "t.title");
    also_grouped_by("SELECT t.title, COUNT(*) FROM staff s INNER JOIN team t ON t.id = s.team AND s.pay > 1 GROUP BY s.team", "t.title");
    also_grouped_by(
        "SELECT t.title, t.city, MAX(s.pay) FROM staff s, team t WHERE s.pay > 1 AND (s.team = t.id) GROUP BY s.team",
        "t.title, t.city",
    );
    also_grouped_by(
        "SELECT t.title FROM tag g LEFT JOIN staff s ON s.id = g.staff JOIN team t ON s.team = t.id GROUP BY s.team",
        "t.title",
    );
    // Through two tables, and in HAVING.
    also_grouped_by(
        "SELECT t.title, s.name FROM tag g JOIN staff s ON s.id = g.staff JOIN team t ON s.team = t.id GROUP BY g.staff",
        "t.title, s.name",
    );
    also_grouped_by("SELECT COUNT(*) FROM staff s JOIN team t ON s.team = t.id GROUP BY s.team HAVING t.title = 'a'", "t.title");
    // A column WHERE holds to a value written out.
    also_grouped_by("SELECT team, name FROM staff WHERE name = 'ann' GROUP BY team", "name");
    also_grouped_by("SELECT team, pay, joined FROM staff WHERE 5 = pay AND joined = '2020-01-01' GROUP BY team", "pay, joined");
    // A UNIQUE key that says no NOT NULL, where an equality leaves no NULL in it: `code`, and the
    // two columns of `tag`.
    also_grouped_by("SELECT code, name FROM staff WHERE code = 'abc' GROUP BY code", "name");
    also_grouped_by("SELECT s.name, COUNT(*) FROM tag g JOIN staff s ON s.code = g.label GROUP BY g.label", "s.name");
    // A column declared a date and a text column are two strings, equal where they are the same.
    also_grouped_by("SELECT s.name, COUNT(*) FROM team t JOIN staff s ON s.code = t.founded GROUP BY t.founded", "s.name");
    let seat = "CREATE TABLE seat (room INTEGER, n INTEGER, who TEXT, PRIMARY KEY (room, n));";
    let q = "SELECT room, who FROM seat WHERE room = 1 AND n = 2 GROUP BY room";
    one_plan_over(seat, q, &q.replace("BY room", "BY room, who"));
    #[track_caller]
    fn not_read_over(ddl: &str, q: &str) {
        let (kind, why) = refusal_of(sqlite_over(ddl, q, q), q);
        assert_eq!((kind, why.as_str()), ("unsupported", "column not functionally dependent on GROUP BY"), "{q}");
    }
    // One column of the key in no equality: the rows where it is NULL are one group.
    not_read_over(seat, "SELECT room, who FROM seat WHERE room = 1 GROUP BY room, n");
    for q in [
        // Some row's value, where the rows of a group differ.
        "SELECT team, name FROM staff GROUP BY team",
        "SELECT b.name FROM staff a JOIN staff b ON a.team = b.team GROUP BY a.id",
        // A UNIQUE key that may hold NULL: the rows with none in it are one group.
        "SELECT code, name FROM staff GROUP BY code",
        "SELECT staff, label, COUNT(*) FROM tag GROUP BY staff",
        // An equality that does not hold of every row grouped: of an outer join's ON, under OR,
        // under NOT. And one with a value written out in an ON, which the dialect leaves to WHERE.
        "SELECT t.title FROM staff s LEFT JOIN team t ON s.team = t.id GROUP BY s.team",
        "SELECT t.title FROM staff s, team t WHERE s.team = t.id OR s.pay = 1 GROUP BY s.team",
        "SELECT t.title FROM staff s JOIN team t ON NOT s.team <> t.id GROUP BY s.team",
        "SELECT t.title, COUNT(*) FROM staff s JOIN team t ON t.title = 'a' GROUP BY s.id",
        // What is equal to more than one value, or is not read as an equality of two of one kind:
        // a value of another kind, a float, a side that is computed, two inequalities.
        "SELECT team, pay FROM staff WHERE pay = '5' GROUP BY team",
        "SELECT team, name FROM staff WHERE name = 5 GROUP BY team",
        "SELECT team, rate FROM staff WHERE rate = 2.5 GROUP BY team",
        "SELECT team, pay FROM staff WHERE pay + 0 = 5 GROUP BY team",
        "SELECT team, pay FROM staff WHERE pay = 2 + 3 GROUP BY team",
        "SELECT team, pay FROM staff WHERE pay >= 5 AND pay <= 5 GROUP BY team",
        // No GROUP BY, and a column no equality of WHERE reaches.
        "SELECT name, COUNT(*) FROM staff",
        "SELECT name, COUNT(*) FROM staff WHERE team = 1",
        "SELECT t.title, COUNT(*) FROM staff s JOIN team t ON s.team = t.id",
        "SELECT name, MAX(pay) FROM staff",
        // No GROUP BY, and a column of a query in FROM or of a WITH query: over no row SQLite
        // computes the expression behind it, and `7 AS x` is 7 where MIN(x) is NULL.
        "SELECT x, COUNT(*) FROM (SELECT 7 AS x FROM staff) AS d WHERE x = 7",
        "SELECT x, COUNT(*) FROM (SELECT name AS x FROM staff) AS d WHERE x = 'ann'",
        "WITH d AS (SELECT COALESCE(pay, 7) AS x FROM staff) SELECT x, COUNT(*) FROM d WHERE x = 7",
        "SELECT d.x, s.name, COUNT(*) FROM staff s, (SELECT 7 AS x FROM team) AS d WHERE d.x = 7 AND s.id = 1",
    ] {
        not_read_over(LITE_DDL, q);
    }
    // Under a GROUP BY there is no group of no row, and such a column is one value in each.
    also_grouped_by("SELECT x, k, COUNT(*) FROM (SELECT 7 AS x, team AS k FROM staff) AS d WHERE x = 7 GROUP BY k", "x");
    // With no GROUP BY the rows are one group, and none where there is no row: SQLite returns
    // NULL for the column there. A column that is one value over the rows is read as its MIN.
    for (q, least) in [
        ("SELECT name, COUNT(*) FROM staff WHERE name = 'ann'", "SELECT MIN(name), COUNT(*) FROM staff WHERE name = 'ann'"),
        ("SELECT name, pay, MAX(rate) FROM staff WHERE id = 7", "SELECT MIN(name), MIN(pay), MAX(rate) FROM staff WHERE id = 7"),
        (
            "SELECT t.title, s.rate, COUNT(*) FROM staff s JOIN team t ON s.team = t.id WHERE s.id = 7",
            "SELECT MIN(t.title), MIN(s.rate), COUNT(*) FROM staff s JOIN team t ON s.team = t.id WHERE s.id = 7",
        ),
        (
            "SELECT COUNT(*) FROM staff WHERE code = 'abc' HAVING name = 'ann'",
            "SELECT COUNT(*) FROM staff WHERE code = 'abc' HAVING MIN(name) = 'ann'",
        ),
        // A column of a table beside one a query in FROM computes, which is not read.
        (
            "SELECT s.name, COUNT(*) FROM staff s, (SELECT 7 AS x FROM team) AS d WHERE d.x = 7 AND s.id = 1",
            "SELECT MIN(s.name), COUNT(*) FROM staff s, (SELECT 7 AS x FROM team) AS d WHERE d.x = 7 AND s.id = 1",
        ),
    ] {
        one_plan(q, least);
    }
    // A HAVING beside it needs an aggregate among the select items, as of any query with no
    // GROUP BY: the column read as its MIN is none to SQLite, which rejects the query.
    refused("SELECT name FROM staff WHERE name = 'ann' HAVING COUNT(*) >= 0", "no aggregate among its select items");
    // And is no key: over no row the group is still there.
    two_plans("SELECT name, COUNT(*) FROM staff WHERE name = 'ann'", "SELECT name, COUNT(*) FROM staff WHERE name = 'ann' GROUP BY name");
}

/// The first of a pair's two plans.
#[track_caller]
fn plan_of(q: &str, other: &str) -> Value {
    queries(&sqlite(q, other).unwrap_or_else(|e| panic!("{q}\n  refused: {e}")))[0].clone()
}

/// A `LIMIT` keeps the rows SQLite keeps: so many from the top of its order, NULLs first where
/// the key ascends, after the rows an `OFFSET` skips. `LIMIT m, n` is `LIMIT n OFFSET m`. A count
/// is read where it is a whole number written out, and refused where SQLite makes something else
/// of it. Every slice here ends its order in the row id, so that no two rows tie
/// ([`a_limit_is_read_where_no_tie_can_change_its_rows`]).
#[test]
fn a_limit_keeps_the_rows_sqlite_keeps() {
    let q = |keys: &str, slice: &str| format!("SELECT id FROM staff ORDER BY {keys}, id {slice}");
    one_plan(&q("pay", "LIMIT 2, 3"), &q("pay", "LIMIT 3 OFFSET 2"));
    one_plan(&q("pay", "LIMIT 0, 3"), &q("pay", "LIMIT 3"));
    one_plan(&q("pay", "LIMIT 3 OFFSET 0"), &q("pay", "LIMIT 3"));
    one_plan(&q("pay", "LIMIT 03 OFFSET 00"), &q("pay", "LIMIT 3"));
    let differ = |a: &str, b: &str| {
        let plan = sqlite(a, b).unwrap_or_else(|e| panic!("{a}\n{b}\n  refused: {e}"));
        assert_ne!(queries(&plan)[0], queries(&plan)[1], "{a}\n  is\n{b}");
    };
    differ(&q("pay", "LIMIT 2, 3"), &q("pay", "LIMIT 2 OFFSET 3"));
    differ(&q("pay", "LIMIT 3"), &q("pay", "LIMIT 3 OFFSET 1"));
    differ(&q("pay", "LIMIT 3"), &q("pay", ""));

    // An ascending key puts its NULLs first and a descending one last, said or not: the plan is
    // the one PostgreSQL makes of the same slice with the placement written out.
    one_plan(&q("pay", "LIMIT 2"), &q("pay ASC NULLS FIRST", "LIMIT 2"));
    one_plan(&q("pay DESC, name", "LIMIT 2"), &q("pay DESC NULLS LAST, name NULLS FIRST", "LIMIT 2"));
    differ(&q("pay", "LIMIT 2"), &q("pay NULLS LAST", "LIMIT 2"));
    differ(&q("pay DESC", "LIMIT 2"), &q("pay DESC NULLS FIRST", "LIMIT 2"));
    let pg = |keys: &str, slice: &str| format!(r#"SELECT "id" FROM "staff" ORDER BY {keys}, "id" NULLS FIRST {slice}"#);
    let lite = sqlite(&q("pay", "LIMIT 2"), &q("pay DESC", "LIMIT 1 OFFSET 4")).unwrap();
    let same = postgres(&pg(r#""pay" NULLS FIRST"#, "LIMIT 2"), &pg(r#""pay" DESC NULLS LAST"#, "LIMIT 1 OFFSET 4")).unwrap();
    assert_eq!(queries(&lite), queries(&same));

    // A slice is read wherever a query is: in a subquery, a derived table, a WITH query, and
    // after a set operation, which it then slices whole.
    read("SELECT name FROM staff WHERE team IN (SELECT id FROM team ORDER BY budget DESC, id LIMIT 2)");
    read("SELECT name FROM staff WHERE EXISTS (SELECT 1 FROM team LIMIT 1 OFFSET 1)");
    read("SELECT d.id FROM (SELECT id, pay FROM staff ORDER BY pay, id LIMIT 3) AS d WHERE d.pay > 1");
    read("WITH top AS (SELECT id FROM staff ORDER BY pay DESC, id LIMIT 3) SELECT id FROM top");
    read("SELECT id FROM staff UNION SELECT id FROM team ORDER BY 1 LIMIT 2");

    // What SQLite makes something else of. A negative count is no bound; a float is the count
    // where it is whole and an error where it is not; a string is the number it reads as.
    for count in ["-1", "2.0", "2.5", "\"2\"", "(2)", "NULL", "(SELECT 2)", "pay"] {
        refused(&format!("SELECT id FROM staff LIMIT {count}"), "LIMIT or OFFSET of anything but a whole number");
        refused(&format!("SELECT id FROM staff LIMIT 2 OFFSET {count}"), "LIMIT or OFFSET of anything but a whole number");
        refused(&format!("SELECT id FROM staff LIMIT {count}, 2"), "LIMIT or OFFSET of anything but a whole number");
    }
    refused("SELECT id FROM staff LIMIT '2'", "a string after LIMIT");
    refused("SELECT id FROM staff LIMIT 1 + 1", "LIMIT or OFFSET of anything but a whole number written out");
    // What SQLite does not have, and the parser reads all the same.
    refused("SELECT id FROM staff LIMIT ALL", "LIMIT ALL, which SQLite does not have");
    refused("SELECT id FROM staff LIMIT all OFFSET 1", "LIMIT ALL, which SQLite does not have");
    refused("SELECT id FROM staff OFFSET 2", "OFFSET without LIMIT");
    refused("SELECT id FROM staff LIMIT 2 OFFSET 1 ROWS", "LIMIT or OFFSET of anything but a whole number");
    refused("SELECT id FROM staff FETCH FIRST 2 ROWS ONLY", "FETCH, FOR or a clause of another dialect");
    // A column called `all` is one, after LIMIT's own count.
    read("SELECT \"all\" FROM (SELECT id AS \"all\" FROM staff ORDER BY id LIMIT 2) AS d");
}

/// SQLite settles a tie by the order it reads the rows in, which is a matter of how it runs the
/// query and none of what the query means: the same join written the other way round keeps
/// another row (`tests/fuzz/sqlite_engine.rs`). So a slice is read only where no tie can change
/// the rows it keeps: no two rows tie, or two that tie are one row twice, or there is one row at
/// most. Anything else is refused, in a query's own slice and in one the two queries share.
#[test]
fn a_limit_is_read_where_no_tie_can_change_its_rows() {
    const OPEN: &str = "a LIMIT over rows its ORDER BY may leave tied, or that has none";
    // Each query stands beside another statement of the same rows. Beside itself it is one
    // statement, which is read whatever it leaves to a tie (the end of this test).
    let beside = |q: &str| format!("WITH unused AS (SELECT 1 AS one) {q}");
    let read = |q: &str| {
        sqlite(q, &beside(q)).unwrap_or_else(|e| panic!("{q}\n  refused: {e}"));
    };
    let refused = |q: &str, fragment: &str| {
        let (kind, why) = refusal_of(sqlite(q, &beside(q)), q);
        assert_eq!(kind, "unsupported", "{q}: {why}");
        assert!(why.contains(fragment), "{q}\n  refused for: {why}\n  expected to say: {fragment}");
    };
    // No two rows tie: the columns sorted by hold a key of the rows. A key of a table that holds
    // no NULL; of a join, one of each side; of a grouping, what it groups by.
    read("SELECT name FROM staff ORDER BY pay DESC, id LIMIT 1");
    read("SELECT name FROM staff WHERE pay > 1 ORDER BY id LIMIT 3");
    read("SELECT s.name FROM staff AS s JOIN team AS t ON s.team = t.id ORDER BY t.budget, s.id, t.id LIMIT 2");
    read("SELECT s.name FROM staff AS s LEFT JOIN team AS t ON s.team = t.id ORDER BY t.id DESC, s.id LIMIT 2");
    read("SELECT team, COUNT(*) FROM staff GROUP BY team ORDER BY COUNT(*) DESC, team LIMIT 1");
    read("SELECT team, pay FROM staff GROUP BY team, pay ORDER BY pay, team LIMIT 2");
    read("SELECT d.id FROM (SELECT id, pay FROM staff WHERE pay > 1) AS d ORDER BY d.pay, d.id LIMIT 2");
    // Two rows that tie are one row twice: every column is one sorted by, or holds one value.
    read("SELECT pay FROM staff ORDER BY pay DESC LIMIT 3");
    read("SELECT pay, name FROM staff ORDER BY 2, 1 LIMIT 3");
    read("SELECT pay, 1, 'top' FROM staff ORDER BY pay LIMIT 3");
    read("SELECT DISTINCT team FROM staff ORDER BY team LIMIT 2");
    read("SELECT label FROM tag ORDER BY staff, label LIMIT 3");
    read("SELECT name FROM staff WHERE EXISTS (SELECT 1 FROM team LIMIT 1)");
    read("SELECT id FROM team WHERE EXISTS (SELECT team.id FROM staff WHERE staff.team = team.id LIMIT 1)");
    // One row at most, and no row at all.
    read("SELECT COUNT(*) FROM staff LIMIT 1");
    read("SELECT id, (SELECT MAX(pay) FROM staff WHERE team = team.id LIMIT 1) FROM team");
    read("SELECT name FROM staff LIMIT 0");
    read("SELECT name FROM staff ORDER BY pay LIMIT 0");

    // A tie can change the rest: no order, an order by what is no key, and a key that holds NULL
    // to SQLite, which a UNIQUE column and a primary key that is no row id do.
    for open in [
        "SELECT name FROM staff LIMIT 1",
        "SELECT name FROM staff ORDER BY pay DESC LIMIT 1",
        "SELECT name, pay FROM staff ORDER BY pay LIMIT 3",
        "SELECT name FROM staff ORDER BY code LIMIT 2",
        "SELECT label, staff FROM tag ORDER BY staff LIMIT 1",
        "SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC LIMIT 1",
        "SELECT team, pay FROM staff GROUP BY team, pay ORDER BY team LIMIT 2",
        "SELECT DISTINCT team, pay FROM staff ORDER BY team LIMIT 2",
        "SELECT id FROM staff UNION ALL SELECT id FROM team LIMIT 2",
        "SELECT id FROM team WHERE id IN (SELECT team FROM staff ORDER BY pay LIMIT 2)",
        "SELECT id, (SELECT name FROM staff LIMIT 1) FROM team",
        "SELECT id FROM team WHERE EXISTS (SELECT name FROM staff LIMIT 1)",
        "SELECT d.name FROM (SELECT name, pay FROM staff ORDER BY pay DESC LIMIT 3) AS d",
        "SELECT name FROM staff ORDER BY pay DESC LIMIT 1 OFFSET 2",
    ] {
        refused(open, OPEN);
    }
    // A key of one side of a join is not taken for one of the join, though this join keeps one
    // row of the team for each of the staff: the plan's keys are read, and no more of it.
    refused("SELECT s.name FROM staff AS s JOIN team AS t ON s.team = t.id ORDER BY s.id LIMIT 2", OPEN);

    // The slice the two queries end in alike, which every dialect drops from both before they
    // are lowered, is asked the same: here the two read the tied rows in two orders.
    let a = "SELECT s.name FROM staff AS s JOIN team AS t ON s.name = t.title ORDER BY s.pay DESC LIMIT 1";
    let b = "SELECT s.name FROM team AS t JOIN staff AS s ON s.name = t.title ORDER BY s.pay DESC LIMIT 1";
    let (kind, why) = refusal_of(sqlite(a, b), a);
    assert_eq!(kind, "unsupported", "{why}");
    assert!(why.contains(OPEN), "{why}");
    // And one no tie can change is dropped as in every dialect, the pair being its two bodies.
    let shared = "ORDER BY pay DESC, id LIMIT 3";
    let plan = sqlite(&format!("SELECT id, pay FROM staff WHERE pay > 1 {shared}"), &format!("SELECT id, pay FROM staff WHERE 1 < pay {shared}"))
        .unwrap_or_else(|e| panic!("refused: {e}"));
    assert!(!queries(&plan).to_string().contains("\"sort\""), "{plan}");

    // One statement spelled twice is read whatever it leaves to a tie: SQLite compiles the two
    // to one program, which keeps the same rows twice. The case and the quotes of a name, the
    // names the tables go by and the words that change nothing are spelling.
    let a = "SELECT s.name FROM staff AS s INNER JOIN team AS t ON s.name = t.title ORDER BY s.pay DESC LIMIT 1";
    for b in [
        a,
        "select S.Name from Staff s join Team t on S.name == T.title order by S.pay desc limit 1",
        "SELECT `staff`.`name` FROM `staff` JOIN [team] ON `staff`.`name` = `team`.`title` ORDER BY `staff`.`pay` DESC LIMIT 1",
        "SELECT x.name FROM staff AS x JOIN team AS s ON x.name = s.title ORDER BY x.pay DESC LIMIT 1",
    ] {
        sqlite(a, b).unwrap_or_else(|e| panic!("{b}\n  refused: {e}"));
        sqlite(b, a).unwrap_or_else(|e| panic!("{b}\n  refused: {e}"));
    }
    for nested in [
        "SELECT id, (SELECT name FROM staff LIMIT 1) FROM team",
        "SELECT id FROM team WHERE id IN (SELECT team FROM staff ORDER BY pay LIMIT 2)",
        "SELECT d.name FROM (SELECT name, pay FROM staff ORDER BY pay DESC LIMIT 3) AS d",
        "SELECT name FROM staff LIMIT 2 OFFSET 1",
    ] {
        sqlite(nested, &nested.to_lowercase()).unwrap_or_else(|e| panic!("{nested}\n  refused: {e}"));
    }
    // What SQLite may run otherwise is another statement: the tables the other way round
    // (above), a join written with a comma, the two sides of a comparison, a name given in the
    // select list, and `ALL`.
    for b in [
        "SELECT s.name FROM staff AS s, team AS t WHERE s.name = t.title ORDER BY s.pay DESC LIMIT 1",
        "SELECT s.name FROM staff AS s INNER JOIN team AS t ON t.title = s.name ORDER BY s.pay DESC LIMIT 1",
        "SELECT s.name AS who FROM staff AS s INNER JOIN team AS t ON s.name = t.title ORDER BY s.pay DESC LIMIT 1",
        "SELECT ALL s.name FROM staff AS s INNER JOIN team AS t ON s.name = t.title ORDER BY s.pay DESC LIMIT 1",
    ] {
        let (kind, why) = refusal_of(sqlite(a, b), b);
        assert_eq!(kind, "unsupported", "{b}: {why}");
        assert!(why.contains(OPEN), "{b}\n  refused for: {why}");
    }
}

/// A subquery used as a value may be a slice of one row: SQLite takes its first row anyway. The
/// first row of a query sorted by the one column it returns is the least or the greatest value
/// of that column, and is lowered as `MIN` or `MAX`, where no NULL can come first.
#[test]
fn the_top_row_of_a_sorted_column_is_its_extremum() {
    let top = |slice: &str| format!("SELECT id, ({slice}) FROM team");
    let one = |slice: &str, aggregate: &str| one_plan(&top(slice), &top(aggregate));
    let two = |slice: &str, aggregate: &str| {
        let plan = sqlite(&top(slice), &top(aggregate)).unwrap_or_else(|e| panic!("{slice}\n  refused: {e}"));
        assert_ne!(queries(&plan)[0], queries(&plan)[1], "{slice}\n  is\n{aggregate}");
    };
    // Descending, a NULL is last: the first row is the greatest value, or NULL of no value.
    one("SELECT pay FROM staff ORDER BY pay DESC LIMIT 1", "SELECT MAX(pay) FROM staff");
    one("SELECT rate FROM staff ORDER BY 1 DESC LIMIT 1", "SELECT MAX(rate) FROM staff");
    one("SELECT name AS n FROM staff ORDER BY n DESC LIMIT 1", "SELECT MAX(name) FROM staff");
    one("SELECT joined FROM staff WHERE team = team.id ORDER BY joined DESC LIMIT 1", "SELECT MAX(joined) FROM staff WHERE team = team.id");
    one("SELECT pay FROM staff ORDER BY pay DESC, id LIMIT 1", "SELECT MAX(pay) FROM staff");
    // Ascending, a NULL is first, and is the first row where there is one.
    two("SELECT pay FROM staff ORDER BY pay LIMIT 1", "SELECT MIN(pay) FROM staff");
    one("SELECT pay FROM staff ORDER BY pay NULLS LAST LIMIT 1", "SELECT MIN(pay) FROM staff");
    one("SELECT pay FROM staff WHERE pay IS NOT NULL ORDER BY pay LIMIT 1", "SELECT MIN(pay) FROM staff");
    two("SELECT pay FROM staff ORDER BY pay DESC NULLS FIRST LIMIT 1", "SELECT MAX(pay) FROM staff");
    // A column that holds no NULL has none to put first: one declared so, and a row id. A key
    // that is no row id holds NULL to SQLite.
    one("SELECT title FROM team ORDER BY title LIMIT 1", "SELECT MIN(title) FROM team");
    one("SELECT id FROM staff ORDER BY id LIMIT 1", "SELECT MIN(id) FROM staff");
    two("SELECT staff FROM tag ORDER BY staff LIMIT 1", "SELECT MIN(staff) FROM tag");
    two("SELECT code FROM staff ORDER BY code LIMIT 1", "SELECT MIN(code) FROM staff");
    // Any other row, or another key before the column, is no extremum.
    two("SELECT pay FROM staff ORDER BY pay DESC LIMIT 1 OFFSET 1", "SELECT MAX(pay) FROM staff");
    two("SELECT pay FROM staff ORDER BY id, pay DESC LIMIT 1", "SELECT MAX(pay) FROM staff");
    two("SELECT name FROM staff ORDER BY pay DESC, id LIMIT 1", "SELECT MAX(name) FROM staff");

    // One row at most is a value, where no tie says which; more than one is still refused.
    read(&top("SELECT name FROM staff ORDER BY pay DESC, id LIMIT 1"));
    read(&top("SELECT name FROM staff ORDER BY id LIMIT 1 OFFSET 3"));
    read(&top("SELECT name FROM staff LIMIT 0"));
    read(&top("SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC, team LIMIT 1"));
    refused(&top("SELECT name FROM staff ORDER BY pay DESC, id LIMIT 2"), "may return several rows");
    refused(&top("SELECT name FROM staff ORDER BY pay DESC"), "may return several rows");
}

/// A slice of groups sorted by an aggregate the select list does not hold: SQLite computes the
/// aggregate beside the list and sorts by it. It is lowered as the query with the aggregate in
/// its list, sliced, and the list cut back to what was written.
#[test]
fn a_slice_of_groups_is_sorted_by_an_aggregate_it_does_not_return() {
    let hidden = plan_of(
        "SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC, MAX(pay), team LIMIT 1",
        "SELECT team FROM staff",
    );
    let shown = plan_of(
        "SELECT team, COUNT(*), MAX(pay) FROM staff GROUP BY team ORDER BY COUNT(*) DESC, MAX(pay), team LIMIT 1",
        "SELECT team, 1, 2 FROM staff",
    );
    assert_eq!(hidden["project"]["source"], shown, "the slice of the wider query");
    assert_eq!(hidden["project"]["target"], json!([{ "column": 0, "type": "INTEGER" }]));
    // A key written twice is one item, and a name the query has already is not taken again.
    read("SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC, COUNT(*), team LIMIT 1");
    read("SELECT team AS sqleq_slice_key_0_0 FROM staff GROUP BY team ORDER BY COUNT(*) DESC, sqleq_slice_key_0_0 LIMIT 1");
    read("SELECT name FROM staff WHERE team IN (SELECT team FROM staff GROUP BY team ORDER BY SUM(pay) DESC, team LIMIT 2)");
    // A key the list holds needs nothing added, and without a slice no order is part of a plan.
    one_plan(
        "SELECT team, COUNT(*) FROM staff GROUP BY team ORDER BY COUNT(*) DESC, team LIMIT 1",
        "SELECT team, COUNT(*) FROM staff GROUP BY team ORDER BY 2 DESC, 1 LIMIT 1",
    );
    one_plan("SELECT team FROM staff GROUP BY team ORDER BY COUNT(*) DESC", "SELECT team FROM staff GROUP BY team");

    // A position counts the items written: one past them is an error to SQLite, not the item added.
    for past in ["COUNT(*) DESC, 2", "2, COUNT(*) DESC"] {
        let q = format!("SELECT team FROM staff GROUP BY team ORDER BY {past} LIMIT 1");
        let (_, why) = refusal_of(sqlite(&q, &q), &q);
        assert!(why.contains("ORDER BY"), "{q}: {why}");
    }
    // Under DISTINCT another item is another row, and a column of no group is no value of one.
    refused("SELECT DISTINCT team FROM staff GROUP BY team ORDER BY COUNT(*) LIMIT 1", "ORDER BY key is not an output column");
    refused("SELECT team FROM staff GROUP BY team ORDER BY name LIMIT 1", "ORDER BY key is not an output column");
    refused("SELECT team FROM staff GROUP BY team ORDER BY COUNT(*), name LIMIT 1", "ORDER BY key is not an output column");
}

/// An expression of a plan written out: a column as `c` and its place, a constant as its text, and
/// an operation as its name over its operands.
fn written(e: &Value) -> String {
    if let Some(column) = e.get("column") {
        return format!("c{column}");
    }
    let name = e["operator"].as_str().unwrap_or("?");
    let operand: Vec<String> = e["operand"].as_array().map(|all| all.iter().map(written).collect()).unwrap_or_default();
    if operand.is_empty() {
        name.to_string()
    } else {
        format!("{name}({})", operand.join(", "))
    }
}

/// The select items of `SELECT {items} FROM staff`, each as the plan writes it. The columns of
/// `staff` are `id`, `name`, `team`, `pay`, `rate`, `joined` and `code`, from `c0` on.
#[track_caller]
fn items(items: &str) -> Vec<String> {
    let q = format!("SELECT {items} FROM staff");
    let plan = plan_of(&q, &q);
    plan["project"]["target"].as_array().unwrap_or_else(|| panic!("{q}: no select list in {plan}")).iter().map(written).collect()
}

/// The two queries lower, and to two plans.
#[track_caller]
fn two_plans(a: &str, b: &str) {
    let plan = sqlite(a, b).unwrap_or_else(|e| panic!("{a}\n{b}\n  refused: {e}"));
    assert_ne!(queries(&plan)[0], queries(&plan)[1], "{a}\n  is\n{b}");
}

/// To SQLite a condition is a value, the integer 1 or 0 and NULL where it is unknown, and a
/// number is a condition, true where it is not 0. The plan says each as the `CASE` and the
/// comparison it is.
#[test]
fn a_condition_is_an_integer_and_a_number_a_condition() {
    let truth = |c: &str| format!("CASE WHEN {c} THEN 1 WHEN NOT {c} THEN 0 END");
    one_plan("SELECT pay > 1 FROM staff", &format!("SELECT {} FROM staff", truth("pay > 1")));
    one_plan("SELECT pay IS NULL, name IN ('a', 'b') FROM staff", &format!("SELECT {}, {} FROM staff", truth("pay IS NULL"), truth("name IN ('a', 'b')")));
    one_plan("SELECT COUNT(pay > 1), SUM(pay > 1) FROM staff", &format!("SELECT COUNT({c}), SUM({c}) FROM staff", c = truth("pay > 1")));
    one_plan("SELECT id FROM staff ORDER BY pay > 1, id", &format!("SELECT id FROM staff ORDER BY {}, id", truth("pay > 1")));
    one_plan(
        "SELECT id FROM staff WHERE (pay > 1) = (team > 2)",
        &format!("SELECT id FROM staff WHERE {} = {}", truth("pay > 1"), truth("team > 2")),
    );
    one_plan(
        "SELECT CASE pay > 1 WHEN 1 THEN 'a' ELSE 'b' END FROM staff",
        &format!("SELECT CASE {} WHEN 1 THEN 'a' ELSE 'b' END FROM staff", truth("pay > 1")),
    );
    one_plan("SELECT IIF(pay > 1, pay > 2, 1) FROM staff", &format!("SELECT CASE WHEN pay > 1 THEN {} ELSE 1 END FROM staff", truth("pay > 2")));
    // An unknown condition is NULL, which a sum passes over and a `CASE` with an `ELSE` does not.
    two_plans("SELECT SUM(pay > 1) FROM staff", "SELECT SUM(CASE WHEN pay > 1 THEN 1 ELSE 0 END) FROM staff");

    // A number where a condition stands: an integer, a float, a subquery, NULL.
    one_plan("SELECT id FROM staff WHERE pay", "SELECT id FROM staff WHERE pay <> 0");
    one_plan("SELECT id FROM staff WHERE NOT pay", "SELECT id FROM staff WHERE NOT pay <> 0");
    one_plan("SELECT id FROM staff WHERE pay AND team OR rate", "SELECT id FROM staff WHERE pay <> 0 AND team <> 0 OR rate <> 0.0");
    one_plan("SELECT id FROM staff WHERE pay - team", "SELECT id FROM staff WHERE pay - team <> 0");
    one_plan("SELECT id FROM staff WHERE NULL", "SELECT id FROM staff WHERE NULL <> 0");
    one_plan(
        "SELECT id FROM staff WHERE (SELECT COUNT(*) FROM team)",
        "SELECT id FROM staff WHERE (SELECT COUNT(*) FROM team) <> 0",
    );
    one_plan("SELECT CASE WHEN pay THEN 1 ELSE 2 END, IIF(pay, 1, 2) FROM staff", "SELECT CASE WHEN pay <> 0 THEN 1 ELSE 2 END, IIF(pay <> 0, 1, 2) FROM staff");
    one_plan(
        "SELECT team FROM staff GROUP BY team HAVING COUNT(*) - 1",
        "SELECT team FROM staff GROUP BY team HAVING COUNT(*) - 1 <> 0",
    );
    // A condition between the two: a value, and then a condition again.
    one_plan("SELECT id FROM staff WHERE (pay > 1) + (team > 1)", &format!("SELECT id FROM staff WHERE {} + {} <> 0", truth("pay > 1"), truth("team > 1")));

    // A string is the number it begins with, which is not read.
    refused("SELECT id FROM staff WHERE name", "a value read as a condition");
    refused("SELECT id FROM staff WHERE joined", "a value read as a condition");
    refused("SELECT CASE WHEN name THEN 1 END FROM staff", "a value read as a condition");
    refused("SELECT id FROM staff WHERE TRUE", "TRUE or FALSE: to SQLite the integers 1 and 0");
    // SQLite ranks `=`, `<>`, `IS` and `IN` below `<`, so `a = b < c` is `a = (b < c)` to it, and
    // another parser may group it otherwise: a condition is an operand only in parentheses.
    for (q, condition, operator) in [
        ("SELECT id FROM staff WHERE pay = team < 3", "team < 3", "="),
        ("SELECT id FROM staff WHERE pay > 1 = 1", "pay > 1", "="),
        ("SELECT id FROM staff WHERE pay < 1 < 1", "pay < 1", "<"),
        ("SELECT id FROM staff WHERE pay IS NULL = 1", "pay IS NULL", "="),
        ("SELECT id FROM staff WHERE pay IN (1, 2) = 1", "pay IN (1, 2)", "="),
        ("SELECT id FROM staff WHERE pay BETWEEN 1 AND 2 = 1", "pay BETWEEN 1 AND 2", "="),
        ("SELECT id FROM staff WHERE pay = 1 IS NULL", "pay = 1", "IS NULL"),
        ("SELECT pay > 1 + 1 > 2 FROM staff", "pay > 1 + 1", ">"),
        ("SELECT id FROM staff WHERE EXISTS (SELECT 1 FROM team) = 1", "EXISTS (SELECT 1 FROM team)", "="),
    ] {
        refused(q, &format!("the condition {condition} as an operand of {operator} without parentheses"));
    }
    read("SELECT id FROM staff WHERE (pay IS NULL) = 1 AND (pay = team) < 3 AND -(pay > 1) = -1");
}

/// SQLite's arithmetic over integers is its own: the integer where 64 bits hold it and a float
/// past them, and NULL of a zero divisor. The plan names each operation as SQLite's, a function
/// to every prover, with the operands of `+` and `*` in one order.
#[test]
fn integer_arithmetic_is_named_as_sqlites_own() {
    assert_eq!(
        items("pay + team, team + pay, pay - team, pay * 2, 2 * pay, pay / team, pay % team, -pay"),
        [
            "q_lite_add_int(c2, c3)",
            "q_lite_add_int(c2, c3)",
            "q_lite_sub_int(c3, c2)",
            "q_lite_mul_int(c3, 2)",
            "q_lite_mul_int(c3, 2)",
            "q_lite_div_int(c3, c2)",
            "q_lite_mod_int(c3, c2)",
            "q_lite_neg_int(c3)",
        ]
    );
    // A number written out keeps its sign, and the negative of a negative one is the number.
    assert_eq!(items("-3, - -3, -(-3), pay - -1"), ["-(3)", "3", "3", "q_lite_sub_int(c3, -(1))"]);
    two_plans("SELECT pay - team FROM staff", "SELECT team - pay FROM staff");
    two_plans("SELECT pay / team FROM staff", "SELECT team / pay FROM staff");

    // Past 64 bits a result is a float, which `=` calls equal to an integer and arithmetic tells
    // from it. So arithmetic over a result reads the arithmetic that made it, by its spelling and
    // its integers, and never the result as a value another could stand for.
    let nested = items("pay + team - 1, (pay + team) * (pay - team), -(-pay)");
    assert!(nested[0].starts_with("q_lite_sub_int(q_lite_exact({"), "{}", nested[0]);
    assert!(nested[0].ends_with(", c2, c3), 1)"), "{}", nested[0]);
    assert_eq!(nested[1].matches("q_lite_exact(").count(), 2, "{}", nested[1]);
    assert!(nested[2].starts_with("q_lite_neg_int(q_lite_exact({"), "{}", nested[2]);
    // `+` is not grouped anew: `(a + b) + c` and `a + (b + c)` differ where one of them leaves 64
    // bits on the way.
    two_plans("SELECT (pay + team) + id FROM staff", "SELECT pay + (team + id) FROM staff");
    one_plan("SELECT pay + team + id FROM staff", "SELECT id + (team + pay) FROM staff");
    two_plans("SELECT pay + 0 FROM staff", "SELECT pay FROM staff");
    two_plans("SELECT pay * 2 FROM staff", "SELECT pay + pay FROM staff");

    // What the plan cannot say of a result that may be a float.
    for (q, said) in [
        // SQLite divides two floats there, and the quotient is no whole number.
        ("SELECT (pay + team) / 2 FROM staff", "`/` or `%` of a number computed by integer arithmetic"),
        ("SELECT COUNT(*) * 100 / COUNT(pay) FROM staff", "`/` or `%` of a number computed by integer arithmetic"),
        ("SELECT pay % (team - 1) FROM staff", "`/` or `%` of a number computed by integer arithmetic"),
        ("SELECT -pay / 2 FROM staff", "`/` or `%` of a number computed by integer arithmetic"),
        ("SELECT pay / team / 2 FROM staff", "`/` or `%` of a number computed by integer arithmetic"),
        ("SELECT pay / -1 / 2 FROM staff", "`/` or `%` of a number computed by integer arithmetic"),
        // It adds floats in the order it meets the rows.
        ("SELECT SUM(pay / team) FROM staff", "SUM or AVG of whole numbers that may be floats past 64 bits"),
        ("SELECT SUM(pay / -1) FROM staff", "SUM or AVG of whole numbers that may be floats past 64 bits"),
        ("SELECT SUM(pay + team) FROM staff", "SUM or AVG of whole numbers that may be floats past 64 bits"),
        ("SELECT AVG(pay * 2) FROM staff", "SUM or AVG of whole numbers that may be floats past 64 bits"),
        // And arithmetic that reads a result through a column, a CASE or a call no longer has
        // the arithmetic that made it.
        ("SELECT d.n + 1 FROM (SELECT pay + team AS n FROM staff) d", "arithmetic over a whole number that may be a float past 64 bits"),
        ("SELECT COALESCE(pay + team, 0) + 1 FROM staff", "arithmetic over a whole number that may be a float past 64 bits"),
        ("SELECT (pay + team) * 2 FROM staff GROUP BY pay + team", "arithmetic over a whole number that may be a float past 64 bits"),
        ("SELECT ABS(pay - team) + 1 FROM staff", "arithmetic over a whole number that may be a float past 64 bits"),
        // A string is the number it begins with.
        ("SELECT pay + name FROM staff", "arithmetic over a string"),
        ("SELECT -name FROM staff", "arithmetic over a string"),
        ("SELECT pay * joined FROM staff", "arithmetic over a string"),
        ("SELECT +pay FROM staff", "the operator + before a value"),
    ] {
        refused(q, said);
    }
    // A result is read as a value by everything else: a comparison, a key, a CASE, a float of it.
    read("SELECT pay + team, CASE WHEN pay - team > 0 THEN pay * team END FROM staff WHERE pay * 2 > team + 1 ORDER BY pay - team, id");
    read("SELECT pay + team, COUNT(*), MAX(pay * 2) FROM staff GROUP BY pay + team HAVING MIN(pay - team) < 0");
    read("SELECT d.n, CAST(d.n AS REAL), ABS(d.n) FROM (SELECT pay + team AS n FROM staff) d WHERE d.n > 1");
    // A remainder is an integer, and so is a quotient by a number written out that is not -1,
    // the one divisor that takes an integer out of 64 bits.
    read("SELECT SUM(pay / 2), SUM(pay % team), SUM(ABS(pay)), SUM(CAST(rate AS INTEGER)) FROM staff");
    read("SELECT pay / 2 / 3, pay / -2 + 1, pay % 2 * 3 FROM staff");
    assert_eq!(items("pay / 2 / 3"), ["q_lite_div_int(q_lite_div_int(c3, 2), 3)"]);
}

/// Beside a float SQLite makes an integer the float of it and computes in floats: `/` then
/// divides, where between two integers it cuts. `CAST(x AS REAL)` and `x * 1.0` are that float.
#[test]
fn a_float_beside_an_integer_makes_the_integer_one() {
    assert_eq!(
        items("rate + 1, 1 + rate, rate - pay, pay - rate, rate * 100, rate / 2, pay / rate, -rate"),
        [
            "q_lite_add_float(c4, q_cast_float8(1.0))",
            "q_lite_add_float(c4, q_cast_float8(1.0))",
            "q_lite_sub_float(c4, q_lite_real(c3))",
            "q_lite_sub_float(q_lite_real(c3), c4)",
            "q_lite_mul_float(c4, q_cast_float8(100.0))",
            "q_lite_div_float(c4, q_cast_float8(2.0))",
            "q_lite_div_float(q_lite_real(c3), c4)",
            "q_lite_neg_float(c4)",
        ]
    );
    // The remainder is of the integers of the two, and a float.
    assert_eq!(items("rate % 2, pay % rate"), ["q_lite_real(q_lite_mod_int(q_lite_int(c4), 2))", "q_lite_real(q_lite_mod_int(c3, q_lite_int(c4)))"]);
    assert_eq!(
        items("CAST(pay AS REAL), pay * 1.0, 1.0 * pay, pay / 1.0, CAST(pay AS FLOAT), CAST(pay AS DOUBLE), CAST(pay AS DOUBLE PRECISION), CAST(rate AS REAL)"),
        ["q_lite_real(c3)", "q_lite_real(c3)", "q_lite_real(c3)", "q_lite_real(c3)", "q_lite_real(c3)", "q_lite_real(c3)", "q_lite_real(c3)", "c4"]
    );
    // The ways to write a quotient that is not cut.
    let quotient = "SELECT CAST(pay AS REAL) / team FROM staff";
    for same in ["pay * 1.0 / team", "1.0 * pay / team", "pay / CAST(team AS REAL)", "pay / (team * 1.0)", "CAST(pay AS REAL) / CAST(team AS REAL)"] {
        one_plan(&format!("SELECT {same} FROM staff"), quotient);
    }
    two_plans("SELECT pay / team FROM staff", quotient);
    two_plans("SELECT CAST(pay / team AS REAL) FROM staff", quotient);
    let percent = "SELECT CAST(pay AS REAL) * 100 / team FROM staff";
    one_plan("SELECT pay * 100.0 / team FROM staff", percent);
    one_plan("SELECT 100.0 * pay / team FROM staff", percent);
    // Floats round, so the order of the operations is part of the result.
    two_plans("SELECT pay * 100.0 / team FROM staff", "SELECT pay / CAST(team AS REAL) * 100 FROM staff");
    two_plans("SELECT rate + 1 + 2 FROM staff", "SELECT rate + 3 FROM staff");

    // A number written out beside a float is the float of it, in a comparison as in arithmetic.
    one_plan("SELECT id FROM staff WHERE rate > 2 AND rate / 2 >= 1", "SELECT id FROM staff WHERE rate > 2.0 AND rate / 2.0 >= 1.0");
    one_plan("SELECT id FROM staff WHERE CAST(pay AS REAL) / team > 1", "SELECT id FROM staff WHERE pay * 1.0 / team > 1.0");
    one_plan("SELECT id FROM staff WHERE rate IN (1, 2) OR rate BETWEEN 3 AND 4", "SELECT id FROM staff WHERE rate IN (1.0, 2.0) OR rate BETWEEN 3.0 AND 4.0");
    // An integer that is none written out is compared with a float as the number it is: with one
    // written out as with the whole number next to it, and with any other the plan does not say.
    one_plan("SELECT id FROM staff WHERE pay / 2 > 1.5", "SELECT id FROM staff WHERE pay / 2 > 1");
    one_plan("SELECT id FROM staff WHERE pay * team <= 10.0", "SELECT id FROM staff WHERE pay * team <= 10");
    refused("SELECT id FROM staff WHERE rate > pay", "an integer held against a float");
    refused("SELECT id FROM staff WHERE pay > (SELECT AVG(pay) FROM staff)", "SQLite compares the two numbers as they are");
    refused("SELECT id FROM staff WHERE rate * 2 > 9007199254740993", "SQLite compares the two numbers as they are");
    // A CASE or a COALESCE over a float and an integer written out returns either, as it is.
    read("SELECT COALESCE(rate, 0), CASE WHEN pay > 1 THEN rate ELSE 0 END, NULLIF(rate, 0) FROM staff");
    refused("SELECT COALESCE(rate, 0) * 2 FROM staff", "arithmetic over a number that may be an integer or a float");
    refused("SELECT CASE WHEN pay > 1 THEN rate ELSE 0 END / 2 FROM staff", "arithmetic over a number that may be an integer or a float");
    // A sum of floats is the order SQLite met the rows in.
    refused("SELECT SUM(rate) FROM staff", "SUM adds in floating point");
    refused("SELECT AVG(rate) FROM staff", "SUM adds in floating point");
    refused("SELECT SUM(pay * 1.5) FROM staff", "SUM adds in floating point");
}

/// `AVG` of integers is a float: the float of their sum over their count. `CAST(x AS INTEGER)`
/// cuts a float, `ROUND` is always a float, and `ABS` is the provers' own.
#[test]
fn an_average_a_cast_and_a_rounding_are_what_sqlite_computes() {
    let average = "SELECT CAST(SUM(pay) AS REAL) / COUNT(pay) FROM staff";
    one_plan("SELECT AVG(pay) FROM staff", average);
    one_plan("SELECT avg(pay) FROM staff", average);
    one_plan("SELECT SUM(pay) * 1.0 / COUNT(pay) FROM staff", average);
    two_plans("SELECT SUM(pay) / COUNT(pay) FROM staff", average);
    two_plans("SELECT CAST(SUM(pay) AS REAL) / COUNT(*) FROM staff", average);
    one_plan("SELECT AVG(DISTINCT pay) FROM staff", "SELECT CAST(SUM(DISTINCT pay) AS REAL) / COUNT(DISTINCT pay) FROM staff");
    one_plan(
        "SELECT team, AVG(pay > 1) FROM staff GROUP BY team HAVING AVG(pay) > 2",
        "SELECT team, CAST(SUM(pay > 1) AS REAL) / COUNT(pay > 1) FROM staff GROUP BY team HAVING CAST(SUM(pay) AS REAL) / COUNT(pay) > 2.0",
    );
    for (q, said) in [
        ("SELECT AVG(pay, 1) FROM staff", "AVG over 2 argument(s)"),
        ("SELECT AVG(*) FROM staff", "AVG over 1 argument(s), `*`"),
        ("SELECT AVG(ALL pay) FROM staff", "AVG with ALL"),
        ("SELECT AVG(pay) FILTER (WHERE pay > 1) FROM staff", "AVG with FILTER"),
        ("SELECT AVG(pay) OVER () FROM staff", "the window function AVG"),
        ("SELECT AVG(name) FROM staff", "SUM or AVG of a string"),
        ("SELECT TOTAL(pay) FROM staff", "the function TOTAL"),
    ] {
        refused(q, said);
    }

    assert_eq!(
        items("CAST(rate AS INTEGER), CAST(pay AS INT), CAST(pay + team AS BIGINT), CAST(7 AS INTEGER), CAST(-7 AS REAL)"),
        ["q_lite_int(c4)", "q_lite_int(c3)", "q_lite_int(q_lite_add_int(c2, c3))", "7", "q_cast_float8(-7.0)"]
    );
    for (q, said) in [
        ("SELECT CAST(pay AS TEXT) FROM staff", "CAST to TEXT"),
        ("SELECT CAST(pay AS NUMERIC) FROM staff", "CAST to NUMERIC"),
        ("SELECT CAST(pay AS DECIMAL(10, 2)) FROM staff", "CAST to DECIMAL(10,2)"),
        ("SELECT CAST(pay AS INTEGER(4)) FROM staff", "CAST to INTEGER(4)"),
        // The names the reader gives a cast are no functions of SQLite's.
        ("SELECT lite_real(pay) FROM staff", "the function LITE_REAL"),
        ("SELECT \"lite_integer\"(pay) FROM staff", "the function \"lite_integer\""),
    ] {
        refused(q, said);
    }

    // `ROUND` of an integer is the float of it; of a float it is a function of its own for each
    // number of digits, of which SQLite reads at most 30.
    assert_eq!(
        items("ROUND(pay), ROUND(pay, 2), ROUND(rate), ROUND(rate, 0), ROUND(rate, 2), ROUND(rate, 31), ROUND(pay / 2), ROUND(CAST(pay AS REAL) / team, 1)"),
        [
            "q_lite_real(c3)",
            "q_lite_real(c3)",
            "q_lite_round_0(c4)",
            "q_lite_round_0(c4)",
            "q_lite_round_2(c4)",
            "q_lite_round_30(c4)",
            "q_lite_real(q_lite_div_int(c3, 2))",
            "q_lite_round_1(q_lite_div_float(q_lite_real(c3), q_lite_real(c2)))",
        ]
    );
    for digits in ["-1", "pay", "2.0", "'2'", "NULL", "100"] {
        refused(&format!("SELECT ROUND(rate, {digits}) FROM staff"), "ROUND over 2 argument(s)");
    }
    refused("SELECT ROUND(name) FROM staff", "arithmetic over a string");
    refused("SELECT ROUND(rate, 1, 2) FROM staff", "ROUND over 3 argument(s)");

    assert_eq!(items("ABS(pay), ABS(rate), ABS(pay - team), NULLIF(pay, 0)"), ["ABS(c3)", "ABS(c4)", "ABS(q_lite_sub_int(c3, c2))", "NULLIF(c3, 0)"]);
    refused("SELECT ABS(name) FROM staff", "arithmetic over a string");
    refused("SELECT NULLIF(pay, 'a') FROM staff", "NULLIF of a value of type INTEGER against one of type VARCHAR");
    refused("SELECT NULLIF(pay) FROM staff", "NULLIF over 1 argument(s)");
}

/// SQLite's `LIKE` matches without the case of ASCII letters, which is to match the value and the
/// pattern in lower case as PostgreSQL's `LIKE` does. The plan says that: SQLite's `LOWER` of the
/// value, under a name of the dialect's own, against the pattern in lower case.
#[test]
fn a_like_is_of_the_value_and_the_pattern_in_lower_case() {
    let like = |pattern: &str| format!("SELECT id FROM staff WHERE name LIKE '{pattern}'");
    one_plan(&like("%Al%"), &like("%aL%"));
    one_plan(&like("%Al%"), "SELECT id FROM staff WHERE LOWER(name) LIKE '%al%'");
    one_plan(&like("%Al%"), "SELECT id FROM staff WHERE UPPER(name) LIKE '%AL%'");
    one_plan("SELECT id FROM staff WHERE name NOT LIKE 'A_'", "SELECT id FROM staff WHERE NOT name LIKE 'a_'");
    one_plan(&like("a_"), "SELECT id FROM staff WHERE name LIKE ('A_')");
    two_plans(&like("%al%"), &like("%al"));
    two_plans(&like("al"), "SELECT id FROM staff WHERE name = 'al'");
    two_plans(&like("a_"), "SELECT id FROM staff WHERE code LIKE 'a_'");
    // `||` binds before LIKE, to SQLite and to the parser.
    one_plan("SELECT id FROM staff WHERE name || code LIKE 'A%'", "SELECT id FROM staff WHERE (name || code) LIKE 'a%'");
    assert_eq!(
        items("name LIKE 'A%', 'AbC' LIKE 'a_C', joined LIKE '2012-%', name NOT LIKE '%'"),
        [
            "CASE(LIKE(q_lite_lower(c1), a%), 1, NOT(LIKE(q_lite_lower(c1), a%)), 0, NULL)",
            "CASE(LIKE(abc, a_c), 1, NOT(LIKE(abc, a_c)), 0, NULL)",
            "CASE(LIKE(q_lite_lower(c5), 2012-%), 1, NOT(LIKE(q_lite_lower(c5), 2012-%)), 0, NULL)",
            "CASE(NOT(LIKE(q_lite_lower(c1), %)), 1, NOT(NOT(LIKE(q_lite_lower(c1), %))), 0, NULL)",
        ]
    );
    // The string `null` is one the lowering writes in two halves, a value or a pattern.
    read("SELECT id FROM staff WHERE name LIKE 'NULL' OR 'Null' LIKE 'nul_'");
    read("SELECT SUM(name LIKE 'a%'), COUNT(*) FROM staff GROUP BY team HAVING MAX(name LIKE '%z') = 1");
    for (q, said) in [
        ("SELECT id FROM staff WHERE name LIKE code", "LIKE with a pattern that is not a string written out"),
        ("SELECT id FROM staff WHERE name LIKE 'a' || '%'", "LIKE with a pattern that is not a string written out"),
        ("SELECT id FROM staff WHERE name LIKE 7", "LIKE with a pattern that is not a string written out"),
        ("SELECT id FROM staff WHERE name LIKE NULL", "LIKE with a pattern that is not a string written out"),
        // A backslash is itself to SQLite and an escape to PostgreSQL's LIKE.
        ("SELECT id FROM staff WHERE name LIKE 'a\\%'", "a backslash in a LIKE pattern"),
        // Of a number SQLite matches the text it writes the number as.
        ("SELECT id FROM staff WHERE pay LIKE '1%'", "LOWER of an integer"),
        ("SELECT id FROM staff WHERE rate LIKE '1%'", "LOWER of a float"),
        ("SELECT id FROM staff WHERE pay + 1 LIKE '1%'", "LOWER of a whole number"),
        // SQLite ranks LIKE with `=`, below `<`, and groups a chain of them from the left; the
        // parser takes `'a' = 1` for the pattern.
        ("SELECT id FROM staff WHERE name = code LIKE 'a'", "as an operand of LIKE without parentheses"),
        ("SELECT id FROM staff WHERE name LIKE 'a' = 1", "LIKE with a pattern that is not a string written out"),
        ("SELECT id FROM staff WHERE name LIKE 'a' LIKE '1'", "as an operand of LIKE without parentheses"),
        ("SELECT id FROM staff WHERE pay < team LIKE '1'", "without parentheses"),
        ("SELECT id FROM staff WHERE name ILIKE 'a'", "SQLite reads a name there"),
    ] {
        refused(q, said);
    }
}

/// SQLite's functions of strings are in the plan under names of the dialect's own, since
/// PostgreSQL's of the same name are others: its `LOWER` and `UPPER` map by a locale, and its
/// `SUBSTRING` fails on a negative length. `||` of two strings is PostgreSQL's, and so is `SUBSTR`
/// from a start and for a length written out that are not negative.
#[test]
fn a_function_of_strings_is_named_as_sqlites_own() {
    assert_eq!(
        items(
            "LOWER(name), UPPER(name), LOWER(UPPER(name)), UPPER(LOWER(UPPER(name))), LOWER('AbC'), UPPER('AbC'), \
             LENGTH(name), INSTR(name, 'a'), REPLACE(name, 'a', code), TRIM(name), LTRIM(name), RTRIM(name), \
             LTRIM(name, 'x'), RTRIM(name, code), TRIM(name, 'x'), SUBSTR(name, -0)"
        ),
        [
            "q_lite_lower(c1)",
            "q_lite_upper(c1)",
            "q_lite_lower(c1)",
            "q_lite_upper(c1)",
            "abc",
            "ABC",
            "q_lite_length(c1)",
            "q_lite_instr(c1, a)",
            "q_lite_replace(c1, a, c6)",
            "q_lite_trim(c1)",
            "q_lite_ltrim(c1)",
            "q_lite_rtrim(c1)",
            "q_lite_ltrim(c1, x)",
            "q_lite_rtrim(c1, c6)",
            "q_lite_trim(c1, x)",
            // A place written with a sign is left to SQLite's own, zero as well.
            "q_lite_substr(c1, -(0))",
        ]
    );
    // What the parser reads and SQLite does not have.
    refused("SELECT SUBSTR(name, 1 FOR 2) FROM staff", "FOR outside quotes: SQLite has it in no query");
    refused("SELECT TRIM(name, 'x', 'y') FROM staff", "TRIM of more than two arguments");
    refused("SELECT name AS for FROM staff", "FOR outside quotes");
    read("SELECT name AS \"for\" FROM staff");
    refused("SELECT TRIM('x' FROM name) FROM staff", "TRIM with BOTH, LEADING, TRAILING or FROM");
    // `SUBSTR` and `SUBSTRING` are one function. From a place written out and not negative it
    // takes the characters PostgreSQL's does; a negative start counts from the end, and a
    // negative length takes the characters before the start.
    assert_eq!(
        items(
            "SUBSTR(name, 1, 4), SUBSTRING(name, 1, 4), substr(name, 0), SUBSTR(name, 2), SUBSTR(name, 0, 0), \
             SUBSTR(name, -2), SUBSTR(name, 2, -1), SUBSTR(name, pay), SUBSTR(name, 1, INSTR(name, ':') - 1), \
             SUBSTR(name, pay + 1, team), SUBSTR(joined, 1, 4), SUBSTR(name, NULL), SUBSTR('abc', 2)"
        ),
        [
            "SUBSTRING(c1, 1, 4)",
            "SUBSTRING(c1, 1, 4)",
            "SUBSTRING(c1, 0)",
            "SUBSTRING(c1, 2)",
            "SUBSTRING(c1, 0, 0)",
            "q_lite_substr(c1, -(2))",
            "q_lite_substr(c1, 2, -(1))",
            "q_lite_substr(c1, c3)",
            "q_lite_substr(c1, 1, q_lite_sub_int(q_lite_instr(c1, :), 1))",
            "q_lite_substr(c1, q_lite_add_int(c3, 1), c2)",
            "SUBSTRING(c5, 1, 4)",
            "q_lite_substr(c1, NULL)",
            "SUBSTRING(abc, 2)",
        ]
    );
    assert_eq!(
        items("name || code, name || '-' || code, 'a' || 'b', (name || 'x') || code, name || (code || 'x'), 'null'"),
        ["||(c1, c6)", "||(||(c1, -), c6)", "||(a, b)", "||(||(c1, x), c6)", "||(c1, ||(c6, x))", "||(n, ull)"]
    );
    // A cast of a string to a number is the number the string begins with, a function of the
    // string under a name of its own; arithmetic over the string itself is not read.
    assert_eq!(
        items("CAST(name AS INTEGER), CAST(joined AS REAL), CAST(SUBSTR(joined, 1, 4) AS INT) + 1, CAST('12' AS BIGINT), CAST(name AS FLOAT) / 2"),
        [
            "q_lite_text_int(c1)",
            "q_lite_text_real(c5)",
            "q_lite_add_int(1, q_lite_text_int(SUBSTRING(c5, 1, 4)))",
            "q_lite_text_int(12)",
            "q_lite_div_float(q_lite_text_real(c1), q_cast_float8(2.0))",
        ]
    );
    refused("SELECT SUBSTR(joined, 1, 4) + 1 FROM staff", "arithmetic over a string");
    refused("SELECT CAST(name AS NUMERIC) FROM staff", "CAST to NUMERIC");
    // What a function of strings returns is a string or an integer like any other.
    read("SELECT id FROM staff WHERE SUBSTR(joined, 1, 4) = '2012' AND LENGTH(name) > 3 AND INSTR(name, 'a') = 0");
    read("SELECT SUBSTR(joined, 1, 7), COUNT(*), MAX(LENGTH(name)) FROM staff GROUP BY SUBSTR(joined, 1, 7) ORDER BY 1");
    read("SELECT LENGTH(name) + 1, LENGTH(name) * 2 > pay, CASE WHEN name LIKE 'a%' THEN name || '!' ELSE UPPER(code) END FROM staff");
    read("SELECT id FROM staff WHERE LOWER(name) IN (SELECT LOWER(title) FROM team) OR TRIM(name) < 'b'");
    for (q, said) in [
        // Of a number SQLite reads the text it writes the number as.
        ("SELECT name || pay FROM staff", "a conversion of an integer to VARCHAR"),
        ("SELECT rate || name FROM staff", "which is not one the dialect reads"),
        ("SELECT LOWER(pay) FROM staff", "LOWER of an integer"),
        ("SELECT UPPER(rate) FROM staff", "UPPER of a float"),
        ("SELECT LENGTH(pay) FROM staff", "LENGTH of an integer"),
        ("SELECT LENGTH(pay + 1) FROM staff", "LENGTH of a whole number"),
        ("SELECT INSTR(name, 1) FROM staff", "INSTR of an integer"),
        ("SELECT REPLACE(name, 'a', pay) FROM staff", "REPLACE of an integer"),
        ("SELECT TRIM(pay) FROM staff", "TRIM of an integer"),
        ("SELECT LTRIM(name, 0) FROM staff", "LTRIM of an integer"),
        ("SELECT SUBSTR(pay, 1, 2) FROM staff", "SUBSTR of an integer"),
        ("SELECT SUBSTR(name, rate) FROM staff", "SUBSTR from or for a float"),
        ("SELECT SUBSTR(name, 1.5) FROM staff", "SUBSTR from or for a float"),
        ("SELECT SUBSTR(name, '2') FROM staff", "SUBSTR from or for a string"),
        ("SELECT SUBSTR(name, 1, joined) FROM staff", "SUBSTR from or for a string of a column declared a date"),
        // And of a string, in arithmetic, the number it begins with.
        ("SELECT LENGTH(name) + name FROM staff", "arithmetic over a string"),
        ("SELECT pay * (name || '1') FROM staff", "arithmetic over a string"),
        // A string of a column declared a date is of a kind of its own; what is cut from one is not.
        ("SELECT COALESCE(SUBSTR(joined, 1, 4), joined) FROM staff", "a COALESCE returns a string and a string of a column declared a date"),
        // The forms SQLite does not have, or has under other arguments.
        ("SELECT SUBSTRING(name FROM 2 FOR 3) FROM staff", "FOR outside quotes: SQLite has it in no query"),
        ("SELECT SUBSTR(name) FROM staff", "SUBSTRING with FROM or FOR, or with no position"),
        ("SELECT TRIM(LEADING FROM name) FROM staff", "TRIM with BOTH, LEADING, TRAILING or FROM"),
        ("SELECT LOWER(name, 'x') FROM staff", "LOWER over 2 argument(s)"),
        ("SELECT INSTR(name) FROM staff", "INSTR over 1 argument(s)"),
        ("SELECT REPLACE(name, 'a') FROM staff", "REPLACE over 2 argument(s)"),
        ("SELECT RTRIM(name, 'a', 'b') FROM staff", "RTRIM over 3 argument(s)"),
        ("SELECT LENGTH(DISTINCT name) FROM staff", "LENGTH over 1 argument(s) with DISTINCT or ALL"),
        ("SELECT CONCAT(name, code) FROM staff", "the function CONCAT"),
        ("SELECT GROUP_CONCAT(name) FROM staff", "the function GROUP_CONCAT"),
        ("SELECT PRINTF('%s', name) FROM staff", "the function PRINTF"),
        // The names the reader gives these are no functions of SQLite's.
        ("SELECT lite_lower(name) FROM staff", "the function LITE_LOWER"),
        ("SELECT lite_substr(name, 1) FROM staff", "the function LITE_SUBSTR"),
    ] {
        refused(q, said);
    }
    // SQLite ranks `||` above `*`, and the parser beside it: beside arithmetic, one of the two is
    // read in parentheses only.
    for q in [
        "SELECT LENGTH(name) * 2 || code FROM staff",
        "SELECT name || LENGTH(name) * 2 FROM staff",
        "SELECT name || code + 1 FROM staff",
        "SELECT pay + name || code FROM staff",
        "SELECT name || -pay FROM staff",
        "SELECT pay % 2 || name FROM staff",
    ] {
        refused(q, "`||` beside arithmetic without parentheses");
    }
}

/// SQLite's date and time functions are functions of their arguments, which are strings: a time
/// value, the modifiers after it and, of `STRFTIME`, the format before it. Of a time value alone
/// `DATE`, `TIME` and `DATETIME` are `STRFTIME` under the format each writes. Arithmetic reads a
/// `STRFTIME` under a format that writes digits alone as the integer it spells. What reads the
/// clock or the time zone of the machine is refused.
#[test]
fn a_date_function_is_a_function_of_its_strings() {
    assert_eq!(
        items(
            "STRFTIME('%Y', joined), strftime('%Y-%m', joined, '+1 month'), DATE(joined), TIME(joined), DATETIME(joined), \
             DATE(joined, '+1 day'), TIME(name, code), DATETIME(joined, 'start of month', '+1 day'), JULIANDAY(joined), \
             JULIANDAY(joined, code), STRFTIME(code, name)"
        ),
        [
            "q_lite_strftime(%Y, c5)",
            "q_lite_strftime(%Y-%m, c5, +1 month)",
            // Of a time value alone, `DATE` is the format it writes. `TIME` and `DATETIME` keep
            // their names: of the time value `subsec` they write a fraction, and no format does.
            "q_lite_strftime(%Y-%m-%d, c5)",
            "q_lite_time(c5)",
            "q_lite_datetime(c5)",
            // With a modifier each keeps its name.
            "q_lite_date(c5, +1 day)",
            "q_lite_time(c1, c6)",
            "q_lite_datetime(c5, start of month, +1 day)",
            "q_lite_julianday(c5)",
            "q_lite_julianday(c5, c6)",
            "q_lite_strftime(c6, c1)",
        ]
    );
    one_plan("SELECT DATE(joined) FROM staff", "SELECT STRFTIME('%Y-%m-%d', joined) FROM staff");
    two_plans("SELECT datetime(joined) FROM staff", "SELECT STRFTIME('%Y-%m-%d %H:%M:%S', joined) FROM staff");
    two_plans("SELECT TIME(joined) FROM staff", "SELECT STRFTIME('%H:%M:%S', joined) FROM staff");
    two_plans("SELECT DATE(joined, code) FROM staff", "SELECT STRFTIME('%Y-%m-%d', joined, code) FROM staff");
    two_plans("SELECT JULIANDAY(joined) FROM staff", "SELECT CAST(STRFTIME('%J', joined) AS REAL) FROM staff");
    // A string of digits is the integer it spells to `+`, `-`, `*`, `/`, `%` and the negative.
    assert_eq!(
        items(
            "STRFTIME('%Y', joined) - STRFTIME('%Y', name), -STRFTIME('%d', joined), STRFTIME('%j', joined) / 7, \
             STRFTIME('%m', joined, '+1 month') % 3, JULIANDAY(joined) - JULIANDAY(name)"
        ),
        [
            "q_lite_sub_int(q_lite_text_int(q_lite_strftime(%Y, c5)), q_lite_text_int(q_lite_strftime(%Y, c1)))",
            "q_lite_neg_int(q_lite_text_int(q_lite_strftime(%d, c5)))",
            "q_lite_div_int(q_lite_text_int(q_lite_strftime(%j, c5)), 7)",
            "q_lite_mod_int(q_lite_text_int(q_lite_strftime(%m, c5, +1 month)), 3)",
            "q_lite_sub_float(q_lite_julianday(c5), q_lite_julianday(c1))",
        ]
    );
    for (a, b) in [
        (
            "SELECT STRFTIME('%Y', joined) - STRFTIME('%Y', name) FROM staff",
            "SELECT CAST(STRFTIME('%Y', joined) AS INTEGER) - CAST(STRFTIME('%Y', name) AS INTEGER) FROM staff",
        ),
        ("SELECT STRFTIME('%m', joined) + 1 FROM staff", "SELECT 1 + CAST(STRFTIME('%m', joined) AS INTEGER) FROM staff"),
        ("SELECT STRFTIME('%Y', joined) * 1.5 FROM staff", "SELECT CAST(STRFTIME('%Y', joined) AS INTEGER) * 1.5 FROM staff"),
        // A modifier that is a column changes none of the nine formats' digits.
        ("SELECT STRFTIME('%Y', joined, name) + 0 FROM staff", "SELECT CAST(STRFTIME('%Y', joined, name) AS INTEGER) + 0 FROM staff"),
        (
            "SELECT id FROM staff WHERE STRFTIME('%Y', joined) - STRFTIME('%Y', name) > 50",
            "SELECT id FROM staff WHERE CAST(STRFTIME('%Y', joined) AS INTEGER) - CAST(STRFTIME('%Y', name) AS INTEGER) > 50",
        ),
    ] {
        one_plan(a, b);
    }
    // The string and the integer it spells are two values where nothing computes with them.
    two_plans("SELECT STRFTIME('%Y', joined) FROM staff", "SELECT CAST(STRFTIME('%Y', joined) AS INTEGER) FROM staff");
    read("SELECT id FROM staff WHERE STRFTIME('%Y', joined) = '2014' AND DATE(joined) < '2014-06-01'");
    read("SELECT STRFTIME('%Y', joined) AS year, COUNT(*) FROM staff GROUP BY STRFTIME('%Y', joined)");
    read("SELECT STRFTIME('%Y', joined) || '-' || STRFTIME('%m', joined) FROM staff");
    // The word in a query that calls no date function is a string like any other.
    read("SELECT id FROM staff WHERE name = 'now' OR name = 'utc'");
    for (q, said) in [
        // The clock, however it is spelled, wherever the query that calls a date function
        // writes the word: a COALESCE, a CASE, a derived table or a WITH may hand it on.
        ("SELECT STRFTIME('%Y', 'now') FROM staff", "'now' in a query that calls STRFTIME: SQLite reads the clock"),
        ("SELECT DATE('NOW') FROM staff", "'now' in a query that calls DATE"),
        ("SELECT JULIANDAY(' now ') - JULIANDAY(joined) FROM staff", "'now' in a query that calls JULIANDAY"),
        ("SELECT STRFTIME('%Y', \"now\") FROM staff", "'now' in a query that calls STRFTIME"),
        ("SELECT STRFTIME('%Y', COALESCE(joined, 'now')) FROM staff", "'now' in a query that calls STRFTIME"),
        ("SELECT DATE(CASE WHEN pay > 1 THEN joined ELSE 'now' END) FROM staff", "'now' in a query that calls DATE"),
        ("SELECT DATETIME(joined, 'localtime') FROM staff", "'localtime' in a query that calls DATETIME"),
        ("SELECT TIME(joined, 'utc') FROM staff", "'utc' in a query that calls TIME"),
        ("SELECT DATETIME(joined, 'subsec') FROM staff", "'subsec' in a query that calls DATETIME"),
        ("SELECT DATE(v.w) FROM staff, (SELECT 'now' AS w) AS v", "'now' in a query that calls DATE"),
        ("WITH v AS (SELECT 'localtime' AS w) SELECT DATETIME(joined, v.w) FROM staff, v", "'localtime' in a query that calls DATETIME"),
        ("SELECT TIME((SELECT 'SubSecond')) FROM staff", "'subsecond' in a query that calls TIME"),
        ("SELECT DATE(joined) FROM staff WHERE name = 'now'", "'now' in a query that calls DATE"),
        ("SELECT DATE() FROM staff", "DATE with no time value: SQLite reads the clock"),
        ("SELECT STRFTIME('%Y') FROM staff", "STRFTIME with no time value"),
        ("SELECT JULIANDAY() FROM staff", "JULIANDAY with no time value"),
        ("SELECT CURRENT_DATE FROM staff", "CURRENT_DATE: SQLite reads the clock"),
        ("SELECT id FROM staff WHERE joined < CURRENT_TIMESTAMP", "CURRENT_TIMESTAMP: SQLite reads the clock"),
        ("SELECT CURRENT_TIME FROM staff", "CURRENT_TIME: SQLite reads the clock"),
        // A number is a day of the Julian calendar there, or seconds.
        ("SELECT STRFTIME('%Y', pay) FROM staff", "a date or time function of an integer"),
        ("SELECT DATE(rate) FROM staff", "a date or time function of a float"),
        ("SELECT DATE(joined, 1) FROM staff", "a date or time function of an integer"),
        ("SELECT JULIANDAY(pay + 1) FROM staff", "a date or time function of a whole number"),
        // A string that may spell an integer or a float, or neither, in arithmetic.
        ("SELECT STRFTIME('%J', joined) - STRFTIME('%J', name) FROM staff", "arithmetic over a string"),
        ("SELECT STRFTIME('%Y-%m', joined) + 0 FROM staff", "arithmetic over a string"),
        ("SELECT STRFTIME(code, joined) + 0 FROM staff", "arithmetic over a string"),
        ("SELECT DATE(joined) - 1 FROM staff", "arithmetic over a string"),
        // Under `subsec`, which a time value or a modifier that is a column may hold, `%s`
        // writes a fraction.
        ("SELECT STRFTIME('%s', joined) / 60 FROM staff", "arithmetic over a string"),
        ("SELECT STRFTIME('%s', joined, name) + 0 FROM staff", "arithmetic over a string"),
        ("SELECT -STRFTIME('%s', joined, '+1 day') FROM staff", "arithmetic over a string"),
        // `ABS` of a string is a float, whatever the string spells.
        ("SELECT ABS(STRFTIME('%Y', joined)) FROM staff", "arithmetic over a string"),
        ("SELECT ROUND(STRFTIME('%Y', joined)) FROM staff", "arithmetic over a string"),
        // What a date function returns is a string, and not one of a column declared a date.
        ("SELECT COALESCE(DATE(joined), joined) FROM staff", "a COALESCE returns a string and a string of a column declared a date"),
        // The forms and the functions that are not read.
        ("SELECT STRFTIME(DISTINCT '%Y', joined) FROM staff", "STRFTIME over 2 argument(s) with DISTINCT or ALL"),
        ("SELECT UNIXEPOCH(joined) FROM staff", "the function UNIXEPOCH"),
        ("SELECT TIMEDIFF(joined, name) FROM staff", "the function TIMEDIFF"),
        ("SELECT DATE '2014-01-01' FROM staff", "after DATE: SQLite reads a name there"),
        ("SELECT lite_strftime('%Y', joined) FROM staff", "the function LITE_STRFTIME"),
        ("SELECT lite_julianday(joined) FROM staff", "the function LITE_JULIANDAY"),
    ] {
        refused(q, said);
    }
}

/// SQLite looks a name of an `ON` up in the whole `FROM`, the tables after the join among them,
/// and only then in the queries around. Of an inner join it takes the condition as one over the
/// whole `FROM`, and of a `LEFT JOIN` it rejects it. The lowering reads an `ON` over the tables up
/// to its join, where the name would be a column of a query around that has it: so an `ON` that
/// names what a table after its join answers to is refused.
#[test]
fn an_on_that_names_a_table_after_its_join_is_refused() {
    let within = |from: &str| format!("SELECT label, (SELECT COUNT(*) FROM {from}) FROM tag AS o");
    for (from, name) in [
        // A bare name the query around has too: to SQLite the later table's.
        ("staff a JOIN staff b ON b.name = label JOIN tag ON tag.staff = a.id", "label"),
        ("staff a JOIN staff b ON b.name = Label JOIN tag ON tag.staff = a.id", "label"),
        ("staff a JOIN staff b ON b.name = [label] JOIN tag ON tag.staff = a.id", "label"),
        // After a comma, in a derived table, in a WITH query's place.
        ("staff a JOIN staff b ON b.name = label, tag", "label"),
        ("staff a JOIN staff b ON b.name = label CROSS JOIN tag", "label"),
        ("staff a JOIN staff b ON b.name = label JOIN (SELECT label FROM tag) AS d ON d.label = a.name", "label"),
        // Two joins on, and in a subquery of the ON, whose free names SQLite reads the same way.
        ("staff a JOIN staff b ON b.name = label JOIN team t ON t.id = a.team JOIN tag ON tag.staff = a.id", "label"),
        ("staff a JOIN staff b ON EXISTS (SELECT 1 FROM team WHERE title = label) JOIN tag ON tag.staff = a.id", "label"),
        // A qualified name, where the query around answers to the qualifier too.
        ("staff a JOIN staff b ON b.name = o.label JOIN tag AS o ON o.staff = a.id", "o.label"),
        // Of a LEFT JOIN SQLite rejects it: "ON clause references tables to its right".
        ("staff a LEFT JOIN staff b ON b.name = label JOIN tag ON tag.staff = a.id", "label"),
        // A name a table before the join has too is ambiguous to SQLite.
        ("staff a JOIN team t ON t.id = a.team AND pay > 0 JOIN staff c ON c.id = a.id", "pay"),
    ] {
        let q = within(from);
        refused(&q, &format!("an ON that names {name}, which a table after its join answers to"));
    }
    // With no query around, such a name was out of reach before, and the refusal says why now.
    refused("SELECT a.id FROM staff a JOIN staff b ON b.name = label JOIN tag ON tag.staff = a.id", "which a table after its join answers to");
    refused("SELECT a.id FROM staff a JOIN staff b ON b.id = t.id JOIN team t ON t.id = a.team", "an ON that names t.id");
    // What a table up to the join answers to, or only a query around, is read as before.
    for from in [
        "staff a JOIN staff b ON b.team = a.team JOIN team t ON t.id = b.team AND t.title = a.name",
        "staff a JOIN staff b ON b.name = o.label JOIN team t ON t.id = a.team",
        "staff a JOIN staff b ON b.name = label JOIN team t ON t.id = a.team",
        "staff a JOIN team t ON t.id = a.team JOIN tag ON tag.label = a.name AND tag.staff = a.id",
        "staff a JOIN team t ON t.id = a.team, tag WHERE tag.label = o.label",
    ] {
        read(&within(from));
    }
    // The name of a query around is read as that query's: the plan is the one that says so.
    one_plan(
        &within("staff a JOIN staff b ON b.name = label JOIN team t ON t.id = a.team"),
        &within("staff a JOIN staff b ON b.name = o.label JOIN team t ON t.id = a.team"),
    );
}

/// A column a derived table or a `WITH` query selects has the name SQLite gives it. In parentheses
/// it is the column, named after it, so a query around reads it by that name before any column of
/// its own. Computed with no alias it is named after its text, which a name in quotes can spell:
/// the reader does not keep the text, so a name that may be one is refused where SQLite could read
/// it off such a column, and is not read off a query around.
#[test]
fn a_derived_column_has_the_name_sqlite_gives_it() {
    // In parentheses: the column, by its name.
    one_plan("SELECT d.pay FROM (SELECT (pay) FROM staff) AS d", "SELECT d.pay FROM (SELECT pay FROM staff) AS d");
    one_plan("SELECT pay FROM (SELECT ((staff.pay)) FROM staff) AS d", "SELECT pay FROM (SELECT staff.pay FROM staff) AS d");
    one_plan("WITH d AS (SELECT (pay), (id) FROM staff) SELECT pay FROM d WHERE id = 1", "WITH d AS (SELECT pay, id FROM staff) SELECT pay FROM d WHERE id = 1");
    one_plan("SELECT pay FROM (SELECT * FROM (SELECT (pay) FROM staff) AS e) AS d", "SELECT pay FROM (SELECT * FROM (SELECT pay FROM staff) AS e) AS d");
    let within = |name: &str| format!("SELECT id FROM staff AS o WHERE EXISTS (SELECT 1 FROM (SELECT (pay) FROM staff) AS d WHERE {name} = 1)");
    one_plan(&within("pay"), &within("d.pay"));
    two_plans(&within("pay"), &within("o.pay"));
    // Anything else in parentheses is no column, and has no name a plain word spells.
    let (kind, why) = refusal_of(sqlite("SELECT d.pay FROM (SELECT (pay + 0) FROM staff) AS d", "SELECT pay FROM staff"), "a sum in parentheses");
    assert!(kind == "schema" && why.contains("d.pay"), "{kind}: {why}");

    // Named after its text: the tables below have columns whose names are such texts.
    let ddl = "CREATE TABLE o (k INTEGER, [pay - 0] INTEGER, [count(pay)] INTEGER, [1] INTEGER, [null] INTEGER); \
               CREATE TABLE a (pay INTEGER, n INTEGER);";
    #[track_caller]
    fn text_refused(ddl: &str, q: &str, said: &str) {
        let (kind, why) = refusal_of(sqlite_over(ddl, q, q), q);
        assert_eq!(kind, "unsupported", "{q}: {why}");
        assert!(why.contains(said), "{q}\n  refused for: {why}\n  expected to say: {said}");
    }
    for q in [
        "SELECT (SELECT COUNT(*) FROM (SELECT pay - 0 FROM a) AS d WHERE [pay - 0] = 1) FROM o",
        "SELECT (SELECT COUNT(*) FROM (SELECT pay - 0 FROM a) AS d WHERE \"pay - 0\" = 1) FROM o",
        "SELECT (SELECT [count(pay)] FROM (SELECT COUNT(pay) FROM a) AS d) FROM o",
        "SELECT (SELECT [COUNT(PAY)] FROM (SELECT COUNT(pay) FROM a) AS d) FROM o",
        "SELECT (SELECT [1] FROM (SELECT 1 FROM a) AS d) FROM o",
        "SELECT (SELECT [null] FROM (SELECT NULL FROM a) AS d) FROM o",
        "WITH d AS (SELECT COUNT(pay) FROM a) SELECT (SELECT [count(pay)] FROM d) FROM o",
        "SELECT (SELECT [count(pay)] FROM (SELECT * FROM (SELECT COUNT(pay) FROM a) AS e) AS d) FROM o",
        // The column is of a query between the name and the table that has it.
        "SELECT (SELECT COUNT(*) FROM (SELECT pay - 0 FROM a) AS d WHERE EXISTS (SELECT 1 FROM a WHERE [pay - 0] = 1)) FROM o",
        // With no table around that has the name, SQLite reads the column all the same.
        "SELECT [pay - 0] FROM (SELECT pay - 0 FROM a) AS d",
    ] {
        text_refused(ddl, q, "SQLite names such a column after its text, which this name may be");
    }
    // In an ON, of a table after the join.
    text_refused(
        ddl,
        "SELECT (SELECT COUNT(*) FROM a JOIN a AS b ON b.n = [pay - 0] JOIN (SELECT pay - 0, n FROM a) AS d ON d.n = b.n) FROM o",
        "an ON that names pay - 0, which a table after its join answers to",
    );
    // Read as before: the column has an alias; the name is a plain word; the name is a column
    // of this query's own table, and the column with no alias is of a query around.
    for q in [
        "SELECT (SELECT COUNT(*) FROM (SELECT pay - 0 AS x FROM a) AS d WHERE [pay - 0] = 1) FROM o",
        "SELECT (SELECT COUNT(*) FROM (SELECT pay - 0 FROM a) AS d WHERE k = 1) FROM o",
        "SELECT (SELECT COUNT(*) FROM o AS i WHERE [pay - 0] = 1) FROM (SELECT pay - 0 FROM a) AS d",
        "SELECT [pay - 0], [count(pay)] FROM o",
    ] {
        sqlite_over(ddl, q, q).unwrap_or_else(|e| panic!("{q}\n  refused: {e}"));
    }
}

/// SQLite takes a `HAVING` only of an aggregate query, one with a `GROUP BY` or with an aggregate
/// among its select items: an aggregate in the `HAVING` itself does not make it one ("HAVING
/// clause on a non-aggregate query"). The plan would make one group of the rows.
#[test]
fn a_having_is_read_of_an_aggregate_query_alone() {
    for q in [
        "SELECT id FROM staff HAVING id > 1",
        "SELECT 1 FROM staff HAVING COUNT(*) > 0",
        "SELECT DISTINCT 1 FROM staff HAVING COUNT(*) > 0",
        "SELECT 1 FROM staff WHERE pay > 0 HAVING MAX(pay) > 0",
        "SELECT (SELECT COUNT(*) FROM team) FROM staff HAVING COUNT(*) > 0",
        "SELECT id FROM team WHERE EXISTS (SELECT 1 FROM staff HAVING COUNT(*) > 0)",
        "SELECT id FROM team WHERE id IN (SELECT 1 FROM staff HAVING MAX(pay) > 0)",
    ] {
        refused(q, "HAVING in a query with no GROUP BY and no aggregate among its select items");
    }
    for q in [
        "SELECT COUNT(*) FROM staff HAVING COUNT(*) > 0",
        "SELECT 1 + MAX(pay) FROM staff HAVING COUNT(*) > 0",
        "SELECT AVG(pay) FROM staff HAVING COUNT(*) > 0",
        "SELECT CAST(SUM(pay) AS REAL) FROM staff HAVING COUNT(*) > 0",
        "SELECT CASE WHEN COUNT(*) > 1 THEN 1 ELSE 0 END FROM staff HAVING MAX(pay) > 0",
        "SELECT IIF(MIN(pay) IS NULL, 0, 1) FROM staff HAVING COUNT(*) > 0",
        "SELECT 1 FROM staff GROUP BY team HAVING COUNT(*) > 1",
        "SELECT id FROM team WHERE EXISTS (SELECT MAX(pay) FROM staff HAVING COUNT(*) > 0)",
    ] {
        read(q);
    }
}

/// What SQLite computes otherwise than the plan's operator of the same name, or by rules the plan
/// does not state: each is refused by name, before or after the lowering.
#[test]
fn what_sqlite_means_otherwise_is_refused() {
    refused("SELECT id FROM staff WHERE TRUE", "TRUE or FALSE: to SQLite the integers 1 and 0");
    // A subquery used as a value that may return several rows: SQLite takes the first.
    refused("SELECT id FROM team WHERE id = (SELECT team FROM staff)", "a subquery used as a value that may return several rows");
    refused("SELECT (SELECT MAX(pay) FROM staff GROUP BY team) FROM team", "may return several rows");
    refused("SELECT (SELECT id FROM team UNION SELECT id FROM staff) FROM team", "may return several rows");
    read("SELECT (SELECT COUNT(*) FROM staff s WHERE s.team = t.id), (SELECT MAX(pay) FROM staff HAVING MAX(pay) > 1) FROM team t");
    // Joins SQLite reads by rules of its own, or the parser otherwise.
    refused("SELECT s.id FROM staff s JOIN team t USING (id)", "NATURAL, USING, RIGHT and FULL are not read");
    refused("SELECT s.id FROM staff s NATURAL JOIN team t", "NATURAL, USING, RIGHT and FULL are not read");
    refused("SELECT s.id FROM staff s RIGHT JOIN team t ON s.team = t.id", "NATURAL, USING, RIGHT and FULL are not read");
    refused("SELECT s.id FROM staff s FULL JOIN team t ON s.team = t.id", "NATURAL, USING, RIGHT and FULL are not read");
    // A join with no ON before another is a cross join to SQLite and to the parser.
    assert_eq!(
        queries(&read("SELECT a.id FROM staff a JOIN staff b JOIN team t ON a.team = t.id")),
        queries(&read("SELECT a.id FROM staff a CROSS JOIN staff b INNER JOIN team t ON a.team = t.id")),
    );
    refused("SELECT id FROM (SELECT id FROM staff)", "a derived table without an alias");
    refused("SELECT a.id FROM staff a JOIN team a ON a.id = 1", "two tables named a in one FROM");
    refused("SELECT id FROM staff JOIN STAFF ON 1 = 1", "two tables named staff in one FROM");
    // A select alias is a name SQLite reads in WHERE, ON, HAVING and inside a key.
    refused("SELECT pay AS p FROM staff WHERE p > 1", "the select alias p named in WHERE or ON");
    refused("SELECT s.pay AS p FROM staff s JOIN team t ON t.id = p", "the select alias p named in WHERE or ON");
    refused("SELECT pay AS p FROM staff WHERE EXISTS (SELECT 1 FROM team WHERE id = p)", "the select alias p named in WHERE or ON");
    refused("SELECT team, COUNT(*) AS n FROM staff GROUP BY team HAVING n > 1", "the select alias n named in HAVING");
    refused("SELECT pay AS p FROM staff GROUP BY COALESCE(p, 0)", "the select alias p named in a GROUP BY key");
    read("SELECT pay AS p, COUNT(*) FROM staff GROUP BY p");
    read("SELECT pay AS pay FROM staff WHERE pay > 1");
    // A value with no alias is named after its text, which a query around could spell.
    refused("SELECT d.* FROM (SELECT *, MAX(pay) FROM staff) d", "SQLite names the value after its text");
    refused("SELECT d.n FROM (SELECT pay AS \"max(pay)\", MAX(pay), id AS n FROM staff) d", "SQLite names the value after its text");
    read("SELECT d.id FROM (SELECT id, COUNT(*) FROM staff GROUP BY id) d");
    let (kind, why) = refusal_of(sqlite("SELECT \"max(pay)\" FROM (SELECT MAX(pay) FROM staff) d", "SELECT MAX(pay) FROM staff"), "a text name");
    assert!(kind == "unsupported" && why.contains("after its text, which this name may be"), "{kind}: {why}");
    // Set operations SQLite does not have, or groups otherwise than the parser.
    refused("SELECT id FROM staff INTERSECT ALL SELECT id FROM team", "SQLite has UNION, UNION ALL, INTERSECT and EXCEPT");
    refused("SELECT id FROM staff EXCEPT ALL SELECT id FROM team", "SQLite has UNION, UNION ALL, INTERSECT and EXCEPT");
    refused("SELECT id FROM staff UNION SELECT id FROM team INTERSECT SELECT id FROM team", "a set operation to the right of another");
    refused("SELECT id FROM staff UNION (SELECT id FROM team)", "a set operation to the right of another");
    refused("(SELECT id FROM staff) UNION SELECT id FROM team", "a query in parentheses as a query");
    read("SELECT id FROM staff INTERSECT SELECT id FROM team UNION SELECT staff FROM tag");
    // Under a set operation SQLite sorts by the first select item that is the column a key names,
    // under any alias, and looks on in the next query; PostgreSQL sorts by the item of that name.
    read("SELECT id, pay FROM staff UNION SELECT pay, id FROM staff ORDER BY id");
    read("SELECT pay AS id, id AS n FROM staff UNION SELECT pay, id FROM staff ORDER BY id");
    read("SELECT * FROM staff UNION SELECT * FROM staff ORDER BY pay");
    for q in [
        "SELECT id AS x, id FROM staff UNION SELECT pay, team FROM staff ORDER BY id",
        "SELECT id AS x, * FROM staff UNION SELECT id, * FROM staff ORDER BY id",
        "SELECT (id), id FROM staff UNION SELECT pay, team FROM staff ORDER BY id",
        "SELECT pay AS p FROM staff UNION SELECT id FROM staff ORDER BY id",
    ] {
        refused(q, "of a set operation: no alias of its first select list");
    }
    // To SQLite a WITH query is in reach of itself, a recursive one with the word RECURSIVE or
    // without, and of the queries of its WITH before it; to PostgreSQL the name is a table's.
    read("WITH a AS (SELECT id FROM staff), b AS (SELECT id FROM a) SELECT id FROM b");
    read("WITH staff AS (SELECT id FROM team) SELECT id FROM staff");
    for q in [
        "WITH staff AS (SELECT 1 AS id UNION SELECT id FROM staff) SELECT id FROM staff",
        "WITH staff AS (SELECT id FROM staff WHERE pay = 1) SELECT id FROM staff",
        "WITH a AS (SELECT id FROM team), team AS (SELECT id FROM staff) SELECT id FROM a",
        "WITH a AS (SELECT id FROM staff WHERE EXISTS (SELECT 1 FROM team)), team AS (SELECT id FROM staff) SELECT id FROM a",
        "WITH a AS (SELECT id FROM (SELECT id FROM A) d) SELECT id FROM a",
    ] {
        refused(q, "named in itself, or in a query of its WITH before it");
    }
    refused("WITH RECURSIVE a AS (SELECT 1 AS id UNION SELECT id FROM a) SELECT id FROM a", "WITH RECURSIVE");
    refused("VALUES (1)", "VALUES as a query");
    refused("SELECT id FROM (VALUES (1)) v", "VALUES as a query");
    // Grouping SQLite reads otherwise than PostgreSQL.
    refused("SELECT team, name FROM staff GROUP BY team", "column not functionally dependent on GROUP BY");
    refused("SELECT id FROM staff HAVING id > 1", "HAVING in a query with no GROUP BY and no aggregate");
    refused("SELECT team FROM staff GROUP BY 'x'", "the GROUP BY key 'x': a constant");
    refused("SELECT team FROM staff ORDER BY 'x'", "the ORDER BY key 'x': a constant");
    refused("SELECT team FROM staff ORDER BY -1", "the ORDER BY key -1: a constant");
    refused("SELECT team FROM staff ORDER BY (1)", "the ORDER BY key (1): a constant");
    refused("SELECT DISTINCT ON (team) team FROM staff", "DISTINCT ON");
    // Functions and operators.
    for (q, said) in [
        ("SELECT TOTAL(pay) FROM staff", "the function TOTAL"),
        ("SELECT GROUP_CONCAT(name) FROM staff", "the function GROUP_CONCAT"),
        ("SELECT IF(pay > 1, 1, 2) FROM staff", "the function IF"),
        ("SELECT UNIXEPOCH(joined) FROM staff", "the function UNIXEPOCH"),
        ("SELECT MIN(pay, 1) FROM staff", "MIN over 2 argument(s)"),
        ("SELECT MAX(DISTINCT pay) FROM staff", "MAX over 1 argument(s) with DISTINCT or ALL"),
        ("SELECT COUNT(DISTINCT *) FROM staff", "COUNT over 1 argument(s) with DISTINCT or ALL"),
        ("SELECT COALESCE(pay) FROM staff", "COALESCE over 1 argument(s)"),
        ("SELECT COUNT(*) FILTER (WHERE pay > 1) FROM staff", "COUNT with FILTER"),
        ("SELECT COUNT(*) OVER () FROM staff", "the window function COUNT"),
        ("SELECT \"count\"(*) FROM staff", "the function \"count\""),
        ("SELECT CAST(pay AS TEXT) FROM staff", "CAST to TEXT"),
        ("SELECT +pay FROM staff", "the operator + before a value"),
        ("SELECT id FROM staff WHERE name LIKE name", "LIKE with a pattern that is not a string written out"),
        ("SELECT id FROM staff WHERE name GLOB name", "the operator GLOB: not read yet"),
        ("SELECT id FROM staff WHERE (pay, team) = (1, 2)", "a row of several values"),
        ("SELECT id FROM staff WHERE pay IS team", "the operator IS: not read yet"),
        ("SELECT id FROM staff WHERE pay IS NOT DISTINCT FROM team", "not a form the SQLite dialect reads"),
        ("SELECT id FROM staff WHERE pay IN ()", "not a form the SQLite dialect reads"),
        ("SELECT id FROM staff WHERE name COLLATE NOCASE = 'a'", "not a form the SQLite dialect reads"),
        ("SELECT id FROM staff WHERE pay = ANY (SELECT id FROM team)", "not a form the SQLite dialect reads"),
        ("WITH RECURSIVE c AS (SELECT 1 AS n) SELECT n FROM c", "WITH RECURSIVE"),
        ("WITH c (n) AS (SELECT 1) SELECT n FROM c", "with a list of column names"),
        ("WITH c AS (SELECT 1 AS n), C AS (SELECT 2 AS n) SELECT n FROM c", "two WITH queries named c"),
        ("SELECT id FROM staff INDEXED BY i", "the table staff with a hint, an index or arguments"),
    ] {
        refused(q, said);
    }
}

/// The text is cut into tokens before the parser reads it, and every token is one SQLite and the
/// parser are known to cut alike. What is not is refused by name.
#[test]
fn a_token_sqlite_reads_otherwise_is_refused() {
    for (q, said) in [
        ("SELECT id FROM staff WHERE pay = ?", "a parameter is not read"),
        ("SELECT id FROM staff WHERE pay = ?1", "a parameter is not read"),
        ("SELECT id FROM staff WHERE pay = :p", "a parameter is not read"),
        ("SELECT id FROM staff WHERE pay = @p", "a parameter is not read"),
        ("SELECT id FROM staff WHERE pay = $1", "a parameter is not read in the SQLite dialect"),
        ("SELECT X'41' FROM staff", "not a token the SQLite dialect reads"),
        ("SELECT id FROM staff WHERE pay & 1 = 1", "not a token the SQLite dialect reads"),
        ("SELECT id FROM staff WHERE pay << 1 = 2", "not a token the SQLite dialect reads"),
        ("SELECT id FROM staff WHERE name -> 'a' = 'b'", "not a token the SQLite dialect reads"),
        ("SELECT id FROM staff WHERE name = E'a'", "SQLite reads a name there, an alias"),
        ("SELECT id FROM staff WHERE name IS 'x'", "IS is read before NULL and NOT NULL only"),
        ("SELECT id FROM staff WHERE name GLOB 'a*'", "of LIKE and its kin the SQLite dialect reads LIKE alone"),
        ("SELECT id FROM staff WHERE name REGEXP 'a'", "of LIKE and its kin the SQLite dialect reads LIKE alone"),
        ("SELECT id FROM staff WHERE name LIKE 'a!%' ESCAPE '!'", "LIKE with ESCAPE is not read"),
        ("SELECT id FROM staff /* a /* b */ c */", "a comment inside a comment"),
        ("SELECT id FROM staff # a comment", "not a token the SQLite dialect reads"),
        ("SELECT id FROM staff WHERE pay = 1x", "right after a number"),
        ("SELECT id FROM staff WHERE name = 'a\0b'", "a NUL character"),
    ] {
        refused(q, said);
    }
    // What the list holds: comments, a string over several lines or with a backslash, which is no
    // escape, and the comparison signs.
    read("SELECT id -- the row id\nFROM staff /* every\nrow */ WHERE name <> 'a\\b' AND name != 'two\nlines' AND pay >= -1");
}
