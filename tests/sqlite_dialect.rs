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
            r#"SELECT "id" FROM "team" WHERE "budget" > 3 AND "budget" <> - 1"#,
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
    refused("SELECT ABS(id) AS h FROM staff", "the function ABS");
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
    let unread = format!("{LITE_DDL}\nSELECT pay + 1 FROM staff ORDER BY 1;\nSELECT pay + 1 FROM staff;\n");
    assert_eq!(pair_orderings(&unread, Dialect::Sqlite).map(|f| f.order), Some(Order::Unordered(Unordered::OneSide)));
    let unread = format!("{LITE_DDL}\nSELECT pay + 1 FROM staff ORDER BY 1;\nSELECT 1 + pay FROM staff ORDER BY 1 DESC;\n");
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
    table_refused("CREATE TABLE t (a INTEGER); CREATE INDEX i ON t (a);", "the SQLite dialect reads CREATE TABLE and a pair of SELECT statements");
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
    // A float beside an integer column, and an integer column beside a float one: SQLite compares
    // the two numbers as they are, and the plan would make the integer a float.
    refused("SELECT id FROM staff WHERE pay = 1.0", "SQLite compares the two numbers as they are");
    refused("SELECT id FROM staff WHERE pay < rate", "an integer held against a float");
    refused("SELECT id FROM staff WHERE pay = (SELECT MAX(budget) FROM team)", "SQLite compares the two numbers as they are");
    // A sum of floats is the order SQLite read the rows in.
    refused("SELECT SUM(rate) FROM staff", "SUM adds in floating point");
}

/// SQLite compares two values of two kinds by the affinity of their columns and by their class. No
/// plan says that, so every operation over two kinds is refused: a string is a string here, and
/// never the number PostgreSQL would read it as.
#[test]
fn two_kinds_do_not_meet() {
    for q in [
        "SELECT id FROM staff WHERE '1' = 1",
        "SELECT id FROM staff WHERE pay = '1'",
        "SELECT id FROM staff WHERE name = 1",
        "SELECT id FROM staff WHERE name > pay",
        "SELECT id FROM staff WHERE pay IN (1, '2')",
        "SELECT id FROM staff WHERE pay BETWEEN '1' AND 2",
        "SELECT id FROM staff WHERE COALESCE(pay, '0') = 0",
        "SELECT CASE WHEN pay > 1 THEN pay ELSE 'none' END FROM staff",
        "SELECT COALESCE(name, 1) FROM staff",
        "SELECT id FROM staff WHERE pay IN (SELECT name FROM staff)",
        "SELECT id FROM staff WHERE pay = (SELECT MAX(name) FROM staff)",
        "SELECT id FROM staff WHERE CASE name WHEN 1 THEN pay ELSE 0 END = 1",
    ] {
        refused(q, "a conversion of an integer to VARCHAR");
    }
    refused("SELECT pay FROM staff UNION SELECT name FROM staff", "set operation over columns of type INTEGER and VARCHAR");
    refused("SELECT pay FROM staff UNION SELECT '1' FROM staff", "set operation over columns of type INTEGER and VARCHAR");
    refused("SELECT id FROM team WHERE budget = '1.5'", "an integer held against a float");
    // A column declared a date has the affinity NUMERIC: a string that reads as a number is held
    // against it as the number. It is compared with its like, and with nothing else.
    read("SELECT s.id FROM staff s JOIN team t ON s.team = t.id WHERE s.joined < t.founded OR s.joined = t.founded");
    read("SELECT COALESCE(joined, joined) FROM staff WHERE joined IN (SELECT founded FROM team)");
    for q in [
        "SELECT id FROM staff WHERE joined = '2020-01-01'",
        "SELECT id FROM staff WHERE joined = name",
        "SELECT id FROM staff WHERE joined BETWEEN '2020' AND '2021'",
        "SELECT COALESCE(joined, 'never') FROM staff",
        "SELECT joined FROM staff UNION SELECT name FROM staff",
        "SELECT id FROM staff WHERE name IN (SELECT founded FROM team)",
    ] {
        refused(q, "a string of a column declared a date");
    }
    refused("SELECT id FROM staff WHERE joined = 2020", "a conversion of an integer to VARCHAR");
    // NULL written out is of every kind.
    read("SELECT COALESCE(pay, NULL), CASE WHEN pay > 1 THEN name END FROM staff WHERE joined = NULL OR pay IN (1, NULL)");
    read("SELECT NULL, name FROM staff UNION SELECT name, NULL FROM staff");
}

/// What SQLite computes otherwise than the plan's operator of the same name, or by rules the plan
/// does not state: each is refused by name, before or after the lowering.
#[test]
fn what_sqlite_means_otherwise_is_refused() {
    // To SQLite a condition is the integer 1 or 0, and a number a condition.
    refused("SELECT pay > 1 FROM staff", "the condition pay > 1 where a value stands");
    refused("SELECT id FROM staff WHERE (pay > 1) = (pay > 2)", "where a value stands");
    refused("SELECT id FROM staff WHERE pay", "the value pay where a condition stands");
    refused("SELECT id FROM staff WHERE NOT pay", "where a condition stands");
    refused("SELECT id FROM staff WHERE NULL", "where a condition stands");
    refused("SELECT id FROM staff WHERE (SELECT COUNT(*) FROM team)", "where a condition stands");
    refused("SELECT COUNT(pay > 1) FROM staff", "where a value stands");
    refused("SELECT CASE WHEN pay THEN 1 ELSE 2 END FROM staff", "where a condition stands");
    refused("SELECT CASE pay > 1 WHEN 1 THEN 1 ELSE 2 END FROM staff", "where a value stands");
    refused("SELECT id FROM staff WHERE TRUE", "TRUE or FALSE: to SQLite the integers 1 and 0");
    refused("SELECT id FROM staff ORDER BY pay > 1", "where a value stands");
    // A subquery used as a value that may return several rows: SQLite takes the first.
    refused("SELECT id FROM team WHERE id = (SELECT team FROM staff)", "a subquery used as a value that may return several rows");
    refused("SELECT (SELECT MAX(pay) FROM staff GROUP BY team) FROM team", "may return several rows");
    refused("SELECT (SELECT id FROM team UNION SELECT id FROM staff) FROM team", "may return several rows");
    read("SELECT (SELECT COUNT(*) FROM staff s WHERE s.team = t.id), (SELECT MAX(pay) FROM staff HAVING MAX(pay) > 1) FROM team t");
    // The rows a LIMIT keeps follow SQLite's order of NULLs and of ties.
    refused("SELECT id FROM staff ORDER BY pay LIMIT 1", "LIMIT or OFFSET");
    refused("SELECT id FROM staff LIMIT 1 OFFSET 2", "LIMIT or OFFSET");
    refused("SELECT id FROM staff WHERE EXISTS (SELECT 1 FROM team LIMIT 1)", "LIMIT or OFFSET");
    // Joins SQLite reads by rules of its own, or the parser otherwise.
    refused("SELECT s.id FROM staff s, team t", "a comma between tables");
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
    assert_eq!(kind, "schema", "{why}");
    // A name in double quotes that names no column is a string to SQLite.
    let (kind, why) = refusal_of(sqlite("SELECT id FROM staff WHERE name = \"ann\"", "SELECT id FROM staff WHERE name = 'ann'"), "a string in double quotes");
    assert_eq!(kind, "schema", "{why}");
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
        ("SELECT AVG(pay) FROM staff", "the function AVG"),
        ("SELECT TOTAL(pay) FROM staff", "the function TOTAL"),
        ("SELECT GROUP_CONCAT(name) FROM staff", "the function GROUP_CONCAT"),
        ("SELECT IFNULL(pay, 0) FROM staff", "the function IFNULL"),
        ("SELECT IIF(pay > 1, 1, 2) FROM staff", "the function IIF"),
        ("SELECT NULLIF(pay, 0) FROM staff", "the function NULLIF"),
        ("SELECT LENGTH(name) FROM staff", "the function LENGTH"),
        ("SELECT STRFTIME('%Y', joined) FROM staff", "the function STRFTIME"),
        ("SELECT MIN(pay, 1) FROM staff", "MIN over 2 argument(s)"),
        ("SELECT MAX(DISTINCT pay) FROM staff", "MAX over 1 argument(s) with DISTINCT or ALL"),
        ("SELECT COUNT(DISTINCT *) FROM staff", "COUNT over 1 argument(s) with DISTINCT or ALL"),
        ("SELECT COALESCE(pay) FROM staff", "COALESCE over 1 argument(s)"),
        ("SELECT COUNT(*) FILTER (WHERE pay > 1) FROM staff", "COUNT with FILTER"),
        ("SELECT COUNT(*) OVER () FROM staff", "the window function COUNT"),
        ("SELECT \"count\"(*) FROM staff", "the function \"count\""),
        ("SELECT CAST(pay AS TEXT) FROM staff", "CAST: not read yet"),
        ("SELECT id FROM staff WHERE name LIKE name", "LIKE: not read yet"),
        ("SELECT id FROM staff WHERE name GLOB name", "the operator GLOB: not read yet"),
        ("SELECT id FROM staff WHERE (pay, team) = (1, 2)", "a row of several values"),
        ("SELECT -pay FROM staff", "`-` before pay: arithmetic is not read yet"),
        ("SELECT pay - 1 FROM staff", "the operator -: not read yet"),
        ("SELECT pay * 2 FROM staff", "the operator *: not read yet"),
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
        ("SELECT name || 'x' FROM staff", "`||` is not read yet"),
        ("SELECT pay + 1 FROM staff", "arithmetic is not read yet"),
        ("SELECT pay / 2 FROM staff", "arithmetic is not read yet"),
        ("SELECT pay % 2 FROM staff", "arithmetic is not read yet"),
        ("SELECT id FROM staff WHERE pay == 1", "write `=`"),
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
        ("SELECT id FROM staff WHERE name LIKE 'a%'", "LIKE and its kin are not read yet"),
        ("SELECT id FROM staff WHERE name GLOB 'a*'", "LIKE and its kin are not read yet"),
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
